use crate::{
    geometry::Rect,
    paint::Painter,
    sdl::{self, Event, Key},
    video::Command,
};
use std::path::{Path, PathBuf};

const MODES: [&str; 14] = [
    "H.264 elementary stream · video only",
    "H.264 elementary stream · PCM tone",
    "H.264 MP4 · production demux",
    "H.264 MP4 · loopback HTTP streaming",
    "Xvid AVI · portrait, MP3",
    "Motion JPEG AVI · 4:3, PCM",
    "Xvid AVI · extended RIFF",
    "Xvid AVI · buffered HTTP",
    "HEVC MOV · native video",
    "Legacy software · performance",
    "Display pixels and circles",
    "Xvid AVI · video only",
    "Motion JPEG AVI · video only",
    "Local AVI · supplied file",
];

fn row(index: usize) -> Rect {
    if index < 4 {
        Rect::new(141.0, 300.0 + index as f32 * 128.0, 829.0, 92.0)
    } else {
        Rect::new(998.0, 245.0 + (index - 4) as f32 * 78.0, 779.0, 64.0)
    }
}

pub fn test_url(value: &str) -> Result<url::Url, String> {
    let url = url::Url::parse(value).map_err(|_| "Invalid Media Test URL")?;
    if matches!(url.scheme(), "http" | "https")
        && matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_private() || ip.is_loopback())
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
    {
        Ok(url)
    } else {
        Err("Use a private IPv4 HTTP or HTTPS test URL without credentials or a query".into())
    }
}

fn test_selection(event: &Event, selected: usize) -> Option<usize> {
    match *event {
        Event::Click(x, y) => {
            (0..MODES.len()).find(|index| row(*index).contains(x as f32, y as f32))
        }
        Event::Key(scan, sym, false) if sdl::key(scan, sym, false) == Key::Ok => Some(selected),
        _ => None,
    }
}

#[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
pub fn rotation_fixture(
    painter: &mut Painter,
    path: &Path,
    rotation: crate::starfish::RotationFixture,
) -> Result<(), String> {
    let angle = path
        .file_stem()
        .and_then(|name| name.to_str())
        .and_then(|name| {
            name.strip_prefix("proof-")
                .or_else(|| name.strip_prefix("orientation-"))
        })
        .filter(|angle| matches!(*angle, "0" | "90" | "180" | "270"));
    let title = match angle {
        Some(angle) => format!("{rotation:?} · {angle}°"),
        None => format!("{rotation:?} · orientation fixture"),
    };
    painter.begin([0, 0, 0, 0]);
    painter.rounded(Rect::new(72.0, 938.0, 620.0, 78.0), 12, [12, 12, 12, 225]);
    painter.text(&title, 96.0, 955.0, 36, [255, 255, 255, 255], 568.0);
    painter.present();
    let title_until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < title_until {
        crate::platform::native::Dispatch::poll();
        let _ = painter.device.events(25);
    }
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| crate::starfish::verify_fixture(path, Some(rotation), false));
        while !worker.is_finished() {
            crate::platform::native::Dispatch::poll();
            let _ = painter.device.events(25);
        }
        worker.join().map_err(|_| "ACB rotation fixture halted")?
    })
}

