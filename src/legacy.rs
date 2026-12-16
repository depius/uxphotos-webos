//! Pinned libavformat over the authenticated range reader, with a bounded legacy decoder.
use crate::{
    legacy_audio::{Audio, BYTES_PER_SECOND},
    stream::{RangeFile, Transport},
    synology::Error,
    video::{Command, Signal},
};
use std::{
    collections::VecDeque,
    ffi::{c_char, c_void, CStr},
    io::{Cursor, Read, Seek, SeekFrom},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc, Mutex, Once,
    },
    time::{Duration, Instant},
};

pub(crate) type ReadFn = unsafe extern "C" fn(*mut c_void, *mut u8, i32) -> i32;
pub(crate) type SeekFn = unsafe extern "C" fn(*mut c_void, i64, i32) -> i64;
pub(crate) type ActiveFn = unsafe extern "C" fn(*mut c_void) -> i32;
static CONFIG: Once = Once::new();

#[repr(C)]
#[derive(Clone, Copy)]
struct MediaInfo {
    width: i32,
    height: i32,
    fps_milli: i32,
    codec: i32,
    audio: i32,
    audio_codec: i32,
    turns: i32,
    duration_us: i64,
    bitrate: i64,
    container: [c_char; 32],
}

#[repr(C)]
struct RawFrame {
    data: *const u8,
    bytes: i32,
    width: i32,
    height: i32,
    samples: i32,
    layout: i32,
    flags: i32,
    planes: [*const u8; 3],
    strides: [i32; 3],
    pts_us: i64,
    duration_us: i64,
    decode_us: i64,
    convert_us: i64,
}

unsafe extern "C" {
    fn ux_ff_version() -> *const c_char;
    fn ux_ff_configure();
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    fn ux_ff_probe(
        source: *mut c_void,
        read: ReadFn,
        seek: SeekFn,
        active: ActiveFn,
        report: unsafe extern "C" fn(*const c_char),
    ) -> i32;
    fn ux_ff_open(
        source: *mut c_void,
        read: ReadFn,
        seek: SeekFn,
        active: ActiveFn,
        report: unsafe extern "C" fn(*const c_char),
        video_only: i32,
        info: *mut MediaInfo,
        status: *mut i32,
    ) -> *mut c_void;
    fn ux_ff_next(decoder: *mut c_void, data: *mut RawFrame, planar: i32) -> i32;
    fn ux_ff_seek(decoder: *mut c_void, at: i64) -> i32;
    fn ux_ff_close(decoder: *mut c_void);
}

pub fn version() -> &'static str {
    unsafe {
        CStr::from_ptr(ux_ff_version())
            .to_str()
            .unwrap_or("Unknown")
    }
}

pub(crate) unsafe extern "C" fn report(message: *const c_char) {
    if let Ok(message) = unsafe { CStr::from_ptr(message) }.to_str() {
        crate::runtime::log("ffmpeg", message);
    }
}

pub(crate) trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

pub(crate) struct Input<'a> {
    source: Box<dyn ReadSeek + 'a>,
    length: i64,
    active: &'a AtomicBool,
}

pub(crate) unsafe extern "C" fn read(user: *mut c_void, output: *mut u8, count: i32) -> i32 {
    if !(1..=4 * 1024 * 1024).contains(&count) || output.is_null() {
        return -1;
    }
    let input = &mut *user.cast::<Input<'_>>();
    let bytes = std::slice::from_raw_parts_mut(output, count as usize);
    input.source.read(bytes).map_or(-1, |n| n as i32)
}

pub(crate) unsafe extern "C" fn seek(user: *mut c_void, offset: i64, mode: i32) -> i64 {
    let input = &mut *user.cast::<Input<'_>>();
    let to = match mode {
        0 if offset >= 0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        2 => SeekFrom::End(offset),
        0x10000 => return input.length,
        _ => return -1,
    };
    // Validate before changing state. AVIO can ask about malformed indexes.
    let position = match to {
        SeekFrom::Start(value) => Some(i128::from(value)),
        SeekFrom::Current(delta) => input
            .source
            .stream_position()
            .ok()
            .map(|value| i128::from(value) + i128::from(delta)),
        SeekFrom::End(delta) => Some(i128::from(input.length) + i128::from(delta)),
    };
    let Some(value) = position.filter(|&value| (0..=i128::from(input.length)).contains(&value))
    else {
        return -1;
    };
    input
        .source
        .seek(SeekFrom::Start(value as u64))
        .map_or(-1, |n| n as i64)
}

