//! Owner-only recovery of native webOS state.
use std::{
    ffi::{CStr, CString},
    fs::{self, File, Metadata},
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Component, Path, PathBuf},
    sync::OnceLock,
};

static ROOT: OnceLock<Selected> = OnceLock::new();

struct Selected {
    directory: File,
    original: PathBuf,
    anchor: PathBuf,
}

pub fn proc_path(file: &File) -> PathBuf {
    Path::new("/proc/self/fd").join(file.as_raw_fd().to_string())
}

pub fn select(original: PathBuf, directory: File) -> io::Result<PathBuf> {
    let anchor = proc_path(&directory);
    if !same_inode(&directory.metadata()?, &fs::metadata(&anchor)?) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let result = anchor.clone();
    ROOT.set(Selected {
        directory,
        original,
        anchor,
    })
    .map_err(|_| io::ErrorKind::AlreadyExists)?;
    Ok(result)
}

pub fn is_root(path: &Path) -> bool {
    ROOT.get().is_some_and(|root| {
        path == root.anchor
            && root
                .directory
                .metadata()
                .is_ok_and(|m| owner(&m) && m.mode() & 0o7777 == 0o700)
    })
}

pub fn logical_path(path: &Path) -> Option<PathBuf> {
    let root = ROOT.get()?;
    Some(root.original.join(path.strip_prefix(&root.anchor).ok()?))
}

pub fn set_umask() {
    unsafe { libc::umask(0o077) };
}

fn open_at(parent: &File, name: &CStr, flags: i32) -> io::Result<File> {
    let handle = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if handle < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(handle) })
}

fn same_inode(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

fn owner(metadata: &Metadata) -> bool {
    metadata.uid() == unsafe { libc::geteuid() } && metadata.gid() == unsafe { libc::getegid() }
}

fn narrow(file: &File, metadata: &Metadata, desired: u32) -> io::Result<bool> {
    if metadata.mode() & 0o7777 == desired {
        return Ok(false);
    }
    // O_PATH validates the inode without opening device files or following symlinks.
    let link = CString::new(proc_path(file).as_os_str().as_bytes())?;
    if unsafe { libc::chmod(link.as_ptr(), desired) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if file.metadata()?.mode() & 0o7777 != desired {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(true)
}

#[derive(Default)]
pub struct Repair {
    pub original_mode: u32,
    pub modes: usize,
    pub retired: usize,
    pub isolated: usize,
}

pub fn recover(path: &Path) -> Result<(File, Repair), (&'static str, io::Error)> {
    if unsafe { libc::geteuid() } == 0 {
        return Err((
            "validate-unprivileged-identity",
            io::ErrorKind::PermissionDenied.into(),
        ));
    }
    let mut parent = File::open("/").map_err(|e| ("open-root", e))?;
    let mut parts = path.components().peekable();
    if parts.next() != Some(Component::RootDir) {
        return Err(("validate-path", io::ErrorKind::InvalidInput.into()));
    }
    while let Some(Component::Normal(part)) = parts.next() {
        let name = CString::new(part.as_bytes()).map_err(|e| ("validate-path", e.into()))?;
        if parts.peek().is_some() {
            parent = open_at(&parent, &name, libc::O_RDONLY | libc::O_DIRECTORY)
                .map_err(|e| ("open-parent", e))?;
            continue;
        }
        let open = || open_at(&parent, &name, libc::O_PATH | libc::O_DIRECTORY);
        let directory = match open() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
                    let error = io::Error::last_os_error();
                    if error.kind() != io::ErrorKind::AlreadyExists {
                        return Err(("mkdir", error));
                    }
                }
                open()
            }
            outcome => outcome,
        }
        .map_err(|e| ("open-app-directory", e))?;
        let metadata = directory.metadata().map_err(|e| ("inspect-directory", e))?;
        if !owner(&metadata) {
            return Err(("validate-owner", io::ErrorKind::PermissionDenied.into()));
        }
        let modes = narrow(&directory, &metadata, 0o700).map_err(|e| ("repair-directory", e))?;
        let mut report = Repair {
            original_mode: metadata.mode() & 0o7777,
            modes: usize::from(modes),
            ..Repair::default()
        };
        repair_children(&directory, "", metadata.dev(), &mut report)
            .map_err(|e| ("repair-contents", e))?;
        let ready = File::open(proc_path(&directory)).map_err(|e| ("open-private-directory", e))?;
        if !same_inode(
            &metadata,
            &ready
                .metadata()
                .map_err(|e| ("inspect-private-directory", e))?,
        ) {
            return Err(("verify-directory", io::ErrorKind::PermissionDenied.into()));
        }
        return Ok((ready, report));
    }
    Err(("validate-path", io::ErrorKind::InvalidInput.into()))
}

