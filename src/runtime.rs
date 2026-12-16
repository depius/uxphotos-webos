use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, OnceLock,
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const APP_ID: &str = if cfg!(feature = "media-test") {
    "com.github.depius.uxphotos.mediatest"
} else {
    "com.github.depius.uxphotos"
};
static LOG: OnceLock<PathBuf> = OnceLock::new();
static LOG_SESSION: OnceLock<String> = OnceLock::new();
static DETAILED_LOGS: AtomicBool = AtomicBool::new(false);
static CA_FILE: OnceLock<PathBuf> = OnceLock::new();
static JOURNAL: OnceLock<PathBuf> = OnceLock::new();
static BOOT_STATE: OnceLock<PathBuf> = OnceLock::new();
static EXIT_STATE: OnceLock<PathBuf> = OnceLock::new();
#[cfg(target_os = "linux")]
static RECOVERED_PERMISSIONS: AtomicBool = AtomicBool::new(false);
static DIAGNOSTICS: Mutex<Health> = Mutex::new(Health {
    media_stage: String::new(),
    media_result: String::new(),
    media_load: String::new(),
    media_feed: String::new(),
    media_callback: String::new(),
    media_loaded: false,
    media_playing: false,
    last_api_error: String::new(),
    startup: "—",
    durable_state: false,
    previous_unclean: false,
    renewed_at: None,
    luna: String::new(),
    backend: String::new(),
});

#[derive(Clone)]
pub struct Health {
    pub media_stage: String,
    pub media_result: String,
    pub media_load: String,
    pub media_feed: String,
    pub media_callback: String,
    pub media_loaded: bool,
    pub media_playing: bool,
    pub last_api_error: String,
    pub startup: &'static str,
    pub durable_state: bool,
    pub previous_unclean: bool,
    pub renewed_at: Option<u64>,
    pub luna: String,
    pub backend: String,
}

pub fn health() -> Health {
    DIAGNOSTICS.lock().unwrap().clone()
}
pub fn api_failure(context: String) {
    DIAGNOSTICS.lock().unwrap().last_api_error = context;
}
pub fn media_stage(stage: &str) {
    let mut health = DIAGNOSTICS.lock().unwrap();
    health.media_stage = stage.to_owned();
    if let Some(load) = stage.strip_prefix("Native Load returned ") {
        health.media_load = load.into();
    } else if stage.starts_with("Native Feed result ") {
        health.media_feed = stage.into();
    } else if let Some(event) = stage.strip_prefix("Callback event ") {
        health.media_callback = event.into();
    }
    health.media_loaded |= stage == "LOADCOMPLETED callback received"
        || stage == "Firmware isLoadCompleted true before callback";
    health.media_playing |= stage == "PLAYING callback received";
    if stage.starts_with("Starfish / ") {
        health.backend = stage.to_owned();
    }
    if stage.starts_with("Luna")
        && (stage.contains("code ")
            || stage.contains("unavailable")
            || stage.contains("dispatching")
            || stage.contains("managed by firmware"))
    {
        health.luna = stage.to_owned();
    }
}
pub fn media_result(result: &str) {
    let mut health = DIAGNOSTICS.lock().unwrap();
    health.media_result = result.to_owned();
    if result == "Starting" {
        health.luna.clear();
        health.media_stage.clear();
        health.media_load.clear();
        health.media_feed.clear();
        health.media_callback.clear();
        health.media_loaded = false;
        health.media_playing = false;
    }
}
pub fn media_backend(backend: &str) {
    DIAGNOSTICS.lock().unwrap().backend = backend.to_owned();
}

pub fn checkpoint(stage: &'static str) {
    DIAGNOSTICS.lock().unwrap().startup = stage;
    journal(stage);
}

pub fn authentication_renewed() {
    DIAGNOSTICS.lock().unwrap().renewed_at = Some(unix_seconds());
    journal("DSM authentication renewed");
}

pub fn boot(message: &str) {
    if crate::sdl::TV {
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "[BOOT] {message}");
        let _ = stderr.flush();
    }
}

pub fn phase(name: &str, start: Instant) {
    log(
        "startup",
        &format!("{name} ms={:.2}", start.elapsed().as_secs_f64() * 1000.0),
    );
}

pub fn begin_startup(settings: &Path) -> bool {
    let Some(directory) = settings.parent().filter(|directory| durable(directory)) else {
        return false;
    };
    let path = directory.join("startup.pending");
    let exit_path = directory.join("shutdown.pending");
    let previous = fs::symlink_metadata(&path)
        .ok()
        .filter(|meta| meta.is_file() && meta.len() <= 16)
        .and_then(|_| fs::read_to_string(&path).ok())
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(0);
    let _ = JOURNAL.set(directory.join("startup-journal.log"));
    let _ = BOOT_STATE.set(path.clone());
    {
        let mut health = DIAGNOSTICS.lock().unwrap();
        health.durable_state = true;
        health.previous_unclean = fs::symlink_metadata(&exit_path).is_ok_and(|meta| meta.is_file());
    }
    let _ = save_private(&exit_path, b"running");
    let _ = EXIT_STATE.set(exit_path);
    let _ = save_private(&path, previous.saturating_add(1).to_string().as_bytes());
    journal(&format!(
        "Start {} {} prior_unfinished={} available_kib={:?}",
        env!("CARGO_PKG_VERSION"),
        env!("UXPHOTOS_COMMIT"),
        previous,
        available_memory()
    ));
    previous >= 2
}

