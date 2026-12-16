use crate::{
    geometry::Rect,
    library_index::{self, Filter, MapQuery, Query, Summary},
    model::{Collection, Item, Kind, Settings, SortOrder, Space},
    synology::Error,
    work::Source,
};
use chrono::{Datelike, Local, NaiveDate};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

const INDEX_LIFETIME: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapDate {
    All,
    Year(i32),
    Month(i32, u32),
    Range(NaiveDate, NaiveDate),
}

impl MapDate {
    pub fn contains(self, date: Option<NaiveDate>) -> bool {
        match self {
            Self::All => true,
            Self::Year(year) => date.is_some_and(|date| date.year() == year),
            Self::Month(year, month) => {
                date.is_some_and(|date| date.year() == year && date.month() == month)
            }
            Self::Range(start, end) => {
                date.is_some_and(|date| (start.min(end)..=start.max(end)).contains(&date))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapFilters {
    pub album: Option<(Space, u64)>,
    pub place: Option<(Space, u64)>,
    pub subject: Option<(Space, u64, u64)>,
    pub date: MapDate,
    pub route: bool,
}

impl Default for MapFilters {
    fn default() -> Self {
        Self {
            album: None,
            place: None,
            subject: None,
            date: MapDate::All,
            route: false,
        }
    }
}

impl MapFilters {
    pub fn draw_route(self) -> bool {
        self.route
            && (self.album.is_some()
                || self.place.is_some()
                || !matches!(self.date, MapDate::All | MapDate::Year(_)))
    }
}

#[derive(Clone)]
pub struct Album {
    pub scope: Space,
    pub id: u64,
    pub title: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MapPanel {
    #[default]
    None,
    Albums,
    Dates,
    Months(i32),
    Range,
}

pub const ROUTE_LIMIT: usize = 1200;

pub fn photo_route(points: impl IntoIterator<Item = (f64, f64, i64)>) -> Vec<Vec<(f64, f64)>> {
    let mut segments: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut previous: Option<(f64, f64, i64)> = None;
    let mut vertices = 0;
    for (x, y, time) in points {
        let split = previous.is_none_or(|(_, _, before)| time.saturating_sub(before) > 18 * 3600);
        let duplicate = previous.is_some_and(|(a, b, _)| {
            ((x - a + 0.5).rem_euclid(1.0) - 0.5).abs() < 0.000015 && (y - b).abs() < 0.000015
        });
        previous = Some((x, y, time));
        if split {
            segments.push(Vec::new());
        }
        if split || !duplicate {
            segments.last_mut().unwrap().push((x, y));
            vertices += 1;
            if vertices >= ROUTE_LIMIT {
                break;
            }
        }
    }
    segments.retain(|segment| segment.len() >= 2);
    segments
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum PlaceGrouping {
    Detailed = 0,
    #[default]
    Cities = 1,
    Countries = 2,
}

impl PlaceGrouping {
    pub fn from_key(key: u64) -> Self {
        match key >> 60 {
            1 => Self::Cities,
            2 => Self::Countries,
            _ => Self::Detailed,
        }
    }

    pub fn label(self, language: crate::model::Language) -> &'static str {
        match self {
            Self::Cities => language.say("Cities", "Mesta"),
            Self::Countries => language.say("Countries", "Države"),
            Self::Detailed => language.say("Detailed", "Podrobno"),
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Location {
    lat: f64,
    lon: f64,
    pub label: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub geocoding_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
}

impl std::fmt::Debug for Location {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[private location]")
    }
}

impl Location {
    pub fn new(lat: f64, lon: f64, label: Option<String>) -> Option<Self> {
        ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some(Self {
            lat,
            lon,
            label,
            description: None,
            geocoding_id: None,
            city: None,
            region: None,
            country: None,
        })
    }

    pub fn project(&self) -> (f64, f64) {
        let latitude = self.lat.clamp(-85.05112878, 85.05112878).to_radians();
        (
            ((self.lon + 180.0) / 360.0).rem_euclid(1.0),
            ((1.0 - latitude.tan().asinh() / std::f64::consts::PI) / 2.0)
                .clamp(0.0, 1.0 - f64::EPSILON),
        )
    }

    fn named_place(&self) -> Option<&str> {
        self.description
            .as_deref()
            .filter(|label| !label.trim().is_empty())
            .or_else(|| {
                self.label
                    .as_deref()
                    .filter(|label| !label.trim().is_empty())
            })
    }

    pub fn place_key(&self) -> u64 {
        if let Some(name) = self.named_place() {
            let normalized = name
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            let hash = ring::digest::digest(&ring::digest::SHA256, normalized.as_bytes());
            return (u64::from_le_bytes(hash.as_ref()[..8].try_into().unwrap()) & ((1 << 62) - 1))
                | (1 << 62);
        }
        let (lat, lon) = self.place_cell();
        (lat << 12) | lon
    }

    fn group_parts(&self, grouping: PlaceGrouping) -> Option<[Option<&str>; 3]> {
        let country = self.country.as_deref()?;
        Some(match grouping {
            PlaceGrouping::Cities => [
                Some(self.city.as_deref()?),
                self.region.as_deref(),
                Some(country),
            ],
            PlaceGrouping::Countries => [Some(country), None, None],
            PlaceGrouping::Detailed => return None,
        })
    }

    pub fn group_key(&self, grouping: PlaceGrouping) -> u64 {
        if grouping == PlaceGrouping::Detailed {
            return self.place_key();
        }
        let id = self.group_parts(grouping).map_or_else(
            || {
                // Separate incomplete metadata from real named groups.
                self.place_key() | (1 << 59)
            },
            |parts| {
                let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
                for value in parts {
                    for word in value.unwrap_or_default().split_whitespace() {
                        hash.update(word.to_lowercase().as_bytes());
                        hash.update(b" ");
                    }
                    hash.update(b"\0");
                }
                u64::from_le_bytes(hash.finish().as_ref()[..8].try_into().unwrap())
                    & ((1 << 59) - 1)
            },
        );
        ((grouping as u64) << 60) | (id & ((1 << 60) - 1))
    }

    pub fn group_title(&self, grouping: PlaceGrouping) -> String {
        self.group_parts(grouping).map_or_else(
            || self.place_title(),
            |parts| {
                [parts[0], parts[2]]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        )
    }

    fn place_cell(&self) -> (u64, u64) {
        (
            (((self.lat + 90.) * 8.).floor() as u64).min(1439),
            (((self.lon + 180.) * 8.).floor() as u64).min(2879),
        )
    }

    pub fn place_title(&self) -> String {
        self.named_place().map(str::to_owned).unwrap_or_else(|| {
            let (lat, lon) = self.place_cell();
            format!(
                "{:.2}°, {:.2}°",
                (lat as f64 + 0.5) / 8. - 90.,
                (lon as f64 + 0.5) / 8. - 180.
            )
        })
    }
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Camera {
    pub x: f64,
    pub y: f64,
    pub zoom: i32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            x: 0.53,
            y: 0.40,
            zoom: 1,
        }
    }
}

impl Camera {
    pub fn extent(self) -> f64 {
        500.0 * 2.0f64.powi(self.zoom)
    }

    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.x = (self.x + dx / self.extent()).rem_euclid(1.0);
        self.y = (self.y + dy / self.extent()).clamp(0.0, 1.0);
    }

    pub fn zoom(&mut self, delta: i32) {
        self.zoom = (self.zoom + delta).clamp(0, 17);
    }

    pub fn validated(self) -> Option<Self> {
        ((0.0..1.0).contains(&self.x)
            && (0.0..=1.0).contains(&self.y)
            && (0..=17).contains(&self.zoom))
        .then_some(self)
    }

    pub fn fit_points(mut points: Vec<(f64, f64)>, rect: Rect) -> Option<Self> {
        if points.is_empty() {
            return None;
        }
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (end, start, _) = (0..points.len())
            .map(|i| {
                let current = points[i].0;
                let next = points[(i + 1) % points.len()].0
                    + if i + 1 == points.len() { 1.0 } else { 0.0 };
                (current, next, next - current)
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .unwrap();
        let span = (end + 1.0 - start).max(0.0);
        let min = points.iter().map(|p| p.1).fold(1.0, f64::min);
        let max = points.iter().map(|p| p.1).fold(0.0, f64::max);
        let scale = (f64::from((rect.w - 196.0).max(50.0)) / span.max(0.00001))
            .min(f64::from((rect.h - 196.0).max(50.0)) / (max - min).max(0.00001));
        let zoom = if span < 1e-8 && max - min < 1e-8 {
            8
        } else {
            (scale / 500.0).log2().floor() as i32
        };
        Some(Self {
            x: ((start + end + 1.0) / 2.0).rem_euclid(1.0),
            y: ((min + max) / 2.0).clamp(0.0, 1.0),
            zoom: zoom.clamp(0, 16),
        })
    }

    pub fn screen(self, rect: Rect, x: f64, y: f64) -> (f32, f32) {
        let dx = (x - self.x + 0.5).rem_euclid(1.0) - 0.5;
        (
            rect.cx() + (dx * self.extent()) as f32,
            rect.cy() + ((y - self.y) * self.extent()) as f32,
        )
    }
}

pub struct Cluster {
    pub position: (f32, f32),
    pub members: Vec<usize>,
    pub count: usize,
    pub filter: Option<Filter>,
}
impl Cluster {
    pub fn location_label<'a>(&self, items: &'a [Item]) -> Option<&'a str> {
        if self.filter.is_some() && self.count > 1 {
            return None;
        }
        let label_at = |index: usize| items.get(index)?.geo.as_ref()?.label.as_deref();
        let label = label_at(*self.members.first()?)?;
        self.members
            .iter()
            .all(|&index| label_at(index) == Some(label))
            .then_some(label)
    }

    pub fn years(&self, items: &[Item]) -> Option<(i32, i32)> {
        if self.filter.is_some() && self.count > 1 {
            return None;
        }
        let mut years = self
            .members
            .iter()
            .filter_map(|&index| items.get(index)?.captured.and_then(local_day))
            .map(|d| d.year());
        let first = years.next()?;
        Some(years.fold((first, first), |(lo, hi), year| {
            (lo.min(year), hi.max(year))
        }))
    }
}

pub fn clusters(
    items: &[Item],
    scope: Option<Space>,
    camera: Camera,
    rect: Rect,
    filters: MapFilters,
) -> Vec<Cluster> {
    // World-aligned cells produce stable membership during panning. A second x
    // boundary at the date line is avoided by centering the first cell there.
    let columns = (camera.extent() / 67.0).ceil() as i32;
    let mut groups = BTreeMap::<(i32, i32), (f64, f64, Vec<usize>)>::new();
    for (index, item) in items.iter().enumerate() {
        if !matches_map(item, scope, filters) {
            continue;
        }
        let Some(location) = item.geo.as_ref() else {
            continue;
        };
        let (x, y) = location.project();
        let column = ((x * f64::from(columns) + 0.5).floor() as i32).rem_euclid(columns);
        let row = (y * f64::from(columns)).floor() as i32;
        let entry = groups.entry((column, row)).or_default();
        entry.0 += if column == 0 && x > 0.5 { x - 1.0 } else { x };
        entry.1 += y;
        entry.2.push(index);
    }
    groups
        .into_values()
        .filter_map(|(x, y, members)| {
            let count = members.len() as f64;
            let position = camera.screen(rect, x / count, y / count);
            rect.inset(26.0)
                .contains(position.0, position.1)
                .then_some(Cluster {
                    position,
                    count: members.len(),
                    members,
                    filter: None,
                })
        })
        .collect()
}

fn matches_map(item: &Item, scope: Option<Space>, filters: MapFilters) -> bool {
    filters
        .album
        .map(|album| album.0)
        .or_else(|| filters.place.map(|place| place.0))
        .or_else(|| filters.subject.map(|subject| subject.0))
        .or(scope)
        .is_none_or(|space| space == item.space)
        && filters.album.is_none_or(|(space, id)| {
            if (space, id) == (Space::Personal, 0) {
                item.id < 14 && item.id % 7 < 3
            } else {
                id % 3 == item.id % 3
            }
        })
        && filters.place.is_none_or(|(space, id)| {
            item.space == space
                && item
                    .geo
                    .as_ref()
                    .is_some_and(|geo| geo.group_key(PlaceGrouping::from_key(id)) == id)
        })
        && filters.subject.is_none_or(|(space, id, _)| {
            item.space == space && item.id >= id && item.id < id + (27 - id % 6)
        })
        && filters.date.contains(item.captured.and_then(local_day))
}

pub fn matches_day(
    items: &[Item],
    today: NaiveDate,
    settings: &Settings,
) -> BTreeMap<i32, Vec<usize>> {
    let mut matched = BTreeMap::<i32, Vec<usize>>::new();
    if !settings.memories_enabled {
        return matched;
    }
    for (i, item) in items.iter().enumerate() {
        if !item.kind.media()
            || (!settings.memories_shared && item.space != Space::Personal)
            || (!settings.memories_videos && item.kind == Kind::Video)
        {
            continue;
        }
        let Some(day) = item.captured.and_then(local_day) else {
            continue;
        };
        if day.year() < today.year()
            && day.month() == today.month()
            && day.day() == today.day()
            && !settings.hidden_memory_years.contains(&day.year())
        {
            matched.entry(day.year()).or_default().push(i);
        }
    }
    matched
}

pub fn local_day(seconds: i64) -> Option<NaiveDate> {
    chrono::DateTime::from_timestamp(seconds, 0).map(|time| time.with_timezone(&Local).date_naive())
}

struct Scan {
    active: Arc<AtomicBool>,
    reply: mpsc::Receiver<Result<(), Error>>,
    worker: std::thread::JoinHandle<()>,
}

struct Read {
    query: Query,
    serial: u64,
    reply: mpsc::Receiver<rusqlite::Result<Summary>>,
    active: Arc<AtomicBool>,
    worker: std::thread::JoinHandle<()>,
}

pub struct Discovery {
    pub camera: Camera,
    pub scope: Option<Space>,
    pub filters: MapFilters,
    pub album_page: usize,
    pub albums: Vec<Album>,
    pub album_total: usize,
    pub dates: Vec<(i32, u32)>,
    pub map_count: (usize, usize),
    pub route: Vec<Vec<(f64, f64)>>,
    indexed_album: Option<(Space, u64)>,
    indexed_subject: Option<(Space, u64, u64)>,
    demo_album_page: Option<usize>,
    pub markers: Vec<Cluster>,
    pub selected: Option<usize>,
    pub items: Vec<Item>,
    pub today: NaiveDate,
    pub years: BTreeMap<i32, Vec<usize>>,
    pub counts: BTreeMap<i32, usize>,
    pub fit: Vec<(f64, f64)>,
    pub total: usize,
    pub geographic: usize,
    pub bytes: u64,
    pub path: Option<PathBuf>,
    pub sharing_validated: bool,
    pub memory_page: usize,
    pub partial: bool,
    pub error: Option<Error>,
    pub refreshed: Option<Instant>,
    scan: Option<Scan>,
    draining: Vec<std::thread::JoinHandle<()>>,
    read: Option<Read>,
    serial: Arc<AtomicU64>,
    last_query: Option<(Query, u64, Instant)>,
    date_check: Instant,
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Discovery {
    pub fn new() -> Self {
        Self {
            camera: Camera::default(),
            scope: None,
            filters: MapFilters::default(),
            album_page: 0,
            albums: Vec::new(),
            album_total: 0,
            dates: Vec::new(),
            map_count: (0, 0),
            route: Vec::new(),
            indexed_album: None,
            indexed_subject: None,
            demo_album_page: None,
            markers: Vec::new(),
            selected: None,
            items: Vec::new(),
            today: Local::now().date_naive(),
            years: BTreeMap::new(),
            counts: BTreeMap::new(),
            fit: Vec::new(),
            total: 0,
            geographic: 0,
            bytes: 0,
            path: None,
            sharing_validated: false,
            memory_page: 0,
            partial: false,
            error: None,
            refreshed: None,
            scan: None,
            draining: Vec::new(),
            read: None,
            serial: Arc::new(AtomicU64::new(0)),
            last_query: None,
            date_check: Instant::now(),
        }
    }

    pub fn loading(&self) -> bool {
        self.scan.is_some()
    }

    pub fn cancel(&mut self) {
        if let Some(scan) = self.scan.take() {
            scan.active.store(false, Ordering::Release);
            self.refreshed = None;
            // A cancelled worker can still be returning from a network call.
            // Let it finish before restarting or removing its database.
            let Scan { worker, .. } = scan;
            self.draining.push(worker);
        }
        if let Some(read) = self.read.take() {
            read.active.store(false, Ordering::Release);
            self.draining.push(read.worker);
        }
        self.last_query = None;
    }

    pub fn clear(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.cancel();
        self.path.take().map(|path| {
            let workers = std::mem::take(&mut self.draining);
            std::thread::spawn(move || {
                for worker in workers {
                    let _ = worker.join();
                }
                library_index::clear_cache(&path);
            })
        })
    }

    pub fn recalculate(&mut self, settings: &Settings) {
        if self.path.is_none() {
            self.years = matches_day(&self.items, self.today, settings);
            self.counts = self
                .years
                .iter()
                .map(|(year, members)| (*year, members.len()))
                .collect();
        } else {
            self.years.retain(|year, _| {
                settings.memories_enabled && !settings.hidden_memory_years.contains(year)
            });
            self.last_query = None;
        }
        self.memory_page = self
            .memory_page
            .min(self.years.len().div_ceil(6).saturating_sub(1));
    }

    pub fn collection(&self, indices: &[usize]) -> Vec<Item> {
        SortOrder::Oldest.arrange(
            indices
                .iter()
                .filter_map(|&i| self.items.get(i).cloned())
                .collect(),
        )
    }

    pub fn update(
        &mut self,
        settings: &Settings,
        source: Option<&Arc<Source>>,
        visible: bool,
        viewport: Option<Rect>,
    ) -> bool {
        let mut changed = false;
        if self.date_check.elapsed() >= Duration::from_secs(30) {
            self.date_check = Instant::now();
            let current = Local::now().date_naive();
            changed = self.today != current;
            self.today = current;
            if changed {
                self.recalculate(settings);
            }
        }
        if let Some(scan) = &self.scan {
            match scan.reply.try_recv() {
                Ok(result) => {
                    self.sharing_validated = result.is_ok();
                    self.error = result.err();
                    self.partial = self.error.is_some();
                    self.refreshed = Some(Instant::now());
                    self.scan = None;
                    self.serial.fetch_add(1, Ordering::Release);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.scan = None;
                    self.refreshed = Some(Instant::now());
                    self.error = Some(Error::Network);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        let map = viewport.map(|rect| MapQuery {
            camera: self.camera,
            viewport: rect,
            scope: self.scope,
            filters: self.filters,
            album_page: self.album_page,
        });
        if self.path.is_none() {
            if let Some(map) = map {
                self.demo_map(map);
            }
            return changed;
        }
        let Some(source) = source else {
            return changed;
        };
        if !visible {
            return changed;
        }
        let query = Query {
            date: self.today,
            shared: settings.memories_shared,
            videos: settings.memories_videos,
            memories: settings.memories_enabled,
            sharing_validated: self.sharing_validated,
            map,
        };
        if self
            .last_query
            .is_some_and(|(previous, _, _)| previous.map != query.map)
            && viewport.is_some()
        {
            self.markers.clear();
            self.selected = None;
            self.fit.clear();
            changed = true;
            self.last_query = None;
        }
        if let Some(read) = &self.read {
            match read.reply.try_recv() {
                Ok(Ok(summary)) if read.query == query => {
                    let done = self.scan.is_none();
                    self.last_query = Some((query, read.serial, Instant::now()));
                    self.apply_summary(summary, viewport, settings, done);
                    changed = true;
                    self.read = None;
                }
                Ok(_) | Err(mpsc::TryRecvError::Disconnected) => self.read = None,
                Err(mpsc::TryRecvError::Empty) => return changed,
            }
        }
        let serial = self.serial.load(Ordering::Acquire);
        if self.last_query.is_none_or(|(last, seen, time)| {
            last != query
                || serial != seen
                    && (self.scan.is_none() || time.elapsed() >= Duration::from_secs(1))
        }) {
            let Some(path) = self.path.clone().filter(|path| path.is_file()) else {
                return changed;
            };
            let source = source.clone();
            let (send, reply) = mpsc::sync_channel(1);
            let active = Arc::new(AtomicBool::new(true));
            let reading = active.clone();
            if let Ok(worker) = std::thread::Builder::new()
                .name("uxphotos-index-read".into())
                .spawn(move || {
                    let result = library_index::summary(&path, &source, query, &|| {
                        reading.load(Ordering::Acquire)
                    });
                    let _ = send.send(result);
                })
            {
                self.last_query = Some((query, serial, Instant::now()));
                self.read = Some(Read {
                    query,
                    serial,
                    reply,
                    active,
                    worker,
                });
            }
        }
        changed
    }

    fn apply_summary(
        &mut self,
        summary: Summary,
        viewport: Option<Rect>,
        settings: &Settings,
        done: bool,
    ) {
        let selected = self
            .selected
            .and_then(|i| self.markers.get(i))
            .and_then(|marker| marker.filter);
        let report = done
            && (self.total != summary.total
                || self.geographic != summary.geographic
                || self.bytes != summary.size
                || self.partial);
        self.total = summary.total;
        self.geographic = summary.geographic;
        self.bytes = summary.size;
        self.fit = summary.fit;
        if viewport.is_some() {
            self.albums = summary.albums;
            self.album_total = summary.album_total;
            self.dates = summary.dates;
            self.map_count = summary.matches;
            self.route = summary.route;
        }
        self.items.clear();
        self.years.clear();
        self.counts.clear();
        self.markers.clear();
        self.selected = None;
        for (year, count, cover) in summary.memories {
            if settings.hidden_memory_years.contains(&year) {
                continue;
            }
            self.counts.insert(year, count);
            self.years.insert(year, vec![self.items.len()]);
            self.items.push(cover);
        }
        self.memory_page = self
            .memory_page
            .min(self.years.len().div_ceil(6).saturating_sub(1));
        if let Some(rect) = viewport {
            for point in summary.locations {
                let position = self.camera.screen(rect, point.center.0, point.center.1);
                if !rect.inset(26.0).contains(position.0, position.1) {
                    continue;
                }
                if selected == Some(point.filter) {
                    self.selected = Some(self.markers.len());
                }
                self.markers.push(Cluster {
                    position,
                    count: point.count,
                    members: vec![self.items.len()],
                    filter: Some(point.filter),
                });
                self.items.push(point.cover);
            }
        }
        if report {
            crate::runtime::log(
                "discovery",
                &format!(
                    "SQLite metadata indexed items={} geographic={} bytes={} partial={}",
                    self.total, self.geographic, self.bytes, self.partial
                ),
            );
        }
    }

    pub fn start(&mut self, source: Arc<Source>, force: bool) {
        self.start_filtered(source, force, self.filters);
    }

    pub fn start_filtered(&mut self, source: Arc<Source>, force: bool, filters: MapFilters) {
        self.draining.retain(|worker| !worker.is_finished());
        if self.scan.is_some()
            || !self.draining.is_empty()
            || !force
                && self.indexed_album == filters.album
                && self.indexed_subject == filters.subject
                && self
                    .refreshed
                    .is_some_and(|at| at.elapsed() < INDEX_LIFETIME)
        {
            return;
        }
        if matches!(*source, Source::Demo(_)) {
            self.items = demo_items(self.today);
            self.refreshed = Some(Instant::now());
            return;
        }
        let (send, reply) = mpsc::sync_channel(1);
        let Some(path) = self.path.clone() else {
            return;
        };
        let active = Arc::new(AtomicBool::new(true));
        let running = active.clone();
        let serial = self.serial.clone();
        if let Ok(worker) = std::thread::Builder::new()
            .name("uxphotos-discovery".into())
            .spawn(move || {
                let current = || running.load(Ordering::Acquire);
                let result =
                    library_index::synchronize(&path, &source, force, filters, &current, &|| {
                        serial.fetch_add(1, Ordering::Release);
                    });
                let _ = send.send(result);
            })
        {
            self.scan = Some(Scan {
                active,
                reply,
                worker,
            });
            self.partial = true;
            self.error = None;
            self.indexed_album = filters.album;
            self.indexed_subject = filters.subject;
        }
    }

    fn demo_map(&mut self, map: MapQuery) {
        let mut dates = std::collections::BTreeSet::new();
        self.map_count = (0, 0);
        let mut points = Vec::new();
        for item in &self.items {
            if matches_map(
                item,
                map.scope,
                MapFilters {
                    date: MapDate::All,
                    ..map.filters
                },
            ) {
                if let Some(date) = item.captured.and_then(local_day) {
                    dates.insert((date.year(), date.month()));
                }
            }
            if !matches_map(item, map.scope, map.filters) {
                continue;
            }
            self.map_count.0 += 1;
            if let Some(location) = &item.geo {
                self.map_count.1 += 1;
                let (x, y) = location.project();
                points.push((x, y, item.captured.unwrap_or(0)));
            }
        }
        self.fit = points.iter().map(|(x, y, _)| (*x, *y)).collect();
        self.dates = dates.into_iter().rev().collect();
        self.route = if map.filters.draw_route() {
            points.sort_by_key(|point| point.2);
            photo_route(points.into_iter().filter(|point| point.2 != 0))
        } else {
            Vec::new()
        };
        if self.demo_album_page != Some(self.album_page) {
            let faults = AtomicBool::new(false);
            let albums = Space::ALL
                .into_iter()
                .flat_map(|scope| {
                    crate::demo::page(scope, Collection::Albums, 0, &faults)
                        .items
                        .into_iter()
                        .take(6)
                        .map(move |item| Album {
                            scope,
                            id: item.id,
                            title: item.title,
                        })
                })
                .collect::<Vec<_>>();
            self.album_total = albums.len();
            self.albums = albums
                .into_iter()
                .skip(self.album_page * 8)
                .take(8)
                .collect();
            self.demo_album_page = Some(self.album_page);
        }
        self.markers = clusters(
            &self.items,
            map.scope,
            map.camera,
            map.viewport,
            map.filters,
        );
    }
}

fn demo_items(today: NaiveDate) -> Vec<Item> {
    let mut items = demo_at(today, Space::Personal);
    items.extend(demo_at(today, Space::Shared));
    items
}

pub fn demo_at(today: NaiveDate, space: Space) -> Vec<Item> {
    let faults = AtomicBool::new(false);
    crate::demo::page(space, Collection::Timeline, 0, &faults)
        .items
        .into_iter()
        .take(if space == Space::Shared { 14 } else { 36 })
        .enumerate()
        .map(|(i, mut item)| {
            let mut year = today.year() - (1 + i as i32 % 3);
            if today.month() == 2 && today.day() == 29 {
                year = (year / 4) * 4 - 4;
            }
            item.captured = NaiveDate::from_ymd_opt(year, today.month(), today.day())
                .and_then(|d| d.and_hms_opt(8 + i as u32 % 12, 0, 0))
                .and_then(|d| d.and_local_timezone(Local).single())
                .map(|d| d.timestamp());
            item.time = item.captured;
            item
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_groups_merge_neighborhoods_and_keep_country_identity() {
        use PlaceGrouping::*;
        let location = |name: &str, city: &str, country: &str| {
            let mut point = Location::new(46.55, 15.65, Some(name.into())).unwrap();
            point.city = Some(city.into());
            point.country = Some(country.into());
            point
        };
        let a = location("Maribor, Center, Slovenia", "Maribor", "Slovenia");
        let b = location("Maribor, Tabor, Slovenia", "  MARIBOR  ", " slovenia ");
        let c = location("Maribor, Austria", "Maribor", "Austria");
        assert_eq!(a.group_key(Cities), b.group_key(Cities));
        assert_ne!(a.group_key(Detailed), b.group_key(Detailed));
        assert_ne!(a.group_key(Cities), c.group_key(Cities));
        assert_ne!(a.group_key(Countries), c.group_key(Countries));
        assert_eq!(a.group_title(Cities), "Maribor, Slovenia");
        assert_eq!(a.group_title(Countries), "Slovenia");
        let gps_only = Location::new(46.55, 15.65, None).unwrap();
        assert_ne!(gps_only.group_key(Countries), a.group_key(Countries));
        assert_eq!(
            PlaceGrouping::from_key(gps_only.group_key(Countries)),
            Countries
        );
        assert!(gps_only.group_title(Cities).contains('°'));
    }

    #[test]
    fn travel_route_merges_near_duplicates_and_splits_unrelated_days() {
        let route = photo_route([
            (0.1, 0.2, 0),
            (0.100001, 0.2, 100),
            (0.15, 0.25, 200),
            (0.32, 0.24, 90000),
            (0.33, 0.25, 90100),
        ]);
        assert_eq!(
            route,
            vec![
                vec![(0.1, 0.2), (0.15, 0.25)],
                vec![(0.32, 0.24), (0.33, 0.25)]
            ]
        );
        assert!(!MapFilters {
            route: true,
            ..MapFilters::default()
        }
        .draw_route());
    }

    #[test]
    fn clamps_poles_wraps_the_date_line_and_splits_clusters() {
        assert!(Location::new(f64::NAN, 1.0, None).is_none());
        assert!(Location::new(1.0, 181.0, None).is_none());
        assert!(Location::new(90.0, 180.0, None).unwrap().project().1.abs() < 1e-8);
        let mut items = demo_items(Local::now().date_naive());
        items.truncate(2);
        items[0].geo = Location::new(2.0, 179.6, None);
        items[1].geo = Location::new(2.0, -179.6, None);
        let rect = Rect::new(0.0, 0.0, 1280.0, 800.0);
        let mut camera = Camera {
            x: 0.0,
            y: items[0].geo.as_ref().unwrap().project().1,
            zoom: 1,
        };
        assert_eq!(
            clusters(&items, None, camera, rect, MapFilters::default())[0]
                .members
                .len(),
            2
        );
        camera.zoom(7);
        assert_eq!(
            clusters(&items, None, camera, rect, MapFilters::default()).len(),
            2
        );
    }

    #[test]
    fn memories_require_exact_local_capture_dates_prior_years_and_opt_in_scopes() {
        let today = NaiveDate::from_ymd_opt(2028, 2, 29).unwrap();
        let mut items = demo_items(today);
        items.truncate(4);
        let stamp = |year, day| {
            NaiveDate::from_ymd_opt(year, 2, day)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap()
                .and_local_timezone(Local)
                .single()
                .unwrap()
                .timestamp()
        };
        items[0].captured = Some(stamp(2024, 29));
        items[1].captured = Some(stamp(2028, 29));
        items[2].captured = Some(stamp(2024, 28));
        items[3].captured = Some(stamp(2024, 29));
        items[3].space = Space::Received;
        let mut settings = Settings::default();
        assert_eq!(matches_day(&items, today, &settings)[&2024], [0]);
        settings.memories_shared = true;
        assert_eq!(matches_day(&items, today, &settings)[&2024], [0, 3]);
        settings.hidden_memory_years.push(2024);
        assert!(matches_day(&items, today, &settings).is_empty());
    }
}
