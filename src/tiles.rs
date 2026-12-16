use crate::{explore::Camera, geometry::Rect};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::Read,
    path::Path,
    sync::{mpsc, Arc, Condvar, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const TILE_BYTES: u64 = 512 * 1024;
const MAX_DISK: u64 = 96 * 1024 * 1024;
pub const GPU_TILES: usize = 44;
const DEFAULT_URL: &str = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Tile(pub i32, pub i32, pub i32);

pub fn viewport(camera: Camera, rect: Rect) -> Vec<(Tile, Rect)> {
    let z = (camera.zoom + 1).clamp(0, 18);
    let width = 1 << z;
    let step = camera.extent() / f64::from(width);
    let x = f64::from(rect.cx()) - camera.x * camera.extent();
    let y = f64::from(rect.cy()) - camera.y * camera.extent();
    let range = |start: f32, end: f32, origin: f64| {
        ((f64::from(start) - origin) / step).floor() as i32
            ..((f64::from(end) - origin) / step).ceil() as i32
    };
    let mut tiles = Vec::new();
    for row in range(rect.y, rect.y + rect.h, y).filter(|row| (0..width).contains(row)) {
        for column in range(rect.x, rect.x + rect.w, x) {
            tiles.push((
                Tile(z, column.rem_euclid(width), row),
                Rect::new(
                    (x + f64::from(column) * step) as f32,
                    (y + f64::from(row) * step) as f32,
                    step as f32 + 0.5,
                    step as f32 + 0.5,
                ),
            ));
        }
    }
    tiles.sort_by(|(_, a), (_, b)| {
        let score = |r: &Rect| (r.cx() - rect.cx()).powi(2) + (r.cy() - rect.cy()).powi(2);
        score(a).total_cmp(&score(b))
    });
    tiles
}

#[derive(Deserialize)]
struct Provider {
    template: String,
    attribution: String,
}

impl Provider {
    fn configured(path: &Path) -> Self {
        let fallback = || Self {
            template: DEFAULT_URL.into(),
            attribution: "© OpenStreetMap contributors".into(),
        };
        if crate::sdl::TV {
            return match fs::symlink_metadata(path.join("map-provider.json")) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => fallback(),
                _ => Self {
                    template: String::new(),
                    attribution: "Natural Earth".into(),
                },
            };
        }
        let Ok(bytes) = fs::read(path.join("map-provider.json")) else {
            return fallback();
        };
        let Some(value) = (bytes.len() <= 4096)
            .then(|| serde_json::from_slice::<Self>(&bytes).ok())
            .flatten()
        else {
            return fallback();
        };
        if value.attribution.is_empty()
            || value.attribution.len() > 90
            || value.attribution.chars().any(char::is_control)
            || !["{z}", "{x}", "{y}"]
                .into_iter()
                .all(|token| value.template.matches(token).count() == 1)
        {
            return fallback();
        }
        let Ok(url) = url::Url::parse(&value.url(Tile(1, 0, 0))) else {
            return fallback();
        };
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return fallback();
        }
        value
    }
    fn url(&self, Tile(z, x, y): Tile) -> String {
        self.template
            .replace("{z}", &z.to_string())
            .replace("{x}", &x.to_string())
            .replace("{y}", &y.to_string())
    }
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Tile>,
    wanted: HashSet<Tile>,
    fetching: Option<Tile>,
    closed: bool,
}

pub struct Tiles {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    output: mpsc::Receiver<(Tile, Option<RgbaImage>)>,
    rejected: HashMap<Tile, Instant>,
    pub attribution: String,
    pub unavailable: bool,
}

impl Tiles {
    pub fn new(path: &Path, demo: bool) -> Self {
        let provider = Provider::configured(path);
        let attribution = if demo {
            "Map tile fixture".into()
        } else {
            provider.attribution.clone()
        };
        let digest = ring::digest::digest(&ring::digest::SHA256, provider.template.as_bytes());
        let cache = path.join("map-tiles").join(
            digest.as_ref()[..8]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        );
        let (sender, output) = mpsc::sync_channel(5);
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let worker = queue.clone();
        let _ = std::thread::Builder::new()
            .name("uxphotos-tiles".into())
            .spawn(move || {
                let agent = ureq::AgentBuilder::new()
                    .try_proxy_from_env(false)
                    .redirects(0)
                    .max_idle_connections(0)
                    .resolver(crate::network::resolve_map)
                    .timeout(Duration::from_secs(5))
                    .user_agent(concat!(
                        "UxPhotos/",
                        env!("CARGO_PKG_VERSION"),
                        " (com.github.depius.uxphotos)"
                    ))
                    .build();
                let mut throttle = Instant::now();
                let mut blocked_until = Instant::now();
                let world = demo.then(|| {
                    image::load_from_memory(include_bytes!("../assets/world-natural-earth.png"))
                        .unwrap()
                        .to_rgba8()
                });
                loop {
                    let mut state = worker
                        .1
                        .wait_while(worker.0.lock().unwrap(), |s| {
                            !s.closed && s.pending.is_empty()
                        })
                        .unwrap();
                    if state.closed {
                        break;
                    }
                    let key = state.pending.pop_front().unwrap();
                    state.fetching = Some(key);
                    drop(state);
                    let left = throttle.saturating_duration_since(Instant::now());
                    if !demo && !left.is_zero() {
                        std::thread::sleep(left);
                    }
                    let wanted = || worker.0.lock().unwrap().wanted.contains(&key);
                    let result = if !wanted() {
                        None
                    } else if demo {
                        Some(fixture(key, world.as_ref().unwrap()))
                    } else {
                        load(&agent, &provider, &cache, key, &mut blocked_until)
                    };
                    throttle = Instant::now() + Duration::from_millis(100);
                    if wanted() && sender.send((key, result)).is_err() {
                        break;
                    }
                    worker.0.lock().unwrap().fetching = None;
                }
            });
        Self {
            queue,
            output,
            rejected: HashMap::new(),
            attribution,
            unavailable: false,
        }
    }

