//! Managed Starfish compressed-video feed and firmware presentation.
//! The symbol signatures and presentation order are based on PlxNative and UxAir.
use crate::{
    movie::{self, Movie, Sample},
    platform::{
        native::{self, Attempt, Export},
        Display,
    },
    stream::{RangeFile, Transport},
    synology::Error,
    video::{Command, Signal},
    video_helper::stage,
};
use libloading::os::unix::Library;
use std::{
    collections::VecDeque,
    ffi::{c_char, c_long, c_void, CStr, CString},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};
use symphonia_codec_aac::AacDecoder;
use symphonia_core::{
    audio::SampleBuffer,
    codecs::{CodecParameters, Decoder, DecoderOptions, CODEC_TYPE_AAC},
    formats::Packet,
};

type Ptr = *mut c_void;
type Verb = unsafe extern "C" fn(Ptr) -> bool;
type Callback = unsafe extern "C" fn(i32, i64, *const c_char, Ptr);
type AcbCallback = unsafe extern "C" fn(c_long, c_long, c_long, c_long, c_long, *const c_char);
type Event = (i32, i64, Option<CString>);
type Load = unsafe extern "C" fn(Ptr, *const c_char, Callback, Ptr) -> i32;

fn envelope_rotation(data: &CStr) -> (&'static str, Option<i32>) {
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(data.to_bytes()) else {
        return ("invalid-envelope", None);
    };
    match payload.pointer("/video/rotation") {
        Some(serde_json::Value::Number(number)) => {
            ("number", number.as_i64().and_then(|n| n.try_into().ok()))
        }
        Some(serde_json::Value::String(text)) => ("string", text.parse().ok()),
        Some(_) => ("other", None),
        None => ("missing", None),
    }
}

#[cfg(feature = "engineering")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RotationFixture {
    Sequence,
    Descriptor,
}

fn rotated_descriptor(data: &CStr, turns: u8) -> Option<CString> {
    let mut envelope: serde_json::Value = serde_json::from_slice(data.to_bytes()).ok()?;
    let rotation = envelope.pointer_mut("/video/rotation")?;
    rotation.as_i64()?;
    // The movie index expresses the container matrix as clockwise quarter turns.
    *rotation = (i32::from(turns) * 90).into();
    CString::new(envelope.to_string()).ok()
}

static SERIAL: Mutex<()> = Mutex::new(());
struct CallbackQueue {
    epoch: usize,
    send: mpsc::SyncSender<Event>,
    observed: [i32; 24],
    next: usize,
    feed_entered: bool,
    buffer_low: u64,
    rotation_ticks: Option<u8>,
}
static CALLBACK: Mutex<Option<CallbackQueue>> = Mutex::new(None);
static COUNT: AtomicUsize = AtomicUsize::new(1);

unsafe extern "C" fn media_event(kind: i32, number: i64, data: *const c_char, context: Ptr) {
    let Ok(mut active) = CALLBACK.lock() else {
        return;
    };
    let Some(queue) = active
        .as_mut()
        .filter(|queue| queue.epoch == context as usize)
    else {
        return;
    };
    if kind == 0 && !queue.feed_entered {
        return;
    }
    if kind == 0x2e {
        queue.buffer_low = queue.buffer_low.saturating_add(1);
    }
    if kind == 0 {
        if let Some(ticks) = &mut queue.rotation_ticks {
            if *ticks < 2 && queue.send.try_send((kind, number, None)).is_ok() {
                *ticks += 1;
            }
            return;
        }
    }
    let once = !matches!(kind, 0x12 | 0x13 | 0x16 | 0x17 | 0x1a | 0x1c);
    if once && (queue.observed[..queue.next].contains(&kind) || queue.next == queue.observed.len())
    {
        return;
    }
    let metadata = if kind == 4 && !data.is_null() {
        unsafe extern "C" {
            fn strnlen(ptr: *const c_char, limit: usize) -> usize;
        }
        let length = strnlen(data, 8192);
        (length < 8192)
            .then(|| std::slice::from_raw_parts(data.cast::<u8>(), length))
            .and_then(|bytes| CString::new(bytes).ok())
    } else {
        None
    };
    if kind == 4 && metadata.is_none() {
        return;
    }
    if queue.send.try_send((kind, number, metadata)).is_ok() && once {
        queue.observed[queue.next] = kind;
        queue.next += 1;
    }
}

unsafe extern "C" fn acb_event(
    _: c_long,
    task: c_long,
    event: c_long,
    first: c_long,
    second: c_long,
    _: *const c_char,
) {
    static EVENTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if EVENTS.fetch_add(1, Ordering::Relaxed) < 30 {
        stage(&format!(
            "ACB callback task {task} event {event} values {first} {second}"
        ));
    }
}

struct Media {
    object: Ptr,
    destructor: unsafe extern "C" fn(Ptr),
    release: unsafe extern "C" fn(Ptr),
    foreground: Option<unsafe extern "C" fn(Ptr)>,
    unload: Verb,
    play: Verb,
    pause: Verb,
    seek: unsafe extern "C" fn(Ptr, *const c_char) -> bool,
    media_id: Option<unsafe extern "C" fn(Ptr) -> *const c_char>,
    feed: Feed,
    eos: Option<Verb>,
    load: Load,
    is_loaded: Option<unsafe extern "C" fn(Ptr) -> i32>,
}

struct Feed {
    invoke: unsafe extern "C" fn(Ptr, Ptr, *const c_char),
    release: unsafe extern "C" fn(Ptr),
    cow: bool,
}

impl Feed {
    unsafe fn resolve(lib: &Library) -> Result<Self, Error> {
        if let Ok(invoke) = lib.get(b"_ZN17StarfishMediaAPIs4FeedEPKc") {
            stage("Resolved legacy COW Starfish Feed _ZN17StarfishMediaAPIs4FeedEPKc");
            return Ok(Self {
                invoke: *invoke,
                release: symbol(lib, b"_ZNSsD1Ev")?,
                cow: true,
            });
        }
        let invoke = symbol(lib, b"_ZN17StarfishMediaAPIs4FeedB5cxx11EPKc")?;
        stage("Resolved CXX11 Starfish Feed _ZN17StarfishMediaAPIs4FeedB5cxx11EPKc");
        Ok(Self {
            invoke,
            release: symbol(lib, b"_ZdlPv")?,
            cow: false,
        })
    }

    unsafe fn send(
        &self,
        object: Ptr,
        data: &[u8],
        pts: u64,
        video: bool,
    ) -> crate::feed_reply::Reply {
        unsafe extern "C" {
            fn ux_feed_packet(
                feed: unsafe extern "C" fn(Ptr, Ptr, *const c_char),
                release: unsafe extern "C" fn(Ptr),
                object: Ptr,
                data: *const u8,
                size: usize,
                pts: u64,
                stream: i32,
                cow: i32,
                output: *mut u8,
            ) -> i32;
        }
        let mut output = [0; 256];
        let length = ux_feed_packet(
            self.invoke,
            self.release,
            object,
            data.as_ptr(),
            data.len(),
            pts,
            if video { 1 } else { 2 },
            i32::from(self.cow),
            output.as_mut_ptr(),
        );
        crate::feed_reply::Reply::classify(
            usize::try_from(length)
                .ok()
                .and_then(|length| output.get(..length)),
        )
    }
}

unsafe fn symbol<T: Copy>(library: &Library, name: &[u8]) -> Result<T, Error> {
    library.get(name).map(|item| *item).map_err(|_| {
        stage(&format!(
            "Missing symbol {}",
            std::str::from_utf8(name).unwrap_or("unknown")
        ));
        Error::VideoBackend
    })
}