pub fn first_frame() {
    checkpoint("First UI frame presented");
    if let Some(path) = BOOT_STATE.get() {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_file_name("uhd.pending"));
    }
}

pub fn previous_uhd_interrupted() -> bool {
    BOOT_STATE.get().is_some_and(|path| {
        fs::symlink_metadata(path.with_file_name("uhd.pending")).is_ok_and(|meta| meta.is_file())
    })
}

pub fn mark_uhd_attempt() {
    if let Some(path) = BOOT_STATE.get() {
        let _ = save_private(&path.with_file_name("uhd.pending"), b"starting");
    }
}

pub fn orderly_exit() {
    if let Some(path) = EXIT_STATE.get() {
        let _ = fs::remove_file(path);
    }
    journal("Application exited normally");
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn journal(message: &str) {
    let Some(path) = JOURNAL.get() else {
        return;
    };
    let Ok(_lock) = LOCK.lock() else {
        return;
    };
    if fs::metadata(path).is_ok_and(|m| m.len() >= 8192)
        && fs::rename(path, path.with_extension("log.1")).is_err()
    {
        return;
    }
    let seconds = unix_seconds();
    append_log(path, &format!("{seconds} {message}\n"));
}

fn durable(directory: &Path) -> bool {
    crate::sdl::TV && tv_persistent_path(directory) && existing_private(directory)
}
static LOCK: Mutex<()> = Mutex::new(());
#[cfg(feature = "b7-unlock-dev")]
static ENCRYPTED_ROOT_REQUIRED: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "b7-unlock-dev")]
pub fn encrypted_root_required() -> bool {
    ENCRYPTED_ROOT_REQUIRED.load(Ordering::Acquire)
}
const FILE_LIMIT: u64 = 2 * 1024 * 1024;

pub fn paths(override_dir: Option<PathBuf>) -> (PathBuf, PathBuf, Vec<String>) {
    #[cfg(target_os = "linux")]
    if crate::sdl::TV {
        crate::storage::set_umask();
    }
    if let Some(dir) = override_dir {
        return (
            dir.join("settings.json"),
            dir.join("uxphotos.log"),
            Vec::new(),
        );
    }
    #[cfg(target_os = "linux")]
    if crate::sdl::TV {
        let temporary = PathBuf::from("/tmp").join(APP_ID);
        let mut directories: Vec<_> = [
            "/media/developer",
            "/media/internal",
            "/media/developer/temp",
        ]
        .into_iter()
        .map(|p| Path::new(p).join(format!(".{APP_ID}")))
        .collect();
        // Native jail layouts may expose a writable application-data subtree under a read-only
        // mount root. Never derive one from an arbitrary or temporary environment path.
        if let Some(data) = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| {
                tv_persistent_path(path)
                    && path.to_str().is_some_and(|path| {
                        path.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric()
                                || matches!(byte, b'/' | b'-' | b'_' | b'.')
                        })
                    })
                    && fs::canonicalize(path)
                        .as_deref()
                        .is_ok_and(|resolved| resolved == path)
            })
        {
            directories.push(data.join(format!(".{APP_ID}")));
        }
        directories.push(Path::new("/media/developer/temp").join(format!("{APP_ID}-state")));
        #[cfg(feature = "b7-unlock-dev")]
        let seen_vaults = {
            let mut seen = std::collections::BTreeSet::new();
            directories.retain(|dir| seen.insert(dir.clone()));
            directories
                .iter()
                .filter(|dir| {
                    fs::symlink_metadata(dir.join(crate::encrypted_vault::FILE_NAME)).is_ok()
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut report = vec![format!("process {}", identity())];
        let mut available = Vec::new();
        let mut writable = Vec::new();
        let mounts = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        for directory in &directories {
            if known_volatile_mount(directory, &mounts) {
                report.push(format!(
                    "candidate {} rejected volatile filesystem",
                    directory.display()
                ));
                continue;
            }
            match crate::storage::recover(directory) {
                Ok((handle, repair)) => {
                    let anchor = crate::storage::proc_path(&handle).join(".");
                    report.push(format!(
                        "recovery {} previous_mode={:04o} modes={} retired_login={} isolated={}",
                        directory.display(),
                        repair.original_mode,
                        repair.modes,
                        repair.retired,
                        repair.isolated
                    ));
                    if probe_writes(&anchor)
                        .map_err(|(operation, error)| {
                            report.push(format!(
                                "candidate {} failed operation={operation} {}",
                                directory.display(),
                                error_code(&error)
                            ));
                        })
                        .is_ok()
                    {
                        report.push(format!(
                            "candidate {} verified create/write/sync/read/rename/unlink",
                            directory.display()
                        ));
                        writable.push(anchor.clone());
                    }
                    available.push((
                        directory.clone(),
                        anchor,
                        handle,
                        repair.modes != 0 || repair.isolated != 0,
                    ));
                }
                Err((operation, error)) => {
                    report.push(format!(
                        "candidate {} failed operation={operation} {}",
                        directory.display(),
                        error_code(&error)
                    ));
                }
            }
        }
        #[cfg(not(feature = "b7-unlock-dev"))]
        let preferred = select_state(&writable);
        #[cfg(feature = "b7-unlock-dev")]
        let preferred = {
            // A change of preferred settings directory may not shed a stored pin.
            let encrypted: Vec<_> = available
                .iter()
                .map(|(_, anchor, _, _)| anchor)
                .filter(|root| {
                    let settings = root.join("settings.json");
                    recoverable_settings(&settings)
                        .is_some_and(|(value, _)| value.encrypted_vault_expected)
                        || !matches!(
                            fs::symlink_metadata(root.join(crate::encrypted_vault::FILE_NAME)),
                            Err(error) if error.kind() == io::ErrorKind::NotFound
                        )
                })
                .collect();
            let lost_root = seen_vaults.iter().any(|path| {
                !available
                    .iter()
                    .any(|(original, anchor, _, _)| original == path && encrypted.contains(&anchor))
            });
            ENCRYPTED_ROOT_REQUIRED.store(lost_root || !encrypted.is_empty(), Ordering::Release);
            match encrypted.as_slice() {
                [] if !lost_root => select_state(&writable),
                [root] if !lost_root && writable.contains(root) => Some((*root).clone()),
                // Unwritable, now unanchored, or conflicting vault roots remain locked.
                _ => None,
            }
        };
        let mut logs = temporary.clone();
        let ranked: Vec<_> = available
            .iter()
            .map(|(_, anchor, _, _)| anchor.clone())
            .collect();
        let previous = select_populated_state(&ranked).cloned();
        let directory = if let Some((original, _, handle, repaired)) =
            preferred.and_then(|selected| {
                available
                    .iter()
                    .position(|(_, anchor, _, _)| *anchor == selected)
                    .map(|index| available.remove(index))
            }) {
            match crate::storage::select(original.clone(), handle) {
                Ok(directory) => {
                    RECOVERED_PERMISSIONS.store(repaired, Ordering::Relaxed);
                    if let Some(previous) = previous.as_ref().filter(|path| path.exists()) {
                        recover_preferences(previous, &directory, &mut report, "previous durable");
                    }
                    recover_preferences(&temporary, &directory, &mut report, "temporary");
                    let path = directory.join("logs");
                    if private_directory(&path)
                        && existing_private(&path)
                        && probe_writes(&path).is_ok()
                    {
                        logs = path;
                    }
                    report.push(format!("selected persistent {}", original.display()));
                    directory
                }
                Err(error) => {
                    report.push(format!(
                        "selected temporary {} anchor failed {}",
                        temporary.display(),
                        error_code(&error)
                    ));
                    temporary.clone()
                }
            }
        } else {
            if let Some(previous) = previous.as_ref() {
                recover_preferences(previous, &temporary, &mut report, "readable durable");
            }
            report.push(format!("selected temporary {}", temporary.display()));
            temporary
        };
        report.push(format!(
            "logs {}",
            crate::storage::logical_path(&logs)
                .as_deref()
                .unwrap_or(&logs)
                .display()
        ));
        return (
            directory.join("settings.json"),
            logs.join("uxphotos.log"),
            report,
        );
    }
    let dir = std::env::var_os(if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "XDG_CONFIG_HOME"
    })
    .map(PathBuf::from)
    .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
    .unwrap_or_else(std::env::temp_dir)
    .join("UxPhotos");
    (
        dir.join("settings.json"),
        dir.join("uxphotos.log"),
        Vec::new(),
    )
}