pub(crate) unsafe extern "C" fn active(user: *mut c_void) -> i32 {
    i32::from((&*user.cast::<Input<'_>>()).active.load(Relaxed))
}

impl<'a> Input<'a> {
    pub(crate) fn open(
        mut source: Box<dyn ReadSeek + 'a>,
        active: &'a AtomicBool,
    ) -> Result<Self, Error> {
        CONFIG.call_once(|| unsafe { ux_ff_configure() });
        let length = source
            .seek(SeekFrom::End(0))
            .ok()
            .and_then(|n| i64::try_from(n).ok())
            .ok_or(Error::Network)?;
        source
            .seek(SeekFrom::Start(0))
            .map_err(|_| Error::Network)?;
        Ok(Self {
            source,
            length,
            active,
        })
    }
}

#[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
pub fn probe(source: &mut (impl Read + Seek), running: &AtomicBool) -> Result<(), Error> {
    let mut input = Input::open(Box::new(source), running)?;
    let status = unsafe {
        ux_ff_probe(
            (&mut input as *mut Input<'_>).cast(),
            read,
            seek,
            active,
            report,
        )
    };
    if status < 0 {
        Err(Error::MediaContainer)
    } else {
        Ok(())
    }
}

struct Decoder<'a> {
    context: *mut c_void,
    info: MediaInfo,
    _input: Box<Input<'a>>,
}

struct Frame {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    layout: i32,
    flags: i32,
    pts: u64,
    duration: u64,
    decode_us: u64,
    convert_us: u64,
}

impl Frame {
    fn video(&self) -> bool {
        self.width > 0
    }
    fn end(&self) -> u64 {
        self.pts.saturating_add(self.duration)
    }
}

impl MediaInfo {
    fn codec(&self) -> &'static str {
        match self.codec {
            1 => "MPEG-4 Part 2",
            2 => "Motion JPEG",
            3 => "WMV1",
            4 => "WMV3",
            5 => "VC-1",
            _ => "Unknown video",
        }
    }
    fn container(&self) -> &str {
        unsafe {
            CStr::from_ptr(self.container.as_ptr())
                .to_str()
                .unwrap_or("unknown")
        }
    }
}

impl<'a> Decoder<'a> {
    fn open(
        source: Box<dyn ReadSeek + 'a>,
        running: &'a AtomicBool,
        video_only: bool,
    ) -> Result<Self, Error> {
        let mut input = Box::new(Input::open(source, running)?);
        let mut info: MediaInfo = unsafe { std::mem::zeroed() };
        let mut status = 0;
        let context = unsafe {
            ux_ff_open(
                (&mut *input as *mut Input<'_>).cast(),
                read,
                seek,
                active,
                report,
                i32::from(video_only),
                &mut info,
                &mut status,
            )
        };
        if context.is_null() {
            return Err(match status {
                -2 => Error::LegacyCodec,
                -3 => Error::LegacyLimit,
                -4 => Error::Network,
                -5 => Error::LegacyResolution,
                -6 => Error::LegacyRate,
                _ => Error::LegacyMedia,
            });
        }
        Ok(Self {
            context,
            info,
            _input: input,
        })
    }

    fn next(&mut self) -> Result<Option<Frame>, Error> {
        self.next_raster(false)
    }

    fn next_raster(&mut self, planar: bool) -> Result<Option<Frame>, Error> {
        let mut raw: RawFrame = unsafe { std::mem::zeroed() };
        let kind = unsafe { ux_ff_next(self.context, &mut raw, i32::from(planar)) };
        if kind == 0 {
            return Ok(None);
        }
        if kind == -4 {
            return Err(Error::Network);
        }
        if kind == -7 {
            return Err(Error::LegacyAudio);
        }
        if !matches!(kind, 1 | 2) || raw.data.is_null() || raw.pts_us < 0 || raw.duration_us <= 0 {
            return Err(Error::LegacyMedia);
        }
        let (width, height) = if kind == 1 {
            (raw.width as u32, raw.height as u32)
        } else {
            (0, 0)
        };
        let size = usize::try_from(raw.bytes).map_err(|_| Error::LegacyMedia)?;
        let valid_size = if kind == 1 {
            (1..=720).contains(&width)
                && (1..=720).contains(&height)
                && size == width as usize * height as usize * 4
                && size <= 640 * 480 * 4
                && (0..=3).contains(&raw.layout)
        } else {
            (1..=8192).contains(&raw.samples) && raw.bytes == raw.samples * 4
        };
        if !valid_size {
            return Err(Error::LegacyMedia);
        }
        let pixels = if raw.layout != 0 {
            let sizes = crate::video_raster::plane_sizes(width, height, raw.layout);
            let compact: usize = sizes.iter().map(|(w, h)| w * h).sum();
            let mut pixels = Vec::with_capacity(compact + 64);
            for ((plane, stride), (w, h)) in raw.planes.into_iter().zip(raw.strides).zip(sizes) {
                if plane.is_null() || !(w as u32..=1 << 20).contains(&stride.unsigned_abs()) {
                    return Err(Error::LegacyMedia);
                }
                // FFmpeg retains the AVFrame until the next decode or seek call.
                for row in 0..h {
                    let line = unsafe {
                        std::slice::from_raw_parts(plane.offset(row as isize * stride as isize), w)
                    };
                    pixels.extend_from_slice(line);
                }
            }
            pixels.resize(compact + 64, 0);
            pixels
        } else {
            unsafe { std::slice::from_raw_parts(raw.data, size) }.to_vec()
        };
        Ok(Some(Frame {
            pixels,
            width,
            height,
            layout: raw.layout,
            flags: raw.flags,
            pts: raw.pts_us as u64,
            duration: raw.duration_us as u64,
            decode_us: raw.decode_us.max(0) as u64,
            convert_us: raw.convert_us.max(0) as u64,
        }))
    }

    fn seek(&mut self, us: u64) -> bool {
        i64::try_from(us).is_ok_and(|at| unsafe { ux_ff_seek(self.context, at) != 0 })
    }
}

impl Drop for Decoder<'_> {
    fn drop(&mut self) {
        unsafe { ux_ff_close(self.context) };
    }
}

enum Prepared {
    Info(MediaInfo),
    Frame(Frame),
    End,
    AudioLost,
    Failed(Error),
}

pub enum InputSource<'a> {
    Remote(&'a str),
    Embedded(&'a [u8]),
    Local(&'a std::path::Path),
}

#[allow(clippy::too_many_arguments)]
fn produce(
    input: InputSource<'_>,
    video_only: bool,
    running: &AtomicBool,
    generation: &AtomicUsize,
    seek_to: &Mutex<Option<(usize, u64)>>,
    transport: &Transport,
    output: mpsc::SyncSender<(usize, Prepared)>,
) -> Result<(), Error> {
    let source: Box<dyn ReadSeek> = match input {
        InputSource::Remote(uri) => Box::new(
            RangeFile::open(uri, running, generation, transport, 4 * 1024 * 1024)
                .map_err(|_| Error::Network)?,
        ),
        InputSource::Embedded(bytes) => Box::new(Cursor::new(bytes)),
        InputSource::Local(path) => {
            Box::new(std::fs::File::open(path).map_err(|_| Error::LegacyMedia)?)
        }
    };
    let mut decoder = Decoder::open(source, running, video_only)?;
    let info = decoder.info;
    let _ = output.try_send((0, Prepared::Info(info)));
    let mut epoch = 0;
    let mut ended = false;
    while running.load(Relaxed) {
        let seek = seek_to.lock().unwrap().take();
        if let Some((target, at)) = seek {
            epoch = target;
            if !decoder.seek(at) {
                let _ = output.try_send((epoch, Prepared::Failed(Error::LegacyMedia)));
                return Ok(());
            }
            ended = false;
        }
        if ended {
            std::thread::park_timeout(Duration::from_millis(8));
            continue;
        }
        let item = match decoder.next_raster(crate::video_raster::planar_enabled()) {
            Ok(Some(frame)) => Prepared::Frame(frame),
            Ok(None) => {
                ended = true;
                Prepared::End
            }
            Err(Error::LegacyAudio) => Prepared::AudioLost,
            Err(error) => {
                ended = true;
                Prepared::Failed(error)
            }
        };
        if generation.load(Relaxed) == epoch && output.send((epoch, item)).is_err() {
            return Ok(());
        }
    }
    Ok(())
}

#[derive(Default)]
struct Profile {
    decoded: u64,
    audio_frames: u64,
    shown: u64,
    dropped: u64,
    output_backpressure: u64,
    submitted_at: Option<Instant>,
    interval_us: u64,
    last_pts: Option<u64>,
    audio_queued_us: u64,
    audio_underruns: u64,
    audio_queue_samples: u64,
    audio_queue_total: u64,
    audio_queue_min: Option<u64>,
    audio_queue_max: u64,
    audio_starvation_since: Option<Instant>,
    audio_starvation_us: u64,
    audio_decode_us: u64,
    audio_resample_us: u64,
    audio_submit_us: u64,
    decode_us: u64,
    convert_us: u64,
    recent_decode: VecDeque<u64>,
    recent_intervals: VecDeque<u64>,
    first_submit: Option<Instant>,
}

impl Profile {
    fn sample(samples: &mut VecDeque<u64>, value: u64) {
        if samples.len() == 240 {
            samples.pop_front();
        }
        samples.push_back(value);
    }

    fn p95(samples: &VecDeque<u64>) -> u64 {
        let mut ordered: Vec<_> = samples.iter().copied().collect();
        ordered.sort_unstable();
        ordered
            .get((ordered.len() * 95).div_ceil(100).saturating_sub(1))
            .copied()
            .unwrap_or(0)
    }

    fn frame(&mut self, f: &Frame) {
        if f.video() {
            self.decoded += 1;
            self.decode_us += f.decode_us;
            self.convert_us += f.convert_us;
            Self::sample(&mut self.recent_decode, f.decode_us);
        } else {
            self.audio_frames += 1;
            self.audio_decode_us += f.decode_us;
            self.audio_resample_us += f.convert_us;
        }
    }

    fn pcm(&mut self, queued: u64, active: bool, starving: bool) {
        self.audio_queued_us = queued;
        if active {
            self.audio_queue_samples += 1;
            self.audio_queue_total += queued;
            self.audio_queue_min = Some(self.audio_queue_min.map_or(queued, |min| min.min(queued)));
            self.audio_queue_max = self.audio_queue_max.max(queued);
        }
        match (starving, self.audio_starvation_since) {
            (true, None) => {
                self.audio_underruns += 1;
                self.audio_starvation_since = Some(Instant::now());
            }
            (false, Some(start)) => {
                self.audio_starvation_us += start.elapsed().as_micros() as u64;
                self.audio_starvation_since = None;
            }
            _ => {}
        }
    }

    fn metrics(&self, count: u64, interval_ms: u64) -> crate::video::SoftwareStats {
        let starving_us = self.audio_starvation_us
            + self
                .audio_starvation_since
                .map_or(0, |time| time.elapsed().as_micros() as u64);
        crate::video::SoftwareStats {
            decoded: self.decoded,
            presented: self.shown,
            dropped: self.dropped,
            late_frames: self.dropped,
            queue_overwrites: 0,
            output_backpressure: self.output_backpressure,
            last_pts_us: self.last_pts,
            presentation_interval_mean_us: self.interval_us / self.shown.saturating_sub(1).max(1),
            presentation_interval_p95_us: Self::p95(&self.recent_intervals),
            audio_queued_us: self.audio_queued_us,
            audio_queue_min_us: self.audio_queue_min.unwrap_or(0),
            audio_queue_max_us: self.audio_queue_max,
            audio_queue_mean_us: self.audio_queue_total / self.audio_queue_samples.max(1),
            audio_decode_mean_us: self.audio_decode_us / self.audio_frames.max(1),
            audio_resample_mean_us: self.audio_resample_us / self.audio_frames.max(1),
            audio_submit_mean_us: self.audio_submit_us / self.audio_frames.max(1),
            audio_starvation_us: starving_us,
            audio_starvation_samples: starving_us.saturating_mul(48_000) / 1_000_000,
            playback_wall_ms: self
                .first_submit
                .map_or(0, |start| start.elapsed().as_millis() as u64),
            decoded_fps_milli: count * 1_000_000 / interval_ms.max(1),
            audio_underruns: self.audio_underruns,
            clock_delta_ms: None,
            decode_mean_us: self.decode_us / self.decoded.max(1),
            decode_p95_us: Self::p95(&self.recent_decode),
            conversion_mean_us: self.convert_us / self.decoded.max(1),
        }
    }

    fn submitted(&mut self, pts: u64, now: Instant) {
        if let Some(previous) = self.submitted_at.replace(now) {
            let interval = now.duration_since(previous).as_micros() as u64;
            self.interval_us += interval;
            Self::sample(&mut self.recent_intervals, interval);
        }
        self.first_submit.get_or_insert(now);
        self.shown += 1;
        self.last_pts = Some(pts);
    }
}

fn drop_grace(pts: u64, end: u64) -> u64 {
    end.saturating_sub(pts).clamp(28_000, 90_000)
}

fn superseded(pts: u64, end: u64, next_pts: u64, position: u64) -> bool {
    next_pts <= position && position.saturating_sub(end) > drop_grace(pts, end)
}

const PENDING_AUDIO_CAP: usize = 8;

fn defer_audio(queue: &mut VecDeque<Frame>, frame: Frame) -> Option<Frame> {
    if queue.len() == PENDING_AUDIO_CAP {
        return Some(frame);
    }
    queue.push_back(frame);
    None
}

pub fn play(
    input: InputSource<'_>,
    video_only: bool,
    commands: &mpsc::Receiver<Command>,
    output: &mpsc::SyncSender<Signal>,
    active: &AtomicBool,
) -> Result<(), Error> {
    let remote = matches!(input, InputSource::Remote(_));
    let video_only = video_only
        || (cfg!(feature = "engineering")
            && std::env::var_os("UXPHOTOS_SOFTWARE_NO_AUDIO").is_some());
    let running = AtomicBool::new(true);
    let epoch = AtomicUsize::new(0);
    let seek_to = Mutex::new(None);
    let stats = Transport::default();
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::sync_channel(5);
        let producer = (&running, &epoch, &seek_to, &stats);
        let worker = std::thread::Builder::new()
            .name("uxphotos-libav".into())
            .spawn_scoped(scope, move || {
                if let Err(error) = produce(
                    input,
                    video_only,
                    producer.0,
                    producer.1,
                    producer.2,
                    producer.3,
                    send.clone(),
                ) {
                    let _ = send.try_send((0, Prepared::Failed(error)));
                }
            })
            .map_err(|_| Error::Unsupported)?;
        let result = schedule(
            commands, output, active, &receive, &epoch, &seek_to, &stats, remote,
        );
        running.store(false, Relaxed);
        worker.thread().unpark();
        drop(receive);
        worker.join().map_err(|_| Error::LegacyMedia)?;
        result
    })
}

#[allow(clippy::too_many_arguments)]
fn schedule(
    commands: &mpsc::Receiver<Command>,
    output: &mpsc::SyncSender<Signal>,
    active: &AtomicBool,
    receive: &mpsc::Receiver<(usize, Prepared)>,
    epoch: &AtomicUsize,
    seek_to: &Mutex<Option<(usize, u64)>>,
    transport: &Transport,
    remote: bool,
) -> Result<(), Error> {
    let mut info = None;
    let mut audio: Option<Audio> = None;
    let mut videos: VecDeque<Frame> = VecDeque::new();
    // AVI and ASF can put a burst of PCM ahead of the next video packet. Keep
    // those audio frames bounded without letting a full SDL queue hide video.
    let mut pending_audio = VecDeque::with_capacity(PENDING_AUDIO_CAP);
    let mut next = None;
    let mut clock = None;
    let mut base = 0u64;
    let mut audio_tail = 0u64;
    let mut shown = false;
    let mut paused = false;
    let mut audio_started = false;
    let mut eos = false;
    let mut ended = false;
    let mut last_end = 0u64;
    let mut profile = Profile::default();
    let mut report = Instant::now();
    let mut decoded_before = 0;
    let mut sent_before: (u64, u64) = (0, 0);
    let mut last_position = Instant::now();
    let mut seek_floor = 0u64;
    let mut position = 0;
    let mut pending = None;
    let trace = crate::runtime::trace_playback();
    let mut decisions = Vec::with_capacity(if trace { 16 } else { 0 });
    let mut warmup = (0, 0, 0);
    let monotonic =
        cfg!(feature = "engineering") && std::env::var_os("UXPHOTOS_SOFTWARE_MONOTONIC").is_some();
    while active.load(Relaxed) {
        let now = Instant::now();
        let control = commands.recv_timeout(Duration::from_millis(4));
        let target = match control {
            Ok(Command::Seek(position)) if info.is_some() => Some(position.saturating_mul(1000)),
            Ok(Command::Play) if ended => {
                paused = false;
                Some(0)
            }
            Ok(Command::Pause) => {
                if let Some(audio) = &audio {
                    audio.pause(true);
                }
                paused = true;
                base = position;
                clock = None;
                None
            }
            Ok(Command::Play) => {
                paused = false;
                if audio_started {
                    if let Some(audio) = &audio {
                        audio.pause(false);
                    }
                }
                clock = Some(Instant::now());
                None
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => None,
        };
        if let Some(at) = target {
            let mut seek = seek_to.lock().unwrap();
            let generation = epoch.fetch_add(1, Relaxed) + 1;
            *seek = Some((generation, at));
            videos.clear();
            pending_audio.clear();
            next = None;
            eos = false;
            ended = false;
            audio_started = false;
            profile.pcm(0, false, false);
            base = at;
            seek_floor = at;
            last_end = at;
            audio_tail = at;
            position = at;
            clock = None;
            shown = false;
            pending = None;
            if let Some(audio) = &audio {
                audio.reset();
            }
            let _ = output.try_send(Signal::Position(at / 1000));
            continue;
        }
        if ended {
            continue;
        }
        let demanding = info.as_ref().is_some_and(|media: &MediaInfo| {
            matches!(media.codec, 2 | 4 | 5) && media.width >= 640 && media.fps_milli >= 25_000
        });
        let video_limit = if demanding { 6 } else { 4 };
        while videos.len() < video_limit {
            let (version, event) = if let Some(event) = next.take() {
                event
            } else {
                match receive.try_recv() {
                    Ok(event) => event,
                    Err(mpsc::TryRecvError::Disconnected) => return Err(Error::LegacyMedia),
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            };
            if version != epoch.load(Relaxed) {
                continue;
            }
            match event {
                Prepared::Info(data) => {
                    crate::runtime::log("software", &format!(
                        "FFmpeg {} demux={} codec={} {}x{} fps_milli={} audio_codec={} bitrate={} native_latency_path=legacy",
                        self::version(), data.container(),data.codec(),data.width,data.height,
                        data.fps_milli,data.audio_codec,data.bitrate));
                    if data.audio == 1 {
                        audio = Audio::open();
                    }
                    if data.audio != 0 && audio.is_none() {
                        let _ = output.try_send(Signal::VideoOnly);
                    }
                    crate::runtime::media_backend(if audio.is_some() {
                        "FFmpeg + SDL PCM"
                    } else {
                        "FFmpeg software"
                    });
                    let _ = output.try_send(Signal::Software);
                    let _ = output.try_send(Signal::Orientation(data.turns as u8));
                    let _ =
                        output.try_send(Signal::Duration(data.duration_us.max(0) as u64 / 1000));
                    info = Some(data);
                }
                Prepared::Frame(frame) if frame.video() => {
                    profile.frame(&frame);
                    if frame.end() > seek_floor {
                        last_end = last_end.max(frame.end());
                        videos.push_back(frame);
                    }
                }
                Prepared::Frame(frame) => {
                    if audio.is_none() || frame.end() <= seek_floor {
                        continue;
                    }
                    if let Some(frame) = defer_audio(&mut pending_audio, frame) {
                        next = Some((version, Prepared::Frame(frame)));
                        break;
                    }
                }
                Prepared::End => {
                    if profile.decoded == 0 {
                        return Err(Error::LegacyMedia);
                    }
                    eos = true;
                    break;
                }
                Prepared::AudioLost => {
                    audio = None;
                    pending_audio.clear();
                    audio_started = false;
                    base = position;
                    clock = (!paused).then(Instant::now);
                    crate::runtime::media_backend("FFmpeg video only");
                    crate::runtime::log("software", "Continuing video after audio decode failure");
                    let _ = output.try_send(Signal::VideoOnly);
                }
                Prepared::Failed(error) => return Err(error),
            }
        }
        let mut audio_lost = false;
        let recover_audio = demanding
            || info
                .as_ref()
                .is_some_and(|media| media.container() == "asf");
        if let Some(device) = &audio {
            while device.queued_us() < 700_000 {
                let Some(frame) = pending_audio.pop_front() else {
                    break;
                };
                let prior = audio_tail
                    .max(seek_floor)
                    .max(if recover_audio && !audio_started {
                        position.saturating_sub(20_000)
                    } else {
                        0
                    });
                if frame.pts > prior + 4_000 {
                    let gap = frame.pts - prior;
                    if gap > 220_000 && device.queued_us() > 0 {
                        pending_audio.push_front(frame);
                        break;
                    }
                    if gap <= 220_000 {
                        let samples = (gap * BYTES_PER_SECOND / 4 / 1_000_000) as usize;
                        if !device.enqueue(&vec![0; samples * 4]) {
                            audio_lost = true;
                            break;
                        }
                    }
                }
                let skip = (prior.saturating_sub(frame.pts) * BYTES_PER_SECOND / 4 / 1_000_000)
                    as usize
                    * 4;
                if skip >= frame.pixels.len() {
                    continue;
                }
                let end = frame.end();
                profile.frame(&frame);
                let submit = Instant::now();
                if !device.enqueue(&frame.pixels[skip..]) {
                    audio_lost = true;
                    break;
                }
                profile.audio_submit_us += submit.elapsed().as_micros() as u64;
                audio_tail = end.max(prior);
                last_end = last_end.max(audio_tail);
            }
        }
        if audio_lost {
            audio = None;
            pending_audio.clear();
            audio_started = false;
            base = position;
            clock = (!paused).then(Instant::now);
            crate::runtime::log(
                "sdl-audio",
                "Could not queue decoded PCM. Continuing video only",
            );
            let _ = output.try_send(Signal::VideoOnly);
        }
        let queue_us = audio.as_ref().map_or(0, Audio::queued_us);
        profile.pcm(
            queue_us,
            audio.is_some()
                && !paused
                && (audio_started || profile.audio_starvation_since.is_some()),
            audio.is_some()
                && !paused
                && !eos
                && queue_us == 0
                && (audio_started || profile.audio_starvation_since.is_some()),
        );
        if let Some(device) = audio.as_ref().filter(|_| !paused) {
            if audio_started && queue_us == 0 && (recover_audio || eos && pending_audio.is_empty())
            {
                // Keep advancing through a temporary break in PCM availability.
                if recover_audio {
                    device.pause(true);
                }
                base = audio_tail.max(position);
                clock = Some(Instant::now());
                audio_started = false;
            } else if !audio_started
                && (queue_us
                    >= if demanding && videos.len() < video_limit {
                        230_000
                    } else {
                        100_000
                    }
                    || eos && queue_us > 0)
                && (!recover_audio || audio_tail.saturating_sub(queue_us) <= position + 40_000)
            {
                device.pause(false);
                audio_started = true;
            }
        }
        let priming = demanding
            && audio.is_some()
            && !eos
            && queue_us < 230_000
            && audio_tail.saturating_sub(queue_us) <= position + 40_000
            && videos.len() < video_limit;
        if !audio_started
            && clock.is_none()
            && !paused
            && !priming
            && (!videos.is_empty() || recover_audio && queue_us > 0)
        {
            clock = Some(Instant::now());
        }
        if !paused {
            let sampled = if audio_started && !monotonic {
                audio_tail.saturating_sub(queue_us)
            } else {
                base.saturating_add(clock.map_or(0, |t| t.elapsed().as_micros() as u64))
            };
            position = position.max(sampled);
        }
        if pending.is_none() && (!paused || !shown) {
            while shown
                && videos
                    .front()
                    .zip(videos.get(1))
                    .is_some_and(|(first, second)| {
                        superseded(first.pts, first.end(), second.pts, position)
                    })
            {
                let late = videos.pop_front().unwrap();
                profile.dropped += 1;
                if trace {
                    decisions.push(format!(
                        "drop=late sequence={} pts_us={} end_us={} clock_us={position} lateness_us={} threshold_us={} previous_pts_us={:?} previous_submit_gap_us={:?} next_pts_us={:?} pcm_queued_us={queue_us}",
                        profile.shown + profile.dropped, late.pts, late.end(), position.saturating_sub(late.end()),
                        drop_grace(late.pts, late.end()), profile.last_pts,
                        profile.submitted_at.map(|t| t.elapsed().as_micros()), videos.front().map(|f| f.pts)));
                }
            }
            if videos
                .front()
                .is_some_and(|f| f.pts <= position + 5_000 || !shown)
            {
                let frame = videos.pop_front().unwrap();
                let image = crate::video_raster::Raster {
                    width: frame.width,
                    height: frame.height,
                    layout: frame.layout,
                    flags: frame.flags,
                    pixels: frame.pixels,
                };
                pending = Some((frame.pts, image));
            }
        }
        if let Some((pts, image)) = if !paused || !shown {
            pending.take()
        } else {
            None
        } {
            match output.try_send(Signal::Raster(image)) {
                Ok(()) => {
                    profile.submitted(pts, Instant::now());
                    shown = true;
                    if trace {
                        decisions.push(format!("submitted sequence={} pts_us={pts} clock_us={position} pcm_queued_us={queue_us}", profile.shown + profile.dropped));
                    }
                }
                Err(mpsc::TrySendError::Full(Signal::Raster(image))) => {
                    profile.output_backpressure += 1;
                    pending = Some((pts, image));
                }
                Err(_) => break,
            }
        }
        if decisions.len() >= 16 {
            crate::runtime::log("software-timing", &decisions.join(" | "));
            decisions.clear();
        }
        if eos
            && videos.is_empty()
            && pending.is_none()
            && pending_audio.is_empty()
            && audio.as_ref().is_none_or(|d| d.queued_us() == 0)
            && position >= last_end
        {
            let _ = output.try_send(Signal::Position(last_end / 1000));
            ended = output.try_send(Signal::Ended).is_ok();
        } else if last_position.elapsed() >= Duration::from_millis(150) && shown {
            let _ = output.try_send(Signal::Position(position / 1000));
            last_position = now;
        }
        if report.elapsed() >= Duration::from_secs(1) {
            if let Some(info) = &info {
                let elapsed = report.elapsed().as_millis() as u64;
                let requests = transport.requests.load(Relaxed);
                let bytes = transport.downloaded.load(Relaxed);
                let mut software = profile.metrics(profile.decoded - decoded_before, elapsed);
                if audio_started {
                    software.clock_delta_ms = profile
                        .last_pts
                        .map(|pts| (pts as i64 - position as i64) / 1000);
                }
                let snapshot = crate::video::Performance {
                    remote,
                    fps_milli: info.fps_milli as u64,
                    width: info.width as u64,
                    height: info.height as u64,
                    codec: info.codec().to_owned(),
                    container: info.container().to_owned(),
                    requests,
                    total_bytes: bytes,
                    requests_per_sec: (requests.saturating_sub(sent_before.0) * 1000 + elapsed / 2)
                        / elapsed,
                    bytes_per_sec: bytes.saturating_sub(sent_before.1) * 1000 / elapsed,
                    largest_range: transport.largest.load(Relaxed),
                    cache_hits: transport.hits.load(Relaxed),
                    cache_misses: transport.misses.load(Relaxed),
                    cache_bytes: transport.cached.load(Relaxed),
                    network_retries: transport.retries.load(Relaxed),
                    buffered_ms: videos
                        .back()
                        .map_or(0, |f| f.end().saturating_sub(position) / 1000),
                    queued: videos.iter().map(|f| f.pixels.len()).sum(),
                    packets: videos.len(),
                    rss_kib: crate::runtime::memory().0.unwrap_or(0),
                    software: Some(software),
                    ..Default::default()
                };
                if let Ok(line) = serde_json::to_string(&snapshot) {
                    crate::runtime::log("software-perf", &line);
                }
                // Assess sustained rendering pressure for the added VGA workloads.
                // Slow fetching and pauses should never count as a decoder failure.
                let shown_now = profile.shown.saturating_sub(warmup.0);
                let lost_now = profile.dropped.saturating_sub(warmup.1);
                let borderline = matches!(info.codec, 2 | 4 | 5)
                    && i64::from(info.width) * i64::from(info.height) * i64::from(info.fps_milli)
                        > 4_608_000_000;
                warmup.2 = if borderline
                    && !eos
                    && !paused
                    && shown_now + lost_now >= 12
                    && lost_now * 3 > shown_now + lost_now
                {
                    warmup.2 + 1
                } else {
                    0
                };
                warmup.0 = profile.shown;
                warmup.1 = profile.dropped;
                if warmup.2 >= 5 {
                    crate::runtime::log("software", "Playback stopped after sustained late-frame loss during capability measurement");
                    return Err(Error::LegacyPerformance);
                }
                let _ = output.try_send(Signal::Performance(Box::new(snapshot)));
                decoded_before = profile.decoded;
                sent_before = (requests, bytes);
            }
            report = now;
        }
    }
    if !decisions.is_empty() {
        crate::runtime::log("software-timing", &decisions.join(" | "));
    }
    if shown {
        if let Ok(line) = serde_json::to_string(&profile.metrics(0, 1)) {
            crate::runtime::log("software", &format!("Software session closed {line}"));
        }
    }
    Ok(())
}

pub fn benchmark(path: &std::path::Path) -> Result<(), String> {
    let active = AtomicBool::new(true);
    let input = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut decoder =
        Decoder::open(Box::new(input), &active, false).map_err(|error| format!("{error:?}"))?;
    let begin = Instant::now();
    let mut profile = Profile::default();
    let mut pcm = 0;
    let mut duration = 0;
    let mut fingerprint = 0u64;
    while let Some(frame) = decoder.next().map_err(|error| format!("{error:?}"))? {
        profile.frame(&frame);
        duration = duration.max(frame.end());
        if !frame.video() {
            pcm += frame.pixels.len();
        }
        fingerprint = fingerprint.rotate_left(5) ^ u64::from(frame.pixels[frame.pixels.len() / 2]);
    }
    let elapsed = begin.elapsed().as_millis() as u64;
    let stats = profile.metrics(profile.decoded, elapsed);
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    println!("FFmpeg {} {name} {} {} {}x{} fps_milli={} frames={} pcm_bytes={pcm} duration_ms={} elapsed_ms={elapsed} decode_mean_us={} decode_p95_us={} conversion_mean_us={} decoded_fps_milli={} rss_kib={} fingerprint={fingerprint}",
        version(),decoder.info.container(),decoder.info.codec(),decoder.info.width,decoder.info.height,
        decoder.info.fps_milli,stats.decoded,duration/1000,stats.decode_mean_us,stats.decode_p95_us,
        stats.conversion_mean_us,stats.decoded_fps_milli,crate::runtime::memory().1.unwrap_or(0));
    if profile.decoded == 0 {
        return Err("No decoded video frames".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mjpeg_planar_frames_can_use_the_rgba_fallback_after_upload_failure() {
        let running = AtomicBool::new(true);
        let fixture = include_bytes!("../assets/test/legacy-mjpeg.avi");
        let mut decoder = Decoder::open(Box::new(Cursor::new(fixture)), &running, true).unwrap();
        let frame = decoder.next_raster(true).unwrap().unwrap();
        assert!(frame.video() && (1..=3).contains(&frame.layout) && frame.flags & 1 == 1);
        assert!(frame.pixels.len() < (frame.width * frame.height * 4) as usize);
        let frame = crate::video_raster::Raster {
            width: frame.width,
            height: frame.height,
            layout: frame.layout,
            flags: frame.flags,
            pixels: frame.pixels,
        };
        let rgba = frame.into_rgba().unwrap();
        assert_eq!(rgba.len(), 320 * 240 * 4);
        assert!(rgba.chunks_exact(4).all(|pixel| pixel[3] == 255));
        assert!(decoder.next_raster(true).unwrap().is_some());
        assert!(decoder.seek(3_200_000));
        assert_eq!(decoder.next().unwrap().unwrap().layout, 0);
    }

    #[test]
    fn interleaved_asf_decodes_pcm_before_the_video_queue_fills() {
        let Some(folder) = std::env::var_os("UXPHOTOS_FIXTURES_118").map(std::path::PathBuf::from)
        else {
            return;
        };
        let fixture = folder.join("wmv3-wmav2-short.wmv");
        if !fixture.is_file() {
            return;
        }
        let active = AtomicBool::new(true);
        let mut decoder = Decoder::open(
            Box::new(std::fs::File::open(fixture).unwrap()),
            &active,
            false,
        )
        .unwrap();
        let (mut video, mut pcm, mut first_audio) = (0, 0, None);
        while let Some(frame) = decoder.next().unwrap() {
            if frame.video() {
                video += 1;
            } else {
                first_audio.get_or_insert(video);
                pcm += frame.pixels.len();
            }
        }
        assert!(first_audio.is_some_and(|video| video <= 4));
        assert_eq!(video, 500);
        assert!(pcm >= 19 * 48_000 * 4);
    }

    #[test]
    fn vga_camera_budget_accepts_decoded_frames_and_preserves_pcm() {
        let Some(folder) = std::env::var_os("UXPHOTOS_FIXTURES_118").map(std::path::PathBuf::from)
        else {
            return;
        };
        let source = std::fs::File::open(folder.join("mjpeg-640-11024-48s.avi")).unwrap();
        let active = AtomicBool::new(true);
        let mut decoder = Decoder::open(Box::new(source), &active, false).unwrap();
        assert_eq!(
            (
                decoder.info.width,
                decoder.info.height,
                decoder.info.fps_milli
            ),
            (640, 480, 30000)
        );
        assert!((14_000_000..=15_500_000).contains(&decoder.info.bitrate));
        let mut video = 0;
        let mut audio = false;
        while video < 30 || !audio {
            let frame = decoder.next().unwrap().unwrap();
            if frame.video() {
                video += 1;
            } else {
                audio = true;
            }
        }
    }

    #[test]
    fn probes_native_mp4_metadata_without_opening_a_decoder() {
        let running = AtomicBool::new(true);
        assert_eq!(
            probe(
                &mut Cursor::new(include_bytes!("../assets/test/avc-aac.mp4")),
                &running
            ),
            Ok(())
        );
        assert_eq!(
            probe(&mut Cursor::new(b"invalid"), &running),
            Err(Error::MediaContainer)
        );
    }

    #[test]
    fn decodes_both_legacy_codecs_with_audio_and_the_second_riff() {
        let fixtures: [(&[u8], i32, (i32, i32)); 4] = [
            (
                include_bytes!("../assets/test/legacy-xvid.avi"),
                1,
                (240, 320),
            ),
            (
                include_bytes!("../assets/test/legacy-mjpeg.avi"),
                2,
                (320, 240),
            ),
            (
                include_bytes!("../assets/test/legacy-extended.avi"),
                1,
                (240, 320),
            ),
            (
                include_bytes!("../assets/test/legacy-mjpeg-u8.avi"),
                2,
                (320, 240),
            ),
        ];
        let running = AtomicBool::new(true);
        for (fixture, codec, dimensions) in fixtures {
            let mut decoder =
                Decoder::open(Box::new(Cursor::new(fixture)), &running, false).unwrap();
            assert_eq!(decoder.info.codec, codec);
            assert_eq!((decoder.info.width, decoder.info.height), dimensions);
            assert_eq!((decoder.info.fps_milli, decoder.info.audio), (15_000, 1));
            let mut video = 0;
            let mut prev = 0;
            let mut pcm = 0;
            while let Some(frame) = decoder.next().unwrap() {
                if frame.video() {
                    assert!(frame.pts >= prev);
                    prev = frame.pts;
                    video += 1;
                } else {
                    pcm += frame.pixels.len();
                }
            }
            assert_eq!(video, 75);
            assert!(pcm >= 900_000);
            assert!(decoder.seek(3_200_000));
            assert!(std::iter::from_fn(|| decoder.next().unwrap())
                .any(|f| f.video() && f.pts >= 3_200_000));
        }
    }

    #[test]
    fn keeps_h264_with_the_native_path_and_rejects_bad_media() {
        let running = AtomicBool::new(true);
        let result = |bytes: &'static [u8]| {
            Decoder::open(Box::new(Cursor::new(bytes)), &running, false).err()
        };
        assert_eq!(
            result(include_bytes!("../assets/test/avc-aac.mp4")),
            Some(Error::LegacyCodec)
        );
        assert_eq!(result(b"invalid"), Some(Error::LegacyMedia));
    }
}
#[test]
fn late_frame_needs_both_a_due_successor_and_sustained_lateness() {
    assert!(!superseded(0, 66_667, 66_667, 74_000));
    assert!(!superseded(0, 66_667, 180_000, 150_000));
    assert!(superseded(0, 66_667, 66_667, 150_000));
    assert!(!superseded(0, 200_000, 200_000, 261_000));
    assert!(superseded(0, 200_000, 200_000, 300_000));
}

#[test]
fn staged_pcm_leaves_room_to_schedule_video_during_an_audio_burst() {
    let pcm = |pts| Frame {
        layout: 0,
        flags: 0,
        pixels: vec![0; 1024],
        width: 0,
        height: 0,
        pts,
        duration: 5400,
        decode_us: 0,
        convert_us: 0,
    };
    let mut pending = VecDeque::new();
    for i in 0..PENDING_AUDIO_CAP {
        assert!(defer_audio(&mut pending, pcm(i as u64 * 5400)).is_none());
    }
    assert_eq!(defer_audio(&mut pending, pcm(43_200)).unwrap().pts, 43_200);
    assert_eq!(pending.pop_front().unwrap().pts, 0);
    assert_eq!(pending.len(), PENDING_AUDIO_CAP - 1);
    // At 15 FPS, a delayed packet batch can make an otherwise presentable
    // frame expire before the next video packet becomes visible to scheduling.
    let frame = (66_667, 133_334);
    assert!(!superseded(frame.0, frame.1, 133_334, 81_000));
    assert!(superseded(frame.0, frame.1, 133_334, 236_000));
}