fn classify(parent: &str, name: &str) -> Option<bool> {
    let hash = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    match parent {
        "" if matches!(name, "logs" | "thumbnails" | "map-tiles") => Some(true),
        "map-tiles" if name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Some(true)
        }
        "tiles" if name.ends_with(".tile") => Some(false),
        "thumbnails" if hash(name) => Some(false),
        "logs" if is_log(name) => Some(false),
        "" if is_log(name)
            || matches!(
                name,
                "settings.json"
                    | "settings.previous.json"
                    | "settings.recovery.json"
                    | "nas-trust.json"
                    | "nas-ca.pem"
                    | "map-provider.json"
                    | "startup.pending"
                    | "shutdown.pending"
                    | "startup-journal.log"
                    | "uhd.pending"
                    | "pairing.json"
                    | "pairing-cert.pem"
                    | "pairing-key.pem"
            )
            || name
                .strip_prefix("index-")
                .and_then(|part| part.split_once('.'))
                .is_some_and(|(key, suffix)| {
                    hash(key)
                        && matches!(
                            suffix,
                            "sqlite3" | "sqlite3-wal" | "sqlite3-shm" | "imported" | "damaged"
                        )
                }) =>
        {
            Some(false)
        }
        _ => None,
    }
}

fn is_log(name: &str) -> bool {
    matches!(
        name,
        "uxphotos.log"
            | "uxphotos.log.1"
            | "uxphotos.log.2"
            | "media.log"
            | "media.log.1"
            | "media.log.2"
    )
}

fn repair_children(
    directory: &File,
    level: &str,
    device: u64,
    report: &mut Repair,
) -> io::Result<()> {
    let before = (report.modes, report.retired, report.isolated);
    for entry in fs::read_dir(proc_path(directory))? {
        let filename = entry?.file_name();
        let Some(name) = filename.to_str() else {
            continue;
        };
        let id = CString::new(filename.as_bytes())?;
        if level.is_empty() && matches!(name, "login.key" | "session.dat") {
            if unsafe { libc::unlinkat(directory.as_raw_fd(), id.as_ptr(), 0) } == 0 {
                report.retired += 1;
            } else {
                isolate(directory, &id)?;
                report.isolated += 1;
            }
            continue;
        }
        let Some(is_directory) = classify(level, name) else {
            continue;
        };
        let object = open_at(directory, &id, libc::O_PATH)?;
        let metadata = object.metadata()?;
        let valid_type = if is_directory {
            metadata.is_dir()
        } else {
            metadata.is_file() && metadata.nlink() == 1
        };
        if !valid_type || !owner(&metadata) || metadata.dev() != device {
            // Presence of a legacy map-provider override keeps native maps offline.
            if level.is_empty() && name == "map-provider.json" {
                continue;
            }
            isolate(directory, &id)?;
            report.isolated += 1;
            continue;
        }
        if narrow(&object, &metadata, if is_directory { 0o700 } else { 0o600 })? {
            report.modes += 1;
        }
        if is_directory {
            repair_children(
                &object,
                if level.is_empty() { name } else { "tiles" },
                device,
                report,
            )?;
        }
    }
    if before != (report.modes, report.retired, report.isolated) {
        File::open(proc_path(directory))?.sync_all()?;
    }
    Ok(())
}