impl Media {
    unsafe fn construct(lib: &Library) -> Result<Self, Error> {
        stage("Library loaded. Resolving Starfish symbols");
        let construct: unsafe extern "C" fn(Ptr, *const c_char) =
            symbol(lib, b"_ZN17StarfishMediaAPIsC1EPKc").map_err(|_| Error::VideoInitialization)?;
        stage("Selected complete-object C1 constructor with null namespace argument");
        let allocate: unsafe extern "C" fn(u32) -> Ptr = symbol(lib, b"_Znwj")
            .or_else(|_| symbol(&Library::this(), b"_Znwj"))
            .map_err(|_| Error::VideoInitialization)?;
        let mut media = Self {
            object: std::ptr::null_mut(),
            destructor: symbol(lib, b"_ZN17StarfishMediaAPIsD1Ev")?,
            release: symbol(lib, b"_ZdlPv").or_else(|_| symbol(&Library::this(), b"_ZdlPv"))?,
            foreground: lib
                .get(b"_ZN17StarfishMediaAPIs16notifyForegroundEv")
                .ok()
                .map(|symbol| *symbol),
            unload: symbol(lib, b"_ZN17StarfishMediaAPIs6UnloadEv")?,
            play: symbol(lib, b"_ZN17StarfishMediaAPIs4PlayEv")?,
            pause: symbol(lib, b"_ZN17StarfishMediaAPIs5PauseEv")?,
            seek: symbol(lib, b"_ZN17StarfishMediaAPIs4SeekEPKc")?,
            media_id: lib
                .get::<unsafe extern "C" fn(Ptr) -> *const c_char>(
                    b"_ZN17StarfishMediaAPIs10getMediaIDEv",
                )
                .ok()
                .map(|symbol| *symbol),
            feed: Feed::resolve(lib)?,
            eos: lib
                .get(b"_ZN17StarfishMediaAPIs7pushEOSEv")
                .ok()
                .map(|s| *s),
            load: symbol(lib, b"_ZN17StarfishMediaAPIs4LoadEPKcPFvixS1_PvES2_")?,
            is_loaded: lib
                .get(b"_ZN17StarfishMediaAPIs15isLoadCompletedEv")
                .ok()
                .map(|symbol| *symbol),
        };
        stage("Entering CXX operator new for Starfish object storage");
        media.object = allocate(65_536);
        if media.object.is_null() {
            return Err(Error::VideoInitialization);
        }
        stage("Entering Starfish constructor C1");
        construct(media.object, std::ptr::null());
        stage("Starfish constructor C1 returned");
        if let Some(foreground) = media.foreground {
            stage("Notifying Starfish of foreground ownership");
            foreground(media.object);
        }
        Ok(media)
    }

