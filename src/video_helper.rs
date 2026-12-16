//! Hosts all firmware media calls in a separate native process.
use crate::{
    runtime,
    synology::Error,
    video::{Command, Signal},
};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    os::{fd::FromRawFd, unix::process::ExitStatusExt},
    process::{Child, Command as Process, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, OnceLock, TryLockError,
    },
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(40);
static MEDIA_GATE: Mutex<()> = Mutex::new(());
static EVENTS: OnceLock<Mutex<File>> = OnceLock::new();

#[derive(Default)]
struct Protocol {
    stage: String,
    ready: bool,
    completed: bool,
    stopped: bool,
}

fn exit_outcome(
    code: Option<i32>,
    signal: Option<i32>,
    protocol: &Protocol,
    stopping: bool,
) -> Result<(), Error> {
    match (code, signal) {
        (Some(0), None)
            if (stopping && protocol.stopped) || (protocol.ready && protocol.completed) =>
        {
            Ok(())
        }
        (Some(0), None)
            if protocol.stage.contains("constructor")
                || protocol.stage.contains("operator new") =>
        {
            Err(Error::VideoInitialization)
        }
        (Some(0), None) => Err(Error::VideoExit),
        (Some(20), None) => Err(Error::Unsupported),
        (Some(21), None) => Err(Error::Invalid),
        (Some(22), None) => Err(Error::Network),
        (Some(23), None) => Err(Error::VideoInitialization),
        (Some(24), None) => Err(Error::VideoTimeout),
        (Some(27), None) => Err(Error::VideoLoadTimeout),
        (Some(28), None) => Err(Error::VideoFeedTimeout),
        (Some(29), None) => Err(Error::MediaContainer),
        (Some(30), None) => Err(Error::VideoProfile),
        (Some(31), None) => Err(Error::MediaIdUnavailable),
        (Some(32), None) => Err(Error::MediaIdRegistration),
        (Some(33), None) => Err(Error::VideoWindowConfiguration),
        (Some(34), None) => Err(Error::PresentationTimeout),
        (Some(35), None) => Err(Error::MediaFragmented),
        (Some(36), None) => Err(Error::MediaSampleDescription),
        (Some(38), None) => Err(Error::NativeVideoCodec),
        _ => Err(Error::VideoBackend),
    }
}

