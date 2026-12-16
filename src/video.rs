use crate::{model::Item, synology::Error, work::Source};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

#[cfg(not(all(target_os = "linux", target_arch = "arm")))]
const WIDTH: u32 = 960;
#[cfg(not(all(target_os = "linux", target_arch = "arm")))]
const HEIGHT: u32 = 540;
#[cfg(not(all(target_os = "linux", target_arch = "arm")))]
const FRAME_MS: u64 = 42;
const SAMPLE: &[u8] = include_bytes!("../assets/demo/shore.mp4");
static ATTEMPTS: AtomicU32 = AtomicU32::new(1);

pub enum Command {
    Pause,
    Play,
    Seek(u64),
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SoftwareStats {
    pub decoded: u64,
    pub presented: u64,
    pub dropped: u64,
    pub late_frames: u64,
    pub queue_overwrites: u64,
    pub output_backpressure: u64,
    pub last_pts_us: Option<u64>,
    pub presentation_interval_mean_us: u64,
    pub presentation_interval_p95_us: u64,
    pub audio_queued_us: u64,
    pub audio_queue_min_us: u64,
    pub audio_queue_max_us: u64,
    pub audio_queue_mean_us: u64,
    pub audio_decode_mean_us: u64,
    pub audio_resample_mean_us: u64,
    pub audio_submit_mean_us: u64,
    pub audio_starvation_us: u64,
    pub audio_starvation_samples: u64,
    pub playback_wall_ms: u64,
    pub decoded_fps_milli: u64,
    pub audio_underruns: u64,
    pub clock_delta_ms: Option<i64>,
    pub decode_mean_us: u64,
    pub decode_p95_us: u64,
    pub conversion_mean_us: u64,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Performance {
    pub remote: bool,
    pub fps_milli: u64,
    pub width: u64,
    pub height: u64,
    pub codec: String,
    pub container: String,
    pub bytes_per_sec: u64,
    pub requests_per_sec: u64,
    pub total_bytes: u64,
    pub requests: u64,
    pub requested_bytes: u64,
    pub largest_range: u64,
    pub header_ms: u64,
    pub body_ms: u64,
    pub transfer_ms: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub cache_bytes: usize,
    pub discarded_bytes: u64,
    pub network_retries: u64,
    pub feed_retries: u64,
    pub underruns: u64,
    pub firmware_buffer_low: u64,
    pub queued: usize,
    pub peak: usize,
    pub packets: usize,
    pub accepted_packets: [u64; 2],
    pub buffered_ms: u64,
    pub video_ahead_ms: u64,
    pub audio_ahead_ms: Option<u64>,
    pub cpu_ticks_per_sec: Option<u64>,
    pub rss_kib: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub software: Option<SoftwareStats>,
}

pub enum Signal {
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    Ready {
        orientation_unsupported: bool,
    },
    VideoOnly,
    Software,
    Orientation(u8),
    Raster(crate::video_raster::Raster),
    #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
    Frame(Vec<u8>),
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    Buffering(bool),
    Performance(Box<Performance>),
    Duration(u64),
    Position(u64),
    Ended,
    Failed(Error),
}

#[derive(Clone, Copy)]
enum Execution {
    Application,
    IsolatedProbe,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    ManagedProbe,
}

pub struct Playback {
    pub item: Item,
    pub details: bool,
    controls_until: Option<Instant>,
    commands: mpsc::SyncSender<Command>,
    signals: mpsc::Receiver<Signal>,
    active: Arc<AtomicBool>,
    start: Instant,
    shown: bool,
    paused: bool,
    error: Option<Error>,
    duration: Option<u64>,
    position: u64,
    pub frame: Option<crate::video_raster::Raster>,
    pub video_only: bool,
    pub buffering: bool,
    pub performance: Option<Performance>,
    software: bool,
    pub manual_turns: u8,
    source_transform: u8,
    native_orientation_unsupported: bool,
    trace_render: Option<Vec<String>>,
}

impl Playback {
    pub fn open(source: Arc<Source>, item: Item) -> Result<Self, Error> {
        Self::open_media(source, item, SAMPLE, Execution::Application)
    }

    fn open_media(
        source: Arc<Source>,
        item: Item,
        demo_media: &'static [u8],
        execution: Execution,
    ) -> Result<Self, Error> {
        let demo = matches!(*source, Source::Demo(_));
        let attempt = format!(
            "{}-{}",
            std::process::id(),
            ATTEMPTS.fetch_add(1, Ordering::Relaxed)
        );
        crate::runtime::log(
            "video",
            &format!(
                "Playback requested version={} attempt={attempt} scope={:?}",
                env!("CARGO_PKG_VERSION"),
                item.space
            ),
        );
        crate::runtime::media_stage("Playback requested");
        crate::runtime::media_result("Starting");
        let active = Arc::new(AtomicBool::new(true));
        let (commands, command) = mpsc::sync_channel(12);
        let (tx, signals) = mpsc::sync_channel(16);
        let player = active.clone();
        let url = if demo && !crate::sdl::TV {
            None
        } else {
            Some(proxy(
                source,
                Some(&item),
                demo_media,
                tx.clone(),
                active.clone(),
            )?)
        };
        crate::runtime::log("video", "Media input prepared");
        let dimensions = item.dimensions;
        if std::thread::Builder::new()
            .name("uxphotos-video".into())
            .spawn(move || {
                let result = backend(url, dimensions, command, &tx, &player, execution);
                crate::runtime::log(
                    "video",
                    &format!("Playback worker completed attempt={attempt} status={result:?}"),
                );
                if let Err(error) = result {
                    let _ = tx.try_send(Signal::Failed(error));
                }
                player.store(false, Ordering::Relaxed);
            })
            .is_err()
        {
            active.store(false, Ordering::Relaxed);
            return Err(Error::Unsupported);
        }
        Ok(Self {
            duration: if demo { Some(7000) } else { item.duration_ms },
            item,
            details: false,
            controls_until: Some(Instant::now() + Duration::from_secs(3)),
            commands,
            signals,
            active,
            start: Instant::now(),
            shown: false,
            paused: false,
            error: None,
            position: 0,
            frame: None,
            video_only: false,
            buffering: false,
            performance: None,
            software: false,
            manual_turns: 0,
            source_transform: 0,
            native_orientation_unsupported: false,
            trace_render: crate::runtime::trace_playback().then(|| Vec::with_capacity(16)),
        })
    }

    pub fn showing_controls(&self, now: Instant) -> bool {
        self.controls_until
            .is_some_and(|until| now < until || self.paused || self.details)
    }

    pub fn show_controls(&mut self, now: Instant) {
        self.controls_until = Some(now + Duration::from_secs(3));
    }

    pub fn hide_controls(&mut self) {
        self.controls_until = None;
        self.details = false;
    }

    pub fn expire_controls(&mut self, now: Instant) -> bool {
        if self.controls_until.is_some() && !self.showing_controls(now) {
            self.hide_controls();
            true
        } else {
            false
        }
    }

    pub fn failed(&self) -> Option<Error> {
        self.error
    }
    pub fn duration(&self) -> Option<u64> {
        self.duration
    }
    pub fn position(&self, _now: Instant) -> u64 {
        self.position
    }
    pub fn paused(&self) -> bool {
        self.paused
    }
    pub fn ready(&self) -> bool {
        self.shown || self.frame.is_some()
    }
    pub fn transparent(&self) -> bool {
        crate::sdl::TV && !self.software && self.shown && self.error.is_none()
    }
    pub fn can_rotate(&self) -> bool {
        self.ready() && self.error.is_none() && (!crate::sdl::TV || self.software)
    }

    pub fn turns(&self) -> u8 {
        ((self.source_transform & 3) + self.manual_turns) % 4
    }

    pub fn mirrored(&self) -> bool {
        self.can_rotate() && self.source_transform & 4 != 0
    }

    pub fn native_orientation_unavailable(&self) -> bool {
        self.native_orientation_unsupported && self.shown && !self.software && self.error.is_none()
    }

    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    fn mark_native_ready(&mut self, orientation_unsupported: bool) {
        self.native_orientation_unsupported = orientation_unsupported;
        self.shown = true;
    }

    pub fn record_render(
        &mut self,
        interval_us: u128,
        upload_us: u64,
        draw_us: u128,
        present_us: u128,
    ) {
        if let Some(trace) = &mut self.trace_render {
            trace.push(format!("position_ms={} interval_us={interval_us} upload_us={upload_us} draw_us={draw_us} present_call_us={present_us}", self.position));
            if trace.len() == 16 {
                crate::runtime::log("software-render", &trace.join(" | "));
                trace.clear();
            }
        }
    }
    pub fn toggle(&mut self, _now: Instant) {
        if !self.ready() || self.error.is_some() {
            return;
        }
        if self
            .commands
            .try_send(if self.paused {
                Command::Play
            } else {
                Command::Pause
            })
            .is_ok()
        {
            self.paused = !self.paused;
        }
    }
    pub fn seek(&mut self, seconds: i64) {
        if !self.ready() || self.error.is_some() {
            return;
        }
        let next = (self.position as i64 + seconds * 1000).max(0) as u64;
        let next = self
            .duration
            .map_or(next, |d| next.min(d.saturating_sub(500)));
        let _ = self.commands.try_send(Command::Seek(next));
    }
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        while let Ok(message) = self.signals.try_recv() {
            changed = true;
            let software_frame = matches!(message, Signal::Raster(_));
            match message {
                #[cfg(all(target_os = "linux", target_arch = "arm"))]
                Signal::Ready {
                    orientation_unsupported,
                } => {
                    self.mark_native_ready(orientation_unsupported);
                    crate::runtime::media_result("Native decoder first frame");
                    crate::runtime::log(
                        "video",
                        &format!(
                            "Native playback ready in {} ms",
                            self.start.elapsed().as_millis()
                        ),
                    );
                }
                Signal::VideoOnly => self.video_only = true,
                Signal::Software => self.software = true,
                Signal::Orientation(transform) => self.source_transform = transform & 7,
                Signal::Raster(frame) => {
                    if !self.shown {
                        crate::runtime::media_result("FFmpeg software video ready");
                    }
                    self.frame = Some(frame);
                    self.shown = true;
                }
                #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
                Signal::Frame(data) => {
                    self.frame = image::RgbaImage::from_raw(WIDTH, HEIGHT, data)
                        .map(crate::video_raster::Raster::from_image);
                    self.shown |= self.frame.is_some();
                    if self.shown {
                        crate::runtime::media_result("Simulator frame");
                    }
                }
                Signal::Duration(ms) if ms > 0 => self.duration = Some(ms),
                Signal::Duration(_) => {}
                Signal::Position(ms) => self.position = ms,
                #[cfg(all(target_os = "linux", target_arch = "arm"))]
                Signal::Buffering(buffering) => self.buffering = buffering,
                Signal::Performance(metrics) => self.performance = Some(*metrics),
                Signal::Ended => {
                    self.paused = true;
                    self.buffering = false;
                    crate::runtime::media_result("Playback reached end");
                }
                Signal::Failed(err) => {
                    if self.error.is_none() {
                        self.error = Some(err);
                        crate::runtime::media_result(&format!("{err:?}"));
                        crate::runtime::log("video", &format!("Playback failed ({err:?})"));
                    }
                    self.active.store(false, Ordering::Relaxed);
                }
            }
            if software_frame {
                // Present this raster before accepting another from the decoder.
                break;
            }
        }
        if !self.ready()
            && self.error.is_none()
            && now.duration_since(self.start) > Duration::from_secs(15)
        {
            self.error = Some(Error::VideoTimeout);
            crate::runtime::media_result("Playback startup timed out");
            self.active.store(false, Ordering::Relaxed);
            crate::runtime::log("video", "Timed out before playback became ready");
            changed = true;
        }
        changed
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Relaxed);
        if let Some(trace) = &self.trace_render {
            if !trace.is_empty() {
                crate::runtime::log("software-render", &trace.join(" | "));
            }
        }
    }
}

