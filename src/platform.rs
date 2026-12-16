use std::sync::OnceLock;

const LEGACY_LIBRARY: &str = "libAcbAPI.so.1";
const PLAYER_LIBRARY: &str = "libplayerAPIs.so.1";

#[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Display {
    Acb,
    Exported,
}

#[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
impl Display {
    pub fn detect(acb: bool, exported: bool, known_modern: bool) -> Option<Self> {
        if exported && (known_modern || !acb) {
            Some(Self::Exported)
        } else if acb {
            Some(Self::Acb)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Acb => "Starfish / ACB",
            Self::Exported => "Starfish / SDL exported window",
        }
    }
}

pub fn generation(version: &str) -> Option<String> {
    let major = version.split('.').next()?.parse::<u8>().ok()?;
    match major {
        3..=6 => Some(format!("webOS {major}.x")),
        7..=11 => Some(format!("webOS {}", major + 15)),
        _ => None,
    }
}

fn release_field(input: &str) -> Option<String> {
    let fields = input.lines().filter_map(|line| line.split_once('='));
    let owned = fields.clone().any(|(key, value)| {
        key == "ID" && matches!(value.trim_matches('"'), "webos" | "webos-tv" | "starfish")
    });
    fields
        .filter(|(key, _)| {
            matches!(*key, "WEBOS_RELEASE" | "WEBOS_VERSION" | "PLATFORM_RELEASE")
                || owned && *key == "VERSION_ID"
        })
        .find_map(|(_, value)| version_field(value))
}

fn version_field(value: &str) -> Option<String> {
    let value = value.trim().trim_matches('"');
    let (version, build) = value
        .split_once('-')
        .map_or((value, None), |(version, build)| (version, Some(build)));
    let numeric = |part: &str| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit());
    let mut parts = version.split('.');
    (value.len() <= 32
        && parts.clone().count() >= 2
        && parts.all(numeric)
        && build.is_none_or(numeric))
    .then(|| value.to_owned())
}

fn nyx_release(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    version_field(value.get("core_os_release")?.as_str()?)
}

pub struct Environment {
    pub release: Option<String>,
    pub generation: Option<String>,
    pub runtime: String,
    pub library_hint: String,
    pub release_source: &'static str,
    pub kernel: Option<String>,
}