pub fn recovered_permissions() -> bool {
    #[cfg(target_os = "linux")]
    return RECOVERED_PERMISSIONS.load(Ordering::Relaxed);
    #[cfg(not(target_os = "linux"))]
    false
}

pub fn tv_persistent_path(path: &Path) -> bool {
    #[cfg(target_os = "linux")]
    let original = crate::storage::logical_path(path);
    #[cfg(target_os = "linux")]
    let path = original.as_deref().unwrap_or(path);
    (path.starts_with("/media/developer") || path.starts_with("/media/internal"))
        && !path
            .components()
            .any(|component| component == std::path::Component::ParentDir)
}

#[cfg(any(test, target_os = "linux"))]
fn known_volatile_mount(path: &Path, mounts: &str) -> bool {
    mounts
        .lines()
        .filter_map(|line| {
            let (fields, filesystem) = line.split_once(" - ")?;
            let mount = Path::new(fields.split_whitespace().nth(4)?);
            path.starts_with(mount)
                .then_some((mount, filesystem.split_whitespace().next()?))
        })
        .max_by_key(|(mount, _)| mount.as_os_str().len())
        .is_some_and(|(_, filesystem)| matches!(filesystem, "tmpfs" | "ramfs" | "rootfs"))
}

#[cfg(any(test, target_os = "linux"))]
fn recover_preferences(old: &Path, new: &Path, report: &mut Vec<String>, source: &str) {
    if !existing_private(old) {
        return;
    }
    let path = new.join("settings.json");
    let candidate = recoverable_settings(&path);
    if candidate
        .as_ref()
        .is_some_and(|(s, _)| !s.server.is_empty())
        || candidate.is_none()
            && (path.exists() || path.with_file_name("settings.previous.json").exists())
    {
        return;
    }
    let Some((previous, _)) = recoverable_settings(&old.join("settings.json")) else {
        return;
    };
    let settings = if let Some((mut current, _)) = candidate {
        if previous.server.is_empty() {
            return;
        }
        current.server = previous.server;
        current.username = previous.username;
        current.remember = previous.remember;
        current.forget_pending = previous.forget_pending;
        current.trust_device = previous.trust_device;
        current
    } else {
        previous
    };
    match save_settings(&path, &settings) {
        Ok(()) => report.push(format!("recovered preferences from {source} state")),
        Err(error) => report.push(format!(
            "preferences recovery from {source} failed {}",
            error_code(&error)
        )),
    }
}