fn isolate(directory: &File, name: &CStr) -> io::Result<()> {
    let mut nonce = [0; 8];
    getrandom::getrandom(&mut nonce).map_err(|_| io::ErrorKind::Other)?;
    let isolated = CString::new(format!(".rejected-{:016x}", u64::from_ne_bytes(nonce))).unwrap();
    let fd = directory.as_raw_fd();
    if unsafe { libc::renameat(fd, name.as_ptr(), fd, isolated.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// Keep the kernel's open-directory reference in SQLite filenames. The stock Unix VFS
// resolves /proc/self/fd back to the replaceable developer-mount pathname.
pub fn sqlite_vfs() -> Option<&'static str> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    REGISTERED
        .get_or_init(|| unsafe {
            use rusqlite::ffi;
            let native = ffi::sqlite3_vfs_find(std::ptr::null());
            if native.is_null() || (*native).xFullPathname.is_none() {
                return false;
            }
            ORIGINAL_PATHNAME.set((*native).xFullPathname.unwrap()).ok();
            let copy = Box::into_raw(Box::new(std::ptr::read(native)));
            (*copy).zName = c"uxphotos-state".as_ptr();
            (*copy).pNext = std::ptr::null_mut();
            (*copy).xFullPathname = Some(sqlite_full_pathname);
            ffi::sqlite3_vfs_register(copy, 0) == ffi::SQLITE_OK
        })
        .then_some("uxphotos-state")
}

type FullPath = unsafe extern "C" fn(
    *mut rusqlite::ffi::sqlite3_vfs,
    *const libc::c_char,
    libc::c_int,
    *mut libc::c_char,
) -> libc::c_int;

static ORIGINAL_PATHNAME: OnceLock<FullPath> = OnceLock::new();

unsafe extern "C" fn sqlite_full_pathname(
    vfs: *mut rusqlite::ffi::sqlite3_vfs,
    input: *const libc::c_char,
    limit: libc::c_int,
    output: *mut libc::c_char,
) -> libc::c_int {
    use rusqlite::ffi;
    let name = CStr::from_ptr(input);
    let file = Path::new(std::ffi::OsStr::from_bytes(name.to_bytes()));
    if logical_path(file).is_none() {
        return ORIGINAL_PATHNAME.get().unwrap()(vfs, input, limit, output);
    }
    let bytes = name.to_bytes_with_nul();
    if limit <= 0
        || bytes.len() > limit as usize
        || file.components().any(|c| c == Component::ParentDir)
    {
        return ffi::SQLITE_CANTOPEN;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), output.cast(), bytes.len());
    ffi::SQLITE_OK
}

#[cfg(all(feature = "engineering", target_arch = "arm"))]
pub fn reboot_fixture(scratch: &Path) -> Result<(), Box<dyn std::error::Error>> {
    use rusqlite::{Connection, OpenFlags};
    use std::os::unix::fs::{symlink, PermissionsExt};
    let path = scratch.join("reboot");
    let settings = path.join("settings.json");
    let metadata = format!("index-{}.sqlite3", "a".repeat(64));
    let thumb = "b".repeat(64);
    let database = Connection::open(path.join(&metadata))?;
    database.execute_batch(
        "PRAGMA journal_mode=WAL; CREATE TABLE items (id); INSERT INTO items VALUES (42);",
    )?;
    fs::write(&settings, br#"{"schema_version":11,"server":"https://nas.example.test:7701/","username":"fixture","remember":false,"sidebar":"Compact"}"#)?;
    for (name, data) in [
        ("nas-trust.json", "obsolete pin"),
        ("login.key", "retired key"),
        ("session.dat", "retired credentials"),
        ("logs/uxphotos.log", "previous boot log"),
    ] {
        fs::write(path.join(name), data)?;
        fs::set_permissions(path.join(name), fs::Permissions::from_mode(0o777))?;
    }
    fs::write(path.join("thumbnails").join(&thumb), b"cached image")?;
    let outside = scratch.join("outside");
    fs::write(&outside, b"outside")?;
    let mode = fs::metadata(&outside)?.mode();
    symlink(&outside, path.join("settings.previous.json"))?;
    fs::hard_link(&outside, path.join("settings.recovery.json"))?;
    for target in [
        settings,
        path.join(&metadata),
        path.join(format!("{metadata}-wal")),
        path.join(format!("{metadata}-shm")),
        path.join("logs"),
        path.join("thumbnails"),
        path.join("thumbnails").join(&thumb),
        path.clone(),
    ] {
        fs::set_permissions(&target, fs::Permissions::from_mode(0o777))?;
    }
    let (directory, report) =
        recover(&path).map_err(|(operation, error)| format!("{operation}: {error}"))?;
    let anchor = select(path.clone(), directory)?;
    assert_eq!(report.original_mode, 0o777);
    assert_eq!(report.retired, 2);
    assert_eq!(report.isolated, 3); // Symlink, hard link and differently owned file.
    assert!(report.modes >= 8);
    assert!(!anchor.join("session.dat").exists() && !anchor.join("login.key").exists());
    assert!(!anchor.join("settings.previous.json").exists());
    assert!(!anchor.join("settings.recovery.json").exists());
    assert_eq!(fs::metadata(&outside)?.mode(), mode);
    assert_eq!(fs::read(&outside)?, b"outside");
    assert_eq!(fs::metadata(anchor.join(&metadata))?.mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(anchor.join("logs"))?.mode() & 0o777, 0o700);
    assert_eq!(
        fs::read(anchor.join("thumbnails").join(&thumb))?,
        b"cached image"
    );
    assert_eq!(
        fs::read(anchor.join("logs/uxphotos.log"))?,
        b"previous boot log"
    );
    let config = crate::runtime::load_settings(&anchor.join("settings.json"));
    assert_eq!(config.server, "https://nas.example.test:7701/");
    assert!(
        !config.remember
            && config.trust_device
            && config.sidebar == crate::model::SidebarMode::Compact
    );
    crate::runtime::save_settings(&anchor.join("settings.json"), &config)?;
    crate::runtime::interrupted_settings_fixture(&anchor.join("settings.json"))?;
    drop(database);
    fs::rename(&path, scratch.join("moved"))?;
    symlink(&outside, &path)?;
    let db = Connection::open_with_flags_and_vfs(
        anchor.join(&metadata),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        sqlite_vfs().ok_or("state VFS unavailable")?,
    )?;
    assert_eq!(
        db.query_row("SELECT id FROM items", [], |row| row.get::<_, i32>(0))?,
        42
    );
    db.execute("INSERT INTO items VALUES (43)", [])?;
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM items", [], |row| row.get::<_, i32>(0))?,
        2
    );
    assert!(crate::session::Store::new(&anchor.join("settings.json")).is_none());
    println!("Reboot normalization fixture recovered state, retired credentials and retained anchored SQLite");
    Ok(())
}