struct Player(Child);
impl Drop for Player {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn read_line(reader: &mut impl BufRead, line: &mut String) -> io::Result<bool> {
    line.clear();
    let n = reader.take(1024).read_line(line)?;
    if n != 0 && !line.ends_with('\n') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(n != 0)
}

pub fn parent(
    uri: &str,
    dimensions: Option<(u32, u32)>,
    commands: mpsc::Receiver<Command>,
    signals: &mpsc::SyncSender<Signal>,
    active: &AtomicBool,
) -> Result<(), Error> {
    let _guard = loop {
        if !active.load(Ordering::Acquire) {
            return Ok(());
        }
        match MEDIA_GATE.try_lock() {
            Ok(guard) => break guard,
            Err(TryLockError::WouldBlock) => std::thread::sleep(POLL),
            Err(TryLockError::Poisoned(_)) => return Err(Error::VideoBackend),
        }
    };
    let exe = std::env::current_exe()
        .map_err(|error| launch_error("Resolving helper executable", error))?;
    runtime::log("video", "Spawning isolated media helper");
    let mut player = Player(
        Process::new(exe)
            .arg("--video-helper")
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| launch_error("Executing helper", error))?,
    );
    runtime::log(
        "video",
        &format!("Native media helper spawned pid={}", player.0.id()),
    );
    let mut input = player.0.stdin.take().ok_or(Error::VideoBackend)?;
    let output = player.0.stdout.take().ok_or(Error::VideoBackend)?;
    let mut stderr = player.0.stderr.take().ok_or(Error::VideoBackend)?;
    let _stderr = std::thread::Builder::new()
        .name("uxphotos-media-stderr".into())
        .spawn(move || {
            let count = io::copy(&mut stderr, &mut io::sink()).unwrap_or(0);
            if count != 0 {
                runtime::log("video", &format!("Firmware stderr bytes={count}"));
            }
        })
        .map_err(|_| Error::VideoBackend)?;
    let (width, height) = dimensions.unwrap_or_default();
    writeln!(input, "{uri}\n{width} {height}")
        .map_err(|error| launch_error("Sending helper request", error))?;
    let (send, receive) = mpsc::sync_channel(24);
    let transcript = Arc::new(Mutex::new(Protocol::default()));
    let observed = transcript.clone();
    let reader = std::thread::Builder::new()
        .name("uxphotos-media-events".into())
        .spawn(move || {
            let mut reader = BufReader::new(output);
            let mut line = String::new();
            while matches!(read_line(&mut reader, &mut line), Ok(true)) {
                let Some(value) = line.trim_end().strip_prefix("UXVIDEO ") else {
                    continue;
                };
                if let Some(stage) = value.strip_prefix("stage ") {
                    if stage.len() < 120
                        && stage
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b" -_./".contains(&byte))
                    {
                        runtime::log("starfish", stage);
                        runtime::media_stage(stage);
                        observed.lock().unwrap().stage = stage.to_owned();
                    }
                    continue;
                }
                let signal = match value {
                    "ready" | "ready-orientation-unsupported" => {
                        observed.lock().unwrap().ready = true;
                        Some(Signal::Ready {
                            orientation_unsupported: value == "ready-orientation-unsupported",
                        })
                    }
                    "ended" => Some(Signal::Ended),
                    "video-only" => Some(Signal::VideoOnly),
                    "buffering" => Some(Signal::Buffering(true)),
                    "buffered" => Some(Signal::Buffering(false)),
                    line if line.starts_with("orientation ") => {
                        line[12..].parse().ok().map(Signal::Orientation)
                    }
                    value if value.starts_with("performance ") => {
                        serde_json::from_str(&value["performance ".len()..])
                            .ok()
                            .map(Signal::Performance)
                    }
                    "complete" => {
                        observed.lock().unwrap().completed = true;
                        None
                    }
                    "stopped" => {
                        observed.lock().unwrap().stopped = true;
                        None
                    }
                    _ => value
                        .strip_prefix("position ")
                        .and_then(|n| n.parse().ok())
                        .map(Signal::Position)
                        .or_else(|| {
                            value
                                .strip_prefix("duration ")
                                .and_then(|n| n.parse().ok())
                                .map(Signal::Duration)
                        }),
                };
                if let Some(signal) = signal {
                    let _ = send.try_send(signal);
                }
            }
        })
        .map_err(|_| Error::VideoBackend)?;
    let mut stopping = None;
    let startup = Instant::now() + Duration::from_secs(25);
    let mut result = Err(Error::VideoBackend);
    let mut exited = None;
    loop {
        while let Ok(signal) = receive.try_recv() {
            let _ = signals.try_send(signal);
        }
        if let Some(status) = player.0.try_wait().map_err(|_| Error::VideoBackend)? {
            if let Some(number) = status.signal() {
                runtime::log(
                    "crash",
                    &format!("Native media helper terminated by signal {number}"),
                );
            } else {
                runtime::log(
                    "video",
                    &format!("Native media helper exit code {:?}", status.code()),
                );
            }
            exited = Some(status);
            break;
        }
        if !active.load(Ordering::Acquire) && stopping.is_none() {
            let _ = writeln!(input, "quit");
            stopping = Some(Instant::now() + Duration::from_secs(2));
        }
        if let Some(until) = stopping {
            if Instant::now() >= until {
                runtime::log("video", "Stopped an unresponsive media helper");
                result = Ok(());
                break;
            }
            std::thread::sleep(POLL);
            continue;
        }
        if Instant::now() >= startup && !transcript.lock().unwrap().ready {
            runtime::log("video", "Media helper startup deadline expired");
            result = Err(Error::VideoTimeout);
            break;
        }
        let command = match commands.recv_timeout(POLL) {
            Ok(Command::Play) => {
                transcript.lock().unwrap().completed = false;
                writeln!(input, "play")
            }
            Ok(Command::Pause) => writeln!(input, "pause"),
            Ok(Command::Seek(ms)) => writeln!(input, "seek {ms}"),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                active.store(false, Ordering::Release);
                continue;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        };
        if command.is_err() {
            break;
        }
    }
    drop(player);
    let _ = reader.join();
    let _ = _stderr.join();
    if let Some(status) = exited {
        let transcript = transcript.lock().unwrap();
        result = exit_outcome(
            status.code(),
            status.signal(),
            &transcript,
            stopping.is_some(),
        );
        runtime::log(
            "video",
            &format!(
                "Helper protocol ready={} stopped={} complete={} last_stage={} outcome={:?}",
                transcript.ready,
                transcript.stopped,
                transcript.completed,
                transcript.stage,
                result.as_ref().err()
            ),
        );
        if let Err(error) = &result {
            runtime::journal(&format!(
                "Media fault code={:?} signal={:?} stage={} outcome={error:?} available_kib={:?}",
                status.code(),
                status.signal(),
                transcript.stage,
                runtime::available_memory()
            ));
        }
    } else if let Err(error) = result {
        runtime::journal(&format!("Media supervision ended with {error:?}"));
    }
    while let Ok(signal) = receive.try_recv() {
        let _ = signals.try_send(signal);
    }
    result
}