    pub fn ask(&mut self, tiles: &[(Tile, Rect)], has: impl Fn(Tile) -> bool) {
        self.rejected
            .retain(|_, at| at.elapsed() < Duration::from_secs(25));
        let mut state = self.queue.0.lock().unwrap();
        let mut wanted = HashSet::new();
        let mut pending = VecDeque::new();
        for &(key, _) in tiles {
            if wanted.insert(key)
                && !has(key)
                && !self.rejected.contains_key(&key)
                && state.fetching != Some(key)
            {
                pending.push_back(key);
            }
        }
        state.wanted = wanted;
        state.pending = pending;
        self.queue.1.notify_one();
    }

    pub fn take(&mut self) -> Option<(Tile, RgbaImage)> {
        while let Ok((key, value)) = self.output.try_recv() {
            if !self.queue.0.lock().unwrap().wanted.contains(&key) {
                continue;
            }
            if let Some(image) = value {
                self.unavailable = false;
                return Some((key, image));
            }
            self.rejected.insert(key, Instant::now());
            self.unavailable = true;
        }
        None
    }

    pub fn pending(&self) -> usize {
        let state = self.queue.0.lock().unwrap();
        state.pending.len() + usize::from(state.fetching.is_some())
    }
}

impl Drop for Tiles {
    fn drop(&mut self) {
        let mut state = self.queue.0.lock().unwrap();
        state.closed = true;
        state.wanted.clear();
        self.queue.1.notify_all();
    }
}

#[derive(Default, Deserialize, Serialize)]
struct Cached {
    expires: u64,
    etag: Option<String>,
    modified: Option<String>,
}

fn time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn load(
    agent: &ureq::Agent,
    provider: &Provider,
    cache: &Path,
    Tile(z, x, y): Tile,
    blocked_until: &mut Instant,
) -> Option<RgbaImage> {
    let path = cache.join(format!("{z}-{x}-{y}.tile"));
    let cached = fs::File::open(&path).ok().and_then(|file| {
        let mut contents = Vec::new();
        file.take(TILE_BYTES + 2048)
            .read_to_end(&mut contents)
            .ok()?;
        let split = contents.iter().position(|byte| *byte == b'\n')?;
        let meta = serde_json::from_slice::<Cached>(&contents[..split]).ok()?;
        Some((meta, contents.split_off(split + 1)))
    });
    let old = cached
        .as_ref()
        .and_then(|(meta, bytes)| decode(bytes).map(|image| (meta, image)));
    if let Some((meta, image)) = old.as_ref() {
        if meta.expires > time() {
            return Some(image.clone());
        }
    }
    if provider.template.is_empty() || !crate::network::maps_allowed() {
        return None;
    }
    if Instant::now() < *blocked_until {
        return old.map(|(_, image)| image);
    }
    let mut request = agent.get(&provider.url(Tile(z, x, y)));
    if let Some((meta, _)) = &old {
        if let Some(etag) = &meta.etag {
            request = request.set("If-None-Match", etag);
        }
        if let Some(date) = &meta.modified {
            request = request.set("If-Modified-Since", date);
        }
    }
    let response = match request.call() {
        Ok(value) => value,
        Err(ureq::Error::Status(429 | 403 | 503, response)) => {
            let retry = response
                .header("Retry-After")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(60)
                .clamp(30, 3600);
            *blocked_until = Instant::now() + Duration::from_secs(retry);
            return old.map(|(_, image)| image);
        }
        Err(_) => return old.map(|(_, image)| image),
    };
    let control = response.header("Cache-Control").unwrap_or("");
    let no_store = control
        .split(',')
        .any(|v| v.trim().eq_ignore_ascii_case("no-store"));
    let no_cache = control
        .split(',')
        .any(|v| v.trim().eq_ignore_ascii_case("no-cache"));
    let max_age = control.split(',').find_map(|value| {
        value
            .trim()
            .strip_prefix("max-age=")?
            .trim_matches('"')
            .parse::<u64>()
            .ok()
    });
    let age = response
        .header("Age")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let expiration = if no_cache {
        time()
    } else if let Some(life) = max_age {
        time().saturating_add(life.saturating_sub(age))
    } else {
        response
            .header("Expires")
            .and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok())
            .map_or(time() + 7 * 86400, |d| d.timestamp().max(0) as u64)
    };
    let valid_header = |name| {
        response
            .header(name)
            .filter(|s| s.len() <= 256 && !s.chars().any(char::is_control))
            .map(str::to_owned)
    };
    let mut meta = Cached {
        expires: expiration,
        etag: valid_header("ETag"),
        modified: valid_header("Last-Modified"),
    };
    let data = if response.status() == 304 {
        let (previous, bytes) = cached?;
        meta.etag = meta.etag.or(previous.etag);
        meta.modified = meta.modified.or(previous.modified);
        bytes
    } else if response.status() == 200 {
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(TILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        bytes
    } else {
        return old.map(|(_, image)| image);
    };
    let image = decode(&data)?;
    if no_store {
        let _ = fs::remove_file(path);
    } else if fs::create_dir_all(cache).is_ok() {
        let mut body = serde_json::to_vec(&meta).ok()?;
        body.push(b'\n');
        body.extend_from_slice(&data);
        let _ = crate::runtime::save_private(&path, &body);
        trim(cache);
    }
    Some(image)
}