#[cfg(any(test, target_os = "linux"))]
fn select_state(directories: &[PathBuf]) -> Option<PathBuf> {
    select_populated_state(directories)
        .or_else(|| directories.first())
        .cloned()
}

#[cfg(any(test, target_os = "linux"))]
fn select_populated_state(directories: &[PathBuf]) -> Option<&PathBuf> {
    let has_file = |directory: &Path, file| {
        fs::symlink_metadata(directory.join(file)).is_ok_and(|meta| meta.is_file())
    };
    directories
        .iter()
        .filter(|dir| existing_private(dir))
        .filter_map(|dir| {
            let path = dir.join("settings.json");
            let (rank, written) = match recoverable_settings(&path) {
                Some((settings, recovered)) => {
                    let file = if recovered {
                        path.with_file_name("settings.previous.json")
                    } else {
                        path
                    };
                    (
                        if settings.server.is_empty() { 1 } else { 0 },
                        fs::metadata(file).and_then(|meta| meta.modified()).ok(),
                    )
                }
                None if has_file(dir, "session.dat")
                    || has_file(dir, "nas-trust.json")
                    || path.exists() =>
                {
                    (2, None)
                }
                None => return None,
            };
            Some((rank, std::cmp::Reverse(written), dir))
        })
        .min_by_key(|(rank, written, _)| (*rank, *written))
        .map(|(_, _, directory)| directory)
}

fn recoverable_settings(path: &Path) -> Option<(crate::model::Settings, bool)> {
    use crate::model::Settings;
    let primary = read_settings(path);
    if primary
        .as_ref()
        .is_some_and(|s| s.schema_version > Settings::SCHEMA)
    {
        return None;
    }
    if primary.as_ref().is_some_and(|s| !s.server.is_empty()) {
        return primary.map(|s| (s, false));
    }
    let backup = read_settings(&path.with_file_name("settings.previous.json"))
        .filter(|s| s.schema_version <= Settings::SCHEMA);
    if let Some(backup) = backup.filter(|s| primary.is_none() || !s.server.is_empty()) {
        return Some((backup, true));
    }
    primary.map(|s| (s, false))
}

fn read_settings(file: &Path) -> Option<crate::model::Settings> {
    let info = fs::symlink_metadata(file).ok()?;
    if !info.is_file() || info.len() > 64 * 1024 {
        return None;
    }
    let settings: crate::model::Settings = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    if (!settings.server.is_empty() && crate::synology::server(&settings.server).is_err())
        || settings.username.len() > 256
        || settings.username.chars().any(char::is_control)
    {
        return None;
    }
    Some(settings)
}

pub fn load_settings(path: &Path) -> crate::model::Settings {
    use crate::model::Settings;
    let (settings, outcome) = match recoverable_settings(path) {
        Some((settings, true)) => (settings, "recovered"),
        Some((settings, false)) if settings.schema_version < Settings::SCHEMA => {
            (settings, "migrated-in-memory")
        }
        Some((settings, false)) => (settings, "loaded"),
        None => (
            Settings {
                remember: !crate::sdl::TV,
                trust_device: !crate::sdl::TV,
                ..Settings::default()
            },
            if path.exists() {
                "unreadable-or-newer"
            } else {
                "missing"
            },
        ),
    };
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let file = |name| fs::symlink_metadata(dir.join(name)).is_ok_and(|meta| meta.is_file());
    #[cfg(target_os = "linux")]
    let original = crate::storage::logical_path(dir);
    #[cfg(target_os = "linux")]
    let dir = original.as_deref().unwrap_or(dir);
    let classification = if !crate::sdl::TV {
        "desktop"
    } else if dir.starts_with("/media/developer/temp") {
        "developer-temp"
    } else if dir.starts_with("/media/developer") {
        "developer"
    } else if dir.starts_with("/media/internal") {
        "internal"
    } else {
        "temporary"
    };
    let summary = format!(
        "State {classification} load={outcome} schema={} connection={} remember={} session_file={} key_file={} trust_file={}",
        settings.schema_version, !settings.server.is_empty(), settings.remember,
        file("session.dat"), file("login.key"), file("nas-trust.json"),
    );
    log("session", &summary);
    journal(&summary);
    settings
}

pub fn save_settings(path: &Path, settings: &crate::model::Settings) -> std::io::Result<()> {
    let previous = path.with_file_name("settings.previous.json");
    let updated = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    if settings.server.is_empty()
        && recoverable_settings(path).is_some_and(|(saved, _)| !saved.server.is_empty())
    {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 64 * 1024) {
        let bytes = fs::read(path)?;
        if bytes == updated {
            return Ok(());
        }
        match serde_json::from_slice::<crate::model::Settings>(&bytes) {
            Ok(value) if value.schema_version > crate::model::Settings::SCHEMA => {
                return Err(std::io::ErrorKind::Unsupported.into())
            }
            Ok(value) if !value.server.is_empty() || !previous.exists() => {
                save_private(&previous, &bytes)?
            }
            Ok(_) => (),
            Err(_) => {
                let recovery = path.with_file_name("settings.recovery.json");
                if !recovery.exists() {
                    save_private(&recovery, &bytes)?;
                }
            }
        }
    }
    save_private(path, &updated)
}