    unsafe fn destroy(self) {
        stage("Entering Starfish destruction after unload fence");
        (self.destructor)(self.object);
        (self.release)(self.object);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Startup {
    LoadCompletion,
    InitialFeed,
    FirstFrame,
    Playing,
}

impl Startup {
    fn limit(self) -> Option<(u64, Error, &'static str)> {
        match self {
            Self::LoadCompletion => Some((5, Error::VideoLoadTimeout, "load completion")),
            Self::InitialFeed => Some((3, Error::VideoFeedTimeout, "initial compressed feed")),
            Self::FirstFrame => Some((4, Error::PresentationTimeout, "first decoded frame")),
            Self::Playing => None,
        }
    }
}

unsafe fn init_sdl_video() -> Option<Library> {
    type Init = unsafe extern "C" fn(u32) -> i32;
    type Ready = unsafe extern "C" fn();
    stage("Discovering SDL video context for the media process");
    let sdl = native::open("libSDL2-2.0.so.0").ok()?;
    let init: Init = symbol(&sdl, b"SDL_InitSubSystem").ok()?;
    let ready: Ready = symbol(&sdl, b"SDL_SetMainReady").ok()?;
    ready();
    stage("Entering SDL video subsystem initialization");
    let status = init(0x20);
    stage(if status == 0 {
        "SDL video subsystem initialized"
    } else {
        "SDL video subsystem did not initialize"
    });
    Some(sdl)
}

type State = unsafe extern "C" fn(c_long, i32, i32, *mut c_long) -> i32;
type SetWindow =
    unsafe extern "C" fn(c_long, c_long, c_long, c_long, c_long, bool, *mut c_long) -> i32;
type Data = unsafe extern "C" fn(c_long, *const c_char, *mut c_long) -> i32;
const ACB_MAIN: i32 = 0;
const ACB_FOREGROUND: i32 = 1;
const ACB_UNLOADED: i32 = 0;
const ACB_LOADED: i32 = 1;
const ACB_PLAYING: i32 = 2;
const ACB_PAUSED: i32 = 3;

struct AcbPlane {
    handle: c_long,
    initialized: bool,
    task: Box<std::cell::Cell<c_long>>,
    state: State,
    window: SetWindow,
    video_info: Option<Data>,
    // The header declares bool. Read the ARM EABI result byte explicitly for
    // diagnostics, as at the existing Starfish Load boundary.
    id: unsafe extern "C" fn(c_long, *const c_char) -> u8,
    sink: unsafe extern "C" fn(c_long, i32) -> u8,
    finalize: unsafe extern "C" fn(c_long) -> i32,
    destroy: unsafe extern "C" fn(c_long),
}

impl AcbPlane {
    unsafe fn open(lib: &Library, app_id: &CStr) -> Result<Self, Error> {
        stage("ACB library loaded. Resolving symbols");
        let create: unsafe extern "C" fn() -> c_long = symbol(lib, b"AcbAPI_create")?;
        let init: unsafe extern "C" fn(c_long, i32, *const c_char, AcbCallback) -> u8 =
            symbol(lib, b"AcbAPI_initialize")?;
        let mut plane = Self {
            handle: 0,
            initialized: false,
            task: Box::default(),
            state: symbol(lib, b"AcbAPI_setState")?,
            window: symbol(lib, b"AcbAPI_setDisplayWindow")?,
            video_info: lib
                .get::<Data>(b"AcbAPI_setMediaVideoData")
                .ok()
                .map(|symbol| *symbol),
            id: symbol(lib, b"AcbAPI_setMediaId")?,
            sink: symbol(lib, b"AcbAPI_setSinkType")?,
            finalize: symbol(lib, b"AcbAPI_finalize")?,
            destroy: symbol(lib, b"AcbAPI_destroy")?,
        };
        stage("ACB symbols resolved. Creating video plane");
        plane.handle = create();
        if plane.handle == 0 {
            return Err(Error::Unsupported);
        }
        stage("Initializing ACB video player");
        let result = init(plane.handle, 10, app_id.as_ptr(), acb_event);
        plane.initialized = result > 0;
        stage(&format!(
            "AcbAPI_initialize status {result} accepted {}",
            plane.initialized
        ));
        if !plane.initialized {
            return Err(Error::Unsupported);
        }
        stage("ACB initialized");
        Ok(plane)
    }

    unsafe fn state(&self, state: i32) {
        stage(&format!(
            "Entering AcbAPI_setState foreground state {state}"
        ));
        self.task.set(0);
        let result = (self.state)(self.handle, ACB_FOREGROUND, state, self.task.as_ptr());
        stage(&format!(
            "AcbAPI_setState state {state} status {result} task {} awaiting presentation",
            self.task.get()
        ));
    }

    unsafe fn show(&self, w: u32, h: u32) {
        let rect = crate::geometry::Rect::FULL.aspect(w as f32, h as f32, false);
        stage(&format!(
            "Entering AcbAPI_setDisplayWindow x {} y {} size {}x{}",
            rect.x as i32, rect.y as i32, rect.w as i32, rect.h as i32
        ));
        self.task.set(0);
        let result = (self.window)(
            self.handle,
            rect.x as c_long,
            rect.y as c_long,
            rect.w as c_long,
            rect.h as c_long,
            true,
            self.task.as_ptr(),
        );
        stage(&format!(
            "AcbAPI_setDisplayWindow status {result} task {}",
            self.task.get()
        ));
    }
}

impl Drop for AcbPlane {
    fn drop(&mut self) {
        unsafe {
            if self.handle != 0 {
                if self.initialized {
                    let result = (self.finalize)(self.handle);
                    stage(&format!("AcbAPI_finalize status {result}"));
                }
                (self.destroy)(self.handle);
                stage("AcbAPI_destroy returned");
            }
        }
    }
}

enum Plane {
    Acb(AcbPlane),
    Exported(Export, CString),
}

impl Plane {
    unsafe fn open(fw: &native::Firmware, app: &CStr) -> Result<Self, Error> {
        match fw.display {
            Display::Acb => Ok(Self::Acb(AcbPlane::open(
                fw.acb.as_ref().ok_or(Error::VideoUnavailable)?,
                app,
            )?)),
            Display::Exported => {
                let export = fw.exported.ok_or(Error::VideoUnavailable)?;
                let id = (export.create)(0);
                if id.is_null() {
                    return Err(Error::VideoInitialization);
                }
                Ok(Self::Exported(export, CStr::from_ptr(id).to_owned()))
            }
        }
    }

    unsafe fn bind(&self, media: &Media) -> Result<(), Error> {
        match self {
            Self::Acb(acb) => {
                stage("Querying Starfish getMediaID const char pointer");
                let Some(get_id) = media.media_id else {
                    stage("Starfish getMediaID pointer symbol unavailable");
                    return Err(Error::MediaIdUnavailable);
                };
                let id = get_id(media.object);
                let available = !id.is_null() && *id != 0;
                stage(&format!("Starfish getMediaID available {available}"));
                if !available {
                    return Err(Error::MediaIdUnavailable);
                }
                stage("Entering AcbAPI_setMediaId");
                let status = (acb.id)(acb.handle, id);
                stage(&format!(
                    "AcbAPI_setMediaId status {status} accepted {}",
                    status > 0
                ));
                if status == 0 {
                    return Err(Error::MediaIdRegistration);
                }
                Ok(())
            }
            Self::Exported(..) => Ok(()),
        }
    }

    unsafe fn loaded(&self, load_start: Instant) {
        if let Self::Acb(acb) = self {
            // UxAir 1.3 and webosbrew SMP issue both requests in this order.
            // A return by itself does not establish that a frame can reach the plane.
            stage(&format!(
                "Entering AcbAPI_setSinkType MAIN since_load_ms {}",
                load_start.elapsed().as_millis()
            ));
            let result = (acb.sink)(acb.handle, ACB_MAIN);
            stage(&format!(
                "AcbAPI_setSinkType MAIN status {result} proceeding to LOADED"
            ));
            acb.state(ACB_LOADED);
        }
    }

    unsafe fn state(&self, state: i32) {
        if let Self::Acb(acb) = self {
            acb.state(state);
        }
    }

    unsafe fn source_info(&self, data: &CStr) -> Option<i32> {
        if let Self::Acb(acb) = self {
            if let Some(video_info) = acb.video_info {
                stage("Entering AcbAPI_setMediaVideoData");
                let (rotation_type, rotation) = envelope_rotation(data);
                acb.task.set(0);
                let status = video_info(acb.handle, data.as_ptr(), acb.task.as_ptr());
                stage(&format!(
                    "AcbAPI_setMediaVideoData status {status} task {} rotation_type={rotation_type} rotation={rotation:?}",
                    acb.task.get(),
                ));
                return Some(status);
            }
        }
        None
    }

    unsafe fn place(&self, width: u32, height: u32) -> bool {
        match self {
            Self::Acb(acb) => {
                acb.show(width, height);
                true
            }
            Self::Exported(export, id) => {
                let rect = crate::geometry::Rect::FULL.aspect(width as f32, height as f32, false);
                stage("Entering SDL_webOSSetExportedWindow");
                let result = (export.place)(
                    id.as_ptr(),
                    &mut [0, 0, width as i32, height as i32],
                    &mut [rect.x as i32, rect.y as i32, rect.w as i32, rect.h as i32],
                );
                stage(&format!("SDL_webOSSetExportedWindow status {result}"));
                result >= 0
            }
        }
    }
}

impl Drop for Plane {
    fn drop(&mut self) {
        if let Self::Exported(export, id) = self {
            unsafe {
                (export.destroy)(id.as_ptr());
            }
        }
    }
}

struct CallbackSlot;
impl Drop for CallbackSlot {
    fn drop(&mut self) {
        if let Ok(mut callback) = CALLBACK.lock() {
            *callback = None;
        }
    }
}

struct AudioDecoder {
    decoder: Option<AacDecoder>,
    pcm: Option<SampleBuffer<i16>>,
    rate: u32,
    channels: usize,
    big_endian: bool,
}

impl AudioDecoder {
    fn open(track: &movie::Audio) -> Result<Self, Error> {
        let rate = track.sample_rate;
        let channels = usize::from(track.channels);
        if !matches!(rate, 32000 | 44100 | 48000) || !matches!(channels, 1 | 2) {
            return Err(Error::Unsupported);
        }
        let decoder = if track.codec == movie::AudioCodec::Aac {
            let mut parameters = CodecParameters::new();
            parameters
                .for_codec(CODEC_TYPE_AAC)
                .with_extra_data(track.configuration.clone().into_boxed_slice());
            Some(
                AacDecoder::try_new(&parameters, &DecoderOptions::default())
                    .map_err(|_| Error::Unsupported)?,
            )
        } else {
            None
        };
        Ok(Self {
            decoder,
            pcm: None,
            rate,
            channels,
            big_endian: track.codec == movie::AudioCodec::PcmS16Be,
        })
    }

    fn decode(&mut self, mut packet: Vec<u8>, sample: Sample) -> Result<Vec<u8>, Error> {
        let Some(decoder) = &mut self.decoder else {
            if packet.is_empty()
                || !packet.len().is_multiple_of(self.channels * 2)
                || packet.len() > self.rate as usize * self.channels * 2
            {
                return Err(Error::Invalid);
            }
            if self.big_endian {
                for sample in packet.chunks_exact_mut(2) {
                    sample.swap(0, 1);
                }
            }
            if self.channels == 2 {
                return Ok(packet);
            }
            let mut stereo = Vec::with_capacity(packet.len() * 2);
            for value in packet.chunks_exact(2) {
                stereo.extend_from_slice(value);
                stereo.extend_from_slice(value);
            }
            return Ok(stereo);
        };
        let packet = Packet::new_from_boxed_slice(
            0,
            sample.pts,
            u64::from(sample.span),
            packet.into_boxed_slice(),
        );
        let pcm = decoder.decode(&packet).map_err(|_| Error::Invalid)?;
        if self
            .pcm
            .as_ref()
            .is_none_or(|buffer| buffer.capacity() < pcm.capacity() * self.channels)
        {
            self.pcm = Some(SampleBuffer::new(pcm.capacity() as u64, *pcm.spec()));
        }
        let buffer = self.pcm.as_mut().unwrap();
        buffer.copy_interleaved_ref(pcm);
        let mut interleaved = Vec::with_capacity(buffer.samples().len() * 4 / self.channels);
        for sample in buffer.samples() {
            interleaved.extend_from_slice(&sample.to_le_bytes());
            if self.channels == 1 {
                interleaved.extend_from_slice(&sample.to_le_bytes());
            }
        }
        Ok(interleaved)
    }
}

fn payload(
    app: &str,
    movie: &Movie,
    audio: Option<&AudioDecoder>,
    plane: &Plane,
) -> Result<CString, Error> {
    let video = &movie.video;
    let measured = video.frame_rate_milli.clamp(1_000, 60_500);
    let legacy = matches!(plane, Plane::Acb(_));
    let fps = (measured + 500) / 1000;
    let (value, scale) = if legacy { (fps, 1) } else { (measured, 1000) };
    let buffer = if legacy {
        2 * 1024 * 1024
    } else {
        8 * 1024 * 1024
    };
    let name = match video.codec {
        movie::Codec::H264 => "H264",
        movie::Codec::Hevc => "H265",
        movie::Codec::Vp9 if !legacy => "VP9",
        movie::Codec::Vp9 => return Err(Error::VideoProfile),
    };
    let mut contents = serde_json::json!({
        "codec":{"video":name},
        "esInfo":{"pauseAtDecodeTime":true,"ptsToDecode":0,"seperatedPTS":true,
                  "videoFpsValue":value,"videoFpsScale":scale},
        "format":"RAW","provider":"Chrome"
    });
    if let Some(audio) = audio {
        contents["codec"]["audio"] = "PCM".into();
        contents["pcmInfo"] = serde_json::json!({
            "channelMode":"stereo","format":"S16LE","sampleRate":f64::from(audio.rate)/1000.0,
            "bitsPerSample":16,"layout":"interleaved"
        });
    }
    let mut message = serde_json::json!({"args":[{"mediaTransportType":"BUFFERSTREAM","option":{
        "appId":app,"queryPosition":false,
        "externalStreamingInfo":{
            "contents":contents,"restartStreaming":false,"streamQualityInfo":true,
            "streamQualityInfoNonFlushable":true,"totalStreamSize":256,
            "bufferingCtrInfo":{"preBufferByte":0,"bufferMinLevel":0,"bufferMaxLevel":0,
                "qBufferLevelAudio":0,"qBufferLevelVideo":0,"srcBufferLevelAudio":{"minimum":1024,"maximum":131072},
                "srcBufferLevelVideo":{"minimum":1024,"maximum":buffer}}
        },
        "adaptiveStreaming":{"audioOnly":false,"maxWidth":video.width,"maxHeight":video.height,
                             "maxFrameRate":fps}
    }}]});
    if let Plane::Exported(_, id) = plane {
        message["args"][0]["option"]["windowId"] = id.to_str().map_err(|_| Error::Invalid)?.into();
    }
    CString::new(message.to_string()).map_err(|_| Error::Invalid)
}

pub fn run(
    uri: &str,
    commands: &mpsc::Receiver<Command>,
    signals: &mpsc::SyncSender<Signal>,
    active: &AtomicBool,
    managed: bool,
    probe_sdl: bool,
) -> Result<(), Error> {
    let _guard = SERIAL.try_lock().map_err(|_| Error::Unsupported)?;
    stage("Backend Starfish Feed, transport BUFFERSTREAM");
    let transport = Transport::default();
    let generation = AtomicUsize::new(0);
    stage("Opening media stream with HTTP Range");
    let mut source = RangeFile::open(uri, active, &generation, &transport, buffer_budget())
        .map_err(|_| Error::Network)?;
    stage("Media stream opened with verified HTTP 206");
    let movie = native_movie(&mut source, active)?;
    play_movie(
        movie,
        &mut source,
        commands,
        signals,
        active,
        managed,
        probe_sdl,
        StreamContext {
            transport: &transport,
            generation: &generation,
            remote: true,
            #[cfg(feature = "engineering")]
            rotation_fixture: None,
        },
    )
}

fn native_movie(
    source: &mut (impl std::io::Read + std::io::Seek),
    active: &AtomicBool,
) -> Result<Movie, Error> {
    match Movie::read(source) {
        Ok(movie) => Ok(movie),
        Err(error) => {
            stage(&format!("Native container index declined: {error:?}"));
            let compatibility = matches!(
                error,
                Error::MediaFragmented | Error::MediaSampleDescription | Error::Invalid
            );
            if compatibility {
                match Movie::compatible_mov(source, active) {
                    Ok(movie) => {
                        stage("FFmpeg compatibility index selected for native hardware decoding");
                        Ok(movie)
                    }
                    Err(Error::Cancelled) => Err(Error::Cancelled),
                    Err(fallback) => {
                        stage(&format!(
                            "FFmpeg compatibility index declined: {fallback:?}"
                        ));
                        let result = crate::legacy::probe(source, active);
                        stage(&format!("Bounded FFmpeg metadata probe: {result:?}"));
                        Err(error)
                    }
                }
            } else {
                if matches!(
                    error,
                    Error::NativeVideoCodec | Error::VideoProfile | Error::Unsupported
                ) {
                    let result = crate::legacy::probe(source, active);
                    stage(&format!("Bounded FFmpeg metadata probe: {result:?}"));
                }
                Err(error)
            }
        }
    }
}

#[cfg(feature = "engineering")]
pub fn verify_fixture(
    path: &std::path::Path,
    rotation_fixture: Option<RotationFixture>,
    probe_sdl: bool,
) -> Result<(), String> {
    let _guard = SERIAL
        .try_lock()
        .map_err(|_| "Media pipeline already in use")?;
    let mut source =
        std::fs::File::open(path).map_err(|_| "Cannot open the local synthetic fixture")?;
    let active = AtomicBool::new(true);
    let movie = native_movie(&mut source, &active)
        .map_err(|e| format!("Synthetic index declined {e:?}"))?;
    if movie.audio.is_none() {
        return Err("Synthetic fixture needs video and audio tracks".into());
    }
    if rotation_fixture.is_some() && (movie.container != "MOV" || movie.video.transform > 3) {
        return Err("ACB rotation comparison requires a synthetic MOV without reflection".into());
    }
    let (control, commands) = mpsc::sync_channel(8);
    let (send, receive) = mpsc::sync_channel(16);
    let transport = Transport::default();
    let generation = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let running = &active;
        let stream = StreamContext {
            transport: &transport,
            generation: &generation,
            remote: false,
            rotation_fixture,
        };
        let worker = scope.spawn(move || {
            play_movie(
                movie,
                &mut source,
                &commands,
                &send,
                running,
                false,
                probe_sdl,
                stream,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(75);
        let mut ready = false;
        let mut ended = false;
        let mut duration = None;
        let mut silent = false;
        while Instant::now() < deadline && !worker.is_finished() {
            match receive.recv_timeout(Duration::from_millis(100)) {
                Ok(Signal::Ready { .. }) if !ready => {
                    ready = true;
                    for action in [Command::Pause, Command::Seek(0), Command::Play] {
                        let _ = control.try_send(action);
                    }
                }
                Ok(Signal::Duration(ms)) => duration = Some(ms),
                Ok(Signal::VideoOnly) => {
                    silent = true;
                    break;
                }
                Ok(Signal::Ended) => {
                    ended = true;
                    break;
                }
                _ => {}
            }
        }
        active.store(false, Ordering::Release);
        let result = worker
            .join()
            .map_err(|_| "Synthetic native feed worker halted")?;
        if !ready || !ended || silent || duration.is_none() {
            return Err(format!("Synthetic native fixture incomplete: ready={ready} eos={ended} duration={duration:?} silent={silent} result={result:?}"));
        }
        result.map_err(|e| format!("Synthetic native shutdown failed {e:?}"))?;
        stage(&format!(
            "Synthetic native fixture reached EOS with audio duration_ms={}",
            duration.unwrap()
        ));
        if rotation_fixture.is_some() {
            println!("Synthetic ACB fixture completed with both media tracks");
        }
        Ok(())
    })
}

pub fn embedded(
    mode: usize,
    commands: &mpsc::Receiver<Command>,
    signals: &mpsc::SyncSender<Signal>,
    active: &AtomicBool,
    probe_sdl: bool,
) -> Result<(), Error> {
    let _guard = SERIAL.try_lock().map_err(|_| Error::Unsupported)?;
    use std::io::Cursor;
    let transport = Transport::default();
    let generation = AtomicUsize::new(0);
    let stream = StreamContext {
        transport: &transport,
        generation: &generation,
        remote: false,
        #[cfg(feature = "engineering")]
        rotation_fixture: None,
    };
    if matches!(mode, 2 | 8) {
        let bytes = if mode == 8 {
            include_bytes!("../assets/test/hevc-aac.mov").as_slice()
        } else {
            include_bytes!("../assets/test/avc-aac.mp4").as_slice()
        };
        let mut source = Cursor::new(bytes);
        let movie = Movie::read(&mut source)?;
        return play_movie(
            movie,
            &mut source,
            commands,
            signals,
            active,
            !probe_sdl,
            probe_sdl,
            stream,
        );
    }
    let video = include_bytes!("../assets/test/mediatest-avc.h264");
    let blocks = include_bytes!("../assets/test/mediatest-avc.au");
    let pcm = if mode == 1 {
        include_bytes!("../assets/test/mediatest-tone.pcm").as_slice()
    } else {
        &[]
    };
    let movie = Movie::elementary(video, blocks, pcm)?;
    let mut source = Cursor::new([video.as_slice(), pcm].concat());
    play_movie(
        movie,
        &mut source,
        commands,
        signals,
        active,
        !probe_sdl,
        probe_sdl,
        stream,
    )
}

#[derive(Clone, Copy)]
struct StreamContext<'a> {
    transport: &'a Transport,
    generation: &'a AtomicUsize,
    remote: bool,
    #[cfg(feature = "engineering")]
    rotation_fixture: Option<RotationFixture>,
}

fn buffer_budget() -> usize {
    if crate::runtime::available_memory().is_some_and(|memory| memory < 180 * 1024) {
        4 * 1024 * 1024
    } else {
        6 * 1024 * 1024
    }
}

#[allow(clippy::too_many_arguments)]
fn play_movie(
    movie: Movie,
    source: &mut dyn movie::ReadSeek,
    commands: &mpsc::Receiver<Command>,
    signals: &mpsc::SyncSender<Signal>,
    active: &AtomicBool,
    managed: bool,
    probe_sdl: bool,
    stream: StreamContext<'_>,
) -> Result<(), Error> {
    let video = &movie.video;
    stage(&format!(
        "Container {} video {:?} profile {} depth {} geometry {}x{} fps_milli {}",
        movie.container,
        video.codec,
        video.profile,
        video.depth,
        video.width,
        video.height,
        video.frame_rate_milli
    ));
    memory_stage("Media index");
    let audio = movie
        .audio
        .as_ref()
        .and_then(|track| match AudioDecoder::open(track) {
            Ok(audio) => Some(audio),
            Err(_) => {
                stage("Unsupported audio configuration. Continuing as video only");
                None
            }
        });
    if let Some(audio) = &audio {
        stage(&format!(
            "{:?} audio rate {} channels {}",
            movie.audio.as_ref().unwrap().codec,
            audio.rate,
            audio.channels
        ));
    } else {
        stage("No supported audio track. Playing video only");
        let _ = signals.try_send(Signal::VideoOnly);
    }
    if !video.compatible_profile() {
        stage("Video profile or frame rate outside supported feed configuration");
        return Err(Error::VideoProfile);
    }
    let first_key = video
        .track
        .samples
        .iter()
        .position(|sample| sample.key)
        .ok_or(Error::VideoProfile)?;
    let first_dts = video.track.time(video.track.samples[first_key].dts);
    let first_audio = movie.audio.as_ref().map_or(0, |audio| {
        audio.track.samples.partition_point(|sample| {
            audio.track.time(sample.dts) < first_dts.saturating_sub(100_000_000)
        })
    });
    stage(&format!(
        "Initial video configuration prepared keyframe_index {first_key} dts_ns {first_dts}"
    ));
    if audio.is_some() {
        stage("Initial PCM audio configuration prepared");
    }
    if !active.load(Ordering::Acquire) {
        return Err(Error::Cancelled);
    }
    let _ = signals.try_send(Signal::Duration(video.track.duration() / 1_000_000));
    let (tx, rx) = mpsc::sync_channel(40);
    let epoch = COUNT.fetch_add(1, Ordering::Relaxed).max(1);
    *CALLBACK.lock().map_err(|_| Error::Unsupported)? = Some(CallbackQueue {
        epoch,
        send: tx,
        observed: [0; 24],
        next: 0,
        feed_entered: false,
        buffer_low: 0,
        rotation_ticks: None,
    });
    let _slot = CallbackSlot;
    let app = std::env::var("APPID").unwrap_or_else(|_| crate::runtime::APP_ID.to_owned());
    if app != crate::runtime::APP_ID {
        stage("Inherited application identity does not match UxPhotos");
        return Err(Error::Unsupported);
    }
    let app_id = CString::new(app.as_str()).map_err(|_| Error::Invalid)?;
    let _attempt = if managed {
        Some(Attempt::begin()?)
    } else {
        None
    };
    unsafe {
        let _sdl = probe_sdl.then(init_sdl_video_safe).flatten();
        let _dispatch = native::Dispatch::start();
        stage("Luna managed by firmware pipeline. No application LS2 registration");
        let firmware = native::firmware()?;
        stage(firmware.display.name());
        let plane = Plane::open(firmware, &app_id)?;
        let late_acb = matches!(&plane, Plane::Acb(acb) if acb.video_info.is_some())
            && crate::platform::environment()
                .release
                .as_deref()
                .is_some_and(|release| release == "3.9" || release.starts_with("3.9."));
        #[cfg(feature = "engineering")]
        if stream.rotation_fixture.is_some() && !matches!(plane, Plane::Acb(_)) {
            return Err(Error::VideoWindowConfiguration);
        }
        #[cfg(feature = "engineering")]
        let late_acb = late_acb || stream.rotation_fixture.is_some();
        if late_acb {
            CALLBACK
                .lock()
                .map_err(|_| Error::Unsupported)?
                .as_mut()
                .ok_or(Error::VideoBackend)?
                .rotation_ticks = Some(0);
        }
        if video.transform != 0 {
            stage(&format!(
                "Embedded orientation turns={} mirrored={}",
                video.transform & 3,
                video.transform & 4 != 0
            ));
            let _ = signals.try_send(Signal::Orientation(video.transform));
        }
        let payload = payload(&app, &movie, audio.as_ref(), &plane)?;
        let media = Media::construct(&firmware.player).map_err(|_| Error::VideoInitialization)?;
        if let Err(error) = plane.bind(&media) {
            stage("Starfish returned no usable media identity");
            media.destroy();
            return Err(error);
        }
        stage("Entering Load with callback and BUFFERSTREAM configuration");
        let load_start = Instant::now();
        unsafe extern "C" {
            fn ux_player_load(
                load: Load,
                player: Ptr,
                payload: *const c_char,
                callback: Callback,
                epoch: Ptr,
            ) -> i32;
        }
        let loaded = ux_player_load(
            media.load,
            media.object,
            payload.as_ptr(),
            media_event,
            epoch as Ptr,
        ) != 0;
        stage(&format!(
            "Native Load returned accepted {} elapsed_ms {}",
            loaded,
            load_start.elapsed().as_millis()
        ));
        if !loaded {
            stage("Firmware refused BUFFERSTREAM Load");
            drop(_slot);
            media.destroy();
            return Err(Error::VideoBackend);
        }
        let result = if plane.place(video.width.into(), video.height.into()) {
            let has_audio = audio.is_some();
            let prepared =
                Prepared::new(stream.generation, [first_key, first_audio], buffer_budget());
            std::thread::scope(|scope| {
                let queue = &prepared;
                let movie = &movie;
                let worker = std::thread::Builder::new()
                    .name("uxphotos-media-packets".into())
                    .spawn_scoped(scope, move || queue.produce(movie, source, audio, active));
                let stop = StopPreparation(queue);
                let result = match worker {
                    Ok(_) => FeedPlayback {
                        movie,
                        queue,
                        has_audio,
                        pending: [None, None],
                        horizon: [
                            first_dts,
                            movie
                                .audio
                                .as_ref()
                                .and_then(|a| {
                                    a.track
                                        .samples
                                        .get(first_audio)
                                        .map(|s| a.track.time(s.dts))
                                })
                                .unwrap_or(first_dts)
                                .max(first_dts),
                        ],
                        base: first_dts,
                        clock: None,
                        paused: false,
                        sent_eos: false,
                        position_report: Instant::now(),
                    }
                    .play(
                        &media,
                        &plane,
                        Driver {
                            commands,
                            signals,
                            active,
                            callbacks: &rx,
                            load_start,
                            dispatch_on_worker: probe_sdl,
                            late_acb,
                            stream,
                        },
                    ),
                    Err(_) => Err(Error::Network),
                };
                drop(stop);
                result
            })
        } else {
            stage("Firmware video window placement failed");
            Err(Error::VideoWindowConfiguration)
        };
        memory_stage("Media shutdown");
        stage("Unloading video pipeline");
        plane.state(ACB_UNLOADED);
        let accepted = (media.unload)(media.object);
        stage(&format!("Starfish Unload accepted {accepted}"));
        let fence = Instant::now() + Duration::from_millis(750);
        while Instant::now() < fence {
            if probe_sdl {
                native::Dispatch::poll();
            }
            if matches!(rx.recv_timeout(Duration::from_millis(25)), Ok((0x17, _, _))) {
                stage("Firmware unload confirmed");
                drop(_slot);
                media.destroy();
                return result;
            }
        }
        stage("Unload confirmation missing. Native objects quarantined");
        if managed {
            Attempt::quarantine();
        }
        std::mem::forget(plane);
        result.and(Err(Error::VideoBackend))
    }
}

fn init_sdl_video_safe() -> Option<Library> {
    unsafe { init_sdl_video() }
}

fn memory_stage(label: &str) {
    let (rss, high_water) = crate::runtime::memory();
    stage(&format!(
        "{label} RSS_KiB {} HWM_KiB {}",
        rss.unwrap_or(0),
        high_water.unwrap_or(0)
    ));
}

fn cpu_ticks() -> Option<u64> {
    let value = std::fs::read_to_string("/proc/self/stat").ok()?;
    let (_, fields) = value.rsplit_once(')')?;
    // The fields after comm begin with state (field 3).
    let mut time = fields.split_ascii_whitespace().skip(11);
    let user = time.next()?.parse::<u64>().ok()?;
    Some(user.saturating_add(time.next()?.parse().ok()?))
}

struct PreparedPacket {
    track: usize,
    pts: u64,
    dts: u64,
    end: u64,
    key: bool,
    bytes: Vec<u8>,
}

struct PacketState {
    restart: [usize; 2],
    lanes: [VecDeque<PreparedPacket>; 2],
    bytes: usize,
    peak: usize,
    done: bool,
    error: Option<Error>,
    stopped: bool,
}

struct Prepared<'a> {
    generation: &'a AtomicUsize,
    ready: Condvar,
    state: Mutex<PacketState>,
    budget: usize,
}

struct StopPreparation<'a>(&'a Prepared<'a>);

impl Drop for StopPreparation<'_> {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().stopped = true;
        self.0.generation.fetch_add(1, Ordering::Relaxed);
        self.0.ready.notify_one();
    }
}