pub fn environment() -> &'static Environment {
    static INFO: OnceLock<Environment> = OnceLock::new();
    INFO.get_or_init(|| {
        let (release, release_source) = if crate::sdl::TV {
            [
                "/var/run/nyx/os_info.json",
                "/etc/webos-release",
                "/usr/lib/os-release",
                "/etc/os-release",
            ]
            .iter()
            .find_map(|path| {
                use std::io::Read;
                let mut data = String::new();
                std::fs::File::open(path)
                    .ok()?
                    .take(8192)
                    .read_to_string(&mut data)
                    .ok()?;
                let release = match *path {
                    "/var/run/nyx/os_info.json" => nyx_release(&data),
                    "/etc/webos-release" => release_field(&data).or_else(|| version_field(&data)),
                    _ => release_field(&data),
                }?;
                Some((Some(release), *path))
            })
            .unwrap_or((None, "unavailable"))
        } else {
            (None, "desktop")
        };
        let generation = release.as_deref().and_then(generation);
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        let runtime = unsafe {
            unsafe extern "C" {
                fn gnu_get_libc_version() -> *const std::ffi::c_char;
            }
            let version = std::ffi::CStr::from_ptr(gnu_get_libc_version()).to_string_lossy();
            format!("ARMv7 EABI5 soft-float / glibc {version}")
        };
        #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
        let runtime = format!("{} / {}", std::env::consts::OS, std::env::consts::ARCH);
        let library_hint = if crate::sdl::TV {
            let firmware = |name| {
                ["/usr/lib", "/lib"]
                    .iter()
                    .any(|directory| std::path::Path::new(directory).join(name).is_file())
            };
            format!(
                "Starfish file {} / ACB file {}",
                firmware(PLAYER_LIBRARY),
                firmware(LEGACY_LIBRARY)
            )
        } else {
            "Desktop simulator".into()
        };
        Environment {
            release,
            generation,
            runtime,
            library_hint,
            release_source,
            kernel: std::fs::read_to_string("/proc/sys/kernel/osrelease")
                .ok()
                .map(|release| release.trim().chars().take(64).collect()),
        }
    })
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
pub mod native {
    use super::{Display, LEGACY_LIBRARY, PLAYER_LIBRARY};
    use crate::{synology::Error, video_helper::stage};
    use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_NOW};
    use std::{ffi::c_char, sync::OnceLock};

    pub type RectI = [i32; 4];
    #[derive(Clone, Copy)]
    pub struct Export {
        pub create: unsafe extern "C" fn(i32) -> *const c_char,
        pub place: unsafe extern "C" fn(*const c_char, *mut RectI, *mut RectI) -> i32,
        pub destroy: unsafe extern "C" fn(*const c_char),
    }

    pub struct Firmware {
        pub player: Library,
        pub acb: Option<Library>,
        pub exported: Option<Export>,
        pub display: Display,
    }

    pub fn open(name: &str) -> Result<Library, Error> {
        unsafe { Library::open(Some(name), RTLD_NOW | RTLD_GLOBAL) }
            .map_err(|_| Error::VideoUnavailable)
    }

    type Iterate = unsafe extern "C" fn(*mut std::ffi::c_void, i32) -> i32;
    static GLIB: OnceLock<Option<(Library, Iterate)>> = OnceLock::new();
    static DISPATCH: AtomicBool = AtomicBool::new(false);

    pub struct Dispatch;
    impl Dispatch {
        pub fn start() -> Self {
            let present = GLIB
                .get_or_init(|| unsafe {
                    let lib = open("libglib-2.0.so.0").ok()?;
                    let iterate = *lib.get(b"g_main_context_iteration").ok()?;
                    Some((lib, iterate))
                })
                .is_some();
            if present {
                DISPATCH.store(true, Ordering::Release);
                stage("Serving the default GLib context without blocking SDL");
            }
            Self
        }

        pub fn poll() {
            if DISPATCH.load(Ordering::Acquire) {
                if let Some(Some((_, iterate))) = GLIB.get() {
                    for _ in 0..4 {
                        if unsafe { iterate(std::ptr::null_mut(), 0) } == 0 {
                            break;
                        }
                    }
                }
            }
        }
    }

    impl Drop for Dispatch {
        fn drop(&mut self) {
            DISPATCH.store(false, Ordering::Release);
        }
    }

    pub fn firmware() -> Result<&'static Firmware, Error> {
        static FIRMWARE: OnceLock<Result<Firmware, Error>> = OnceLock::new();
        FIRMWARE
            .get_or_init(|| unsafe {
                // These are optional system libraries, loaded only when a video has been demuxed.
                if let Ok(runtime) = open("libstdc++.so.6") {
                    std::mem::forget(runtime);
                }
                let player = open(PLAYER_LIBRARY)?;
                let acb = open(LEGACY_LIBRARY).ok().filter(|lib| {
                    [
                        b"AcbAPI_create".as_slice(),
                        b"AcbAPI_initialize",
                        b"AcbAPI_setState",
                        b"AcbAPI_setDisplayWindow",
                        b"AcbAPI_setMediaVideoData",
                        b"AcbAPI_setMediaId",
                        b"AcbAPI_setSinkType",
                        b"AcbAPI_finalize",
                        b"AcbAPI_destroy",
                    ]
                    .iter()
                    .all(|symbol| lib.get::<unsafe extern "C" fn()>(symbol).is_ok())
                });
                let sdl = open("libSDL2-2.0.so.0").ok();
                let exported = (|| {
                    Some(Export {
                        create: *sdl.as_ref()?.get(b"SDL_webOSCreateExportedWindow").ok()?,
                        place: *sdl.as_ref()?.get(b"SDL_webOSSetExportedWindow").ok()?,
                        destroy: *sdl.as_ref()?.get(b"SDL_webOSDestroyExportedWindow").ok()?,
                    })
                })();
                if let Some(sdl) = sdl {
                    std::mem::forget(sdl);
                }
                let modern = super::environment()
                    .release
                    .as_deref()
                    .and_then(|v| v.split('.').next()?.parse::<u8>().ok())
                    .is_some_and(|major| major >= 5);
                let display = Display::detect(acb.is_some(), exported.is_some(), modern)
                    .ok_or(Error::VideoUnavailable)?;
                stage(display.name());
                Ok(Firmware {
                    player,
                    acb,
                    exported,
                    display,
                })
            })
            .as_ref()
            .map_err(|error| *error)
    }

    use std::{
        path::{Path, PathBuf},
        sync::atomic::{AtomicBool, Ordering},
    };
    static MARKER: OnceLock<PathBuf> = OnceLock::new();
    static BLOCKED: AtomicBool = AtomicBool::new(false);

    pub fn recover(settings: &Path) {
        let Some(directory) = settings.parent() else {
            return;
        };
        let path = directory.join("native-playback.pending");
        if path.is_file() {
            BLOCKED.store(true, Ordering::Release);
            crate::runtime::journal("Interrupted native playback. Opening the gallery with video disabled for this launch");
            let _ = std::fs::remove_file(&path);
        }
        let _ = MARKER.set(path);
    }

    pub struct Attempt(&'static Path);
    impl Attempt {
        pub fn begin() -> Result<Self, Error> {
            if BLOCKED.load(Ordering::Acquire) {
                return Err(Error::VideoRecovery);
            }
            let path = MARKER.get().ok_or(Error::VideoRecovery)?;
            crate::runtime::save_private(path, b"native media active\n")
                .map_err(|_| Error::VideoRecovery)?;
            Ok(Self(path))
        }
        pub fn quarantine() {
            BLOCKED.store(true, Ordering::Release);
            crate::runtime::journal(
                "Native object quarantined. Restart is required before another video",
            );
        }
    }
    impl Drop for Attempt {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn firmware_labels_and_native_selection_are_independent() {
        assert_eq!(
            release_field("ID=webos\nVERSION_ID=\"3.9.0\""),
            Some("3.9.0".into())
        );
        assert_eq!(release_field("ID=debian\nVERSION_ID=11"), None);
        assert_eq!(
            release_field("WEBOS_RELEASE=3.9.0-62705"),
            Some("3.9.0-62705".into())
        );
        assert_eq!(generation("7.3.0"), Some("webOS 22".into()));
        assert_eq!(generation("11.2.0"), Some("webOS 26".into()));
        assert_eq!(generation("12.0.0"), None);
        assert_eq!(
            Display::detect(true, true, false).unwrap().name(),
            "Starfish / ACB"
        );
        assert_eq!(
            Display::detect(false, true, false).unwrap().name(),
            "Starfish / SDL exported window"
        );
        assert_eq!(Display::detect(false, false, true), None);
        assert_eq!(Display::detect(true, true, true), Some(Display::Exported));
        assert_eq!(Display::detect(true, false, true), Some(Display::Acb));
        assert_eq!(
            nyx_release(r#"{"core_os_release":"3.9.0-62705","junk":"private"}"#),
            Some("3.9.0-62705".into())
        );
    }
}
