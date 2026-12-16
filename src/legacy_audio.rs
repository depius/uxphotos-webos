//! Bounded SDL PCM for texture-rendered video, including older callback-only runtimes.
use libloading::Library;
use std::{
    collections::VecDeque,
    ffi::{c_char, c_void, CStr},
    sync::Mutex,
};

const AUDIO: u32 = 0x10;
pub const RATE: u64 = 48_000;
pub const BYTES_PER_SECOND: u64 = RATE * 4;
const MAX_QUEUE: usize = BYTES_PER_SECOND as usize * 11 / 10;

#[repr(C)]
#[derive(Clone, Copy)]
struct Spec {
    freq: i32,
    format: u16,
    channels: u8,
    silence: u8,
    samples: u16,
    padding: u16,
    size: u32,
    callback: Option<unsafe extern "C" fn(*mut c_void, *mut u8, i32)>,
    userdata: *mut c_void,
}

type Pcm = Mutex<VecDeque<u8>>;
enum Output {
    Queued {
        write: unsafe extern "C" fn(u32, *const u8, u32) -> i32,
        size: unsafe extern "C" fn(u32) -> u32,
        clear: unsafe extern "C" fn(u32),
    },
    Callback(Box<Pcm>),
}

unsafe extern "C" fn pcm_callback(pcm: *mut c_void, buffer: *mut u8, bytes: i32) {
    if bytes <= 0 || bytes > 32_768 || buffer.is_null() || pcm.is_null() {
        return;
    }
    let output = unsafe { std::slice::from_raw_parts_mut(buffer, bytes as usize) };
    output.fill(0);
    let Ok(mut pcm) = (unsafe { &*pcm.cast::<Pcm>() }).try_lock() else {
        return;
    };
    let count = pcm.len().min(output.len());
    let (a, b) = pcm.as_slices();
    let head = a.len().min(count);
    output[..head].copy_from_slice(&a[..head]);
    output[head..count].copy_from_slice(&b[..count - head]);
    pcm.drain(..count);
}

pub struct Audio {
    device: u32,
    output: Output,
    pause: unsafe extern "C" fn(u32, i32),
    close: unsafe extern "C" fn(u32),
    quit: unsafe extern "C" fn(u32),
    _library: Library,
}

fn log(message: &str) {
    crate::runtime::log("sdl-audio", message);
}

impl Audio {
    pub fn open() -> Option<Self> {
        unsafe {
            let path = if cfg!(windows) {
                "SDL2.dll"
            } else {
                "libSDL2-2.0.so.0"
            };
            let library = Library::new(path).ok()?;
            let init: unsafe extern "C" fn(u32) -> i32 =
                *library.get(b"SDL_InitSubSystem\0").ok()?;
            let open: unsafe extern "C" fn(*const i8, i32, *const Spec, *mut Spec, i32) -> u32 =
                *library.get(b"SDL_OpenAudioDevice\0").ok()?;
            let pause = *library.get(b"SDL_PauseAudioDevice\0").ok()?;
            let close: unsafe extern "C" fn(u32) = *library.get(b"SDL_CloseAudioDevice\0").ok()?;
            let quit: unsafe extern "C" fn(u32) = *library.get(b"SDL_QuitSubSystem\0").ok()?;
            let error: unsafe extern "C" fn() -> *const c_char =
                *library.get(b"SDL_GetError\0").ok()?;
            let show_error = |stage: &str| {
                let raw = error();
                let description = if raw.is_null() {
                    "Unknown SDL error".into()
                } else {
                    CStr::from_ptr(raw).to_string_lossy()
                };
                log(&format!("{stage} failed: {description}"));
            };
            if init(AUDIO) != 0 {
                show_error("SDL_InitSubSystem(AUDIO)");
                return None;
            }
            let spec = Spec {
                freq: RATE as i32,
                format: 0x8010,
                channels: 2,
                silence: 0,
                samples: 512,
                padding: 0,
                size: 0,
                callback: None,
                userdata: std::ptr::null_mut(),
            };
            let queued = || {
                Some(Output::Queued {
                    write: *library.get(b"SDL_QueueAudio\0").ok()?,
                    size: *library.get(b"SDL_GetQueuedAudioSize\0").ok()?,
                    clear: *library.get(b"SDL_ClearQueuedAudio\0").ok()?,
                })
            };
            let mut selected = None;
            if let Some(output) =
                queued().filter(|_| std::env::var_os("UXPHOTOS_AUDIO_CALLBACK").is_none())
            {
                selected = Self::open_device(open, close, spec, output);
                if selected.is_none() {
                    show_error("SDL_OpenAudioDevice (queued)");
                }
            }
            if selected.is_none() {
                let mut pcm = Box::new(Mutex::new(VecDeque::with_capacity(MAX_QUEUE)));
                let callback = Spec {
                    callback: Some(pcm_callback),
                    userdata: (&mut *pcm as *mut Pcm).cast(),
                    ..spec
                };
                selected = Self::open_device(open, close, callback, Output::Callback(pcm));
                if selected.is_none() {
                    show_error("SDL_OpenAudioDevice (callback)");
                }
            }
            let (device, output) = selected.or_else(|| {
                quit(AUDIO);
                None
            })?;
            Some(Self {
                device,
                output,
                pause,
                close,
                quit,
                _library: library,
            })
        }
    }

    unsafe fn open_device(
        open: unsafe extern "C" fn(*const i8, i32, *const Spec, *mut Spec, i32) -> u32,
        close: unsafe extern "C" fn(u32),
        spec: Spec,
        output: Output,
    ) -> Option<(u32, Output)> {
        let mut obtained = spec;
        let device = unsafe { open(std::ptr::null(), 0, &spec, &mut obtained, 0) };
        if device == 0 {
            return None;
        }
        let mode = if spec.callback.is_some() {
            "callback"
        } else {
            "queued"
        };
        log(&format!(
            "SDL_OpenAudioDevice mode={mode} rate={} format={:#06x} channels={} buffer_samples={}",
            obtained.freq, obtained.format, obtained.channels, obtained.samples
        ));
        if obtained.freq != spec.freq
            || obtained.format != spec.format
            || obtained.channels != spec.channels
        {
            unsafe { close(device) };
            return None;
        }
        Some((device, output))
    }

    pub fn enqueue(&self, bytes: &[u8]) -> bool {
        match &self.output {
            Output::Queued { write, .. } => unsafe {
                write(self.device, bytes.as_ptr(), bytes.len() as u32) == 0
            },
            Output::Callback(pcm) => {
                let mut pcm = pcm.lock().unwrap();
                if pcm.len() + bytes.len() > MAX_QUEUE {
                    return false;
                }
                pcm.extend(bytes);
                true
            }
        }
    }

    pub fn queued_us(&self) -> u64 {
        let bytes = match &self.output {
            Output::Queued { size, .. } => u64::from(unsafe { size(self.device) }),
            Output::Callback(pcm) => pcm.lock().unwrap().len() as u64,
        };
        bytes * 1_000_000 / BYTES_PER_SECOND
    }

    pub fn pause(&self, value: bool) {
        unsafe { (self.pause)(self.device, i32::from(value)) };
    }

    pub fn reset(&self) {
        self.pause(true);
        match &self.output {
            Output::Queued { clear, .. } => unsafe { clear(self.device) },
            Output::Callback(pcm) => pcm.lock().unwrap().clear(),
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.reset();
        unsafe {
            (self.close)(self.device);
            (self.quit)(AUDIO);
        }
    }
}