fn decode(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.len() as u64 > TILE_BYTES
        || bytes.get(..8)? != b"\x89PNG\r\n\x1a\n"
        || bytes.get(16..24)? != [0, 0, 1, 0, 0, 0, 1, 0]
    {
        return None;
    }
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()
        .map(|image| image.to_rgba8())
}

fn trim(cache: &Path) {
    let Ok(reader) = fs::read_dir(cache) else {
        return;
    };
    let mut files: Vec<_> = reader
        .flatten()
        .filter_map(|file| {
            let meta = file.metadata().ok()?;
            (meta.is_file() && file.path().extension().is_some_and(|ext| ext == "tile")).then(
                || {
                    (
                        meta.modified().unwrap_or(UNIX_EPOCH),
                        meta.len(),
                        file.path(),
                    )
                },
            )
        })
        .collect();
    let mut total = files.iter().map(|f| f.1).sum::<u64>();
    if total <= MAX_DISK {
        return;
    }
    files.sort_unstable_by_key(|f| f.0);
    for (_, size, path) in files {
        if total <= MAX_DISK {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

fn fixture(Tile(z, x, y): Tile, world: &RgbaImage) -> RgbaImage {
    // Distinct deterministic tile imagery for panning and zoom tests. No public tile
    // service is contacted by the simulator's automated capture.
    RgbaImage::from_fn(256, 256, |a, b| {
        if z <= 4 {
            let span = 256 << z;
            let px = (x as u32 * 256 + a) * world.width() / span;
            let py = (y as u32 * 256 + b) * world.height() / span;
            return *world.get_pixel(px, py);
        }
        let grid = a % 64 == 0 || b % 64 == 0;
        let road = (a as i32 - (b as i32 * 2 + 23 * x + 11 * y).rem_euclid(256)).abs() < 3;
        let river = (a as i32 - (b as i32 / 2 + y * 13).rem_euclid(256)).abs() < 9;
        let tint = (x + 2 * y + z).rem_euclid(4) as u8;
        image::Rgba(if road {
            [250, 238, 199, 255]
        } else if river {
            [135, 194, 228, 255]
        } else if grid {
            [186, 205, 170, 255]
        } else {
            [221 - tint * 5, 232 - tint * 4, 207, 255]
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximum_zoom_preserves_tile_alignment_at_the_date_line() {
        let camera = Camera {
            x: 0.999_999,
            y: 0.5,
            zoom: 17,
        };
        let rect = Rect::new(0.0, 0.0, 1200.0, 800.0);
        let tiles = viewport(camera, rect);
        let span = 1 << 18;
        assert!(tiles.iter().any(|(tile, _)| tile.1 == span - 1));
        assert!(tiles.iter().any(|(tile, _)| tile.1 == 0));
        for (_, tile_rect) in &tiles {
            assert!((tile_rect.w - 250.5).abs() < 0.01);
        }
        let mut row = tiles
            .iter()
            .filter(|(tile, _)| tile.2 == span / 2)
            .map(|(_, rect)| rect.x)
            .collect::<Vec<_>>();
        row.sort_by(|a, b| a.total_cmp(b));
        assert!(row.windows(2).all(|a| (a[1] - a[0] - 250.0).abs() < 0.01));
    }
}