fn launch_error(stage: &str, error: io::Error) -> Error {
    runtime::log(
        "video",
        &format!(
            "{stage} failed with {:?} errno={:?}",
            error.kind(),
            error.raw_os_error()
        ),
    );
    Error::VideoBackend
}

pub fn stage(message: &str) {
    if EVENTS.get().is_none() {
        runtime::log("starfish", message);
        runtime::media_stage(message);
        if message.starts_with("Entering") || message.contains("quarantined") {
            runtime::journal(message);
        }
        return;
    }
    emit(format_args!("stage {message}"));
}

fn emit(message: std::fmt::Arguments<'_>) {
    let Some(events) = EVENTS.get() else {
        return;
    };
    let mut out = events.lock().unwrap();
    let _ = writeln!(out, "UXVIDEO {message}");
    let _ = out.flush();
}

fn separate_events() -> bool {
    unsafe extern "C" {
        fn fcntl(fd: i32, command: i32, ...) -> i32;
        fn dup2(from: i32, to: i32) -> i32;
    }
    // Preserve the supervisor pipe separately from all native stdout/stderr.
    let fd = unsafe { fcntl(1, 1030, 3) }; // F_DUPFD_CLOEXEC
    if fd < 0 {
        return false;
    }
    let file = unsafe { File::from_raw_fd(fd) };
    (unsafe { dup2(2, 1) == 1 }) && EVENTS.set(Mutex::new(file)).is_ok()
}