pub fn private_directory(dir: &Path) -> bool {
    #[cfg(target_os = "linux")]
    if crate::storage::is_root(dir) {
        return true;
    }
    #[cfg(unix)]
    let result = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    };
    #[cfg(not(unix))]
    let result = fs::create_dir_all(dir);
    result.is_ok() && fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_dir())
}

#[cfg(target_os = "linux")]
pub(crate) fn identity() -> String {
    unsafe extern "C" {
        fn geteuid() -> u32;
        fn getegid() -> u32;
    }
    format!("euid={} egid={}", unsafe { geteuid() }, unsafe {
        getegid()
    })
}

pub fn error_code(error: &io::Error) -> String {
    format!("kind={:?} errno={:?}", error.kind(), error.raw_os_error())
}

#[cfg(any(
    test,
    all(feature = "engineering", target_os = "linux", target_arch = "arm")
))]
fn probe_directory(dir: &Path) -> Result<(), (&'static str, io::Error)> {
    let parent = dir
        .parent()
        .ok_or(("parent", io::ErrorKind::InvalidInput.into()))?;
    let canonical = fs::canonicalize(parent).map_err(|error| ("resolve-parent", error))?;
    if crate::sdl::TV && canonical != parent {
        return Err(("alias-parent", io::ErrorKind::PermissionDenied.into()));
    }
    if let Err(error) = fs::symlink_metadata(dir) {
        if error.kind() != io::ErrorKind::NotFound {
            return Err(("inspect-directory", error));
        }
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(dir).map_err(|error| ("mkdir", error))?;
    }
    let metadata = fs::symlink_metadata(dir).map_err(|error| ("open-directory-metadata", error))?;
    if !metadata.is_dir() {
        return Err((
            "validate-directory-type",
            io::ErrorKind::PermissionDenied.into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        if metadata.uid() != unsafe { geteuid() } {
            return Err(("validate-owner", io::ErrorKind::PermissionDenied.into()));
        }
        if metadata.mode() & 0o077 != 0 {
            return Err(("validate-mode", io::ErrorKind::PermissionDenied.into()));
        }
    }
    probe_writes(dir)
}

#[cfg(any(test, target_os = "linux"))]
fn probe_writes(dir: &Path) -> Result<(), (&'static str, io::Error)> {
    let mut nonce = [0; 8];
    getrandom::getrandom(&mut nonce).map_err(|_| ("nonce", io::ErrorKind::Other.into()))?;
    let path = dir.join(format!(".probe-{:016x}", u64::from_ne_bytes(nonce)));
    let renamed = path.with_extension("renamed");
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(|error| ("create-file", error))?;
    let result = (|| {
        file.write_all(&nonce).map_err(|error| ("write", error))?;
        file.sync_all().map_err(|error| ("fsync-file", error))?;
        drop(file);
        fs::rename(&path, &renamed).map_err(|error| ("rename", error))?;
        let saved = fs::read(&renamed).map_err(|error| ("read-back", error))?;
        if saved != nonce {
            return Err(("verify-bytes", io::ErrorKind::InvalidData.into()));
        }
        fs::remove_file(&renamed).map_err(|error| ("unlink", error))?;
        #[cfg(unix)]
        fs::File::open(dir)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| ("fsync-directory", error))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(renamed);
    }
    result
}

#[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
pub fn storage_capability_fixture() -> Result<(), String> {
    let root = Path::new("/media/developer/uxphotos-qemu-permissions");
    if identity() != "euid=1234 egid=1234" || !root.join("fixture").is_file() {
        return Err("Storage probe requires the isolated unprivileged QEMU fixture".into());
    }
    for (name, stage, errno) in [
        ("wrong-owner", "validate-owner", None),
        ("wrong-mode", "validate-mode", None),
        ("missing/app", "resolve-parent", Some(2)),
        ("inaccessible/app", "mkdir", Some(13)),
        ("readonly/app", "mkdir", Some(30)),
    ] {
        let Err((observed, error)) = probe_directory(&root.join(name)) else {
            return Err(format!("Storage probe unexpectedly accepted {name}"));
        };
        println!(
            "storage fixture {name} operation={observed} {}",
            error_code(&error)
        );
        if stage != observed || errno != error.raw_os_error() {
            return Err(format!("Unexpected storage diagnostic for {name}"));
        }
    }
    probe_directory(&root.join("writable")).map_err(|(operation, error)| {
        format!(
            "Private writable storage {operation} {}",
            error_code(&error)
        )
    })?;
    if crate::session::Store::new(&root.join("writable/settings.json")).is_some() {
        return Err("Unverified TV state accepted for protected login".into());
    }
    crate::storage::reboot_fixture(root).map_err(|error| error.to_string())?;
    println!("Storage classification and capability checks passed");
    Ok(())
}

pub fn existing_private(dir: &Path) -> bool {
    #[cfg(target_os = "linux")]
    if crate::storage::is_root(dir) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        if !fs::symlink_metadata(dir)
            .is_ok_and(|m| m.is_dir() && m.uid() == unsafe { geteuid() } && m.mode() & 0o077 == 0)
        {
            return false;
        }
    }
    fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir())
}

pub fn save_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    save_private_mode(path, bytes, true, || {})
}

#[cfg(feature = "b7-unlock-dev")]
pub fn save_private_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    save_private_mode(path, bytes, false, || {})
}

#[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
fn save_private_before_rename(path: &Path, bytes: &[u8], ready: impl FnOnce()) -> io::Result<()> {
    save_private_mode(path, bytes, true, ready)
}