pub fn isolation_probe() -> Result<(), String> {
    playback_probe(None)
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
pub fn feed_probe() -> Result<(), String> {
    playback_probe(Some(include_bytes!("../assets/test/hevc-aac.mov")))?;
    playback_probe(Some(include_bytes!("../assets/test/avc-aac.mp4")))?;
    playback_probe(Some(include_bytes!("../assets/test/avc-aac-stereo.mov")))?;
    playback_probe(Some(include_bytes!("../assets/test/avc-pcm.mkv")))?;
    playback_probe(Some(include_bytes!("../assets/test/hevc-main10-1080p.mov")))?;
    playback_probe(Some(include_bytes!(
        "../assets/test/avc-video-only-1440p.mp4"
    )))?;
    playback_probe(Some(include_bytes!("../assets/test/hevc-uhd60-aac.mp4")))?;
    if std::env::var_os("UX_TEST_MODERN_FIXTURE").is_some() {
        playback_probe(Some(include_bytes!("../assets/test/vp9-video-only.webm")))?;
    }
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
pub fn avi_probe() -> Result<(), String> {
    playback_probe(Some(include_bytes!("../assets/test/avc-pcm.avi")))
}

fn playback_probe(media: Option<&'static [u8]>) -> Result<(), String> {
    playback_probe_with_execution(media, Execution::IsolatedProbe)
}

#[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
pub fn acb_sequence_probe(directory: &std::path::Path) -> Result<(), String> {
    for angle in [0, 90, 180, 270, 0] {
        let media = std::fs::read(directory.join(format!("proof-{angle}.mov")))
            .map_err(|error| error.kind().to_string())?;
        if media.len() > 8 * 1024 * 1024 {
            return Err("Synthetic playback fixture exceeds its size limit".into());
        }
        // The loopback server requires process-lifetime bytes. These clips only run in a fixture process.
        let media: &'static [u8] = Box::leak(media.into_boxed_slice());
        playback_probe_with_execution(Some(media), Execution::ManagedProbe)?;
        println!("Managed ACB rotation fixture angle={angle} completed");
    }
    Ok(())
}

fn playback_probe_with_execution(
    media: Option<&'static [u8]>,
    execution: Execution,
) -> Result<(), String> {
    let mut playback = probe_playback(media.unwrap_or(SAMPLE), execution)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut controlled = false;
    while Instant::now() < deadline {
        playback.tick(Instant::now());
        if media.is_none() && playback.failed().is_some() {
            crate::runtime::boot("Video backend failure isolated. Application survived");
            return Ok(());
        }
        if media.is_some() {
            if let Some(error) = playback.failed() {
                return Err(format!("Video feed probe failed {error:?}"));
            }
            if playback.ready() && !controlled {
                controlled = true;
                playback.toggle(Instant::now());
                playback.seek(0);
                playback.toggle(Instant::now());
            }
            if controlled
                && playback.paused()
                && playback
                    .duration()
                    .is_some_and(|duration| playback.position.abs_diff(duration) <= 1)
            {
                drop(playback);
                std::thread::sleep(Duration::from_millis(400));
                crate::runtime::boot("Video fixture reached decoded frame and EOS. Helper stopped");
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err("Video probe did not reach the expected state".into())
}

fn probe_playback(media: &'static [u8], execution: Execution) -> Result<Playback, String> {
    let source = Arc::new(Source::Demo(AtomicBool::new(false)));
    let item = crate::demo::page(
        crate::model::Space::Personal,
        crate::model::Collection::Videos,
        0,
        &AtomicBool::new(false),
    )
    .items
    .into_iter()
    .next()
    .ok_or("Video probe fixture unavailable")?;
    Playback::open_media(source, item, media, execution)
        .map_err(|error| format!("Video probe could not initialize {error:?}"))
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
pub fn recovery_probe() -> Result<(), String> {
    let mut playback = probe_playback(SAMPLE, Execution::ManagedProbe)?;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        playback.tick(Instant::now());
        if let Some(error) = playback.failed() {
            if error == Error::VideoRecovery {
                crate::runtime::boot("Interrupted managed playback blocked for this launch. Gallery process survived");
                return Ok(());
            }
            return Err(format!("Unexpected playback recovery failure {error:?}"));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err("Managed playback recovery probe did not reach its expected condition".into())
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
fn backend(
    url: Option<String>,
    dimensions: Option<(u32, u32)>,
    commands: mpsc::Receiver<Command>,
    tx: &mpsc::SyncSender<Signal>,
    active: &AtomicBool,
    execution: Execution,
) -> Result<(), Error> {
    let url = url.as_deref().ok_or(Error::Unsupported)?;
    if matches!(execution, Execution::IsolatedProbe) {
        crate::video_helper::parent(url, dimensions, commands, tx, active)
    } else {
        let result = crate::starfish::run(
            url,
            &commands,
            tx,
            active,
            true,
            matches!(execution, Execution::ManagedProbe),
        );
        if matches!(result, Err(Error::MediaContainer | Error::VideoProfile)) {
            crate::runtime::log(
                "video",
                "Native parser or capability declined input. Probing FFmpeg.",
            );
            return crate::legacy::play(
                crate::legacy::InputSource::Remote(url),
                false,
                &commands,
                tx,
                active,
            );
        }
        if let Err(error) = result {
            crate::runtime::journal(&format!("Managed native player returned {error:?}"));
        }
        result
    }
}

#[cfg(not(all(target_os = "linux", target_arch = "arm")))]
fn backend(
    url: Option<String>,
    _dimensions: Option<(u32, u32)>,
    commands: mpsc::Receiver<Command>,
    tx: &mpsc::SyncSender<Signal>,
    active: &AtomicBool,
    _execution: Execution,
) -> Result<(), Error> {
    use std::process::{Child, Command as Process, Stdio};
    if let Some(uri) = url.as_deref() {
        match crate::legacy::play(
            crate::legacy::InputSource::Remote(uri),
            false,
            &commands,
            tx,
            active,
        ) {
            Err(Error::LegacyCodec | Error::LegacyMedia) => {}
            other => return other,
        }
    }
    struct Decoder(Child);
    impl Drop for Decoder {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut start = 0;
    let mut paused = false;
    let mut ended = false;
    while active.load(Ordering::Relaxed) {
        let mut process = Process::new("ffmpeg");
        for key in [
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
        ] {
            process.env_remove(key);
        }
        let at = format!("{:.3}", start as f64 / 1000.0);
        process.args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-threads",
            "2",
        ]);
        if let Some(url) = &url {
            process.args(["-rw_timeout", "6000000", "-ss", &at, "-i", url]);
        } else {
            process
                .args(["-i", "pipe:0", "-ss", &at])
                .stdin(Stdio::piped());
        }
        process.args([
            "-an", "-sn", "-dn", "-filter_threads", "1",
            "-vf", "fps=24,scale=960:540:force_original_aspect_ratio=decrease,pad=960:540:(ow-iw)/2:(oh-ih)/2",
            "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
            .stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            process.creation_flags(0x08000000);
        }
        let mut child = Decoder(process.spawn().map_err(|_| Error::Unsupported)?);
        if let Some(mut input) = child.0.stdin.take() {
            std::thread::spawn(move || {
                let _ = input.write_all(SAMPLE);
            });
        }
        let mut output = child.0.stdout.take().ok_or(Error::Unsupported)?;
        let mut position = start;
        let mut total = 0;
        loop {
            match commands.try_recv() {
                Ok(Command::Seek(ms)) => {
                    start = ms;
                    ended = false;
                    break;
                }
                Ok(Command::Pause) => paused = true,
                Ok(Command::Play) if ended => {
                    start = 0;
                    paused = false;
                    ended = false;
                    break;
                }
                Ok(Command::Play) => paused = false,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if !active.load(Ordering::Relaxed) {
                return Ok(());
            }
            if paused && (position != start || ended) {
                std::thread::sleep(Duration::from_millis(24));
                continue;
            }
            let before = Instant::now();
            let mut buffer = vec![0; (WIDTH * HEIGHT * 4) as usize];
            if output.read_exact(&mut buffer).is_err() {
                if total == 0 {
                    return Err(Error::Unsupported);
                }
                let _ = tx.try_send(Signal::Duration(position));
                let _ = tx.try_send(Signal::Ended);
                ended = true;
                paused = true;
                continue;
            }
            total += 1;
            let _ = tx.try_send(Signal::Frame(buffer));
            let _ = tx.try_send(Signal::Position(position));
            position += FRAME_MS;
            std::thread::sleep(Duration::from_millis(FRAME_MS).saturating_sub(before.elapsed()));
        }
    }
    Ok(())
}

fn proxy(
    source: Arc<Source>,
    item: Option<&Item>,
    demo_media: &'static [u8],
    signals: mpsc::SyncSender<Signal>,
    active: Arc<AtomicBool>,
) -> Result<String, Error> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| Error::Network)?;
    listener.set_nonblocking(true).map_err(|_| Error::Network)?;
    let port = listener.local_addr().map_err(|_| Error::Network)?.port();
    let mut nonce = [0u8; 24];
    getrandom::getrandom(&mut nonce).map_err(|_| Error::Network)?;
    let token = nonce.iter().map(|v| format!("{v:02x}")).collect::<String>();
    let path = format!("/{token}.media");
    let url = format!("http://127.0.0.1:{port}{path}");
    crate::runtime::log("video", "Authenticated loopback stream prepared");
    let (space, id) = item.map_or((crate::model::Space::Personal, 0), |i| (i.space, i.id));
    let reference = item.and_then(|i| i.image.as_ref());
    let share = reference.and_then(|image| image.share.clone());
    let unit = reference.map_or(id, |image| image.id);
    std::thread::Builder::new()
        .name("uxphotos-video-http".into())
        .spawn(move || {
            let mut selected = None;
            while active.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        if let Err(e) = serve_connection(
                            stream,
                            &path,
                            &source,
                            (space, id, unit, share.as_ref()),
                            demo_media,
                            &active,
                            &mut selected,
                        ) {
                            if !matches!(e, Error::Cancelled | Error::Network) {
                                let _ = signals.try_send(Signal::Failed(e));
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(4))
                    }
                    Err(_) => break,
                }
            }
        })
        .map_err(|_| Error::Network)?;
    Ok(url)
}

pub fn test_stream(
    signals: &mpsc::SyncSender<Signal>,
    active: Arc<AtomicBool>,
    media: &'static [u8],
) -> Result<String, Error> {
    proxy(
        Arc::new(Source::Demo(AtomicBool::new(false))),
        None,
        media,
        signals.clone(),
        active,
    )
}

#[derive(Clone, Copy)]
enum DownloadRoute {
    Original,
    ReceivedUnit,
}

struct ValidatedMedia {
    route: DownloadRoute,
    length: u64,
    etag: Option<String>,
}

struct MediaReply {
    partial: bool,
    count: u64,
    headers: Vec<(&'static str, String)>,
    media: ValidatedMedia,
    body: Box<dyn Read + Send>,
}

pub const HEADER_CAP: usize = 408;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Container {
    IsoBmff,
    Matroska,
    Avi,
    TransportStream,
    ProgramStream,
    Asf,
}

pub fn container(prefix: &[u8], length: u64) -> Option<Container> {
    if prefix.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return Some(Container::Matroska);
    }
    if prefix.starts_with(b"RIFF") && prefix.get(8..12) == Some(b"AVI ") {
        return Some(Container::Avi);
    }
    if prefix.starts_with(&[0, 0, 1, 0xba]) {
        return Some(Container::ProgramStream);
    }
    if prefix.starts_with(&[
        0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66, 0xcf, 0x11, 0xa6, 0xd9, 0, 0xaa, 0, 0x62, 0xce, 0x6c,
    ]) {
        return Some(Container::Asf);
    }
    if [(0, 188), (4, 192)].into_iter().any(|(start, stride)| {
        (0..3).all(|packet| prefix.get(start + stride * packet) == Some(&0x47))
    }) {
        return Some(Container::TransportStream);
    }
    let atom = prefix.get(..8)?;
    let size = u32::from_be_bytes(atom[..4].try_into().unwrap());
    (matches!(
        &atom[4..],
        b"ftyp" | b"moov" | b"mdat" | b"free" | b"wide" | b"skip" | b"uuid"
    ) && match size {
        0 => true,
        1 => length >= 16,
        8.. => u64::from(size) <= length,
        _ => false,
    })
    .then_some(Container::IsoBmff)
}

fn media_reply(
    response: ureq::Response,
    range: Option<&str>,
    route: DownloadRoute,
    selected: Option<&ValidatedMedia>,
) -> Result<MediaReply, Error> {
    let partial = response.status() == 206;
    let mime = response
        .header("Content-Type")
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let category = match mime.as_str() {
        "" => "absent",
        s if s.starts_with("video/") => "video",
        s if s.starts_with("text/") || s.contains("json") || s.contains("xml") => "text",
        s if s.starts_with("image/") => "image",
        s if s.contains("zip") => "archive",
        _ => "generic",
    };
    if selected.is_none() {
        crate::runtime::log(
            "video",
            &format!(
                "Original media response status={} type_class={category}",
                response.status()
            ),
        );
    }
    if matches!(category, "text" | "image" | "archive") {
        return Err(Error::MediaPayload);
    }
    let invalid = || Error::MediaPayload;
    let count = response
        .header("Content-Length")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| invalid())?;
    let (start, length, count) = if partial {
        let (bounds, length) = response
            .header("Content-Range")
            .and_then(|s| s.strip_prefix("bytes "))
            .and_then(|s| s.split_once('/'))
            .ok_or_else(invalid)?;
        let (start, end) = bounds.split_once('-').ok_or_else(invalid)?;
        let start = start.parse::<u64>().map_err(|_| invalid())?;
        let end = end.parse::<u64>().map_err(|_| invalid())?;
        let length = length.parse::<u64>().map_err(|_| invalid())?;
        let (wanted_start, wanted_end) = range
            .and_then(|s| s.strip_prefix("bytes="))
            .and_then(|s| s.split_once('-'))
            .ok_or_else(invalid)?;
        let (first, last) = if wanted_start.is_empty() {
            let suffix = wanted_end.parse::<u64>().map_err(|_| invalid())?;
            (length.saturating_sub(suffix), length.saturating_sub(1))
        } else {
            let first = wanted_start.parse::<u64>().map_err(|_| invalid())?;
            let last = wanted_end
                .parse::<u64>()
                .ok()
                .unwrap_or(u64::MAX)
                .min(length.saturating_sub(1));
            (first, last)
        };
        if start != first
            || end != last
            || start > end
            || end >= length
            || count.is_some_and(|count| count != end - start + 1)
        {
            return Err(invalid());
        }
        (start, length, end - start + 1)
    } else if response.status() == 200 && range.is_none() {
        let length = count.ok_or_else(invalid)?;
        (0, length, length)
    } else {
        return Err(invalid());
    };
    let etag = response
        .header("ETag")
        .filter(|value| value.len() <= 256 && !value.starts_with("W/"))
        .map(str::to_owned);
    if selected.is_some_and(|old| {
        old.length != length
            || old
                .etag
                .as_ref()
                .zip(etag.as_ref())
                .is_some_and(|(a, b)| a != b)
    }) {
        return Err(invalid());
    }
    let headers = ["Content-Range", "Accept-Ranges"]
        .into_iter()
        .filter_map(|name| {
            response
                .header(name)
                .filter(|value| !value.contains(['\r', '\n']))
                .map(|value| (name, value.to_owned()))
        })
        .collect();
    let mut body = response.into_reader();
    if selected.is_none() && start == 0 && count >= 4 {
        let mut prefix = vec![0; count.min(HEADER_CAP as u64) as usize];
        body.read_exact(&mut prefix).map_err(|_| invalid())?;
        let Some(detected) = container(&prefix, length) else {
            crate::runtime::log(
                "video",
                "Original media did not contain a recognized movie header",
            );
            return Err(invalid());
        };
        crate::runtime::log("video", &format!("Original media container {detected:?}"));
        body = Box::new(std::io::Cursor::new(prefix).chain(body));
    } else if selected.is_none() {
        return Err(invalid());
    }
    Ok(MediaReply {
        partial,
        count,
        headers,
        media: ValidatedMedia {
            route,
            length,
            etag,
        },
        body,
    })
}

type VideoItem<'a> = (
    crate::model::Space,
    u64,
    u64,
    Option<&'a Arc<crate::model::Share>>,
);

fn serve_connection(
    stream: TcpStream,
    path: &str,
    source: &Source,
    item: VideoItem<'_>,
    demo_media: &[u8],
    active: &AtomicBool,
    selected: &mut Option<ValidatedMedia>,
) -> Result<(), Error> {
    // Winsock inherits nonblocking mode from the listener.
    stream
        .set_nonblocking(false)
        .map_err(|_| Error::Cancelled)?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut connection = BufReader::new(stream);
    while active.load(Ordering::Relaxed) {
        let request = read_request(&mut connection, path)?;
        let Some((head, range, keep_alive)) = request else {
            break;
        };
        if !serve(
            connection.get_mut(),
            source,
            item,
            demo_media,
            active,
            selected,
            head,
            range.as_deref(),
            keep_alive,
        )? {
            break;
        }
    }
    Ok(())
}

type MediaRequest = (bool, Option<String>, bool);

fn read_request(
    connection: &mut BufReader<TcpStream>,
    path: &str,
) -> Result<Option<MediaRequest>, Error> {
    let mut input = connection.take(8192);
    let mut first = String::new();
    if input.read_line(&mut first).map_err(|_| Error::Cancelled)? == 0 {
        return Ok(None);
    }
    let mut request = first.split_ascii_whitespace();
    let method = request.next();
    let target = request.next();
    let version = request.next();
    if !matches!(method, Some("GET" | "HEAD")) || target != Some(path) {
        let _ = input
            .into_inner()
            .get_mut()
            .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
        return Ok(None);
    }
    let mut range = None;
    let mut close = false;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).map_err(|_| Error::Cancelled)? == 0 {
            return Err(Error::Cancelled);
        }
        if line == "\r\n" {
            break;
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(Error::Cancelled);
        };
        if key.eq_ignore_ascii_case("range") {
            if range.is_some() || !valid_range(value.trim()) {
                return Err(Error::Cancelled);
            }
            range = Some(value.trim().to_owned());
        }
        if key.eq_ignore_ascii_case("connection") {
            close |= value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("close"));
        }
    }
    let keep_alive = range.is_some() && version == Some("HTTP/1.1") && !close;
    Ok(Some((method == Some("HEAD"), range, keep_alive)))
}

