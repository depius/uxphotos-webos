//! Bounded app-to-DB8 protocol. LS2 activates the service without carrying stored values.
use serde::Deserialize;
use std::{
    ffi::CString,
    fs, io,
    io::{BufRead, BufReader, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const MAX_FRAME: u64 = 256 * 1024;
static CHANNEL: Mutex<()> = Mutex::new(());

unsafe extern "C" {
    fn ux_storage_open_executable_diagnostic(
        path: *const libc::c_char,
        operation: *mut *const libc::c_char,
    ) -> libc::c_int;
    fn ux_storage_open_peer(pid: libc::pid_t) -> libc::c_int;
    fn ux_storage_same_file(first: libc::c_int, second: libc::c_int) -> libc::c_int;
}

#[derive(Deserialize)]
struct Reply {
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    revision: Option<u64>,
    #[serde(default)]
    value: Option<String>,
    #[cfg(feature = "media-test")]
    #[serde(default)]
    stage: Option<String>,
    #[cfg(feature = "media-test")]
    #[serde(default)]
    fixture: bool,
}

pub struct Snapshot {
    pub revision: Option<u64>,
    pub value: Option<Zeroizing<String>>,
}

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

fn stage<T>(result: io::Result<T>, name: &'static str) -> io::Result<T> {
    result.map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("{name} {}", crate::runtime::error_code(&error)),
        )
    })
}

fn identity_fd(fd: libc::c_int) -> io::Result<fs::File> {
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { fs::File::from_raw_fd(fd) })
    }
}