pub fn child() -> u8 {
    unsafe extern "C" {
        fn prctl(option: i32, ...) -> i32;
        fn getppid() -> u32;
    }
    let parent = std::env::args().nth(2).and_then(|n| n.parse::<u32>().ok());
    if unsafe { prctl(1, 9usize, 0usize, 0usize, 0usize) != 0 || Some(getppid()) != parent } {
        return 125;
    }
    let mut input = BufReader::new(io::stdin());
    let mut uri = String::new();
    let mut size = String::new();
    if !matches!(read_line(&mut input, &mut uri), Ok(true))
        || !matches!(read_line(&mut input, &mut size), Ok(true))
    {
        return 125;
    }
    let Ok(url) = url::Url::parse(uri.trim_end()) else {
        return 125;
    };
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || url.port().is_none()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return 125;
    }
    if !separate_events() {
        return 125;
    }
    stage("Native media helper started");
    unsafe extern "C" {
        fn geteuid() -> u32;
        fn getegid() -> u32;
    }
    stage(&format!(
        "Media helper pid {} parent {} uid {} gid {} APPID {} Wayland runtime {}",
        std::process::id(),
        parent.unwrap(),
        unsafe { geteuid() },
        unsafe { getegid() },
        std::env::var_os("APPID").is_some(),
        std::env::var_os("XDG_RUNTIME_DIR").is_some()
    ));
    let active = Arc::new(AtomicBool::new(true));
    let control = active.clone();
    let stopping = Arc::new(AtomicBool::new(false));
    let stop_command = stopping.clone();
    let (send, commands) = mpsc::sync_channel(12);
    std::thread::spawn(move || {
        let mut line = String::new();
        while matches!(read_line(&mut input, &mut line), Ok(true)) {
            let command = match line.trim_end() {
                "play" => Some(Command::Play),
                "pause" => Some(Command::Pause),
                "quit" => {
                    stop_command.store(true, Ordering::Release);
                    break;
                }
                text => text
                    .strip_prefix("seek ")
                    .and_then(|n| n.parse().ok())
                    .map(Command::Seek),
            };
            if let Some(command) = command {
                let _ = send.try_send(command);
            }
        }
        control.store(false, Ordering::Release);
    });
    let (signals, receive) = mpsc::sync_channel(18);
    let output = std::thread::spawn(move || {
        while let Ok(signal) = receive.recv() {
            match signal {
                Signal::Ready {
                    orientation_unsupported,
                } => emit(format_args!(
                    "{}",
                    if orientation_unsupported {
                        "ready-orientation-unsupported"
                    } else {
                        "ready"
                    }
                )),
                Signal::VideoOnly => emit(format_args!("video-only")),
                Signal::Buffering(true) => emit(format_args!("buffering")),
                Signal::Buffering(false) => emit(format_args!("buffered")),
                Signal::Performance(metrics) => {
                    if let Ok(line) = serde_json::to_string(&metrics) {
                        emit(format_args!("performance {line}"));
                    }
                }
                Signal::Position(ms) => emit(format_args!("position {ms}")),
                Signal::Duration(ms) => emit(format_args!("duration {ms}")),
                Signal::Orientation(transform) => emit(format_args!("orientation {transform}")),
                Signal::Ended => {
                    emit(format_args!("ended"));
                    emit(format_args!("complete"));
                }
                Signal::Failed(_) | Signal::Software | Signal::Raster(_) => {}
            }
        }
    });
    let result = crate::starfish::run(url.as_str(), &commands, &signals, &active, false, true);
    if let Err(error) = result {
        stage(&format!("Playback failed {error:?}"));
    }
    drop(signals);
    let _ = output.join();
    match result {
        Ok(()) if stopping.load(Ordering::Acquire) => {
            emit(format_args!("stopped"));
            0
        }
        Ok(()) => 25,
        Err(Error::Unsupported) => 20,
        Err(Error::Invalid) => 21,
        Err(Error::Network) => 22,
        Err(Error::VideoInitialization) => 23,
        Err(Error::VideoTimeout) => 24,
        Err(Error::VideoLoadTimeout) => 27,
        Err(Error::VideoFeedTimeout) => 28,
        Err(Error::MediaContainer) => 29,
        Err(Error::VideoProfile) => 30,
        Err(Error::MediaIdUnavailable) => 31,
        Err(Error::MediaIdRegistration) => 32,
        Err(Error::VideoWindowConfiguration) => 33,
        Err(Error::PresentationTimeout) => 34,
        Err(Error::MediaFragmented) => 35,
        Err(Error::MediaSampleDescription) => 36,
        Err(Error::NativeVideoCodec) => 38,
        Err(_) => 26,
    }
}