impl<'a> Prepared<'a> {
    fn new(generation: &'a AtomicUsize, restart: [usize; 2], budget: usize) -> Self {
        Self {
            generation,
            ready: Condvar::new(),
            budget,
            state: Mutex::new(PacketState {
                restart,
                lanes: Default::default(),
                bytes: 0,
                peak: 0,
                done: false,
                error: None,
                stopped: false,
            }),
        }
    }

    fn restart(&self, cursors: [usize; 2]) {
        let mut state = self.state.lock().unwrap();
        self.generation.fetch_add(1, Ordering::Relaxed);
        state.restart = cursors;
        state.done = false;
        state.error = None;
        state.lanes.iter_mut().for_each(VecDeque::clear);
        state.bytes = 0;
        self.ready.notify_one();
    }

    fn produce(
        &self,
        movie: &Movie,
        source: &mut dyn movie::ReadSeek,
        mut audio: Option<AudioDecoder>,
        active: &AtomicBool,
    ) {
        let mut epoch = None;
        let mut cursors = [0; 2];
        let tracks = [
            Some(&movie.video.track),
            movie
                .audio
                .as_ref()
                .filter(|_| audio.is_some())
                .map(|a| &a.track),
        ];
        let mut state = self.state.lock().unwrap();
        while !state.stopped && active.load(Ordering::Relaxed) {
            let generation = self.generation.load(Ordering::Relaxed);
            if epoch != Some(generation) {
                epoch = Some(generation);
                cursors = state.restart;
                if let Some(decoder) = audio.as_mut().and_then(|audio| audio.decoder.as_mut()) {
                    decoder.reset();
                }
            }
            if state.done
                || state.error.is_some()
                || state.bytes >= self.budget
                || state.lanes.iter().map(VecDeque::len).sum::<usize>() >= 384
                || state.lanes.iter().any(|lane| {
                    lane.front().zip(lane.back()).is_some_and(|(first, last)| {
                        last.dts.saturating_sub(first.dts) >= 3_000_000_000
                    })
                })
            {
                state = self.ready.wait(state).unwrap();
                continue;
            }
            let candidate = |lane: usize| {
                let track = tracks[lane]?;
                let sample = *track.samples.get(cursors[lane])?;
                if lane == 1 && track.time(sample.dts) > movie.video.track.duration() {
                    return None;
                }
                Some((lane, sample, track))
            };
            let next = match (candidate(0), candidate(1)) {
                (Some(v), Some(a)) => Some(if v.2.time(v.1.dts) <= a.2.time(a.1.dts) {
                    v
                } else {
                    a
                }),
                (packet, None) | (None, packet) => packet,
            };
            let Some((track, sample, timing)) = next else {
                state.done = true;
                continue;
            };
            drop(state);
            let bytes = movie::read_sample(source, sample).and_then(|bytes| {
                if track == 0 {
                    movie.video.annex_b(&bytes, sample.key || cursors[0] == 0)
                } else {
                    audio
                        .as_mut()
                        .ok_or(Error::Unsupported)?
                        .decode(bytes, sample)
                }
            });
            state = self.state.lock().unwrap();
            if state.stopped || self.generation.load(Ordering::Relaxed) != generation {
                continue;
            }
            let bytes = match bytes {
                Ok(bytes) => bytes,
                Err(error) => {
                    state.error = Some(error);
                    continue;
                }
            };
            while !state.stopped
                && self.generation.load(Ordering::Relaxed) == generation
                && state.bytes != 0
                && state.bytes.saturating_add(bytes.len()) > self.budget
            {
                state = self.ready.wait(state).unwrap();
            }
            if state.stopped || self.generation.load(Ordering::Relaxed) != generation {
                continue;
            }
            cursors[track] += 1;
            state.bytes += bytes.len();
            state.peak = state.peak.max(state.bytes);
            state.lanes[track].push_back(PreparedPacket {
                track,
                pts: timing.time(sample.pts),
                dts: timing.time(sample.dts),
                end: timing.time(sample.pts.saturating_add(u64::from(sample.span))),
                key: sample.key,
                bytes,
            });
        }
    }