fn save_private_mode(
    path: &Path,
    bytes: &[u8],
    replace: bool,
    ready: impl FnOnce(),
) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|dir| private_directory(dir) && existing_private(dir))
        .ok_or(std::io::ErrorKind::PermissionDenied)?;
    let mut nonce = [0u8; 8];
    getrandom::getrandom(&mut nonce).map_err(|_| std::io::ErrorKind::Other)?;
    let temporary = parent.join(format!(".uxphotos-{:016x}", u64::from_ne_bytes(nonce)));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        ready();
        if replace {
            fs::rename(&temporary, path)?;
        } else {
            // Never replace a vault that appeared during key derivation.
            fs::hard_link(&temporary, path)?;
            fs::remove_file(&temporary)?;
        }
        #[cfg(unix)]
        fs::File::open(parent).and_then(|dir| dir.sync_all())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
pub fn interrupted_settings_fixture(path: &Path) -> io::Result<()> {
    let before = fs::read(path)?;
    let child = unsafe { libc::fork() };
    if child < 0 {
        return Err(io::Error::last_os_error());
    }
    if child == 0 {
        let _ =
            save_private_before_rename(path, b"interrupted fixture", || unsafe { libc::_exit(42) });
        unsafe { libc::_exit(1) };
    }
    let mut status = 0;
    if unsafe { libc::waitpid(child, &mut status, 0) } != child {
        return Err(io::Error::last_os_error());
    }
    if !libc::WIFEXITED(status) || libc::WEXITSTATUS(status) != 42 || fs::read(path)? != before {
        return Err(io::ErrorKind::InvalidData.into());
    }
    println!("Atomic settings survived process exit before rename");
    Ok(())
}

pub fn init(path: PathBuf, settings: &Path) {
    crate::nas_tls::init(settings);
    if let Some(dir) = settings.parent().filter(|_| !crate::sdl::TV) {
        let _ = CA_FILE.set(dir.join("nas-ca.pem"));
    }
    if path
        .parent()
        .is_some_and(|parent| private_directory(parent) && existing_private(parent))
    {
        let _ = LOG.set(path);
    }
    let mut nonce = [0; 8];
    let id = getrandom::getrandom(&mut nonce)
        .map(|_| format!("{:016x}", u64::from_ne_bytes(nonce)))
        .unwrap_or_else(|_| format!("{}-{}", unix_seconds(), std::process::id()));
    let _ = LOG_SESSION.set(id);
    log("session", &log_header());
    std::panic::set_hook(Box::new(|panic| {
        let tag = panic.location().map_or("unknown location".into(), |loc| {
            format!("{}:{}", loc.file(), loc.line())
        });
        log("error", &format!("Rust panic at {tag}"));
    }));
}

fn log_header() -> String {
    format!(
        "Log start version={} commit={} platform={} architecture={}",
        env!("CARGO_PKG_VERSION"),
        env!("UXPHOTOS_COMMIT"),
        if crate::sdl::TV {
            "webOS"
        } else {
            std::env::consts::OS
        },
        std::env::consts::ARCH
    )
}

pub fn detailed_logging(enabled: bool) {
    DETAILED_LOGS.store(enabled, Ordering::Relaxed);
}

pub fn memory_snapshot(stage: &str, known_bytes: usize) {
    if !DETAILED_LOGS.load(Ordering::Relaxed) {
        return;
    }
    let (rss, hwm) = memory();
    let (pss, private) = memory_breakdown();
    log("memory", &format!(
        "snapshot {stage} rss_kib={rss:?} hwm_kib={hwm:?} pss_kib={pss:?} private_kib={private:?} available_kib={:?} known_bytes={known_bytes}",
        available_memory(),
    ));
}

fn memory_breakdown() -> (Option<u64>, Option<u64>) {
    use std::io::{BufRead, BufReader, Read};
    let Ok(file) =
        fs::File::open("/proc/self/smaps_rollup").or_else(|_| fs::File::open("/proc/self/smaps"))
    else {
        return (None, None);
    };
    const LIMIT: u64 = 2 * 1024 * 1024;
    let mut buffer = BufReader::new(file.take(LIMIT));
    let mut line = Vec::new();
    let mut pss = None;
    let mut private = None;
    loop {
        line.clear();
        match buffer.read_until(b'\n', &mut line) {
            Ok(0) if buffer.get_ref().limit() != 0 => return (pss, private),
            Ok(0) | Err(_) => return (None, None),
            Ok(_) => {}
        }
        let Ok(line) = std::str::from_utf8(&line) else {
            continue;
        };
        let Some((field, value)) = line.split_once(':') else {
            continue;
        };
        let total = match field {
            "Pss" => &mut pss,
            "Private_Clean" | "Private_Dirty" | "Private_Hugetlb" => &mut private,
            _ => continue,
        };
        if let Some(value) = value
            .split_whitespace()
            .next()
            .and_then(|value| value.parse::<u64>().ok())
        {
            *total = Some(total.unwrap_or(0) + value);
        }
    }
}

pub fn trace_playback() -> bool {
    DETAILED_LOGS.load(Ordering::Relaxed)
        || cfg!(feature = "engineering")
            && std::env::var_os("UXPHOTOS_TRACE_FRAME_TIMING").is_some()
}

