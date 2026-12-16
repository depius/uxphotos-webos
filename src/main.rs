mod app;
mod appearance;
mod auth;
#[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
mod b7_native_storage;
mod circle;
mod demo;
#[cfg(feature = "b7-unlock-dev")]
mod encrypted_vault;
mod explore;
#[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
mod feed_reply;
mod geometry;
mod image_scale;
mod legacy;
mod legacy_audio;
mod library_index;
mod localize;
mod mediatest;
mod model;
#[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
mod movie;
mod nas_tls;
#[cfg(all(target_os = "linux", target_arch = "arm"))]
mod native_db8;
mod network;
mod paint;
mod pairing;
mod platform;
mod runtime;
mod sdl;
mod session;
mod sidebar;
mod simulator;
#[cfg(all(target_os = "linux", target_arch = "arm"))]
mod starfish;
#[cfg(target_os = "linux")]
mod storage;
mod stream;
mod synology;
mod thumbnail_cache;
mod tiles;
mod ui;
#[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
mod vault;
mod video;
#[cfg(all(target_os = "linux", target_arch = "arm"))]
mod video_helper;
mod video_raster;
mod work;

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Options {
    demo: bool,
    faults: bool,
    fullscreen: bool,
    capture: Option<PathBuf>,
    capture_appearance: Option<PathBuf>,
    capture_languages: Option<PathBuf>,
    capture_4k: Option<PathBuf>,
    phone_form_preview: Option<PathBuf>,
    media_test: bool,
    auto_media_test: bool,
    legacy_benchmark: Option<PathBuf>,
    legacy_verify: Option<PathBuf>,
    media_test_url: Option<url::Url>,
    media_test_file: Option<PathBuf>,
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    acb_rotation: Option<starfish::RotationFixture>,
    capture_media_test: Option<PathBuf>,
    state: Option<PathBuf>,
    benchmark: Option<u64>,
    image_benchmark: Option<bool>,
    image_comparison: Option<PathBuf>,
    startup_probe: Option<StartupProbe>,
    inspect_nas: Option<String>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum StartupProbe {
    Headless,
    Graphics,
    LegacyPlayback,
    VideoIsolation,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    VideoFeed,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    AviFeed,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    MediaRecovery,
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    LoginStorage,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    ElementaryFeed,
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    NasTls,
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    StorageCapabilities,
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    AcbSequence,
    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
    StorageRelay,
    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
    StorageAuthority,
    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
    StorageFiles,
    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
    NativeStorage(b7_native_storage::Stage),
}

impl StartupProbe {
    fn fixture_only(self) -> bool {
        !matches!(self, Self::Headless | Self::Graphics)
    }
}

fn options() -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => options.demo = true,
            "--inspect-nas-certificate" => {
                options.inspect_nas = Some(args.next().ok_or("Missing NAS HTTPS address")?);
            }
            "--demo-faults" => {
                options.demo = true;
                options.faults = true;
            }
            "--fullscreen" => options.fullscreen = true,
            "--media-test" => options.media_test = true,
            "--media-test-avc" => options.auto_media_test = true,
            "--legacy-benchmark" => {
                options.legacy_benchmark = Some(
                    args.next()
                        .ok_or("--legacy-benchmark requires a file")?
                        .into(),
                );
            }
            "--media-test-url" => {
                let value = args.next().ok_or("--media-test-url requires an HTTP URL")?;
                options.media_test_url = Some(mediatest::test_url(&value)?);
                options.media_test = true;
            }
            "--verify-legacy-file" => {
                options.legacy_verify = Some(
                    args.next()
                        .ok_or("--verify-legacy-file requires an AVI path")?
                        .into(),
                );
            }
            "--media-test-file" => {
                options.media_test_file = Some(
                    args.next()
                        .ok_or("--media-test-file requires a local AVI path")?
                        .into(),
                );
                options.media_test = true;
            }
            #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
            "--acb-rotation-fixture" => {
                options.acb_rotation = Some(match args.next().as_deref() {
                    Some("sequence") => starfish::RotationFixture::Sequence,
                    Some("descriptor") => starfish::RotationFixture::Descriptor,
                    _ => return Err("ACB rotation fixture requires sequence or descriptor".into()),
                });
            }
            "--capture-media-test" => {
                options.capture_media_test = Some(
                    args.next()
                        .ok_or("--capture-media-test needs a PNG path")?
                        .into(),
                )
            }
            "--state-dir" => {
                options.state = Some(
                    args.next()
                        .ok_or("--state-dir requires a directory")?
                        .into(),
                )
            }
            "--capture" => {
                options.capture = Some(args.next().ok_or("--capture requires a directory")?.into())
            }
            "--capture-appearance" => {
                options.capture_appearance = Some(
                    args.next()
                        .ok_or("--capture-appearance requires a directory")?
                        .into(),
                )
            }
            "--capture-languages" => {
                options.capture_languages = Some(
                    args.next()
                        .ok_or("--capture-languages requires a directory")?
                        .into(),
                );
            }
            "--capture-4k" => {
                options.capture_4k = Some(
                    args.next()
                        .ok_or("--capture-4k requires a PNG path")?
                        .into(),
                );
            }
            "--phone-form-preview" => {
                options.phone_form_preview = Some(
                    args.next()
                        .ok_or("--phone-form-preview requires an HTML path")?
                        .into(),
                );
            }
            "--image-benchmark" => options.image_benchmark = Some(false),
            "--panorama-benchmark" => options.image_benchmark = Some(true),
            "--image-comparison" => {
                options.image_comparison = Some(
                    args.next()
                        .ok_or("--image-comparison requires a directory")?
                        .into(),
                );
                options.image_benchmark = Some(true);
            }
            "--benchmark" => {
                let secs = args
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|s| (1..=86400).contains(s))
                    .ok_or("--benchmark requires a duration in seconds between 1 and 86400")?;
                options.benchmark = Some(secs);
            }
            "--startup-probe" => {
                options.startup_probe = Some(match args.next().as_deref() {
                    Some("headless") => StartupProbe::Headless,
                    Some("graphics") => StartupProbe::Graphics,
                    Some("legacy-playback") => StartupProbe::LegacyPlayback,
                    Some("video-isolation") => StartupProbe::VideoIsolation,
                    #[cfg(all(target_os = "linux", target_arch = "arm"))]
                    Some("video-feed") => StartupProbe::VideoFeed,
                    #[cfg(all(target_os = "linux", target_arch = "arm"))]
                    Some("avi-feed") => StartupProbe::AviFeed,
                    #[cfg(all(target_os = "linux", target_arch = "arm"))]
                    Some("media-recovery") => StartupProbe::MediaRecovery,
                    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
                    Some("login-storage") => StartupProbe::LoginStorage,
                    #[cfg(all(target_os = "linux", target_arch = "arm"))]
                    Some("elementary-feed") => StartupProbe::ElementaryFeed,
                    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
                    Some("nas-tls") => StartupProbe::NasTls,
                    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
                    Some("storage-capabilities") => StartupProbe::StorageCapabilities,
                    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
                    Some("acb-sequence") => StartupProbe::AcbSequence,
                    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
                    Some("storage-relay") => StartupProbe::StorageRelay,
                    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
                    Some("storage-authority") => StartupProbe::StorageAuthority,
                    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
                    Some("storage-files") => StartupProbe::StorageFiles,
                    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
                    Some("native-storage") => {
                        StartupProbe::NativeStorage(b7_native_storage::Stage::Lifecycle)
                    }
                    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
                    Some("native-storage-seed") => {
                        StartupProbe::NativeStorage(b7_native_storage::Stage::Seed)
                    }
                    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
                    Some("native-storage-read") => {
                        StartupProbe::NativeStorage(b7_native_storage::Stage::Read)
                    }
                    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
                    Some("native-storage-cleanup") => {
                        StartupProbe::NativeStorage(b7_native_storage::Stage::Cleanup)
                    }
                    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
                    Some("native-storage-peer") => {
                        StartupProbe::NativeStorage(b7_native_storage::Stage::Peer)
                    }
                    _ => return Err("Unknown --startup-probe mode".into()),
                });
            }
            _ if sdl::TV => {} // Application manager may pass native launch cookies.
            _ => return Err(format!("Unknown option {arg}")),
        }
    }
    Ok(options)
}