#[allow(clippy::too_many_arguments)]
fn serve(
    mut stream: &mut TcpStream,
    source: &Source,
    item: VideoItem<'_>,
    demo_media: &[u8],
    active: &AtomicBool,
    selected: &mut Option<ValidatedMedia>,
    head: bool,
    range: Option<&str>,
    keep_alive: bool,
) -> Result<bool, Error> {
    let connection = if keep_alive { "keep-alive" } else { "close" };
    match source {
        Source::Demo(_) => {
            let bounds = range
                .and_then(|r| r.strip_prefix("bytes="))
                .and_then(|r| r.split_once('-'));
            let total = demo_media.len();
            let (first, end) = if let Some((start, end)) = bounds {
                if start.is_empty() {
                    (
                        total.saturating_sub(end.parse::<usize>().unwrap_or(0)),
                        total,
                    )
                } else {
                    (
                        start.parse().unwrap_or(total),
                        end.parse::<usize>()
                            .ok()
                            .map_or(total, |n| n.saturating_add(1).min(total)),
                    )
                }
            } else {
                (0, total)
            };
            if first >= end || end > total {
                let _ = write!(stream, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                return Ok(false);
            }
            let status = if range.is_some() {
                "206 Partial Content"
            } else {
                "200 OK"
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: {connection}\r\n", end - first);
            if range.is_some() {
                let _ = write!(
                    stream,
                    "Content-Range: bytes {first}-{}/{total}\r\n",
                    end - 1
                );
            }
            let _ = stream.write_all(b"\r\n");
            if !head {
                stream
                    .write_all(&demo_media[first..end])
                    .map_err(|_| Error::Cancelled)?;
            }
        }
        Source::Nas(client) => {
            if selected.is_none() {
                crate::runtime::log("video", "Opening original media stream");
            }
            let (space, id, unit, share) = item;
            let request = |route| {
                let response =
                    client.request(&|| active.load(Ordering::Relaxed), |client| {
                        match (route, share) {
                            (DownloadRoute::ReceivedUnit, Some(share)) => {
                                client.received_video_unit(unit, range, share)
                            }
                            _ => client.original(space, id, range, true, share),
                        }
                    })?;
                media_reply(response, range, route, selected.as_ref())
            };
            let route = selected
                .as_ref()
                .map_or(DownloadRoute::Original, |media| media.route);
            let response = match request(route) {
                Err(Error::MediaPayload | Error::Unsupported | Error::Dsm(101 | 120))
                    if selected.is_none()
                        && space == crate::model::Space::Received
                        && share.is_some() =>
                {
                    crate::runtime::log("video", "Trying the authorized received video unit route");
                    request(DownloadRoute::ReceivedUnit)
                }
                result => result,
            };
            let response = match response {
                Ok(response) => response,
                Err(error) => {
                    let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
                    return Err(error);
                }
            };
            if selected.is_none() {
                *selected = Some(response.media);
            }
            let status = if response.partial {
                "206 Partial Content"
            } else {
                "200 OK"
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nConnection: {connection}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n", response.count
            );
            for (key, value) in response.headers {
                let _ = write!(stream, "{key}: {value}\r\n");
            }
            let _ = stream.write_all(b"\r\n");
            if !head {
                let mut body = response.body.take(response.count);
                crate::synology::pipe(&mut body, &mut stream, &|| active.load(Ordering::Relaxed))
                    .map_err(|_| Error::Network)?;
                if body.limit() != 0 {
                    return Err(Error::Network);
                }
                let mut tail = [0];
                if body
                    .into_inner()
                    .read(&mut tail)
                    .map_err(|_| Error::Network)?
                    != 0
                {
                    return Err(Error::MediaPayload);
                }
            }
        }
    }
    Ok(keep_alive)
}

fn valid_range(value: &str) -> bool {
    value.len() < 52
        && value
            .strip_prefix("bytes=")
            .and_then(|s| s.split_once('-'))
            .is_some_and(|(a, b)| {
                (!a.is_empty() || !b.is_empty())
                    && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit())
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn received_range_accepts_generic_movie_and_rejects_non_movie_or_wrong_range() {
        for (mime, first, correct_range, expected) in [
            ("application/force-download", b"\0\0\0\x18ftyp", true, true),
            ("application/octet-stream", b"\0\0\0\x18ftyp", true, true),
            ("video/quicktime", b"<html> x", true, false),
            ("application/force-download", b"PK\x03\x04junk", true, false),
            (
                "application/force-download",
                b"\0\0\0\x18ftyp",
                false,
                false,
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                    line.clear();
                }
                let start = if correct_range { 0 } else { 1 };
                write!(stream, "HTTP/1.1 206 Partial Content\r\nContent-Type: {mime}\r\nContent-Range: bytes {start}-{}/24\r\nContent-Length: 8\r\nConnection: close\r\n\r\n", start + 7).unwrap();
                stream.write_all(first).unwrap();
            });
            let response = ureq::get(&format!("http://{address}/sample.mov"))
                .call()
                .unwrap();
            let reply = media_reply(response, Some("bytes=0-7"), DownloadRoute::Original, None);
            assert_eq!(
                reply.is_ok(),
                expected,
                "{mime}, range valid {correct_range}"
            );
            if let Ok(mut reply) = reply {
                let mut forwarded = Vec::new();
                reply.body.read_to_end(&mut forwarded).unwrap();
                assert_eq!(&forwarded, first);
            }
            server.join().unwrap();
        }
    }

    fn pending_playback() -> Playback {
        let (commands, _) = mpsc::sync_channel(1);
        let (_, signals) = mpsc::sync_channel(1);
        Playback {
            item: crate::demo::page(
                crate::model::Space::Personal,
                crate::model::Collection::Videos,
                0,
                &AtomicBool::new(false),
            )
            .items
            .remove(0),
            details: false,
            controls_until: Some(Instant::now() + Duration::from_secs(3)),
            commands,
            signals,
            active: Arc::new(AtomicBool::new(true)),
            start: Instant::now(),
            shown: false,
            paused: false,
            error: None,
            duration: None,
            position: 0,
            frame: None,
            video_only: false,
            buffering: false,
            performance: None,
            software: false,
            manual_turns: 0,
            source_transform: 0,
            native_orientation_unsupported: false,
            trace_render: None,
        }
    }

    #[test]
    fn startup_timeout_cancels_the_player() {
        let mut playback = pending_playback();
        assert!(playback.tick(playback.start + Duration::from_secs(28)));
        assert_eq!(playback.failed(), Some(Error::VideoTimeout));
        assert!(!playback.active.load(Ordering::Relaxed));
    }

    #[test]
    fn native_orientation_warning_requires_a_definitive_result() {
        let mut playback = pending_playback();
        playback.source_transform = 1;
        assert!(!playback.native_orientation_unavailable());
        playback.mark_native_ready(false);
        assert!(!playback.native_orientation_unavailable());

        let mut mirrored = pending_playback();
        mirrored.source_transform = 5;
        assert!(!mirrored.native_orientation_unavailable());
        mirrored.mark_native_ready(true);
        assert!(mirrored.native_orientation_unavailable());
        mirrored.software = true;
        assert!(!mirrored.native_orientation_unavailable());
    }
    #[test]
    fn accepts_single_range_and_rejects_header_injection() {
        for range in ["bytes=0-", "bytes=123-900", "bytes=-24"] {
            assert!(valid_range(range));
        }
        for range in ["bytes=0-1,2-3", "bytes=-", "bytes=1-\r\nX: t"] {
            assert!(!valid_range(range));
        }
    }

    #[test]
    fn loopback_stream_serves_exact_single_range() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            serve_connection(
                stream,
                "/fixture.mp4",
                &Source::Demo(AtomicBool::new(false)),
                (crate::model::Space::Personal, 8, 8, None),
                SAMPLE,
                &AtomicBool::new(true),
                &mut None,
            )
            .unwrap();
        });
        let mut client = TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        client
            .write_all(
                b"GET /fixture.mp4 HTTP/1.1\r\nRange: bytes=10-24\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let mut reply = Vec::new();
        client.read_to_end(&mut reply).unwrap();
        let split = reply.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
        let header = std::str::from_utf8(&reply[..split]).unwrap();
        assert!(header.starts_with("HTTP/1.1 206 Partial Content"));
        assert!(header.contains(&format!("Content-Range: bytes 10-24/{}", SAMPLE.len())));
        assert_eq!(&reply[split + 4..], &SAMPLE[10..25]);
        server.join().unwrap();
    }
}
#[test]
fn identifies_legacy_containers_without_accepting_a_lone_ts_sync_byte() {
    let mut transport = [0; HEADER_CAP];
    transport[0] = 0x47;
    assert_eq!(container(&transport, HEADER_CAP as u64), None);
    transport[188] = 0x47;
    transport[376] = 0x47;
    assert_eq!(
        container(&transport, HEADER_CAP as u64),
        Some(Container::TransportStream)
    );
    assert_eq!(
        container(b"RIFF\x18\x00\x00\x00AVI ", 32),
        Some(Container::Avi)
    );
    assert_eq!(container(b"RIFF\x18\x00\x00\x00WEBP", 32), None);
    assert_eq!(
        container(b"\0\0\x01\xba", 32),
        Some(Container::ProgramStream)
    );
}