pub fn clear_logs() -> std::io::Result<()> {
    let path = LOG.get().ok_or(std::io::ErrorKind::NotFound)?;
    let _lock = LOCK.lock().map_err(|_| std::io::ErrorKind::Other)?;
    let mut result = Ok(());
    for path in [path.clone(), path.with_file_name("media.log")] {
        for file in [
            path.clone(),
            path.with_extension("log.1"),
            path.with_extension("log.2"),
        ] {
            if let Err(error) = fs::remove_file(file) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    result = Err(error);
                }
            }
        }
        append_log(&path, &log_line("session", &log_header()));
    }
    result
}

pub fn ca_file() -> Option<&'static Path> {
    CA_FILE.get().map(PathBuf::as_path)
}

fn log_line(category: &str, message: &str) -> String {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!(
        "{}.{:03} [{category}] {message} session={}\n",
        time.as_secs(),
        time.subsec_millis(),
        LOG_SESSION.get().map_or("startup", String::as_str)
    )
}

pub fn log(category: &str, message: &str) {
    let line = log_line(category, message);
    let path = LOG.get();
    if path.is_none() || matches!(category, "launcher" | "renderer" | "crash" | "error") {
        eprint!("{line}");
    }
    let Some(path) = path else {
        return;
    };
    let Ok(_lock) = LOCK.lock() else {
        return;
    };
    append_log(path, &line);
    if matches!(
        category,
        "session"
            | "video"
            | "starfish"
            | "crash"
            | "mediatest"
            | "media-perf"
            | "software"
            | "software-perf"
            | "software-timing"
            | "software-render"
            | "ffmpeg"
            | "sdl-audio"
    ) {
        append_log(&path.with_file_name("media.log"), &line);
    }
}

fn append_log(path: &Path, line: &str) {
    if line.len() as u64 > FILE_LIMIT || fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        return;
    }
    if fs::metadata(path).is_ok_and(|m| m.len().saturating_add(line.len() as u64) > FILE_LIMIT) {
        let old = path.with_extension("log.1");
        let oldest = path.with_extension("log.2");
        match fs::rename(&old, &oldest) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return,
        }
        if fs::rename(path, old).is_err() {
            return;
        }
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        #[cfg(target_os = "linux")]
        options.custom_flags(0x20000); // O_NOFOLLOW
    }
    if let Ok(mut file) = options.open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn memory() -> (Option<u64>, Option<u64>) {
    #[cfg(windows)]
    unsafe {
        type Read = unsafe extern "system" fn(isize, *mut Counters, u32) -> i32;
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            size: u32,
            faults: u32,
            peak_ws: usize,
            rss: usize,
            page_peak: usize,
            page: usize,
            np_peak: usize,
            np: usize,
            pagefile: usize,
            peak_pagefile: usize,
        }
        let Ok(lib) = libloading::Library::new("kernel32.dll") else {
            return (None, None);
        };
        let Ok(read) = lib.get::<Read>(b"K32GetProcessMemoryInfo") else {
            return (None, None);
        };
        let size = std::mem::size_of::<Counters>() as u32;
        let mut mem = Counters {
            size,
            ..Counters::default()
        };
        if read(-1, &mut mem, size) != 0 {
            (Some(mem.rss as u64 / 1024), Some(mem.peak_ws as u64 / 1024))
        } else {
            (None, None)
        }
    }
    #[cfg(not(windows))]
    {
        let data = fs::read_to_string("/proc/self/status").unwrap_or_default();
        let field = |key: &str| {
            data.lines()
                .find_map(|line| line.strip_prefix(key))
                .and_then(|line| line.split_whitespace().next()?.parse().ok())
        };
        (field("VmRSS:"), field("VmHWM:"))
    }
}