fn main() -> std::process::ExitCode {
    let entered = Instant::now();
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    if std::env::args().nth(1).as_deref() == Some("--video-helper") {
        return std::process::ExitCode::from(crate::video_helper::child());
    }
    runtime::boot("Rust main entered");
    match run(entered) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            runtime::log("error", &error);
            runtime::log("app", "Exiting native application reason=fatal-error");
            std::process::ExitCode::FAILURE
        }
    }
}

const ENGINEERING: bool = cfg!(feature = "engineering");

fn run(entered: Instant) -> Result<(), String> {
    let options = options()?;
    if !ENGINEERING
        && (options.media_test
            || options.auto_media_test
            || options.capture_media_test.is_some()
            || options
                .startup_probe
                .is_some_and(StartupProbe::fixture_only))
    {
        return Err("Media fixtures require the engineering build".into());
    }
    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
    if let Some(StartupProbe::NativeStorage(stage)) = options.startup_probe {
        return b7_native_storage::run(stage).inspect_err(|error| eprintln!("{error}"));
    }
    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
    if b7_native_storage::is_installed_peer() {
        return Err("Run the installed native peer through the B7 qualification script".into());
    }
    if let Some(path) = options
        .phone_form_preview
        .filter(|_| !cfg!(feature = "media-test"))
    {
        if sdl::TV {
            return Err("Phone form preview is available on desktop only".into());
        }
        return std::fs::write(path, pairing::phone_form(model::Language::En, true))
            .map_err(|error| error.to_string());
    }
    if let Some(panoramas_only) = options
        .image_benchmark
        .filter(|_| !cfg!(feature = "media-test"))
    {
        return work::image_benchmark(panoramas_only, options.image_comparison.as_deref());
    }
    let locating = Instant::now();
    let (settings, logs, storage_report) = runtime::paths(options.state);
    let initializing = Instant::now();
    runtime::init(logs, &settings);
    for event in storage_report {
        runtime::log("storage", &event);
    }
    runtime::phase("Process entry to state discovery complete", entered);
    runtime::log(
        "startup",
        &format!(
            "State discovery ms={:.2}",
            initializing.duration_since(locating).as_secs_f64() * 1000.0
        ),
    );
    runtime::boot("Runtime initialized");
    runtime::log(
        "launcher",
        concat!(
            "UxPhotos ",
            env!("CARGO_PKG_VERSION"),
            " build=",
            env!("UXPHOTOS_BUILD_VARIANT"),
            ":",
            env!("UXPHOTOS_COMMIT")
        ),
    );
    if let Some(address) = options.inspect_nas {
        let certificate =
            nas_tls::probe(&address).map_err(|error| format!("NAS inspection failed {error:?}"))?;
        if certificate.lines().iter().all(|line| line.len() == 47) {
            println!("NAS TLS inspection passed with a complete SHA-256 fingerprint and no HTTP");
            return Ok(());
        }
        return Err("Incomplete NAS fingerprint".into());
    }
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    if options.startup_probe == Some(StartupProbe::NasTls) {
        return nas_tls::tests::arm_fixture();
    }
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    if options.startup_probe == Some(StartupProbe::StorageCapabilities) {
        return runtime::storage_capability_fixture();
    }
    runtime::boot("Configuration paths initialized");
    runtime::boot("Platform initialization started");
    if sdl::TV {
        if std::env::var_os("EGL_PLATFORM").is_none() {
            std::env::set_var("EGL_PLATFORM", "wayland");
        }
        if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
            std::env::set_var("XDG_RUNTIME_DIR", "/tmp/xdg");
        }
    }
    runtime::boot("Platform environment prepared");
    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
    if options.startup_probe == Some(StartupProbe::StorageRelay) {
        println!("Native relay probe {}", runtime::identity());
        let stage = crate::vault::probe()
            .map_err(|error| format!("Private relay probe failed: {error}"))?;
        println!("Native storage relay authenticated. DB8 backing check {stage}");
        return Ok(());
    }
    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
    if options.startup_probe == Some(StartupProbe::StorageAuthority) {
        crate::vault::probe_authority()
            .map_err(|error| format!("Synthetic trust authority failed: {error}"))?;
        println!(
            "Synthetic trust write, readback and deletion authorized through the private relay"
        );
        return Ok(());
    }
    #[cfg(all(feature = "media-test", target_os = "linux", target_arch = "arm"))]
    if options.startup_probe == Some(StartupProbe::StorageFiles) {
        crate::vault::backing_access();
        return Ok(());
    }
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    if options.startup_probe == Some(StartupProbe::AcbSequence) {
        crate::platform::native::recover(&settings);
        return video::acb_sequence_probe(
            options
                .media_test_file
                .as_deref()
                .ok_or("Missing synthetic fixture directory")?,
        );
    }
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    if let Some(rotation) = options.acb_rotation {
        if options.startup_probe != Some(StartupProbe::VideoFeed) {
            return Err("ACB rotation fixture requires --startup-probe video-feed".into());
        }
        if !options.fullscreen {
            return starfish::verify_fixture(
                options
                    .media_test_file
                    .as_deref()
                    .ok_or("Missing synthetic MOV fixture")?,
                Some(rotation),
                true,
            );
        }
    }
    let environment = platform::environment();
    runtime::log(
        "platform",
        &format!(
            "Firmware {:?} generation {:?} runtime {} hint {} source {} kernel {} FFmpeg {}",
            environment.release,
            environment.generation,
            environment.runtime,
            environment.library_hint,
            environment.release_source,
            environment.kernel.as_deref().unwrap_or("unavailable"),
            crate::legacy::version()
        ),
    );
    if options.startup_probe == Some(StartupProbe::Headless) {
        runtime::boot("Headless startup probe completed");
        return Ok(());
    }
    if let Some(path) = &options.legacy_benchmark {
        return legacy::benchmark(path);
    }
    if ENGINEERING && options.startup_probe == Some(StartupProbe::LegacyPlayback) {
        return mediatest::legacy_probe();
    }
    if ENGINEERING
        && !cfg!(feature = "media-test")
        && options.startup_probe == Some(StartupProbe::VideoIsolation)
    {
        return video::isolation_probe();
    }
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    if ENGINEERING
        && !cfg!(feature = "media-test")
        && options.startup_probe == Some(StartupProbe::VideoFeed)
    {
        #[cfg(feature = "engineering")]
        if options.acb_rotation.is_none() {
            if let Some(path) = options.media_test_file.as_deref() {
                return starfish::verify_fixture(path, None, true);
            }
            return video::feed_probe();
        }
        #[cfg(not(feature = "engineering"))]
        return video::feed_probe();
    }
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    if ENGINEERING
        && !cfg!(feature = "media-test")
        && options.startup_probe == Some(StartupProbe::AviFeed)
    {
        return video::avi_probe();
    }
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    if ENGINEERING && options.startup_probe == Some(StartupProbe::ElementaryFeed) {
        return mediatest::probe();
    }
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    if !cfg!(feature = "media-test") && options.startup_probe == Some(StartupProbe::LoginStorage) {
        if !settings.starts_with("/media/developer/uxphotos-qemu-auth-check") {
            return Err("Login storage probe requires a dedicated test state directory".into());
        }
        session::storage_probe(&settings)
            .map_err(|e| format!("Login storage probe failed {:?}", e.kind()))?;
        runtime::boot("Protected login migration encryption tamper rejection and deletion passed");
        return Ok(());
    }
    let safe_start = options.startup_probe.is_none()
        && options.capture.is_none()
        && options.capture_4k.is_none()
        && !options.demo
        && options.benchmark.is_none()
        && runtime::begin_startup(&settings);
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    crate::platform::native::recover(&settings);
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    if ENGINEERING
        && !cfg!(feature = "media-test")
        && options.startup_probe == Some(StartupProbe::MediaRecovery)
    {
        if !settings.starts_with("/media/developer/uxphotos-qemu-media-check") {
            return Err("Media recovery probe requires a dedicated state directory".into());
        }
        return video::recovery_probe();
    }
    let loading_settings = Instant::now();
    let mut preferences = runtime::load_settings(&settings);
    runtime::detailed_logging(preferences.detailed_diagnostics);
    runtime::phase("Settings load and recovery", loading_settings);
    runtime::memory_snapshot("before SDL renderer", 0);
    if let Some(accent) = std::env::var("UXPHOTOS_ACCENT")
        .ok()
        .and_then(|code| appearance::Accent::from_code(&code))
    {
        preferences.appearance.accent = accent;
    }
    runtime::checkpoint("Opening SDL renderer");
    let headless = !sdl::TV
        && (options.capture_4k.is_some()
            || ((options.capture.is_some()
                || options.capture_appearance.is_some()
                || options.capture_languages.is_some()
                || options.legacy_verify.is_some()
                || options.benchmark.is_some()
                || options.capture_media_test.is_some())
                && std::env::var("SDL_VIDEODRIVER").as_deref() == Ok("dummy")));
    let interrupted_uhd = runtime::previous_uhd_interrupted();
    if interrupted_uhd {
        runtime::log(
            "renderer",
            "Previous 4K startup did not present a UI frame. Using 1080p for this launch",
        );
    }
    let resolution = if safe_start || interrupted_uhd {
        model::DisplayResolution::FullHd
    } else {
        preferences.display_resolution
    };
    let device = sdl::Device::start(
        options.fullscreen,
        headless,
        resolution,
        !sdl::TV && options.capture_4k.is_some(),
    )?;
    runtime::checkpoint("SDL renderer initialized");
    runtime::memory_snapshot("after SDL renderer", 0);
    runtime::log(
        "renderer",
        &format!(
            "{} / SDL {} / {} / {:?}",
            device.render_name,
            device.version,
            device.driver,
            device.output()
        ),
    );
    runtime::log(
        "renderer",
        &format!(
            "Display preference {:?}, SDL display mode {:?}, 4K mode advertised {}, window {:?}, logical 1920x1080, drawable {:?}, EGL draw surface {:?}, texture limit {:?}",
            resolution, device.display_mode, device.uhd_mode_exposed, device.window_size(), device.output(), device.egl_surface, device.max_texture
        ),
    );
    let opening_painter = Instant::now();
    let mut painter = paint::Painter::new(device)?;
    runtime::phase("Painter initialized", opening_painter);
    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    if let Some(rotation) = options.acb_rotation {
        return mediatest::rotation_fixture(
            &mut painter,
            options
                .media_test_file
                .as_deref()
                .ok_or("Missing synthetic MOV fixture")?,
            rotation,
        );
    }
    if let Some(path) = options.legacy_verify.as_deref() {
        return mediatest::verify_legacy(&mut painter, path, options.media_test_url.as_ref());
    }
    if cfg!(feature = "media-test")
        || ENGINEERING
            && (options.media_test
                || options.auto_media_test
                || options.capture_media_test.is_some())
    {
        let result = mediatest::run(
            &mut painter,
            options.capture_media_test.as_deref(),
            options.auto_media_test,
            options.media_test_url.as_ref(),
            options.media_test_file.as_deref(),
        );
        if result.is_ok() && options.capture_media_test.is_none() {
            runtime::orderly_exit();
        }
        return result.map(|_| ());
    }
    let mut app = app::App::with_settings(settings, options.fullscreen, preferences);
    app.uhd_photo = resolution != model::DisplayResolution::FullHd && painter.device.native_uhd();
    runtime::boot("UxPhotos application initialized");
    runtime::boot("UI initialized");

    if options.startup_probe == Some(StartupProbe::Graphics) {
        painter.device.probe_clear()?;
        runtime::boot("GPU clear presented");
        ui::draw(&mut app, &mut painter, Instant::now(), false);
        painter.present();
        runtime::boot("First complete UI frame presented");
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut input = false;
        while Instant::now() < deadline {
            let events = painter.device.events(100);
            input |= events.iter().any(|e| {
                matches!(
                    e,
                    sdl::Event::Key(..) | sdl::Event::Click(..) | sdl::Event::Wheel(..)
                )
            });
            if events.iter().any(|e| matches!(e, sdl::Event::Quit(_))) {
                break;
            }
        }
        runtime::boot(if input {
            "Native input observed"
        } else {
            "Native event polling completed; no button input observed"
        });
        return Ok(());
    }

    // Capture commands return before the ordinary SDL loop. Present the first
    // real frame and start the same asynchronous local-vault check here.
    if !sdl::TV
        && (options.capture.is_some()
            || options.capture_appearance.is_some()
            || options.capture_languages.is_some()
            || options.benchmark.is_some())
    {
        ui::draw(&mut app, &mut painter, Instant::now(), true);
        painter.present();
        app.first_frame_presented();
        simulator::settle_startup(&mut app, &mut painter)?;
    }
    if let Some(directory) = options.capture {
        return simulator::capture(&mut app, &mut painter, directory);
    }
    if let Some(directory) = options.capture_appearance {
        return simulator::capture_appearance(&mut app, &mut painter, directory);
    }
    if let Some(directory) = options.capture_languages {
        return simulator::capture_languages(&mut app, &mut painter, directory);
    }
    if let Some(path) = options.capture_4k {
        if sdl::TV || !painter.device.native_uhd() {
            return Err("4K screenshot requires a 3840 × 2160 simulator drawable".into());
        }
        app.act(app::Action::Pattern, &mut painter, Instant::now());
        ui::draw(&mut app, &mut painter, Instant::now(), false);

        return painter.screenshot(&path);
    }
    if options.demo || options.benchmark.is_some() {
        app.demo(options.faults, &mut painter);
    } else {
        app.startup(safe_start);
    }
    if let Some(seconds) = options.benchmark {
        return simulator::benchmark(&mut app, &mut painter, seconds);
    }
    let mut first = true;
    let mut first_input = true;
    let mut first_foreground = true;
    let mut first_home = true;
    let mut first_timeline = true;
    let mut last_redraw = Instant::now();
    while !app.exit {
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        platform::native::Dispatch::poll();
        let n = Instant::now();
        let animating = app.sidebar.moving()
            || app
                .viewer
                .as_ref()
                .is_some_and(|viewer| viewer.motion(&app.settings, n))
            || (matches!(app.focus, app::Action::Card(_))
                && !app.settings.reduced_motion
                && n.duration_since(app.focus_since) < Duration::from_millis(120));
        let last_input = app.last_input;
        let wait = if app.suspended {
            200
        } else if animating || app.shelf.loading || app.video.is_some() {
            7
        } else {
            38
        };
        for event in painter.device.events(if app.dirty { 0 } else { wait }) {
            if first_foreground && matches!(event, sdl::Event::Foreground) {
                first_foreground = false;
                runtime::phase("First foreground event", entered);
            }
            if first_input
                && matches!(
                    event,
                    sdl::Event::Key(..) | sdl::Event::Click(..) | sdl::Event::Wheel(_)
                )
            {
                first_input = false;
                runtime::phase("First input received", entered);
            }
            app.handle(event, &mut painter, Instant::now());
        }
        let now = Instant::now();
        app.update(&mut painter, now);
        if app.exit {
            break;
        }
        if !app.suspended && painter.poll_backdrop() {
            app.dirty = true;
        }
        if !app.suspended
            && (app.dirty
                || animating
                || app.settings.fps && now.duration_since(last_redraw) >= Duration::from_secs(1))
        {
            if last_input != app.last_input {
                app.metrics.input_ms = app.last_input.elapsed().as_secs_f64() * 1000.0;
            }
            let begin = Instant::now();
            let raster_ready = app
                .video
                .as_ref()
                .is_some_and(|video| video.frame.is_some());
            ui::draw(&mut app, &mut painter, now, first);

            let presenting = Instant::now();
            painter.present();
            let completed = Instant::now();
            let first_draw = first;
            if first_draw {
                app.first_frame_presented();
            }
            if !first && app.view == app::View::Library {
                if first_home && app.shelf.id == model::Collection::Home {
                    first_home = false;
                    runtime::phase("First Home present", entered);
                }
                if first_timeline && app.shelf.id == model::Collection::Timeline {
                    first_timeline = false;
                    runtime::phase("First Timeline present", entered);
                }
            }
            if raster_ready {
                if let Some(video) = &mut app.video {
                    video.record_render(
                        begin.duration_since(last_redraw).as_micros(),
                        painter.video_upload_us,
                        presenting.duration_since(begin).as_micros(),
                        completed.duration_since(presenting).as_micros(),
                    );
                }
            }
            if first {
                runtime::log("startup", &format!(
                    "First frame draw_ms={:.2} present_call_ms={:.2} since_entry_ms={:.2} rss_peak_kib={:?}",
                    (presenting-begin).as_secs_f64()*1000.0, (completed-presenting).as_secs_f64()*1000.0,
                    completed.duration_since(entered).as_secs_f64()*1000.0, runtime::memory()));
                runtime::boot("First frame presented");
                runtime::memory_snapshot("first full frame", painter.texture_bytes());
                runtime::log("renderer",&format!("First-frame drawable {:?}, EGL surface {:?}, GL viewport {:?}, native UHD {}",
                    painter.device.output(),painter.device.egl_surface,painter.device.gl_viewport(),
                    resolution != model::DisplayResolution::FullHd && painter.device.native_uhd()));
                first = false;
                runtime::first_frame();
            }
            app.metrics.frame(
                (presenting - begin).as_secs_f64() * 1000.0,
                (completed - presenting).as_secs_f64() * 1000.0,
                completed,
                animating || last_input != app.last_input,
            );
            last_redraw = now;
            app.dirty = first_draw;
        }
    }
    app.store_map_camera();
    runtime::log(
        "app",
        &format!("Exiting native application reason={}", app.exit_reason),
    );
    runtime::orderly_exit();
    Ok(())
}
