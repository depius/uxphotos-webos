//! SDL2 ABI shared by the native television build and desktop simulator.
use crate::model::DisplayResolution;
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::path::PathBuf;
use std::ptr::null;

pub type Handle = *mut c_void;
pub const RGBA32: u32 = 0x1676_2004;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Box2 {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[repr(C)]
pub struct Info {
    name: *const c_char,
    flags: u32,
    formats: u32,
    texture_formats: [u32; 16],
    max_width: i32,
    max_height: i32,
}

#[repr(C)]
#[derive(Default)]
pub struct DisplayMode {
    format: u32,
    w: i32,
    h: i32,
    refresh_rate: i32,
    driver_data: Handle,
}

#[repr(C, align(8))]
pub struct RawEvent([u8; 128]);
impl RawEvent {
    fn i32(&self, offset: usize) -> i32 {
        i32::from_ne_bytes(self.0[offset..offset + 4].try_into().unwrap())
    }

    fn read(&self, lg: bool) -> Option<Event> {
        Some(match self.i32(0) {
            0x100 => Event::Quit("sdl-quit"),
            0x101 => Event::Quit("app-terminating"),
            0x103 | 0x104 => Event::Background,
            0x105 | 0x106 => Event::Foreground,
            0x200 => match self.0[12] {
                2 | 7 => Event::Background,
                1 | 9 | 12 => Event::Foreground,
                3..=6 => Event::Expose,
                14 => Event::Quit("window-close"),
                _ => return None,
            },
            // LG's keyboard record has one extra four-byte word before the state.
            0x300 if lg => Event::Key(self.i32(20), self.i32(24), self.i32(16) & 0x100 != 0),
            0x300 => Event::Key(self.i32(16), self.i32(20), self.0[13] != 0),
            0x303 => {
                let src = &self.0[12..44];
                let n = src.iter().position(|b| *b == 0).unwrap_or(src.len());
                Event::Text(String::from_utf8_lossy(&src[..n]).into_owned())
            }
            0x400 if self.i32(16) & 1 != 0 => Event::Drag(self.i32(20), self.i32(24)),
            0x400 => Event::Motion(self.i32(20), self.i32(24)),
            0x402 if lg || self.0[16] == 1 => Event::Click(self.i32(20), self.i32(24)),
            0x403 => Event::Wheel(self.i32(20).clamp(-3, 3)),
            _ => return None,
        })
    }
}

pub enum Event {
    Quit(&'static str),
    Background,
    Foreground,
    Expose,
    Text(String),
    Motion(i32, i32),
    Drag(i32, i32),
    Click(i32, i32),
    Wheel(i32),
    Key(i32, i32, bool),
}

macro_rules! sdl_api {
    ($($field:ident = $name:literal ($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        pub struct Api {
            $(pub $field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            _lib: Library,
        }
        impl Api {
            unsafe fn open(lib: Library) -> Result<Self, libloading::Error> {
                Ok(Self {
                    $($field: *lib.get(concat!($name, "\0").as_bytes())?,)*
                    _lib: lib,
                })
            }
        }
    }
}

sdl_api! {
    ready = "SDL_SetMainReady"();
    init = "SDL_Init"(u32) -> c_int;
    quit = "SDL_Quit"();
    error = "SDL_GetError"() -> *const c_char;
    hint = "SDL_SetHint"(*const c_char, *const c_char) -> c_int;
    video_driver = "SDL_GetCurrentVideoDriver"() -> *const c_char;
    version = "SDL_GetVersion"(*mut u8);
    get_display = "SDL_GetCurrentDisplayMode"(c_int, *mut DisplayMode) -> c_int;
    gl_attr = "SDL_GL_SetAttribute"(c_int, c_int) -> c_int;
    gl_proc = "SDL_GL_GetProcAddress"(*const c_char) -> Handle;
    create_window = "SDL_CreateWindow"(*const c_char, c_int, c_int, c_int, c_int, u32) -> Handle;
    destroy_window = "SDL_DestroyWindow"(Handle);
    create_renderer = "SDL_CreateRenderer"(Handle, c_int, u32) -> Handle;
    destroy_renderer = "SDL_DestroyRenderer"(Handle);
    info = "SDL_GetRendererInfo"(Handle, *mut Info) -> c_int;
    output = "SDL_GetRendererOutputSize"(Handle, *mut i32, *mut i32) -> c_int;
    logical = "SDL_RenderSetLogicalSize"(Handle, i32, i32) -> c_int;
    clip = "SDL_RenderSetClipRect"(Handle, *const Box2) -> c_int;
    mode = "SDL_SetRenderDrawBlendMode"(Handle, i32) -> c_int;
    color = "SDL_SetRenderDrawColor"(Handle, u8, u8, u8, u8) -> c_int;
    fill = "SDL_RenderFillRect"(Handle, *const Box2) -> c_int;
    line = "SDL_RenderDrawLine"(Handle, i32, i32, i32, i32) -> c_int;
    clear = "SDL_RenderClear"(Handle) -> c_int;
    present = "SDL_RenderPresent"(Handle);
    create_texture = "SDL_CreateTexture"(Handle, u32, i32, i32, i32) -> Handle;
    update_texture = "SDL_UpdateTexture"(Handle, *const Box2, *const c_void, i32) -> c_int;
    destroy_texture = "SDL_DestroyTexture"(Handle);
    blend = "SDL_SetTextureBlendMode"(Handle, i32) -> c_int;
    alpha = "SDL_SetTextureAlphaMod"(Handle, u8) -> c_int;
    tint = "SDL_SetTextureColorMod"(Handle, u8, u8, u8) -> c_int;
    copy = "SDL_RenderCopy"(Handle, Handle, *const Box2, *const Box2) -> c_int;
    copy_ex = "SDL_RenderCopyEx"(Handle, Handle, *const Box2, *const Box2, f64, *const c_void, u32) -> c_int;
    read = "SDL_RenderReadPixels"(Handle, *const Box2, u32, *mut c_void, i32) -> c_int;
    show_cursor = "SDL_ShowCursor"(i32) -> c_int;
    allow_saver = "SDL_EnableScreenSaver"();
    start_text = "SDL_StartTextInput"();
    stop_text = "SDL_StopTextInput"();
    set_fullscreen = "SDL_SetWindowFullscreen"(Handle, u32) -> c_int;
    wait = "SDL_WaitEventTimeout"(*mut RawEvent, c_int) -> c_int;
    poll = "SDL_PollEvent"(*mut RawEvent) -> c_int;
}

pub const TV: bool = cfg!(all(target_os = "linux", target_arch = "arm"));

pub struct Device {
    pub api: Api,
    pub window: Handle,
    pub renderer: Handle,
    pub render_name: String,
    pub driver: String,
    pub version: String,
    pub gpu: String,
    pub egl: String,
    pub egl_surface: Option<(i32, i32)>,
    pub display_mode: Option<(i32, i32)>,
    pub uhd_mode_exposed: bool,
    pub max_texture: (i32, i32),
}

fn string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SDL returns a library-owned NUL-terminated string for each queried pointer.
    unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
}

impl Device {
    pub(crate) unsafe fn optional<T: Copy>(&self, name: &[u8]) -> Option<T> {
        self.api._lib.get(name).ok().map(|symbol| *symbol)
    }

    pub fn start(
        fullscreen: bool,
        headless: bool,
        resolution: DisplayResolution,
        capture_4k: bool,
    ) -> Result<Self, String> {
        Self::open(fullscreen, headless, resolution, capture_4k).or_else(|error| {
            if TV && resolution != DisplayResolution::FullHd {
                crate::runtime::log(
                    "renderer",
                    &format!("Retrying with 1080p after renderer initialization failed: {error}"),
                );
                Self::open(fullscreen, headless, DisplayResolution::FullHd, false)
            } else {
                Err(error)
            }
        })
    }

    fn open(
        fullscreen: bool,
        headless: bool,
        resolution: DisplayResolution,
        capture_4k: bool,
    ) -> Result<Self, String> {
        crate::runtime::boot("Loading SDL2 runtime");
        let names: Vec<PathBuf> = if cfg!(windows) {
            vec![std::env::current_exe()
                .map_err(|_| "Cannot locate simulator")?
                .with_file_name("SDL2.dll")]
        } else if cfg!(target_os = "macos") {
            vec![
                "libSDL2-2.0.0.dylib".into(),
                "/opt/homebrew/lib/libSDL2.dylib".into(),
                "/usr/local/lib/libSDL2.dylib".into(),
            ]
        } else {
            vec!["libSDL2-2.0.so.0".into()]
        };
        let mut last_error = String::new();
        let api = names
            .iter()
            .find_map(|name| {
                match unsafe { Library::new(name).and_then(|library| Api::open(library)) } {
                    Ok(api) => Some(api),
                    Err(error) => {
                        last_error = format!("{}: {error}", name.display());
                        None
                    }
                }
            })
            .ok_or_else(|| format!("Compatible SDL2 runtime unavailable ({last_error})"))?;
        crate::runtime::boot("SDL2 runtime symbols resolved");
        unsafe {
            (api.ready)();
            (api.hint)(c"SDL_RENDER_SCALE_QUALITY".as_ptr(), c"linear".as_ptr());
            (api.hint)(c"SDL_VIDEO_ALLOW_SCREENSAVER".as_ptr(), c"1".as_ptr());
            if TV {
                (api.hint)(
                    c"SDL_WEBOS_ACCESS_POLICY_KEYS_BACK".as_ptr(),
                    c"true".as_ptr(),
                );
                (api.hint)(
                    c"SDL_WEBOS_ACCESS_POLICY_KEYS_EXIT".as_ptr(),
                    c"true".as_ptr(),
                );
                (api.hint)(c"SDL_RENDER_DRIVER".as_ptr(), c"opengles2".as_ptr());
            } else if cfg!(windows) && !headless && std::env::var_os("SDL_RENDER_DRIVER").is_none()
            {
                // The default SDL Direct3D 9 driver presented at 30 Hz on the test system.
                // SDL still considers its other render drivers if Direct3D 11 fails to open.
                (api.hint)(c"SDL_RENDER_DRIVER".as_ptr(), c"direct3d11".as_ptr());
            }
            crate::runtime::boot("SDL initialization started");
            let opening = std::time::Instant::now();
            if (api.init)(0x20) != 0 {
                return Err(string((api.error)()));
            }
            crate::runtime::boot("SDL initialization completed");
            crate::runtime::phase("SDL video and display connection", opening);
            (api.allow_saver)();
            // An alpha-capable surface allows the compositor to show the native video plane.
            (api.gl_attr)(3, 8);
            (api.gl_attr)(4, 32);
            let mut mode = DisplayMode::default();
            let display_mode = ((api.get_display)(0, &mut mode) == 0 && mode.w > 0 && mode.h > 0)
                .then_some((mode.w, mode.h));
            let native_mode = if TV {
                Self::uhd_mode(&api, &mode)
            } else {
                None
            };
            let uhd_mode_exposed = native_mode.is_some();
            let request_uhd = uhd_mode_exposed && resolution != DisplayResolution::FullHd;
            if request_uhd {
                crate::runtime::mark_uhd_attempt();
            }
            let (width, height, flags) = if capture_4k {
                (3840, 2160, 0x8)
            } else if request_uhd {
                (3840, 2160, 0)
            } else if TV {
                (
                    if mode.w > 0 { mode.w.min(1920) } else { 1920 },
                    if mode.h > 0 { mode.h.min(1080) } else { 1080 },
                    0x1,
                )
            } else if fullscreen {
                (1920, 1080, 0x1001)
            } else {
                (1920, 1080, 0x20)
            };
            crate::runtime::boot("Native window creation started");
            let opening = std::time::Instant::now();
            let window = (api.create_window)(
                c"UxPhotos".as_ptr(),
                0x2fff_0000,
                0x2fff_0000,
                width,
                height,
                if capture_4k { flags } else { flags | 4 },
            );
            if window.is_null() {
                let error = string((api.error)());
                (api.quit)();
                return Err(error);
            }
            if request_uhd && display_mode != Some((3840, 2160)) {
                type SetWindowMode = unsafe extern "C" fn(Handle, *const DisplayMode) -> c_int;
                let accepted = api
                    ._lib
                    .get::<SetWindowMode>(b"SDL_SetWindowDisplayMode")
                    .ok()
                    .is_some_and(|set| {
                        set(window, native_mode.as_ref().unwrap()) == 0
                            && (api.set_fullscreen)(window, 1) == 0
                    });
                if !accepted {
                    (api.destroy_window)(window);
                    (api.quit)();
                    return Err("SDL rejected the advertised 3840 × 2160 display mode".into());
                }
            }
            crate::runtime::boot("Native window created");
            crate::runtime::phase("Native window creation", opening);
            crate::runtime::boot("GPU renderer creation started (SDL manages EGL and GLES)");
            let opening = std::time::Instant::now();
            let mut renderer = (api.create_renderer)(window, -1, if headless { 1 } else { 2 | 4 });
            if !headless && renderer.is_null() {
                renderer = (api.create_renderer)(window, -1, 2);
            }
            let mut info: Info = std::mem::zeroed();
            if renderer.is_null()
                || (api.info)(renderer, &mut info) != 0
                || !headless && info.flags & 2 == 0
            {
                let error = string((api.error)());
                if !renderer.is_null() {
                    (api.destroy_renderer)(renderer);
                }
                (api.destroy_window)(window);
                (api.quit)();
                return Err(format!("Accelerated SDL renderer unavailable ({error})"));
            }
            (api.logical)(renderer, 1920, 1080);
            crate::runtime::phase("SDL GLES renderer and driver context", opening);
            (api.mode)(renderer, 1);
            (api.stop_text)();
            let mut ver = [0u8; 3];
            (api.version)(ver.as_mut_ptr());
            let render_name = string(info.name);
            let mut egl = String::new();
            let mut egl_surface = None;
            let mut gpu = String::new();
            let mut gl_texture = 0;
            if render_name.starts_with("opengl") {
                let get_integer = (api.gl_proc)(c"glGetIntegerv".as_ptr());
                if !get_integer.is_null() {
                    let get_integer: unsafe extern "system" fn(u32, *mut i32) =
                        std::mem::transmute(get_integer);
                    get_integer(0x0d33, &mut gl_texture); // GL_MAX_TEXTURE_SIZE
                    let mut channels = [0; 4];
                    for (i, bits) in channels.iter_mut().enumerate() {
                        get_integer(0x0d52 + i as u32, bits); // GL_RED_BITS through GL_ALPHA_BITS
                    }
                    if channels[..3].iter().all(|bits| *bits > 0) {
                        crate::runtime::log(
                            "renderer",
                            &format!("Current GL framebuffer RGBA channel bits {channels:?}"),
                        );
                    }
                }
                let precision = (api.gl_proc)(c"glGetShaderPrecisionFormat".as_ptr());
                if !precision.is_null() && render_name.starts_with("opengles") {
                    let precision: unsafe extern "system" fn(u32, u32, *mut i32, *mut i32) =
                        std::mem::transmute(precision);
                    for (kind, name) in [(0x8df1, "medium"), (0x8df2, "high")] {
                        let (mut range, mut bits) = ([0; 2], 0);
                        precision(0x8b30, kind, range.as_mut_ptr(), &mut bits);
                        crate::runtime::log(
                            "renderer",
                            &format!("GLES fragment {name} precision bits={bits} range={range:?}"),
                        );
                    }
                }
                let function = (api.gl_proc)(c"glGetString".as_ptr());
                if !function.is_null() {
                    let gl_string: unsafe extern "system" fn(u32) -> *const c_char =
                        std::mem::transmute(function);
                    gpu = [0x1f00, 0x1f01, 0x1f02]
                        .into_iter()
                        .map(|name| string(gl_string(name)))
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" / ");
                }
                if TV {
                    (egl, egl_surface) = egl_details();
                }
            }
            crate::runtime::boot(&format!("GPU renderer initialized ({render_name})"));
            let texture_limit = |sdl: i32| {
                if gl_texture > 0 {
                    if sdl > 0 {
                        sdl.min(gl_texture)
                    } else {
                        gl_texture
                    }
                } else if sdl > 0 {
                    sdl
                } else {
                    4096
                }
            };
            let device = Self {
                version: format!("{}.{}.{}", ver[0], ver[1], ver[2]),
                driver: string((api.video_driver)()),
                render_name,
                gpu,
                egl,
                egl_surface,
                display_mode,
                uhd_mode_exposed,
                window,
                renderer,
                max_texture: (
                    texture_limit(info.max_width),
                    texture_limit(info.max_height),
                ),
                api,
            };
            if request_uhd && !device.native_uhd() {
                return Err(format!(
                    "3840 × 2160 mode produced drawable {:?}, EGL surface {:?}",
                    device.output(),
                    device.egl_surface
                ));
            }
            Ok(device)
        }
    }

    unsafe fn uhd_mode(api: &Api, current: &DisplayMode) -> Option<DisplayMode> {
        const UHD: (i32, i32) = (3840, 2160);
        if (current.w, current.h) == UHD {
            return Some(DisplayMode {
                w: current.w,
                h: current.h,
                ..DisplayMode::default()
            });
        }
        type Count = unsafe extern "C" fn(c_int) -> c_int;
        type Get = unsafe extern "C" fn(c_int, c_int, *mut DisplayMode) -> c_int;
        let count = api._lib.get::<Count>(b"SDL_GetNumDisplayModes").ok()?;
        let get = api._lib.get::<Get>(b"SDL_GetDisplayMode").ok()?;
        (0..count(0).clamp(0, 256)).find_map(|index| {
            let mut mode = DisplayMode::default();
            (get(0, index, &mut mode) == 0 && (mode.w, mode.h) == UHD).then_some(mode)
        })
    }

    pub fn native_uhd(&self) -> bool {
        self.output() == (3840, 2160) && (!TV || self.egl_surface == Some((3840, 2160)))
    }

    pub fn window_size(&self) -> Option<(i32, i32)> {
        type Get = unsafe extern "C" fn(Handle, *mut i32, *mut i32);
        let get = unsafe { self.api._lib.get::<Get>(b"SDL_GetWindowSize").ok()? };
        let (mut width, mut height) = (0, 0);
        unsafe { get(self.window, &mut width, &mut height) };
        (width > 0 && height > 0).then_some((width, height))
    }

    pub fn gl_viewport(&self) -> Option<[i32; 4]> {
        if !self.render_name.starts_with("opengl") {
            return None;
        }
        unsafe {
            let function = (self.api.gl_proc)(c"glGetIntegerv".as_ptr());
            if function.is_null() {
                return None;
            }
            let get: unsafe extern "system" fn(u32, *mut i32) = std::mem::transmute(function);
            let mut viewport = [0; 4];
            get(0x0ba2, viewport.as_mut_ptr());
            (viewport[2] > 0 && viewport[3] > 0).then_some(viewport)
        }
    }

    pub fn probe_clear(&self) -> Result<(), String> {
        unsafe {
            if (self.api.color)(self.renderer, 10, 15, 20, 255) != 0
                || (self.api.clear)(self.renderer) != 0
            {
                return Err(format!("GPU clear failed ({})", self.last_error()));
            }
            (self.api.present)(self.renderer);
        }
        Ok(())
    }

    pub fn events(&self, wait_ms: i32) -> Vec<Event> {
        let mut result = Vec::new();
        let mut event = RawEvent([0; 128]);
        unsafe {
            if (self.api.wait)(&mut event, wait_ms) == 1 {
                if let Some(event) = event.read(TV) {
                    result.push(event);
                }
                for _ in 0..63 {
                    if (self.api.poll)(&mut event) != 1 {
                        break;
                    }
                    if let Some(event) = event.read(TV) {
                        result.push(event);
                    }
                }
            }
        }
        result
    }

    pub fn output(&self) -> (i32, i32) {
        let (mut width, mut height) = (0, 0);
        unsafe {
            (self.api.output)(self.renderer, &mut width, &mut height);
        }
        (width, height)
    }

    pub fn fullscreen(&self, enabled: bool) {
        unsafe {
            (self.api.set_fullscreen)(self.window, if enabled { 0x1001 } else { 0 });
        }
    }

    pub fn text_entry(&self, enabled: bool) {
        if TV {
            return;
        }
        unsafe {
            if enabled {
                (self.api.start_text)();
            } else {
                (self.api.stop_text)();
            }
        }
    }

    pub fn cursor(&self, visible: bool) {
        unsafe {
            (self.api.show_cursor)(i32::from(visible));
        }
    }

    pub fn last_error(&self) -> String {
        unsafe { string((self.api.error)()) }
    }

    pub fn clip(&self, rect: Option<Box2>) {
        unsafe {
            (self.api.clip)(self.renderer, rect.as_ref().map_or(null(), |r| r));
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            (self.api.destroy_renderer)(self.renderer);
            (self.api.destroy_window)(self.window);
            (self.api.quit)();
        }
    }
}

unsafe fn egl_details() -> (String, Option<(i32, i32)>) {
    type GetCurrentDisplay = unsafe extern "C" fn() -> Handle;
    type QueryString = unsafe extern "C" fn(Handle, i32) -> *const c_char;
    type GetSurface = unsafe extern "C" fn(i32) -> Handle;
    type QuerySurface = unsafe extern "C" fn(Handle, Handle, i32, *mut i32) -> u32;
    let Ok(lib) = Library::new("libEGL.so.1") else {
        return (String::new(), None);
    };
    let (Ok(current), Ok(query)) = (
        lib.get::<GetCurrentDisplay>(b"eglGetCurrentDisplay"),
        lib.get::<QueryString>(b"eglQueryString"),
    ) else {
        return (String::new(), None);
    };
    let display = current();
    if display.is_null() {
        crate::runtime::boot("Current EGL display could not be observed");
        (String::new(), None)
    } else {
        crate::runtime::boot("EGL display initialized");
        if let Ok(context) = lib.get::<GetCurrentDisplay>(b"eglGetCurrentContext") {
            if !context().is_null() {
                crate::runtime::boot("EGL context current");
            }
        }
        let size = if let (Ok(surface), Ok(query_size)) = (
            lib.get::<GetSurface>(b"eglGetCurrentSurface"),
            lib.get::<QuerySurface>(b"eglQuerySurface"),
        ) {
            let surface = surface(0x3059); // EGL_DRAW
            let (mut w, mut h) = (0, 0);
            (!surface.is_null()
                && query_size(display, surface, 0x3057, &mut w) != 0
                && query_size(display, surface, 0x3056, &mut h) != 0
                && w > 0
                && h > 0)
                .then_some((w, h))
        } else {
            None
        };
        (string(query(display, 0x3054)), size)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
    Play,
    Stop,
    Prev,
    Next,
    Info,
    Delete,
    Fullscreen,
    Search,
    Other,
}

// Standard SDL keys plus the Magic Remote scancode families recorded by PlxNative.
pub fn key(scan: i32, sym: i32, editing: bool) -> Key {
    match scan {
        79 => Key::Right,
        80 => Key::Left,
        81 => Key::Down,
        82 => Key::Up,
        40 | 77 | 88 | 119 => Key::Ok,
        41 | 270 | 461 | 482 | 505 => Key::Back,
        42 if editing => Key::Delete,
        42 => Key::Back,
        72 | 261 | 402 | 415 | 450 => Key::Play,
        260 | 413 => Key::Stop,
        75 | 452 => Key::Prev,
        78 | 453 => Key::Next,
        68 => Key::Fullscreen,
        12 if !editing => Key::Info,
        44 if !editing => Key::Play,
        56 if !editing => Key::Search,
        _ if matches!(sym, 13 | 271 | 0x40000058) => Key::Ok,
        _ if matches!(sym, 461 | 482) => Key::Back,
        _ => Key::Other,
    }
}

#[cfg(all(test, feature = "b7-unlock-dev", windows))]
pub(crate) fn lg_first_press_fixture(scan: i32) -> Event {
    let mut raw = [0; 128];
    raw[..4].copy_from_slice(&0x300i32.to_ne_bytes());
    raw[16] = 1; // pressed; repeat byte stays zero
    raw[20..24].copy_from_slice(&scan.to_ne_bytes());
    RawEvent(raw).read(true).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_desktop_and_lg_remote_key_records() {
        let mut data = [0; 128];
        data[..4].copy_from_slice(&0x300i32.to_ne_bytes());
        data[16..20].copy_from_slice(&0x101i32.to_ne_bytes());
        data[20..24].copy_from_slice(&482i32.to_ne_bytes());
        assert!(matches!(
            RawEvent(data).read(true),
            Some(Event::Key(482, 0, true))
        ));
        assert_eq!(key(482, 0, false), Key::Back);
        data[16..20].copy_from_slice(&79i32.to_ne_bytes());
        data[20..24].copy_from_slice(&(79i32 | 1 << 30).to_ne_bytes());
        assert!(matches!(
            RawEvent(data).read(false),
            Some(Event::Key(79, _, false))
        ));
        assert_eq!(key(79, 0, false), Key::Right);
    }
}