    fn take(&self, eligible: [bool; 2], lead: u64) -> Result<Option<PreparedPacket>, Error> {
        let mut state = self.state.lock().unwrap();
        let lane = state
            .lanes
            .iter()
            .enumerate()
            .filter(|(index, _)| eligible[*index])
            .filter_map(|(index, queue)| {
                queue
                    .front()
                    .filter(|packet| packet.dts <= lead)
                    .map(|packet| (index, packet.dts))
            })
            .min_by_key(|(_, dts)| *dts)
            .map(|(index, _)| index);
        if let Some(lane) = lane {
            let packet = state.lanes[lane].pop_front().unwrap();
            Ok(Some(packet))
        } else if state.lanes.iter().all(VecDeque::is_empty) && state.error.is_some() {
            Err(state.error.unwrap())
        } else {
            Ok(None)
        }
    }

    fn drained(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.done && state.lanes.iter().all(VecDeque::is_empty)
    }

    fn release(&self, bytes: usize) {
        self.state.lock().unwrap().bytes -= bytes;
        self.ready.notify_one();
    }
}

struct FeedPlayback<'a> {
    movie: &'a Movie,
    queue: &'a Prepared<'a>,
    has_audio: bool,
    pending: [Option<PreparedPacket>; 2],
    horizon: [u64; 2],
    base: u64,
    clock: Option<Instant>,
    paused: bool,
    sent_eos: bool,
    position_report: Instant,
}