pub fn available_memory() -> Option<u64> {
    fs::read_to_string("/proc/meminfo")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Settings, SortOrder};

    #[test]
    fn log_rotation_keeps_two_bounded_archives() {
        let mut nonce = [0; 8];
        getrandom::getrandom(&mut nonce).unwrap();
        let root =
            std::env::temp_dir().join(format!("uxphotos-rotate-{:x}", u64::from_ne_bytes(nonce)));
        assert!(private_directory(&root));
        let path = root.join("media.log");
        let line = "x".repeat(FILE_LIMIT as usize);
        for _ in 0..5 {
            append_log(&path, &line);
        }
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
        for file in [
            path.clone(),
            path.with_extension("log.1"),
            path.with_extension("log.2"),
        ] {
            assert_eq!(fs::metadata(&file).unwrap().len(), FILE_LIMIT);
            fs::remove_file(file).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn upgrade_recovers_valid_settings_and_preserves_the_existing_state_root() {
        let mut nonce = [0; 8];
        getrandom::getrandom(&mut nonce).unwrap();
        let root =
            std::env::temp_dir().join(format!("uxphotos-upgrade-{:x}", u64::from_ne_bytes(nonce)));
        let candidates = [root.join("first"), root.join("original")];
        assert!(private_directory(&candidates[0]));
        let path = candidates[1].join("settings.json");
        save_private(&path, br#"{"schema_version":2,"server":"https://nas.example.test/","username":"fixture","remember":true,"interval":17}"#).unwrap();
        save_private(&candidates[1].join("session.dat"), b"protected fixture").unwrap();
        assert_eq!(select_state(&candidates).as_ref(), Some(&candidates[1]));
        let mut settings = load_settings(&path);
        assert_eq!(settings.schema_version, 2);
        assert!(settings.remember && !settings.show_filenames && !settings.show_capture_dates);
        assert!(settings.sidebar == crate::model::SidebarMode::Expanded);
        for value in ["Auto", "Compact", "Expanded"] {
            let explicit: Settings =
                serde_json::from_value(serde_json::json!({"sidebar": value})).unwrap();
            assert_eq!(serde_json::to_value(explicit).unwrap()["sidebar"], value);
        }
        settings.validate();
        settings
            .sort_preferences
            .insert("a".repeat(64), SortOrder::NameDesc);
        save_settings(&path, &settings).unwrap();
        assert_eq!(
            load_settings(&path).sort_preferences,
            settings.sort_preferences
        );
        save_private(&path, b"incomplete settings").unwrap();
        let recovered = load_settings(&path);
        assert_eq!(recovered.interval, 17);
        assert!(recovered.remember);
        save_settings(&path, &recovered).unwrap();
        assert_eq!(
            fs::read(path.with_file_name("settings.recovery.json")).unwrap(),
            b"incomplete settings"
        );
        assert_eq!(
            fs::read(path.with_file_name("session.dat")).unwrap(),
            b"protected fixture"
        );
        let future = br#"{"schema_version":99}"#;
        save_private(&path, future).unwrap();
        assert!(save_settings(&path, &Settings::default()).is_err());
        assert_eq!(fs::read(&path).unwrap(), future);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_blank_primary_cannot_hide_or_overwrite_a_configured_backup() {
        let root =
            std::env::temp_dir().join(format!("uxphotos-blank-recovery-{}", std::process::id()));
        let path = root.join("settings.json");
        let backup = root.join("settings.previous.json");
        let approved = br#"{"schema_version":11,"server":"https://nas.example.test:7701/","username":"fixture","remember":false}"#;
        assert!(private_directory(&root));
        save_private(&path, br#"{"schema_version":11}"#).unwrap();
        save_private(&backup, approved).unwrap();
        assert_eq!(
            load_settings(&path).server,
            "https://nas.example.test:7701/"
        );
        assert!(save_settings(&path, &Settings::default()).is_err());
        let recovered = load_settings(&path);
        save_settings(&path, &recovered).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), approved);
        assert!(!load_settings(&path).remember);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn volatile_recovery_preserves_preferences_without_moving_credentials_or_pins() {
        let root = std::env::temp_dir().join(format!("uxphotos-volatile-{}", std::process::id()));
        let old = root.join("volatile");
        let new = root.join("persistent");
        save_private(&old.join("settings.json"),
            br#"{"schema_version":11,"server":"http://fixture.test:7700/","username":"fixture","remember":true}"#).unwrap();
        save_private(&old.join("session.dat"), b"fixture never to be imported").unwrap();
        save_private(&old.join("nas-trust.json"), b"temporary fixture").unwrap();
        save_private(
            &new.join("settings.json"),
            br#"{"schema_version":11,"interval":17}"#,
        )
        .unwrap();
        recover_preferences(&old, &new, &mut Vec::new(), "temporary");
        let settings = load_settings(&new.join("settings.json"));
        assert_eq!(settings.server, "http://fixture.test:7700/");
        assert_eq!(settings.username, "fixture");
        assert_eq!(settings.interval, 17);
        assert!(settings.remember);
        assert!(!new.join("session.dat").exists() && !new.join("nas-trust.json").exists());
        assert!(old.join("nas-trust.json").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn probes_private_storage_and_classifies_missing_parent_and_invalid_leaf() {
        let root = std::env::temp_dir().join(format!("uxphotos-capability-{}", std::process::id()));
        assert_eq!(
            probe_directory(&root.join("missing/state")).unwrap_err().0,
            "resolve-parent"
        );
        assert!(private_directory(&root));
        let candidate = root.join("state");
        probe_directory(&candidate).unwrap();
        assert!(fs::read_dir(&candidate).unwrap().next().is_none());
        fs::remove_dir(&candidate).unwrap();
        fs::write(&candidate, b"wrong type").unwrap();
        assert_eq!(
            probe_directory(&candidate).unwrap_err().0,
            "validate-directory-type"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn new_authentication_defaults_and_saved_choices_survive_reopening() {
        let fresh: Settings = serde_json::from_str(r#"{"schema_version":11}"#).unwrap();
        assert!(fresh.remember && fresh.trust_device);
        assert_eq!(fresh.sidebar, crate::model::SidebarMode::Expanded);
        let root = std::env::temp_dir().join(format!("uxphotos-auth-prefs-{}", std::process::id()));
        let path = root.join("settings.json");
        let mut settings = fresh;
        settings.remember = false;
        settings.trust_device = false;
        settings.sidebar = crate::model::SidebarMode::Compact;
        save_settings(&path, &settings).unwrap();
        let saved = load_settings(&path);
        assert!(!saved.remember && !saved.trust_device);
        assert_eq!(saved.sidebar, crate::model::SidebarMode::Compact);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn persistent_mount_classification_uses_the_most_specific_view() {
        let mountinfo = "1 0 0:1 / / rw - rootfs root rw\n2 1 4:3 / /media rw - ext4 block rw\n3 2 0:2 / /media/developer/temp rw - tmpfs tmp rw\n";
        assert!(!known_volatile_mount(
            Path::new("/media/developer/.app"),
            mountinfo
        ));
        assert!(known_volatile_mount(
            Path::new("/media/developer/temp/app"),
            mountinfo
        ));
        assert!(!known_volatile_mount(
            Path::new("/media/developer/tempdata/app"),
            mountinfo
        ));
        assert!(!known_volatile_mount(Path::new("/media/internal/app"), ""));
    }
}