pub fn run(
    painter: &mut Painter,
    capture: Option<&Path>,
    auto: bool,
    test_url: Option<&url::Url>,
    test_file: Option<&Path>,
) -> Result<bool, String> {
    let colors = painter.palette();
    let mut selected = 0usize;
    let mut note = if auto {
        "Starting H.264 video only…"
    } else {
        "OK starts a test. During playback, OK pauses, arrows seek, and Back stops."
    };
    let mut launch = auto.then_some(0);
    let mut first = true;
    let mut playing: Option<Trial> = None;
    let mut stopping: Option<std::thread::JoinHandle<()>> = None;
    let mut graphics = false;
    let rows = if test_file.is_some() {
        MODES.len()
    } else {
        MODES.len() - 1
    };
    loop {
        if stopping.as_ref().is_some_and(|job| job.is_finished()) {
            stopping.take();
            note = "Test stopped. Choose a test with OK.";
        }
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        crate::platform::native::Dispatch::poll();
        let visible = if let Some(trial) = &mut playing {
            loop {
                match trial.signals.try_recv() {
                    #[cfg(all(target_os = "linux", target_arch = "arm"))]
                    Ok(crate::video::Signal::Ready { .. }) => {
                        trial.visible = true;
                        crate::runtime::log("mediatest", "Firmware reported first frame");
                        note = "Firmware reported a frame. Check for movement and, in tone mode, sound.";
                    }
                    Ok(crate::video::Signal::Raster(frame)) => {
                        if !trial.visible {
                            crate::runtime::log("mediatest", "Software first frame available");
                        }
                        trial.frame = Some(frame);
                        trial.visible = true;
                        break;
                    }
                    Ok(crate::video::Signal::Software) => trial.software = true,
                    Ok(crate::video::Signal::Performance(stats)) => {
                        trial.performance = stats.software
                    }
                    Ok(crate::video::Signal::Position(ms)) => trial.position = ms,
                    Ok(crate::video::Signal::Duration(ms)) => trial.duration = ms,
                    Ok(crate::video::Signal::Ended) => {
                        if trial.software {
                            crate::runtime::log(
                                "mediatest",
                                "Software playback reached end of stream",
                            );
                        }
                        trial.finished = true;
                        note = "Test ended. Back returns to the menu.";
                    }
                    Ok(crate::video::Signal::Failed(error)) => {
                        trial.finished = true;
                        note = crate::app::error_text(crate::model::Language::En, error);
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) if !trial.finished => {
                        trial.finished = true;
                        note = "Media worker exited. See the diagnostic log.";
                        break;
                    }
                    Err(_) => break,
                    Ok(_) => (),
                }
            }
            trial.visible && !trial.finished
        } else {
            false
        };
        let software = playing.as_ref().is_some_and(|trial| trial.software);
        painter.begin(if visible && !software {
            [0, 0, 0, 0]
        } else if visible {
            crate::paint::BLACK
        } else {
            colors.bg
        });
        if graphics {
            painter.resolution_pattern();
            for (size, x, color) in [
                (42.0, 80.25, colors.accent),
                (156.0, 180.75, colors.text),
                (236.0, 410.5, colors.accent),
            ] {
                let area = Rect::new(x, 125.25, size, size);
                painter.circle(area, colors.panel, 0);
                painter.circle(area, color, 3);
            }
            let (w, h) = painter.device.output();
            painter.rounded(Rect::new(86.0, 835.0, 808.0, 107.0), 16, colors.bg);
            painter.text(
                &format!("Drawable {w} × {h} · Back returns to the tests"),
                108.0,
                866.0,
                24,
                colors.text,
                746.0,
            );
        } else if visible && software {
            if let Some(trial) = &mut playing {
                painter.video_frame(trial.frame.take(), 0, false);
                if selected == 9 {
                    if let Some(stats) = &trial.performance {
                        let label=format!("Decoded {}  ·  submitted {}  ·  dropped {}  ·  decode p95 {:.2} ms  ·  upload {:.2} ms",
                            stats.decoded,stats.presented,stats.dropped,stats.decode_p95_us as f64/1000.,painter.video_upload_us as f64/1000.);
                        painter.rounded(Rect::new(72.0, 60.0, 1360.0, 68.0), 12, colors.panel);
                        painter.text(&label, 96.0, 78.0, 25, colors.text, 1320.0);
                    }
                }
            }
        } else if !visible {
            painter.clear_video();
            painter.text("UxPhotos Media Test", 138.0, 100.0, 72, colors.text, 1610.0);
            painter.text(
                "Synthetic fixtures · no NAS or internet required",
                142.0,
                196.0,
                32,
                colors.muted,
                1610.0,
            );
            for (i, label) in MODES.into_iter().take(rows).enumerate() {
                let label = if i == 3 && test_url.is_some() {
                    "Configured LAN fixture · HTTP streaming"
                } else {
                    label
                };
                let area = row(i);
                painter.rounded(
                    area,
                    14,
                    if i == selected {
                        colors.accent
                    } else {
                        colors.panel
                    },
                );
                painter.text(
                    label,
                    area.x + 26.0,
                    area.y + if i < 4 { 25.0 } else { 15.0 },
                    if i < 4 { 32 } else { 26 },
                    if i == selected {
                        colors.bg
                    } else {
                        colors.text
                    },
                    area.w - 52.0,
                );
            }
            painter.text(note, 145.0, 821.0, 25, colors.muted, 825.0);
            let health = crate::runtime::health();
            painter.text(&health.media_stage, 145.0, 877.0, 24, colors.text, 825.0);
            painter.text(&health.media_feed, 145.0, 919.0, 24, colors.text, 825.0);
        }
        if let Some(path) = capture {
            return painter.screenshot(path).map(|()| false);
        }
        painter.present();
        if first {
            crate::runtime::boot("First media test menu frame presented");
            crate::runtime::first_frame();
            first = false;
        }
        let can_launch = stopping.is_none();
        if let Some(mode) = can_launch.then(|| launch.take()).flatten() {
            crate::runtime::log(
                "mediatest",
                &format!("Selected fixture {} {}", mode + 1, MODES[mode]),
            );
            if mode == 10 {
                graphics = true;
            } else if crate::sdl::TV || legacy_fixture(mode).is_some() || mode == 13 {
                playing = Some(Trial::start(
                    mode,
                    false,
                    test_url.cloned(),
                    test_file.map(Path::to_owned),
                ));
            } else {
                note = "The firmware trial runs on webOS ARM.";
            }
        }
        for event in painter
            .device
            .events(if visible && software { 12 } else { 45 })
        {
            if graphics {
                if matches!(event, Event::Quit(_)) {
                    return Ok(true);
                }
                if matches!(event, Event::Key(scan,sym,_) if sdl::key(scan,sym,false)==Key::Back) {
                    graphics = false;
                }
                continue;
            }
            if let (Some(trial), Event::Key(scan, sym, false)) = (&mut playing, &event) {
                if trial.visible && !trial.finished && trial.control(sdl::key(*scan, *sym, false)) {
                    continue;
                }
            }
            if let Some(index) = test_selection(&event, selected).filter(|&i| i < rows) {
                selected = index;
                if playing.as_ref().is_some_and(|trial| !trial.finished) || stopping.is_some() {
                    continue;
                }
                if let Some(mut trial) = playing.take() {
                    stopping = trial.stop();
                }
                launch = Some(index);
                note = "Opening test media…";
                continue;
            }
            let key = match event {
                Event::Quit(_) => return Ok(true),
                Event::Background => Key::Stop,
                Event::Key(scan, sym, _) => sdl::key(scan, sym, false),
                Event::Motion(x, y) => {
                    if let Some(index) =
                        (0..rows).find(|index| row(*index).contains(x as f32, y as f32))
                    {
                        selected = index;
                    }
                    continue;
                }
                _ => continue,
            };
            match key {
                Key::Up => selected = selected.saturating_sub(1),
                Key::Down => selected = (selected + 1).min(rows - 1),
                Key::Right if selected < 4 => selected += 4,
                Key::Left if selected >= 4 => selected = (selected - 4).min(3),
                Key::Back | Key::Stop => {
                    if launch.take().is_some() {
                        note = "Test cancelled. Choose a test with OK.";
                        continue;
                    }
                    if let Some(mut trial) = playing.take() {
                        crate::runtime::log("mediatest", "Back requested fixture cancellation");
                        stopping = trial.stop();
                        note = "Stopping the test…";
                        continue;
                    }
                    if stopping.is_some() {
                        continue;
                    }
                    return Ok(false);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
#[test]
fn selects_the_clicked_row_or_accepts_remote_ok_once() {
    assert_eq!(test_selection(&Event::Click(180, 460), 0), Some(1));
    assert_eq!(test_selection(&Event::Click(180, 610), 0), Some(2));
    assert_eq!(test_selection(&Event::Click(180, 715), 0), Some(3));
    assert_eq!(test_selection(&Event::Click(20, 460), 0), None);
    assert_eq!(test_selection(&Event::Key(0, 13, false), 2), Some(2));
    assert_eq!(test_selection(&Event::Key(40, 13, true), 2), None);
}

#[cfg(test)]
#[test]
fn streaming_fixture_uses_an_explicit_lan_address() {
    assert!(test_url("http://192.168.1.5:8080/fixture.mp4").is_ok());
    assert!(test_url("http://127.0.0.1/fixture.mp4").is_ok());
    for rejected in [
        "http://example.test/fixture.mp4",
        "http://1.1.1.1/fixture.mp4",
        "http://user:pass@192.168.1.5/fixture.mp4",
        "http://192.168.1.5/fixture.mp4?token=abc",
        "file:///fixture.mp4",
    ] {
        assert!(test_url(rejected).is_err());
    }
}

fn legacy_fixture(mode: usize) -> Option<&'static [u8]> {
    if !cfg!(feature = "engineering") {
        return None;
    }
    match mode {
        4 | 7 | 9 | 11 => Some(include_bytes!("../assets/test/legacy-xvid.avi")),
        5 => Some(include_bytes!("../assets/test/legacy-mjpeg-u8.avi")),
        12 if cfg!(feature = "media-test") => {
            Some(include_bytes!("../assets/test/legacy-mjpeg-u8.avi"))
        }
        12 => Some(include_bytes!("../assets/test/legacy-mjpeg.avi")),
        6 => Some(include_bytes!("../assets/test/legacy-extended.avi")),
        _ => None,
    }
}

struct Trial {
    active: std::sync::Arc<std::sync::atomic::AtomicBool>,
    signals: std::sync::mpsc::Receiver<crate::video::Signal>,
    commands: std::sync::mpsc::SyncSender<Command>,
    visible: bool,
    finished: bool,
    software: bool,
    paused: bool,
    position: u64,
    duration: u64,
    frame: Option<crate::video_raster::Raster>,
    performance: Option<crate::video::SoftwareStats>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Trial {
    fn start(
        mode: usize,
        probe: bool,
        test_url: Option<url::Url>,
        test_file: Option<PathBuf>,
    ) -> Self {
        use std::sync::{atomic::AtomicBool, mpsc, Arc};
        let active = Arc::new(AtomicBool::new(true));
        let worker = active.clone();
        let (output, signals) = mpsc::sync_channel(20);
        let (control, commands) = mpsc::sync_channel(8);
        crate::runtime::media_result("Starting");
        let worker = std::thread::spawn(move || {
            let result = if mode == 13 {
                let input = match (test_url.as_ref(), test_file.as_deref()) {
                    (Some(url), _) => Ok(crate::legacy::InputSource::Remote(url.as_str())),
                    (None, Some(path)) => Ok(crate::legacy::InputSource::Local(path)),
                    _ => Err(crate::synology::Error::LegacyMedia),
                };
                input.and_then(|input| {
                    crate::legacy::play(input, false, &commands, &output, &worker)
                })
            } else if !cfg!(feature = "engineering") {
                Err(crate::synology::Error::Unsupported)
            } else if let Some(bytes) = legacy_fixture(mode) {
                let url = if mode == 7 {
                    test_url
                        .map_or_else(
                            || crate::video::test_stream(&output, worker.clone(), bytes),
                            |url| Ok(url.to_string()),
                        )
                        .map(Some)
                } else {
                    Ok(None)
                };
                url.and_then(|uri| {
                    crate::legacy::play(
                        uri.as_deref().map_or(
                            crate::legacy::InputSource::Embedded(bytes),
                            crate::legacy::InputSource::Remote,
                        ),
                        matches!(mode, 11 | 12),
                        &commands,
                        &output,
                        &worker,
                    )
                })
            } else {
                #[cfg(all(target_os = "linux", target_arch = "arm"))]
                {
                    if mode == 3 {
                        let url = test_url.map_or_else(
                            || {
                                crate::video::test_stream(
                                    &output,
                                    worker.clone(),
                                    include_bytes!("../assets/test/avc-aac.mp4"),
                                )
                            },
                            |url| Ok(url.to_string()),
                        );
                        url.and_then(|url| {
                            crate::starfish::run(&url, &commands, &output, &worker, !probe, probe)
                        })
                    } else {
                        crate::starfish::embedded(mode, &commands, &output, &worker, probe)
                    }
                }
                #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
                {
                    let _ = probe;
                    Err(crate::synology::Error::Unsupported)
                }
            };
            if let Err(error) = result {
                crate::runtime::log("mediatest", &format!("Fixture playback failed {error:?}"));
                let _ = output.try_send(crate::video::Signal::Failed(error));
            }
            worker.store(false, std::sync::atomic::Ordering::Release);
        });
        Self {
            active,
            signals,
            commands: control,
            visible: false,
            finished: false,
            software: false,
            paused: false,
            position: 0,
            duration: 0,
            frame: None,
            performance: None,
            worker: Some(worker),
        }
    }

    fn control(&mut self, key: Key) -> bool {
        match key {
            Key::Ok | Key::Play => {
                let command = if self.paused {
                    Command::Play
                } else {
                    Command::Pause
                };
                if self.commands.try_send(command).is_ok() {
                    self.paused = !self.paused;
                }
            }
            Key::Left | Key::Right | Key::Prev | Key::Next if self.duration > 0 => {
                let delta = match key {
                    Key::Left => -2000,
                    Key::Right => 2000,
                    Key::Prev => -10000,
                    _ => 10000,
                };
                let target = self
                    .position
                    .saturating_add_signed(delta)
                    .min(self.duration.saturating_sub(100));
                let _ = self.commands.try_send(Command::Seek(target));
            }
            _ => return false,
        }
        true
    }

    fn stop(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.active
            .store(false, std::sync::atomic::Ordering::Release);
        self.worker.take()
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        self.active
            .store(false, std::sync::atomic::Ordering::Release);
    }
}

pub fn verify_legacy(
    painter: &mut Painter,
    path: &Path,
    remote: Option<&url::Url>,
) -> Result<(), String> {
    use crate::video::Signal;
    use std::time::{Duration, Instant};
    let remote = remote.cloned();
    let mut trial = Trial::start(13, false, remote.clone(), Some(path.into()));
    let started = Instant::now();
    let mut frames = 0u64;
    let mut audio_clock = false;
    let mut duration_ms = None;
    let mut upload_us = 0u64;
    let mut submit_us = 0u64;
    let mut last_present: Option<Instant> = None;
    let mut intervals = Vec::new();
    let result = loop {
        if started.elapsed() >= Duration::from_secs(180) {
            break Err("Legacy renderer probe did not reach end of stream".into());
        }
        match trial.signals.recv_timeout(Duration::from_millis(50)) {
            Ok(Signal::Raster(image)) => {
                painter.begin(crate::paint::BLACK);
                let draw = Instant::now();
                painter.video_frame(Some(image), 0, false);
                upload_us += painter.video_upload_us;
                painter.present();
                submit_us += draw.elapsed().as_micros() as u64;
                let presented = Instant::now();
                if let Some(previous) = last_present.replace(presented) {
                    intervals.push(presented.duration_since(previous).as_micros() as u64);
                }
                frames += 1;
            }
            Ok(Signal::Performance(stats)) => {
                audio_clock |= stats
                    .software
                    .as_ref()
                    .is_some_and(|s| s.clock_delta_ms.is_some());
            }
            Ok(Signal::Duration(ms)) => duration_ms = Some(ms),
            Ok(Signal::Ended) => break Ok(()),
            Ok(Signal::Failed(error)) => break Err(format!("Legacy playback failed {error:?}")),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                break Err("Legacy playback disconnected".into())
            }
            _ => {}
        }
    };
    if let Some(worker) = trial.stop() {
        worker
            .join()
            .map_err(|_| "Legacy decoder worker terminated")?;
    }
    result?;
    let interval_mean = intervals.iter().sum::<u64>() / intervals.len().max(1) as u64;
    intervals.sort_unstable();
    let interval_p95 = intervals
        .get((intervals.len() * 95).div_ceil(100).saturating_sub(1))
        .copied()
        .unwrap_or(0);
    println!(
        "{}",
        serde_json::json!({
            "commit": env!("UXPHOTOS_COMMIT"),
            "renderer": painter.device.render_name, "elapsed_ms": started.elapsed().as_millis(),
            "frames_rendered": frames, "reported_duration_ms": duration_ms, "remote": remote.is_some(),
            "used_audio_clock": audio_clock, "upload_mean_us": upload_us / frames.max(1),
            "draw_and_submit_mean_us": submit_us / frames.max(1),
            "presentation_mean_us": interval_mean, "presentation_p95_us": interval_p95,
        })
    );
    (frames != 0)
        .then_some(())
        .ok_or("Legacy rendering produced no frames".into())
}

pub fn legacy_probe() -> Result<(), String> {
    use crate::video::{Command, Signal};
    use std::time::{Duration, Instant};
    for mode in [4, 5, 6, 7, 11, 12] {
        let mut trial = Trial::start(mode, false, None, None);
        let deadline = Instant::now() + Duration::from_secs(35);
        let mut frames = 0;
        let mut exercised_audio = false;
        let mut sought = false;
        let mut ended = false;
        while Instant::now() < deadline {
            match trial.signals.recv_timeout(Duration::from_millis(100)) {
                Ok(Signal::Raster(image)) => {
                    let expected = if matches!(mode, 5 | 12) {
                        (320, 240)
                    } else {
                        (240, 320)
                    };
                    if image.dimensions() != expected {
                        return Err("Legacy fixture geometry changed".into());
                    }
                    frames += 1;
                    if mode == 6 && frames == 8 {
                        for command in [Command::Pause, Command::Seek(3200), Command::Play] {
                            trial
                                .commands
                                .send(command)
                                .map_err(|_| "Legacy commands disconnected")?;
                        }
                        sought = true;
                    }
                }
                Ok(Signal::Performance(stats)) => {
                    exercised_audio |= stats
                        .software
                        .as_ref()
                        .is_some_and(|s| s.clock_delta_ms.is_some());
                }
                Ok(Signal::VideoOnly) => {
                    return Err("SDL audio was not available for the test fixture".into())
                }
                Ok(Signal::Ended) => {
                    ended = true;
                    break;
                }
                Ok(Signal::Failed(error)) => {
                    return Err(format!("Legacy fixture failed {error:?}"))
                }
                _ => {}
            }
        }
        let video_only = matches!(mode, 11 | 12);
        let minimum_frames = if mode == 5 { 70 } else { 15 };
        if !ended
            || frames < minimum_frames
            || exercised_audio == video_only
            || (mode == 6 && !sought)
        {
            return Err(format!("Legacy fixture {} incomplete: frames {frames} audio {exercised_audio} ended {ended}", mode + 1));
        }
        if let Some(worker) = trial.stop() {
            worker
                .join()
                .map_err(|_| "Legacy decoder worker terminated")?;
        }
        println!("Legacy software fixture {} reached EOS. Frames {frames}, PCM clock {exercised_audio}, seek {sought}.",mode + 1);
    }
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
pub fn probe() -> Result<(), String> {
    use crate::video::Signal;
    use std::time::{Duration, Instant};
    for mode in [0, 1, 2, 3] {
        let mut trial = Trial::start(mode, true, None, None);
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut frame = false;
        while Instant::now() < deadline {
            match trial.signals.recv_timeout(Duration::from_millis(100)) {
                Ok(Signal::Ready { .. }) => {
                    frame = true;
                    break;
                }
                Ok(Signal::Failed(error)) => {
                    return Err(format!("Embedded fixture failed {error:?}"))
                }
                _ => {}
            }
        }
        if !frame {
            return Err("Embedded fixture did not report a frame".into());
        }
        if mode == 3 {
            crate::runtime::log("mediatest", "Loopback HTTP fixture reached first frame");
        }
        if let Some(worker) = trial.stop() {
            worker
                .join()
                .map_err(|_| "Embedded playback worker terminated")?;
        }
    }
    crate::runtime::boot(
        "Embedded video-only, PCM and MP4 fixtures reached frame and safe cancellation",
    );
    Ok(())
}