struct Driver<'a> {
    commands: &'a mpsc::Receiver<Command>,
    signals: &'a mpsc::SyncSender<Signal>,
    active: &'a AtomicBool,
    callbacks: &'a mpsc::Receiver<Event>,
    load_start: Instant,
    dispatch_on_worker: bool,
    late_acb: bool,
    stream: StreamContext<'a>,
}

impl FeedPlayback<'_> {
    fn available_until(&self) -> u64 {
        let audio_end = self.movie.audio.as_ref().map_or(0, |a| a.track.duration());
        if self.has_audio && audio_end.saturating_sub(self.horizon[1]) > 60_000_000 {
            self.horizon[0].min(self.horizon[1])
        } else {
            self.horizon[0]
        }
    }

    fn position(&self) -> u64 {
        let end = if self.sent_eos {
            self.movie.video.track.duration()
        } else {
            self.available_until()
        };
        self.base
            .saturating_add(
                self.clock
                    .map_or(0, |clock| clock.elapsed().as_nanos() as u64),
            )
            .min(end)
            .max(self.base)
    }

    fn seek(&mut self, ms: u64) -> u64 {
        let time = ms
            .saturating_mul(1_000_000)
            .min(self.movie.video.track.duration());
        let video = &self.movie.video.track;
        let mut index = video
            .samples
            .partition_point(|sample| video.time(sample.dts) <= time)
            .saturating_sub(1);
        while index > 0 && !video.samples[index].key {
            index -= 1;
        }
        self.base = video.time(video.samples[index].dts);
        let first_audio = self.movie.audio.as_ref().map_or(0, |audio| {
            audio
                .track
                .samples
                .partition_point(|sample| audio.track.time(sample.dts) < self.base)
        });
        self.queue.restart([index, first_audio]);
        self.pending = [None, None];
        let next_audio = self
            .movie
            .audio
            .as_ref()
            .and_then(|a| {
                a.track
                    .samples
                    .get(first_audio)
                    .map(|s| a.track.time(s.dts))
            })
            .unwrap_or(self.base);
        self.horizon = [self.base, next_audio.max(self.base)];
        self.sent_eos = false;
        self.clock = (!self.paused).then(Instant::now);
        self.base / 1_000_000
    }

    unsafe fn play(
        &mut self,
        media: &Media,
        plane: &Plane,
        driver: Driver<'_>,
    ) -> Result<(), Error> {
        let Driver {
            commands,
            signals,
            active,
            callbacks,
            load_start,
            dispatch_on_worker,
            late_acb,
            stream,
        } = driver;
        let mut loaded = false;
        let mut started = false;
        let mut phase = Startup::InitialFeed;
        let mut phase_start = Instant::now();
        let mut ended = false;
        let mut fed = [false, false];
        let mut last_feed = Instant::now();
        let mut next_play = Instant::now();
        let mut next_probe = Instant::now();
        let mut attempts = [0, 0];
        let mut early_play = false;
        let mut reported_play = false;
        let mut frame = false;
        let mut acb_playing = false;
        let mut orientation_unsupported = self.movie.video.transform != 0;
        let mut video_info = None;
        let mut position_ticks = 0u8;
        let mut preroll_bytes = 0usize;
        let mut preroll_packets = 0;
        let mut next_feed = [Instant::now(); 2];
        let mut accepted_packets = [0u64; 2];
        let mut feed_retries = 0u64;
        let mut underruns = 0u64;
        let mut starving_since: Option<Instant> = None;
        let mut buffering = false;
        let mut native_paused = false;
        let mut last_stats = Instant::now();
        let mut last_downloaded = 0;
        let mut last_requests = 0;
        let mut last_cpu = cpu_ticks();
        while active.load(Ordering::Relaxed) {
            if dispatch_on_worker {
                native::Dispatch::poll();
            }
            let mut completed = false;
            while let Ok((kind, value, data)) = callbacks.try_recv() {
                stage(&format!(
                    "Callback event 0x{kind:02x} id {kind} value {value} since_load_ms {}",
                    load_start.elapsed().as_millis()
                ));
                match kind {
                    4 if data.is_some() => video_info = data,
                    0x12 | 0x13 => {
                        stage("Firmware reported a decoder error");
                        return Err(Error::VideoBackend);
                    }
                    0x16 if !loaded => {
                        stage("LOADCOMPLETED callback received");
                        completed = true;
                    }
                    0 if fed[0] => {
                        frame = true;
                        position_ticks = position_ticks.saturating_add(1);
                        if !late_acb {
                            stage("First decoded video frame callback");
                        }
                    }
                    0x1a => {
                        reported_play = true;
                        stage("PLAYING callback received");
                    }
                    0x1c => {
                        ended = true;
                        self.clock = None;
                        self.base = self.movie.video.track.duration();
                        let _ = signals.try_send(Signal::Position(self.base / 1_000_000));
                        let _ = signals.try_send(Signal::Ended);
                    }
                    _ => {}
                }
            }
            if !loaded && Instant::now() >= next_probe {
                next_probe = Instant::now() + Duration::from_millis(50);
                if !completed
                    && media
                        .is_loaded
                        .is_some_and(|poll| poll(media.object) & 0xff != 0)
                {
                    stage("Firmware isLoadCompleted true before callback");
                    completed = true;
                }
            }
            if completed && !loaded {
                stage("Firmware load completed. Attaching main video sink");
                plane.loaded(load_start);
                loaded = true;
                phase = if fed[0] {
                    Startup::FirstFrame
                } else {
                    Startup::InitialFeed
                };
                phase_start = Instant::now();
            }
            if loaded && !late_acb {
                if let Some(info) = video_info.take() {
                    if self.movie.video.transform != 0 {
                        stage(&format!(
                            "Orientation envelope context turns={} mirrored={} accepted_video_packets={} position_callback_seen={frame} playing_callback_seen={reported_play}",
                            self.movie.video.transform & 3,
                            self.movie.video.transform & 4 != 0,
                            accepted_packets[0],
                        ));
                    }
                    let _ = plane.source_info(&info);
                }
            }
            if loaded && !started && Instant::now() >= next_play {
                stage(if early_play {
                    "Reissuing Play after LOADCOMPLETED"
                } else {
                    "Requesting Play after LOADCOMPLETED"
                });
                started = (media.play)(media.object);
                next_play = Instant::now() + Duration::from_millis(100);
                if started {
                    stage("Firmware accepted Play request");
                }
            }
            if late_acb && loaded && started && reported_play && position_ticks >= 2 && !acb_playing
            {
                if let Some(info) = video_info.take() {
                    let video = &self.movie.video;
                    let mut size = (u32::from(video.width), u32::from(video.height));
                    let transform = video.transform;
                    let descriptor = matches!(transform, 1..=3);
                    #[cfg(feature = "engineering")]
                    let descriptor = stream
                        .rotation_fixture
                        .map_or(descriptor, |mode| mode == RotationFixture::Descriptor);
                    let rotated = descriptor
                        .then(|| rotated_descriptor(&info, transform))
                        .flatten();
                    #[cfg(feature = "engineering")]
                    if let Some(mode) = stream.rotation_fixture {
                        if descriptor && rotated.is_none() {
                            return Err(Error::VideoBackend);
                        }
                        stage(&format!("ACB rotation fixture mode={mode:?} turns={transform} position_ticks={position_ticks}"));
                        let (_, submitted) = envelope_rotation(rotated.as_ref().unwrap_or(&info));
                        println!("ACB rotation comparison mode={mode:?} turns={transform} submitted={submitted:?} ticks={position_ticks}");
                    }
                    if rotated.is_some() && transform % 2 == 1 {
                        size = (size.1, size.0);
                    }
                    stage(&format!(
                        "Late ACB presentation turns={} position_ticks={position_ticks}",
                        transform & 3
                    ));
                    if !plane
                        .source_info(rotated.as_ref().unwrap_or(&info))
                        .is_some_and(|status| status >= 0)
                        || !plane.place(size.0, size.1)
                    {
                        return Err(Error::VideoWindowConfiguration);
                    }
                    plane.state(ACB_PLAYING);
                    acb_playing = true;
                    if rotated.is_some() && transform != 0 {
                        stage(&format!(
                            "Native ACB rotation applied clockwise={}",
                            u16::from(transform) * 90
                        ));
                        orientation_unsupported = false;
                    }
                }
            }
            if loaded && started && reported_play && !acb_playing && !late_acb {
                plane.state(ACB_PLAYING);
                acb_playing = true;
            }
            if phase == Startup::FirstFrame
                && frame
                && started
                && reported_play
                && (!late_acb || acb_playing)
            {
                phase = Startup::Playing;
                self.clock = Some(Instant::now());
                stage("First frame reported and native presentation ready");
                // Report the orientation decision atomically with the first usable native frame.
                let _ = signals.try_send(Signal::Ready {
                    orientation_unsupported,
                });
            }
            if let Some((limit, error, label)) = phase.limit() {
                if phase_start.elapsed() >= Duration::from_secs(limit) {
                    stage(&format!("Startup deadline expired at {label}"));
                    return Err(error);
                }
            }
            if !ended && (!self.paused || !started) {
                let lead = self.position().saturating_add(if loaded {
                    1_200_000_000
                } else {
                    3_000_000_000
                });
                for _ in 0..12 {
                    if !loaded && (preroll_packets >= 256 || preroll_bytes >= 8 * 1024 * 1024) {
                        break;
                    }
                    let eligible = next_feed.map(|retry| Instant::now() >= retry);
                    let retry = self
                        .pending
                        .iter()
                        .enumerate()
                        .find(|(lane, packet)| eligible[*lane] && packet.is_some())
                        .map(|(lane, _)| lane);
                    let next = if let Some(lane) = retry {
                        self.pending[lane].take()
                    } else {
                        self.queue.take(
                            [
                                eligible[0] && self.pending[0].is_none(),
                                eligible[1] && self.pending[1].is_none(),
                            ],
                            lead,
                        )?
                    };
                    let Some(PreparedPacket {
                        track,
                        pts,
                        dts,
                        end,
                        key,
                        bytes: packet,
                    }) = next
                    else {
                        break;
                    };
                    if !loaded && preroll_bytes.saturating_add(packet.len()) > 8 * 1024 * 1024 {
                        self.pending[track] = Some(PreparedPacket {
                            track,
                            pts,
                            dts,
                            end,
                            key,
                            bytes: packet,
                        });
                        break;
                    }
                    if track == 0 && attempts[0] == 0 {
                        if let Some(queue) = CALLBACK.lock().unwrap().as_mut() {
                            queue.feed_entered = true;
                        }
                    }
                    if packet.is_empty() {
                        self.horizon[track] = self.horizon[track].max(end);
                        self.queue.release(0);
                        continue;
                    }
                    let result = media.feed.send(media.object, &packet, pts, track == 0);
                    if attempts[track] < 4 || result.verdict == crate::feed_reply::Verdict::Fatal {
                        attempts[track] += 1;
                        let point = if loaded { "after" } else { "before" };
                        let played = early_play || started;
                        let lane = track + 1;
                        stage(&format!("Feed {point} LOADCOMPLETED esData {lane} bytes {} pts_ns {pts} key {key} play_requested {played}", packet.len()));
                        stage(&format!(
                            "Native Feed result {} {} since_load_ms {}",
                            result.description,
                            result.status(),
                            load_start.elapsed().as_millis()
                        ));
                    }
                    let accepted = match result.verdict {
                        crate::feed_reply::Verdict::Accepted => true,
                        crate::feed_reply::Verdict::Retry => false,
                        crate::feed_reply::Verdict::Fatal => return Err(Error::VideoBackend),
                    };
                    if accepted {
                        if !fed[track] {
                            stage(if track == 0 {
                                "First compressed video packet accepted"
                            } else {
                                "First PCM audio packet accepted"
                            });
                        }
                        fed[track] = true;
                        if track == 0 && phase == Startup::InitialFeed {
                            phase = if loaded {
                                Startup::FirstFrame
                            } else {
                                Startup::LoadCompletion
                            };
                            phase_start = Instant::now();
                        }
                        if !loaded {
                            preroll_packets += 1;
                            preroll_bytes += packet.len();
                            if !early_play && !packet.is_empty() {
                                early_play = true;
                                stage("Requesting preroll Play after first accepted Feed");
                                stage(if (media.play)(media.object) {
                                    "Firmware accepted preroll Play request"
                                } else {
                                    "Firmware did not accept preroll Play request"
                                });
                            }
                        }
                        self.horizon[track] = self.horizon[track].max(end);
                        self.queue.release(packet.len());
                        accepted_packets[track] += 1;
                        last_feed = Instant::now();
                    } else {
                        feed_retries += 1;
                        self.pending[track] = Some(PreparedPacket {
                            track,
                            pts,
                            dts,
                            end,
                            key,
                            bytes: packet,
                        });
                        next_feed[track] = Instant::now() + Duration::from_millis(10);
                        if last_feed.elapsed() > Duration::from_secs(5) {
                            stage("Timed out waiting for firmware feed buffer");
                            return Err(Error::VideoBackend);
                        }
                        if !loaded {
                            break;
                        }
                    }
                }
                let drained = self.pending.iter().all(Option::is_none) && self.queue.drained();
                if started && drained && !self.sent_eos {
                    if let Some(eos) = media.eos {
                        eos(media.object);
                    }
                    self.sent_eos = true;
                    stage("All media packets submitted");
                }
                if self.sent_eos && self.position() >= self.movie.video.track.duration() {
                    ended = true;
                    self.base = self.movie.video.track.duration();
                    self.clock = None;
                    let _ = signals.try_send(Signal::Position(self.base / 1_000_000));
                    let _ = signals.try_send(Signal::Ended);
                }
            }
            let buffered = self.available_until().saturating_sub(self.position());
            if started && phase == Startup::Playing && !self.paused && !ended && !self.sent_eos {
                if buffered < 80_000_000 {
                    let since = starving_since.get_or_insert_with(Instant::now);
                    if !buffering && since.elapsed() >= Duration::from_millis(120) {
                        buffering = true;
                        underruns += 1;
                        native_paused = (media.pause)(media.object);
                        self.base = self.position();
                        self.clock = None;
                        let _ = signals.try_send(Signal::Buffering(true));
                    }
                } else {
                    starving_since = None;
                }
            }
            if buffering && !self.paused && (ended || self.sent_eos || buffered >= 500_000_000) {
                if !ended && native_paused && !(media.play)(media.object) {
                    return Err(Error::VideoBackend);
                }
                buffering = false;
                native_paused = false;
                self.clock = (!ended).then(Instant::now);
                let _ = signals.try_send(Signal::Buffering(false));
            }
            let report_elapsed = last_stats.elapsed();
            if report_elapsed >= Duration::from_secs(1) {
                let transport = stream.transport;
                let load = |counter: &std::sync::atomic::AtomicU64| counter.load(Ordering::Relaxed);
                let downloaded = load(&transport.downloaded);
                let requests = load(&transport.requests);
                let cpu = cpu_ticks();
                let elapsed_ms = report_elapsed.as_millis() as u64;
                let rate = |delta: u64| (delta * 1000 + elapsed_ms / 2) / elapsed_ms;
                let (packets, queued, peak) = {
                    let state = self.queue.state.lock().unwrap();
                    (
                        state.lanes.iter().map(VecDeque::len).sum(),
                        state.bytes,
                        state.peak,
                    )
                };
                let metrics = crate::video::Performance {
                    remote: stream.remote,
                    fps_milli: self.movie.video.frame_rate_milli.into(),
                    width: self.movie.video.width.into(),
                    height: self.movie.video.height.into(),
                    codec: format!("{:?}", self.movie.video.codec),
                    container: self.movie.container.to_owned(),
                    bytes_per_sec: rate(downloaded.saturating_sub(last_downloaded)),
                    requests_per_sec: rate(requests.saturating_sub(last_requests)),
                    total_bytes: downloaded,
                    requests,
                    requested_bytes: load(&transport.requested),
                    largest_range: load(&transport.largest),
                    header_ms: load(&transport.header_ms),
                    body_ms: load(&transport.body_ms),
                    transfer_ms: load(&transport.transfer_ms),
                    cache_hits: load(&transport.hits),
                    cache_misses: load(&transport.misses),
                    cache_bytes: transport.cached.load(Ordering::Relaxed),
                    discarded_bytes: load(&transport.discarded),
                    network_retries: load(&transport.retries),
                    feed_retries,
                    underruns,
                    firmware_buffer_low: CALLBACK
                        .lock()
                        .unwrap()
                        .as_ref()
                        .map_or(0, |q| q.buffer_low),
                    queued,
                    peak,
                    packets,
                    accepted_packets,
                    buffered_ms: buffered / 1_000_000,
                    video_ahead_ms: self.horizon[0].saturating_sub(self.position()) / 1_000_000,
                    audio_ahead_ms: if self.has_audio {
                        Some(self.horizon[1].saturating_sub(self.position()) / 1_000_000)
                    } else {
                        None
                    },
                    cpu_ticks_per_sec: cpu
                        .zip(last_cpu)
                        .map(|(new, old)| rate(new.saturating_sub(old))),
                    rss_kib: crate::runtime::memory().0.unwrap_or(0),
                    software: None,
                };
                if let Ok(line) = serde_json::to_string(&metrics) {
                    crate::runtime::log("media-perf", &line);
                }
                let _ = signals.try_send(Signal::Performance(Box::new(metrics)));
                last_downloaded = downloaded;
                last_requests = requests;
                last_cpu = cpu;
                last_stats = Instant::now();
            }
            if started && self.position_report.elapsed() >= Duration::from_millis(200) {
                self.position_report = Instant::now();
                let _ = signals.try_send(Signal::Position(self.position() / 1_000_000));
            }
            let sleep_ms = if ended || self.paused {
                25
            } else if phase == Startup::Playing {
                8
            } else {
                5
            };
            match commands.recv_timeout(Duration::from_millis(sleep_ms)) {
                Ok(Command::Pause) if started => {
                    if (media.pause)(media.object) {
                        self.base = self.position();
                        self.clock = None;
                        self.paused = true;
                        plane.state(ACB_PAUSED);
                        stage("Firmware accepted Pause request");
                    }
                }
                Ok(Command::Play) if started => {
                    if ended {
                        if !(media.seek)(media.object, c"0".as_ptr()) {
                            continue;
                        }
                        self.seek(0);
                        ended = false;
                    }
                    if (media.play)(media.object) {
                        self.paused = false;
                        self.clock = Some(Instant::now());
                        buffering = false;
                        native_paused = false;
                        starving_since = None;
                        let _ = signals.try_send(Signal::Buffering(false));
                        plane.state(ACB_PLAYING);
                        stage("Firmware accepted Resume request");
                    }
                }
                Ok(Command::Seek(ms)) if started => {
                    let track = &self.movie.video.track;
                    let key = track.samples.iter().rev().find(|sample| {
                        sample.key && track.time(sample.dts) <= ms.saturating_mul(1_000_000)
                    });
                    let key_ms = key.map_or(0, |sample| track.time(sample.dts) / 1_000_000);
                    let target = CString::new(key_ms.to_string()).map_err(|_| Error::Invalid)?;
                    if (media.seek)(media.object, target.as_ptr()) {
                        self.seek(ms);
                        if buffering {
                            self.clock = None;
                            starving_since = None;
                        }
                        next_feed = [Instant::now(); 2];
                        ended = false;
                        last_feed = Instant::now();
                        stage("Firmware accepted keyframe seek");
                    } else {
                        stage("Firmware declined seek request");
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                _ => {}
            }
        }
        Ok(())
    }
}