fn protected_binary(path: &Path, role: &str) -> io::Result<fs::File> {
    let path =
        CString::new(path.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut operation = std::ptr::null();
    let fd = unsafe { ux_storage_open_executable_diagnostic(path.as_ptr(), &mut operation) };
    identity_fd(fd).map_err(|error| {
        let operation = unsafe { std::ffi::CStr::from_ptr(operation) }.to_string_lossy();
        io::Error::new(
            error.kind(),
            format!("{role} {operation} {}", crate::runtime::error_code(&error)),
        )
    })
}

fn executed_binary(pid: libc::pid_t) -> io::Result<fs::File> {
    identity_fd(unsafe { ux_storage_open_peer(pid) })
}

fn same_binary(first: &fs::File, second: &fs::File) -> bool {
    unsafe { ux_storage_same_file(first.as_raw_fd(), second.as_raw_fd()) == 1 }
}

fn app_path() -> io::Result<PathBuf> {
    let app = std::env::current_exe()?;
    if app.file_name().and_then(|name| name.to_str()) != Some("uxphotos.bin")
        || app
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            != Some(crate::runtime::APP_ID)
    {
        return Err(denied());
    }
    Ok(app)
}

fn relay_path() -> io::Result<PathBuf> {
    let app = app_path()?;
    protected_binary(&app, "application")?;
    Ok(app.with_file_name("uxphotos-storage-relay"))
}

pub fn packaged() -> bool {
    !cfg!(feature = "media-test") && app_path().is_ok()
}

pub fn installed() -> bool {
    !cfg!(feature = "media-test")
        && relay_path()
            .and_then(|path| protected_binary(&path, "helper"))
            .is_ok()
}

fn peer(stream: &UnixStream, expected: &fs::File, uid: u32) -> io::Result<()> {
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if result != 0
        || len as usize != std::mem::size_of::<libc::ucred>()
        || credentials.uid != uid
        || credentials.pid <= 0
    {
        return stage(Err(denied()), "helper kernel peer credentials");
    }
    let executable = stage(
        executed_binary(credentials.pid),
        "helper peer executable visibility",
    )?;
    if !same_binary(&executable, expected) {
        return stage(Err(denied()), "helper peer executable identity");
    }
    Ok(())
}

fn connect(directory: &Path, expected: &fs::File, uid: u32) -> io::Result<UnixStream> {
    let dir = stage(directory.symlink_metadata(), "socket directory lookup")?;
    if !dir.is_dir() || dir.uid() != uid || dir.mode() & 0o777 != 0o700 {
        return stage(Err(denied()), "socket directory ownership and mode");
    }
    let path = directory.join("socket");
    let socket = stage(path.symlink_metadata(), "socket lookup")?;
    if !socket.file_type().is_socket() || socket.uid() != uid || socket.mode() & 0o777 != 0o600 {
        return stage(Err(denied()), "socket ownership and mode");
    }
    let stream = stage(UnixStream::connect(path), "socket connect")?;
    peer(&stream, expected, uid)?;
    Ok(stream)
}

fn wake() -> io::Result<()> {
    let executable = ["/usr/bin/luna-send", "/bin/luna-send"]
        .into_iter()
        .find_map(|path| {
            let path = fs::canonicalize(path).ok()?;
            protected_binary(&path, "luna-send").ok().map(|_| path)
        })
        .ok_or(io::ErrorKind::NotFound)?;
    let uri = format!("luna://{}.storage/wake", crate::runtime::APP_ID);
    let mut child = Command::new(executable)
        .args(["-n", "1", "-w", "1200", uri.as_str(), "{}"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err(io::ErrorKind::ConnectionRefused.into());
            }
            let mut reply = Vec::new();
            let stdout = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
            if unsafe { libc::fcntl(stdout.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
                return Err(io::Error::last_os_error());
            }
            stdout.take(1025).read_to_end(&mut reply)?;
            if reply.len() <= 1024
                && serde_json::from_slice::<serde_json::Value>(&reply)
                    .ok()
                    .and_then(|value| value["returnValue"].as_bool())
                    == Some(true)
            {
                return Ok(());
            }
            return Err(io::ErrorKind::ConnectionRefused.into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(io::ErrorKind::TimedOut.into())
}

fn exchange(request: &impl serde::Serialize) -> io::Result<Reply> {
    let _guard = CHANNEL.lock().map_err(|_| io::ErrorKind::Other)?;
    let uid = unsafe { libc::geteuid() };
    if uid == 0 || uid != unsafe { libc::getuid() } {
        return stage(Err(denied()), "application real and effective UID");
    }
    let app = stage(app_path(), "installed application identity")?;
    let expected_app = protected_binary(&app, "application")?;
    let running_app = stage(
        executed_binary(unsafe { libc::getpid() }),
        "running application executable",
    )?;
    if !same_binary(&expected_app, &running_app) {
        return stage(Err(denied()), "running application executable identity");
    }
    let expected = protected_binary(&app.with_file_name("uxphotos-storage-relay"), "helper")?;
    let namespace = if cfg!(feature = "media-test") {
        "fixture"
    } else {
        "store"
    };
    let directory = PathBuf::from(format!("/tmp/uxphotos-{namespace}-{uid}"));
    let mut stream = match connect(&directory, &expected, uid) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            stage(wake(), "Luna helper activation")?;
            let deadline = Instant::now() + Duration::from_millis(1100);
            loop {
                match connect(&directory, &expected, uid) {
                    Ok(stream) => break stream,
                    Err(error)
                        if Instant::now() < deadline
                            && matches!(
                                error.kind(),
                                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                            ) =>
                    {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        Err(error) => return Err(error),
    };
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.set_read_timeout(Some(Duration::from_secs(6)))?;
    let request =
        Zeroizing::new(serde_json::to_vec(request).map_err(|_| io::ErrorKind::InvalidInput)?);
    if request.len() as u64 + 1 > MAX_FRAME {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    stage(stream.write_all(&request), "private request write")?;
    stage(stream.write_all(b"\n"), "private request terminator")?;
    let mut wire = Zeroizing::new(Vec::new());
    stage(
        BufReader::new(stream)
            .take(MAX_FRAME)
            .read_until(b'\n', &mut wire),
        "private response read",
    )?;
    if !wire.ends_with(b"\n") {
        return stage(
            Err(io::ErrorKind::UnexpectedEof.into()),
            "private response ended without a frame",
        );
    }
    let reply: Reply = serde_json::from_slice(&wire).map_err(|_| io::ErrorKind::InvalidData)?;
    if !reply.ok {
        return stage(
            Err(match reply.error.as_deref() {
                Some("invalid") => io::ErrorKind::InvalidData,
                Some("permission") => io::ErrorKind::PermissionDenied,
                Some("conflict") => io::ErrorKind::Interrupted,
                _ => io::ErrorKind::NotConnected,
            }
            .into()),
            "helper authorization or DB8 operation",
        );
    }
    Ok(reply)
}

#[cfg(feature = "media-test")]
pub fn probe() -> io::Result<String> {
    let reply = exchange(&serde_json::json!({"op":"probe"}))?;
    if reply.fixture != cfg!(feature = "media-test") {
        return Err(denied());
    }
    reply.stage.ok_or(io::ErrorKind::InvalidData.into())
}

#[cfg(feature = "media-test")]
pub fn backing_access() {
    use std::os::unix::fs::OpenOptionsExt;
    let namespace = fs::read_link("/proc/self/ns/mnt").map_or_else(
        |error| crate::runtime::error_code(&error),
        |link| link.display().to_string(),
    );
    if let Ok(temp) = fs::symlink_metadata("/tmp") {
        println!(
            "Native temporary directory device={} inode={} uid={} mode={:o}",
            temp.dev(),
            temp.ino(),
            temp.uid(),
            temp.mode() & 0o7777
        );
    }
    let directory = Path::new("/var/db/main");
    let mut files = Vec::new();
    let visibility = match fs::read_dir(directory) {
        Ok(entries) => {
            files.extend(
                entries
                    .filter_map(Result::ok)
                    .filter_map(|entry| {
                        let name = entry.file_name();
                        let name = name.to_str()?;
                        let manifest = name.strip_prefix("MANIFEST-");
                        let data = name.rsplit_once('.').and_then(|(number, suffix)| {
                            matches!(suffix, "ldb" | "sst" | "log").then_some(number)
                        });
                        manifest
                            .or(data)
                            .is_some_and(|number| {
                                !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
                            })
                            .then(|| entry.path())
                    })
                    .take(64),
            );
            "visible".into()
        }
        Err(error) => crate::runtime::error_code(&error),
    };
    let read_open = |path: &Path| {
        let result = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .and_then(|file| {
                if file.metadata()?.is_file() {
                    Ok(())
                } else {
                    Err(io::ErrorKind::InvalidData.into())
                }
            });
        result.map_or_else(
            |error| crate::runtime::error_code(&error),
            |()| "allowed".into(),
        )
    };
    let mut outcomes = std::collections::BTreeMap::new();
    for path in files {
        *outcomes.entry(read_open(&path)).or_insert(0) += 1;
    }
    println!(
        "Native backing access {} mount={} directory={} lock-read-open={} data-read-open={:?}",
        crate::runtime::identity(),
        namespace,
        visibility,
        read_open(&directory.join("LOCK")),
        outcomes
    );
}

#[cfg(feature = "media-test")]
pub fn probe_authority() -> io::Result<()> {
    const VALUE: &str = "synthetic-storage-relay-trust";
    let before = read("trust")?;
    if before.value.as_deref().is_some_and(|value| value != VALUE) {
        return Err(denied());
    }
    let revision = replace("trust", before.revision, Some(VALUE))?;
    let deleted = replace("trust", Some(revision), None)?;
    let after = read("trust")?;
    if after.revision != Some(deleted) || after.value.is_some() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub fn read(slot: &str) -> io::Result<Snapshot> {
    let reply = exchange(&serde_json::json!({"op":"read", "slot":slot}))?;
    if reply.revision.is_none() && reply.value.is_some() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Snapshot {
        revision: reply.revision,
        value: reply.value.map(Zeroizing::new),
    })
}

pub fn replace(slot: &str, expected: Option<u64>, value: Option<&str>) -> io::Result<u64> {
    #[derive(serde::Serialize)]
    struct WriteRecord<'a> {
        op: &'static str,
        slot: &'a str,
        expected: Option<u64>,
        value: Option<&'a str>,
    }
    let reply = exchange(&WriteRecord {
        op: "replace",
        slot,
        expected,
        value,
    })?;
    reply
        .revision
        .filter(|rev| *rev > expected.unwrap_or(0))
        .ok_or(io::ErrorKind::InvalidData.into())
}
