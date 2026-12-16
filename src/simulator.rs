use crate::{
    app::{Action, App, Field, View},
    model::Kind,
    paint::Painter,
    sdl::Event,
    ui,
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn picture(
    app: &mut App,
    painter: &mut Painter,
    output: &Path,
    stem: &str,
    startup: bool,
) -> Result<(), String> {
    let start = Instant::now();
    let quiet = if stem == "digital-frame" {
        Duration::from_millis(1080)
    } else {
        Duration::from_millis(480)
    };
    loop {
        let now = Instant::now();
        for event in painter.device.events(12) {
            if matches!(event, Event::Quit(_)) {
                return Err("Simulator window was closed".into());
            }
        }
        app.update(painter, now);
        let begin = Instant::now();
        ui::draw(app, painter, now, startup);
        let ready = !matches!(stem, "video" | "video-performance")
            || app.video.as_ref().is_some_and(|video| video.ready());
        let elapsed = now.duration_since(start);
        if !ready && elapsed >= Duration::from_secs(6) {
            return Err("Desktop video did not decode. Check FFmpeg on PATH.".into());
        }

        let drawn = Instant::now();
        let capture = elapsed > quiet && ready;
        if capture {
            painter.screenshot(&output.join(format!("{stem}.png")))?;
        }
        let presenting = Instant::now();
        painter.present();
        let completed = Instant::now();
        app.metrics.frame(
            (drawn - begin).as_secs_f64() * 1000.0,
            (completed - presenting).as_secs_f64() * 1000.0,
            completed,
            false,
        );
        if capture {
            break;
        }
    }
    Ok(())
}

pub fn settle_startup(app: &mut App, painter: &mut Painter) -> Result<(), String> {
    #[cfg(feature = "b7-unlock-dev")]
    {
        let start = Instant::now();
        while app.vault_gate() {
            if start.elapsed() >= Duration::from_secs(3) {
                return Err("Use a fresh isolated state directory for simulator captures".into());
            }
            app.update(painter, Instant::now());
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    #[cfg(not(feature = "b7-unlock-dev"))]
    let _ = (app, painter);
    Ok(())
}

pub fn capture(app: &mut App, p: &mut Painter, output: PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(&output).map_err(|e| e.to_string())?;
    picture(app, p, &output, "startup", true)?;
    picture(app, p, &output, "welcome", false)?;
    app.view = View::Pair;
    app.phone_status = crate::pairing::Status::Unavailable(crate::pairing::SetupIssue::Missing);
    app.focus(Action::ManualSignIn);
    picture(app, p, &output, "phone-sign-in-unavailable", false)?;
    app.phone = Some(crate::pairing::Session::preview());
    app.phone_status = crate::pairing::Status::Waiting;
    picture(app, p, &output, "phone-sign-in-qr", false)?;
    app.act(Action::Back, p, Instant::now());
    app.act(Action::Configure, p, Instant::now());
    picture(app, p, &output, "server", false)?;
    app.act(Action::Field(Field::Host), p, Instant::now());
    app.handle(Event::Text("nas.example.test".into()), p, Instant::now());
    picture(app, p, &output, "keyboard", false)?;
    app.act(Action::Keyboard(crate::app::KEY_CANCEL), p, Instant::now());
    app.demo(false, p);
    picture(app, p, &output, "home", false)?;
    let sidebar = app.settings.sidebar;
    app.settings.sidebar = crate::model::SidebarMode::Auto;
    app.sidebar = crate::sidebar::Sidebar::new(Instant::now());
    sidebar_sequence(app, p, &output)?;
    app.settings.sidebar = sidebar;
    if app.shelf.items.len() < 12 {
        return Err("Demo fixture did not paginate".into());
    }
    app.handle(Event::Key(79, 0, false), p, Instant::now());
    if app.focus != Action::Card(0) {
        return Err("Right did not enter the gallery from Home".into());
    }
    app.handle(Event::Key(40, 13, false), p, Instant::now());
    picture(app, p, &output, "viewer", false)?;
    picture(app, p, &output, "photo-information-landscape", false)?;
    app.handle(Event::Wheel(-2), p, Instant::now());
    app.handle(Event::Wheel(1), p, Instant::now());
    picture(app, p, &output, "viewer-rapid-navigation", false)?;
    if app
        .viewer
        .as_ref()
        .is_none_or(|viewer| viewer.index != 1 || viewer.previous.is_some())
    {
        return Err("Rapid navigation retained an obsolete photo".into());
    }
    app.handle(Event::Key(81, 0, false), p, Instant::now());
    app.handle(Event::Wheel(-1), p, Instant::now());
    picture(app, p, &output, "viewer-wheel-toolbar", false)?;
    app.handle(Event::Wheel(1), p, Instant::now());
    if app.viewer.as_ref().is_none_or(|viewer| viewer.index != 1) {
        return Err("Viewer toolbar interrupted wheel navigation".into());
    }
    picture(app, p, &output, "viewer-toolbar-focused", false)?;
    app.handle(Event::Key(82, 0, false), p, Instant::now());
    app.settings.language = crate::model::Language::Sl;
    picture(app, p, &output, "viewer-slovenian-toolbar", false)?;
    app.settings.language = crate::model::Language::En;
    app.act(Action::Previous, p, Instant::now());
    app.act(Action::CloseViewer, p, Instant::now());
    if app.focus != Action::Card(0) {
        return Err("Closing a photo did not restore focus".into());
    }
    app.open_item(4, Instant::now());
    picture(app, p, &output, "viewer-portrait", false)?;
    picture(app, p, &output, "photo-information-portrait", false)?;
    let future = Instant::now() + Duration::from_secs(4);
    app.viewer.as_mut().unwrap().controls = Some(future);
    app.update(p, future);
    picture(app, p, &output, "viewer-controls-hidden", false)?;
    app.act(Action::CloseViewer, p, Instant::now());
    app.route(1);
    picture(app, p, &output, "timeline", false)?;
    app.route(2);
    picture(app, p, &output, "albums", false)?;
    app.open_item(0, Instant::now());
    picture(app, p, &output, "album", false)?;
    app.act(Action::Slide, p, Instant::now());
    picture(app, p, &output, "slideshow", false)?;
    app.act(Action::CloseViewer, p, Instant::now());
    app.act(Action::Frame, p, Instant::now());
    picture(app, p, &output, "digital-frame", false)?;
    app.act(Action::CloseViewer, p, Instant::now());
    app.route(3);
    picture(app, p, &output, "people", false)?;
    app.focus(Action::Card(0));
    picture(app, p, &output, "people-focused-portrait", false)?;
    app.route(4);
    picture(app, p, &output, "folders", false)?;
    app.route(5);
    picture(app, p, &output, "favorites", false)?;
    app.route(6);
    picture(app, p, &output, "videos", false)?;
    if app
        .shelf
        .items
        .first()
        .is_none_or(|item| item.kind != Kind::Video)
    {
        return Err("Video fixture is empty".into());
    }
    app.last_input = Instant::now();
    app.open_item(0, app.last_input);
    picture(app, p, &output, "video", false)?;
    app.settings.video_performance = true;
    if let Some(record) = std::env::var_os("UXPHOTOS_CAPTURE_MEDIA_STATS") {
        let json = std::fs::read_to_string(record).map_err(|error| error.to_string())?;
        app.video.as_mut().unwrap().performance =
            Some(serde_json::from_str(&json).map_err(|error| error.to_string())?);
    }
    picture(app, p, &output, "video-performance", false)?;
    app.settings.video_performance = false;
    app.act(Action::CloseViewer, p, Instant::now());
    app.route(0);
    app.route(crate::app::SHARED_NAV);
    picture(app, p, &output, "shared-space", false)?;
    app.act(Action::SharedTab(4), p, Instant::now());
    picture(app, p, &output, "shared-folders", false)?;
    app.route(crate::app::RECEIVED_NAV);
    picture(app, p, &output, "shared-with-me", false)?;
    app.settings.language = crate::model::Language::Sl;
    picture(app, p, &output, "sharing-slovenian", false)?;
    app.settings.language = crate::model::Language::En;
    app.handle(Event::Key(79, 0, false), p, Instant::now());
    if app.focus != Action::Card(0) {
        return Err("Right did not enter received albums".into());
    }
    app.open_item(0, Instant::now());
    picture(app, p, &output, "shared-album", false)?;
    app.act(Action::Sort, p, Instant::now());
    picture(app, p, &output, "album-sort", false)?;
    app.act(
        Action::SortChoice(Some(crate::model::SortOrder::NameAsc)),
        p,
        Instant::now(),
    );
    picture(app, p, &output, "shared-album-filename-order", false)?;
    if app.shelf.sort != crate::model::SortOrder::NameAsc || app.shelf.items.len() != 256 {
        return Err("Album filename sorting did not cover the full demo collection".into());
    }
    app.handle(Event::Key(41, 27, false), p, Instant::now());
    if app.space != crate::model::Space::Received
        || !app.trail.is_empty()
        || app.focus != Action::Card(0)
    {
        return Err("Back did not restore the prior album card".into());
    }
    app.route(8);
    picture(app, p, &output, "settings", false)?;
    app.act(Action::SidebarAppearance, p, Instant::now());
    picture(app, p, &output, "sidebar-appearance", false)?;
    app.act(
        Action::SidebarMode(crate::model::SidebarMode::Expanded),
        p,
        Instant::now(),
    );
    app.route(1);
    picture(app, p, &output, "sidebar-pinned-expanded", false)?;
    app.route(8);
    app.act(Action::SidebarAppearance, p, Instant::now());
    app.act(
        Action::SidebarMode(crate::model::SidebarMode::Auto),
        p,
        Instant::now(),
    );
    app.route(8);
    app.act(Action::GalleryAppearance, p, Instant::now());
    picture(app, p, &output, "gallery-appearance", false)?;
    app.act(Action::PhotoInformation, p, Instant::now());
    picture(app, p, &output, "photo-information-settings", false)?;
    app.act(Action::Back, p, Instant::now());
    app.act(Action::GalleryOption(0), p, Instant::now());
    app.act(Action::GalleryOption(1), p, Instant::now());
    app.route(1);
    picture(app, p, &output, "timeline-with-captions", false)?;
    app.settings.show_filenames = false;
    app.settings.show_capture_dates = false;
    app.route(8);
    app.act(Action::Diagnostic, p, Instant::now());
    picture(app, p, &output, "diagnostics", false)?;
    app.act(Action::HealthCheck, p, Instant::now());
    picture(app, p, &output, "diagnostics-health", false)?;
    if app.health_check != Some(Ok(())) {
        return Err("Demo health check did not complete".into());
    }
    app.act(Action::Pattern, p, Instant::now());
    picture(app, p, &output, "pixel-test", false)?;
    app.route(crate::app::MAP_NAV);
    picture(app, p, &output, "photo-map", false)?;
    map_timing(app, p, &output)?;
    let fitted = app.discovery.camera;
    let focus = crate::explore::Location::new(46.37, 14.11, None)
        .unwrap()
        .project();
    app.discovery.camera.x = focus.0;
    app.discovery.camera.y = focus.1;
    app.act(Action::MapZoom(4), p, Instant::now());
    picture(app, p, &output, "photo-map-regional", false)?;
    app.act(Action::MapZoom(4), p, Instant::now());
    picture(app, p, &output, "photo-map-local", false)?;
    app.discovery.camera = fitted;
    picture(app, p, &output, "photo-map-world-restored", false)?;
    let index = app
        .discovery
        .markers
        .iter()
        .position(|marker| marker.count > 1)
        .ok_or("Map fixture has no aggregate")?;
    app.discovery.selected = Some(index);
    picture(app, p, &output, "photo-map-cluster", false)?;
    app.act(Action::MapCluster(index), p, Instant::now());
    picture(app, p, &output, "map-location-gallery", false)?;
    let photo = app
        .shelf
        .items
        .iter()
        .position(|item| item.kind == Kind::Photo)
        .ok_or("Location fixture needs a photo")?;
    app.open_item(photo, Instant::now());
    picture(app, p, &output, "map-location-photo", false)?;
    app.act(Action::Back, p, Instant::now());
    app.act(Action::Back, p, Instant::now());
    if app.view != View::Map || app.discovery.selected.is_none() {
        return Err("Location gallery did not return to selected cluster".into());
    }
    use crate::explore::{MapDate, MapPanel};
    app.act(Action::MapPanel(MapPanel::Albums), p, Instant::now());
    picture(app, p, &output, "map-album-picker", false)?;
    app.act(
        Action::MapAlbum(Some((crate::model::Space::Personal, 0))),
        p,
        Instant::now(),
    );
    picture(app, p, &output, "map-filtered-album", false)?;
    if app.discovery.map_count.0 == 0 || app.discovery.map_count.0 >= app.discovery.items.len() {
        return Err("Album filter did not reduce the displayed map fixtures".into());
    }
    app.act(Action::MapRoute, p, Instant::now());
    picture(app, p, &output, "map-travel-route", false)?;
    if app.discovery.route.is_empty() {
        return Err("Travel fixture did not produce a route".into());
    }
    app.act(Action::MapPanel(MapPanel::Dates), p, Instant::now());
    picture(app, p, &output, "map-date-picker", false)?;
    app.act(Action::MapPanel(MapPanel::Range), p, Instant::now());
    picture(app, p, &output, "map-date-range-picker", false)?;
    app.act(Action::MapDate(MapDate::All), p, Instant::now());
    app.act(Action::MapReset, p, Instant::now());
    app.route(crate::app::MEMORIES_NAV);
    picture(app, p, &output, "memories", false)?;
    let year = *app
        .discovery
        .years
        .last_key_value()
        .ok_or("Demo fixture needs this date in a prior year")?
        .0;
    app.act(Action::Memory(year, false), p, Instant::now());
    picture(app, p, &output, "memory-gallery", false)?;
    app.act(Action::Back, p, Instant::now());
    if app.view != View::Memories {
        return Err("Memory gallery did not return to Memories".into());
    }
    app.settings.language = crate::model::Language::Sl;
    picture(app, p, &output, "memories-slovenian", false)?;
    app.settings.language = crate::model::Language::En;
    app.view = View::Connect;
    app.error = Some(crate::synology::Error::Credentials);
    picture(app, p, &output, "error", false)?;
    Ok(())
}

fn measure_scene(app: &mut App, p: &mut Painter, theme: &str, scene: &str) -> serde_json::Value {
    let mut timings = Vec::new();
    for _ in 0..24 {
        let begin = Instant::now();
        ui::draw(app, p, begin, false);
        timings.push(begin.elapsed().as_secs_f64() * 1000.);
        p.present();
    }
    timings.sort_by(f64::total_cmp);
    serde_json::json!({"theme":theme,"scene":scene,"mean_ms":timings.iter().sum::<f64>()/24.,
        "p95_ms":timings[22],"draw_calls":p.draw_calls(),"texture_bytes":p.texture_bytes(),"rss_kib":crate::runtime::memory().0})
}

pub fn capture_appearance(app: &mut App, p: &mut Painter, output: PathBuf) -> Result<(), String> {
    use crate::{
        app,
        appearance::{Background, Glass, Theme},
        model::{Language, SidebarMode},
    };
    let mut measurements = Vec::new();
    for (name, theme) in [("dark", Theme::Dark), ("light", Theme::Light)] {
        let output = output.join(name);
        std::fs::create_dir_all(&output).map_err(|error| error.to_string())?;
        app.act(Action::Theme(theme), p, Instant::now());
        app.act(Action::Glass(Glass::Full), p, Instant::now());
        app.settings.language = Language::En;
        app.settings.sidebar = SidebarMode::Auto;
        app.settings.appearance.background = Background::Gradient;
        picture(app, p, &output, "branding", true)?;
        picture(app, p, &output, "welcome", false)?;
        app.act(Action::Configure, p, Instant::now());
        app.setup.https = true;
        app.setup.remember = true;
        app.setup.trust_device = true;
        picture(app, p, &output, "login", false)?;
        picture(app, p, &output, "login-https", false)?;
        app.setup.needs_otp = true;
        app.focus(Action::Field(app::Field::Code));
        picture(app, p, &output, "login-otp", false)?;
        if !app.vault_auth() {
            app.focus(Action::Remember);
            app.handle(Event::Key(79, 0, false), p, Instant::now());
            if app.focus != Action::TrustDevice {
                return Err("Right did not reach the adjacent authentication preference".into());
            }
            app.handle(Event::Key(40, 13, false), p, Instant::now());
            if app.setup.trust_device || !app.setup.remember || app.setup.busy {
                return Err("OK did not toggle only the trusted-device preference".into());
            }
            picture(app, p, &output, "login-otp-mixed", false)?;
            app.handle(Event::Key(81, 0, false), p, Instant::now());
            if app.focus != Action::Cancel {
                return Err("Down did not move from the preference row to the action row".into());
            }
            app.handle(Event::Click(313, 746), p, Instant::now());
            if app.setup.remember || app.setup.trust_device || app.setup.busy {
                return Err("The pointer did not toggle only Remember Me".into());
            }
            picture(app, p, &output, "login-otp-disabled", false)?;
            app.handle(Event::Click(873, 746), p, Instant::now());
            picture(app, p, &output, "login-otp-device-only", false)?;
        }
        app.setup.remember = true;
        app.settings.language = Language::De;
        picture(app, p, &output, "login-otp-german", false)?;
        app.settings.language = Language::Ru;
        picture(app, p, &output, "login-otp-russian", false)?;
        app.settings.language = Language::En;
        app.settings.remember = true;
        app.settings.trust_device = true;
        app.setup.needs_otp = false;
        app.setup.host = "192.168.200.254".into();
        app.setup.port = "7719".into();
        let endpoint = app.setup.address().map_err(|err| format!("{err:?}"))?;
        let fixture = crate::nas_tls::Certificate {
            fingerprint: std::array::from_fn(|byte| (byte * 7) as u8),
            subject: "CN=Sample NAS".into(),
            issuer: "CN=Sample local issuer".into(),
            from: "2026-01-01 00:00 UTC".into(),
            until: "2030-01-01 00:00 UTC".into(),
        };
        use crate::{nas_tls::Issue, synology::Error};
        for (error, scene) in [
            (Issue::Untrusted, "https-untrusted"),
            (Issue::Name, "https-name-mismatch"),
            (Issue::Expired, "https-expired"),
            (Issue::Version, "https-protocol"),
            (Issue::Changed, "https-changed"),
        ] {
            app.error = Some(Error::Tls(error));
            picture(app, p, &output, scene, false)?;
        }
        app.certificate_dialog = Some(app::CertificateDialog {
            address: endpoint.clone(),
            certificate: fixture.clone(),
            verifying: true,
        });
        app.focus(Action::Back);
        picture(app, p, &output, "https-verify-fingerprint", false)?;
        if app.vault_auth() {
            // The production transport does not write trust without an unlocked
            // vault. A review frame uses a synthetic certificate, not a bypass.
            app.certificate_dialog = None;
            app.error = None;
        } else {
            let old_pin = crate::nas_tls::saved(&endpoint);
            let old_server = app.settings.server.clone();
            let old_demo = app.demo_mode;
            crate::nas_tls::save(&endpoint, Some(fixture)).map_err(|err| err.to_string())?;
            let result = (|| {
                picture(app, p, &output, "https-verify-replacement", false)?;
                app.certificate_dialog = None;
                app.error = None;
                app.demo_mode = false;
                app.settings.server = endpoint.clone();
                app.route(8);
                app.settings_section = app::SettingsSection::Connection;
                app.focus(Action::ViewCertificate);
                picture(app, p, &output, "https-connection-security", false)?;
                app.act(Action::ViewCertificate, p, Instant::now());
                picture(app, p, &output, "https-manage-certificate", false)
            })();
            app.certificate_dialog = None;
            app.settings.server = old_server;
            app.demo_mode = old_demo;
            crate::nas_tls::save(&endpoint, old_pin).map_err(|err| err.to_string())?;
            result?;
        }
        app.demo(false, p);
        app.route(8);
        let now = Instant::now();
        app.act(
            Action::SettingsSection(app::SettingsSection::Connection),
            p,
            now,
        );
        picture(app, p, &output, "settings-connection", false)?;
        app.act(
            Action::SettingsSection(app::SettingsSection::Privacy),
            p,
            now,
        );
        app.focus(Action::LocalOnly);
        picture(app, p, &output, "settings-privacy", false)?;
        app.act(Action::LocalOnly, p, now);
        picture(app, p, &output, "settings-local-only-confirmation", false)?;
        app.act(Action::Back, p, now);
        app.settings.local_only = true;
        picture(app, p, &output, "settings-local-only", false)?;
        app.settings.local_only = false;
        app.act(
            Action::SettingsSection(app::SettingsSection::Diagnostics),
            p,
            now,
        );
        app.act(Action::ClearLogs, p, now);
        picture(app, p, &output, "settings-clear-logs-confirmation", false)?;
        app.act(Action::Back, p, now);
        app.settings_section = app::SettingsSection::General;
        for (nav, scene) in [
            (0, "home"),
            (1, "timeline"),
            (2, "albums"),
            (3, "people"),
            (4, "folders"),
            (app::PLACES_NAV, "places"),
            (app::MAP_NAV, "map"),
            (6, "videos-newest"),
            (8, "settings"),
        ] {
            app.route(nav);
            picture(app, p, &output, scene, false)?;
            measurements.push(measure_scene(app, p, name, scene));
            if matches!(nav, 1..=3 | app::PLACES_NAV) && !app.shelf.items.is_empty() {
                app.focus(Action::Card(0));
                picture(app, p, &output, &format!("{scene}-focused"), false)?;
            }
            if nav == 0 {
                if let Some(hero) = app
                    .hits
                    .iter()
                    .find(|hit| hit.rect.y == 144. && hit.rect.w > 1000.)
                {
                    app.focus(hero.action);
                    picture(app, p, &output, "home-hero-focused", false)?;
                }
            }
            if nav == 1 {
                if let Some(bottom) = app.timeline_rows(app.shelf.top).get(2) {
                    let item = bottom[bottom.len().min(2) - 1];
                    app.focus(Action::Card(item));
                    let top = app.shelf.top;
                    app.handle(Event::Key(81, 0, false), p, Instant::now());
                    if app.shelf.top <= top {
                        return Err("Timeline Down did not scroll past the third row".into());
                    }
                    picture(app, p, &output, "timeline-after-down", false)?;
                }
            }
            if nav == 6 {
                app.act(
                    Action::SortChoice(Some(crate::model::SortOrder::Oldest)),
                    p,
                    Instant::now(),
                );
                picture(app, p, &output, "videos-oldest", false)?;
                app.act(
                    Action::SortChoice(Some(crate::model::SortOrder::Newest)),
                    p,
                    Instant::now(),
                );
                picture(app, p, &output, "videos-newest", false)?;
            }
            if matches!(nav, 1 | 6) {
                let original = app.shelf.items.clone();
                let next = app.shelf.next.take();
                let sort = app.shelf.sort;
                app.shelf.sort = crate::model::SortOrder::Newest;
                app.shelf.top = 0;
                app.shelf.focus = 0;
                app.shelf.offset = 0;
                for (i, item) in app.shelf.items.iter_mut().enumerate() {
                    let year = 2026 - (i / 2).min(23) as i32;
                    let stamp = chrono::NaiveDate::from_ymd_opt(year, 7, 1)
                        .unwrap()
                        .and_hms_opt(12, 0, 0)
                        .unwrap()
                        .and_utc()
                        .timestamp();
                    item.time = Some(stamp);
                    item.captured = Some(stamp);
                }
                let first = *app
                    .gallery_years()
                    .first()
                    .ok_or("Year navigator missing")?;
                let last = *app.gallery_years().last().ok_or("Year navigator missing")?;
                if last == first {
                    return Err("Year navigator requires multiple populated years".into());
                }
                app.focus(Action::GalleryYear(first));
                picture(app, p, &output, &format!("{scene}-years"), false)?;
                app.act(Action::GalleryYear(last), p, Instant::now());
                assert_eq!(app.current_gallery_year(), Some(last));
                picture(app, p, &output, &format!("{scene}-year-jump"), false)?;
                app.focus(Action::GalleryYear(last));
                app.handle(Event::Key(80, 0, false), p, Instant::now());
                assert!(matches!(app.focus, Action::Card(_)));
                if nav == 1 {
                    app.shelf.items.truncate(6);
                    app.shelf.top = 0;
                    app.shelf.focus = 0;
                    app.focus(Action::Card(0));
                    picture(app, p, &output, "timeline-years-compact", false)?;
                }
                app.shelf.items = original;
                app.shelf.next = next;
                app.shelf.sort = sort;
                app.shelf.top = 0;
                app.shelf.focus = 0;
                app.shelf.selected = Action::Card(0);
                app.focus(Action::Card(0));
            }
            if nav == app::PLACES_NAV {
                use crate::explore::PlaceGrouping;
                for (mode, scene) in [
                    (PlaceGrouping::Countries, "places-countries"),
                    (PlaceGrouping::Detailed, "places-detailed"),
                    (PlaceGrouping::Cities, "places-cities"),
                ] {
                    app.act(Action::PlaceGrouping(mode), p, Instant::now());
                    picture(app, p, &output, scene, false)?;
                }
                app.open_item(0, Instant::now());
                picture(app, p, &output, "places-collection", false)?;
                let expected = app.shelf.items.len();
                if expected == 0 {
                    return Err("The demo place must open its photo collection".into());
                }
                app.act(Action::AlbumMap, p, Instant::now());
                picture(app, p, &output, "places-map", false)?;
                if app.discovery.map_count.0 != expected {
                    return Err("Map and Places returned different photo membership".into());
                }
                app.act(Action::SharedTab(app::PLACES_NAV), p, Instant::now());
                picture(app, p, &output, "places-shared", false)?;
            }
        }
        app.act(Action::Appearance, p, Instant::now());
        picture(app, p, &output, "appearance-full", false)?;
        app.act(Action::GlassLevel(false, -50), p, Instant::now());
        app.act(Action::GlassLevel(true, -50), p, Instant::now());
        picture(app, p, &output, "appearance-opacity-15-blur-0", false)?;
        app.act(Action::GlassLevel(false, 85), p, Instant::now());
        app.act(Action::GlassLevel(true, 100), p, Instant::now());
        picture(app, p, &output, "appearance-opacity-100-blur-100", false)?;
        app.act(Action::GlassLevel(false, -35), p, Instant::now());
        picture(app, p, &output, "appearance-opacity-65-blur-100", false)?;
        app.act(Action::GlassLevel(true, -50), p, Instant::now());
        for (effect, scene) in [
            (Glass::Reduced, "appearance-reduced"),
            (Glass::Off, "appearance-off"),
        ] {
            app.act(Action::Glass(effect), p, Instant::now());
            picture(app, p, &output, scene, false)?;
        }
        app.settings.language = Language::Sl;
        app.act(Action::Theme(Theme::Auto), p, Instant::now());
        picture(app, p, &output, "appearance-auto-sl", false)?;
        app.act(Action::Theme(theme), p, Instant::now());
        app.act(Action::Glass(Glass::Full), p, Instant::now());
        app.settings.language = Language::En;
        app.route(0);
        app.settings.sidebar = SidebarMode::Expanded;
        picture(app, p, &output, "sidebar-expanded", false)?;
        measurements.push(measure_scene(app, p, name, "sidebar-expanded"));
        app.focus(Action::Support);
        picture(app, p, &output, "home-donation-focused", false)?;
        let support = app
            .hits
            .iter()
            .find(|hit| hit.action == Action::Support)
            .ok_or("Home donation action is missing")?
            .rect;
        app.handle(
            Event::Click(support.cx() as i32, support.cy() as i32),
            p,
            Instant::now(),
        );
        if !app.support_open {
            return Err("The Home logo did not open the donation dialog".into());
        }
        picture(app, p, &output, "buy-me-a-coffee", false)?;
        app.act(Action::Back, p, Instant::now());
        if app.support_open {
            return Err("Back did not close the donation dialog".into());
        }
        app.route(8);
        app.route(app::ABOUT_NAV);
        picture(app, p, &output, "about", false)?;
        app.handle(Event::Key(79, 0, false), p, Instant::now());
        if app.focus != Action::Support {
            return Err("Remote Right did not focus the About donation icon".into());
        }
        picture(app, p, &output, "about-donation-focused", false)?;
        app.handle(Event::Key(40, 13, false), p, Instant::now());
        if !app.support_open {
            return Err("Remote OK did not open the About donation dialog".into());
        }
        picture(app, p, &output, "about-donation", false)?;
        app.act(Action::Back, p, Instant::now());
        if app.support_open || app.focus != Action::Support || app.view != View::About {
            return Err("Closing the donation dialog did not restore About focus".into());
        }
        app.act(Action::Back, p, Instant::now());
        if app.view != View::Library {
            return Err("Back from About did not restore the library".into());
        }
        app.route(0);
        app.settings.sidebar = SidebarMode::Compact;
        picture(app, p, &output, "sidebar-compact", false)?;
        app.route(2);
        picture(app, p, &output, "combined-albums", false)?;
        if let Some(index) = app
            .shelf
            .items
            .iter()
            .position(|row| row.space == crate::model::Space::Received)
        {
            app.open_item(index, Instant::now());
            picture(app, p, &output, "combined-received-collection", false)?;
            if app.collection_position(12).total != Some(256)
                || app
                    .shelf
                    .items
                    .iter()
                    .any(|row| row.space != crate::model::Space::Received)
            {
                return Err("Combined Albums lost the original shared context".into());
            }
        } else {
            return Err("Combined Albums did not include received albums".into());
        }
        app.route(app::RECEIVED_NAV);
        picture(app, p, &output, "shared-albums", false)?;
        app.open_item(0, Instant::now());
        picture(app, p, &output, "shared-collection", false)?;
        app.open_item(12, Instant::now());
        if app.collection_position(12).total != Some(256) {
            return Err("Shared demo must show 13 of 256".into());
        }
        picture(app, p, &output, "shared-fullscreen-13-of-256", false)?;
        app.act(Action::CloseViewer, p, Instant::now());
        app.act(Action::Background(Background::Solid), p, Instant::now());
        for (nav, scene) in [
            (1, "timeline-solid"),
            (4, "folders-solid"),
            (8, "settings-solid"),
        ] {
            app.route(nav);
            picture(app, p, &output, scene, false)?;
        }
        app.route(1);
        picture(app, p, &output, "timeline-before-viewer", false)?;
        app.open_item(0, Instant::now());
        picture(app, p, &output, "photo-controls", false)?;
        measurements.push(measure_scene(app, p, name, "photo-controls"));
        app.act(Action::CloseViewer, p, Instant::now());
        app.route(6);
        picture(app, p, &output, "videos", false)?;
        app.open_item(0, Instant::now());
        if app.settings.video_performance {
            return Err("Video performance is enabled in the acceptance fixture".into());
        }
        picture(app, p, &output, "video", false)?;
        measurements.push(measure_scene(app, p, name, "video-controls"));
        app.handle(Event::Key(82, 0, false), p, Instant::now());
        if app
            .video
            .as_ref()
            .is_some_and(|video| video.showing_controls(Instant::now()))
        {
            return Err("Remote Up failed to hide video controls".into());
        }
        picture(app, p, &output, "video-controls-hidden", false)?;
        app.handle(Event::Key(81, 0, false), p, Instant::now());
        if !app
            .video
            .as_ref()
            .is_some_and(|video| video.showing_controls(Instant::now()))
        {
            return Err("Remote Down failed to restore video controls".into());
        }
        picture(app, p, &output, "video-controls-restored", false)?;
        app.focus(Action::VideoRotate(1));
        let position = app.video.as_ref().unwrap().position(Instant::now());
        app.handle(Event::Key(40, 13, false), p, Instant::now());
        let video = app.video.as_ref().unwrap();
        if video.manual_turns != 1 || video.position(Instant::now()) != position {
            return Err(
                "Rotate right changed playback position or failed to turn the image".into(),
            );
        }
        picture(app, p, &output, "video-rotate-right", false)?;
        app.handle(Event::Key(80, 0, false), p, Instant::now());
        if app.focus != Action::VideoRotate(-1) {
            return Err("Left did not focus Rotate left".into());
        }
        app.handle(Event::Key(40, 13, false), p, Instant::now());
        if app.video.as_ref().unwrap().manual_turns != 0 {
            return Err("Rotate left did not restore original orientation".into());
        }
        app.handle(Event::Key(40, 13, false), p, Instant::now());
        picture(app, p, &output, "video-rotate-left", false)?;
        app.act(Action::CloseViewer, p, Instant::now());
        app.view = View::Pair;
        app.phone_status = crate::pairing::Status::Unavailable(crate::pairing::SetupIssue::Missing);
        app.focus(Action::ManualSignIn);
        picture(app, p, &output, "phone-setup", false)?;
        app.phone = Some(crate::pairing::Session::preview());
        app.phone_status = crate::pairing::Status::Waiting;
        picture(app, p, &output, "phone-qr", false)?;
        app.phone = None;
        app.view = View::Welcome;
    }
    std::fs::write(
        output.join("appearance-performance.json"),
        serde_json::to_string_pretty(&measurements).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

pub fn capture_languages(app: &mut App, p: &mut Painter, output: PathBuf) -> Result<(), String> {
    use crate::{
        app,
        model::{Language, SidebarMode},
    };
    for language in Language::ALL {
        let output = output.join(language.code());
        std::fs::create_dir_all(&output).map_err(|error| error.to_string())?;
        app.settings.language = language;
        app.settings.sidebar = SidebarMode::Expanded;
        app.demo(false, p);
        for (nav, label) in [
            (0, "home-sidebar"),
            (1, "timeline"),
            (2, "albums"),
            (6, "videos"),
            (app::PLACES_NAV, "places"),
            (8, "settings"),
        ] {
            app.route(nav);
            picture(app, p, &output, label, false)?;
        }
        app.act(Action::Setting(0), p, Instant::now());
        picture(app, p, &output, "language", false)?;
        app.route(1);
        picture(app, p, &output, "timeline", false)?;
        app.open_item(0, Instant::now());
        picture(app, p, &output, "viewer", false)?;
        app.act(Action::CloseViewer, p, Instant::now());
        app.view = View::Connect;
        app.error = None;
        app.setup.needs_otp = false;
        picture(app, p, &output, "authentication", false)?;
        app.setup.needs_otp = true;
        app.error = Some(crate::synology::Error::WrongOtp);
        picture(app, p, &output, "verification-error", false)?;
    }
    Ok(())
}

fn map_timing(app: &mut App, painter: &mut Painter, output: &Path) -> Result<(), String> {
    let camera = app.discovery.camera;
    let mut samples = Vec::new();
    let started = Instant::now();
    for frame in 0..24 {
        app.discovery
            .camera
            .pan(if frame < 12 { 12.0 } else { -12.0 }, 3.0);
        let began = Instant::now();
        ui::draw(app, painter, began, false);

        samples.push(began.elapsed().as_secs_f64() * 1000.0);
        painter.present();
    }
    app.discovery.camera = camera;
    ui::draw(app, painter, Instant::now(), false);
    let report = serde_json::json!({
        "commit": env!("UXPHOTOS_COMMIT"),
        "renderer": painter.device.render_name,
        "elapsed_ms": started.elapsed().as_secs_f64()*1000.0,
        "draw_and_resolve_ms": samples,
        "indexed_items": app.discovery.items.len(),
        "visible_clusters": app.discovery.markers.len(),
        "basemap_texture_bytes": painter.map_texture_bytes(),
        "photo_texture_bytes": painter.texture_bytes(),
        "rss_and_peak_kib": crate::runtime::memory(),
    });
    std::fs::write(
        output.join("map-performance.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .map_err(|error| error.to_string())
}

fn sidebar_sequence(app: &mut App, painter: &mut Painter, output: &Path) -> Result<(), String> {
    let frames = output.join("sidebar-frames");
    std::fs::create_dir_all(&frames).map_err(|error| error.to_string())?;
    let initial_textures = painter.texture_bytes();
    let start = Instant::now();
    let mut draw_ms = Vec::new();
    let mut widths = Vec::new();
    let collection = app.shelf.id;
    let selection = app.shelf.selected;
    let view = app.view;
    for frame in 0..28 {
        let now = start + Duration::from_millis(frame * 40);
        match frame {
            1 => app.handle(Event::Motion(62, 188), painter, now),
            10 => app.handle(Event::Motion(211, 199), painter, now),
            12 => {
                let x = 197;
                let y = (145..424)
                    .find(|&y| {
                        !app.hits.iter().any(|hit| {
                            matches!(hit.action, Action::Nav(_) | Action::SidebarLogout)
                                && hit.rect.contains(x as f32, y as f32)
                        })
                    })
                    .ok_or("Sidebar fixture needs a gap over the Home hero")?;
                app.handle(Event::Click(x, y), painter, now);
            }
            14 => app.handle(Event::Motion(431, 674), painter, now),
            _ => {}
        }
        if app.view != view || app.shelf.id != collection || app.shelf.selected != selection {
            return Err("Sidebar overlay changed the gallery selection".into());
        }
        let width = app.sidebar.area().w;
        app.update(painter, now);
        let began = Instant::now();
        ui::draw(app, painter, now, false);

        if (width - app.sidebar.area().w).abs() > 0.01 {
            draw_ms.push(began.elapsed().as_secs_f64() * 1000.0);
        }
        widths.push(app.sidebar.area().w);
        painter.screenshot(&frames.join(format!("{frame:02}.png")))?;
        painter.present();
    }
    if widths[0] != crate::sidebar::COLLAPSED
        || widths[9] != crate::sidebar::EXPANDED
        || widths[27] != crate::sidebar::COLLAPSED
    {
        return Err("The sidebar interaction did not reach both endpoints".into());
    }
    std::fs::copy(frames.join("00.png"), output.join("sidebar-collapsed.png"))
        .map_err(|error| error.to_string())?;
    std::fs::copy(frames.join("10.png"), output.join("sidebar-expanded.png"))
        .map_err(|error| error.to_string())?;
    let report = serde_json::json!({
        "commit": env!("UXPHOTOS_COMMIT"),
        "backend": painter.device.render_name,
        "draw_and_resolve_ms_during_sidebar_transition": draw_ms,
        "photo_texture_bytes_at_start": initial_textures,
        "photo_texture_bytes_at_end": painter.texture_bytes(),
        "replay_frame_interval_ms": 40,
        "sidebar_width_per_frame": widths,
    });
    std::fs::write(
        output.join("sidebar-performance.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .map_err(|error| error.to_string())?;
    // Reset the synthetic clock before the capture returns to real elapsed time.
    app.sidebar = crate::sidebar::Sidebar::new(Instant::now());
    app.focus(Action::Nav(0));
    app.act(Action::SidebarLogout, painter, Instant::now());
    picture(app, painter, output, "sidebar-sign-out-confirmation", false)?;
    if !app.has_account() || app.sign_out_from.is_none() {
        return Err("Opening the confirmation changed the authenticated account".into());
    }
    app.act(Action::Back, painter, Instant::now());
    app.focus(Action::Nav(0));
    app.handle(Event::Key(81, 0, false), painter, Instant::now());
    picture(app, painter, output, "sidebar-directional", false)?;
    app.handle(Event::Key(79, 0, false), painter, Instant::now());
    if app.focus != Action::Card(0) || app.sidebar.remote {
        return Err("Directional sidebar exit did not restore the gallery".into());
    }
    app.focus(Action::Nav(0));
    Ok(())
}

pub fn benchmark(app: &mut App, p: &mut Painter, seconds: u64) -> Result<(), String> {
    let started = Instant::now();
    let (w, h) = p.device.output();
    let mut rendered = 0u64;
    let mut next = started;
    let mut maximum_rss = 0u64;
    let mut max_textures = 0usize;
    let mut sample = started;
    let mut focus = 2;
    while started.elapsed() < Duration::from_secs(seconds) {
        if p.device
            .events(2)
            .iter()
            .any(|e| matches!(e, Event::Quit(_)))
        {
            return Err("Benchmark interrupted".into());
        }
        let now = Instant::now();
        if rendered == 2 {
            app.route(1);
        }
        if now >= next && !app.shelf.items.is_empty() {
            app.handle(Event::Key(81, 0, true), p, now);
            focus += 1;
            if focus % 31 == 0 {
                app.route(if app.active == 1 { 2 } else { 1 });
            }
            next = now + Duration::from_millis(75);
        }
        app.update(p, now);
        let began = Instant::now();
        ui::draw(app, p, now, false);

        let presenting = Instant::now();
        p.present();
        let completed = Instant::now();
        app.metrics.frame(
            (presenting - began).as_secs_f64() * 1000.0,
            (completed - presenting).as_secs_f64() * 1000.0,
            completed,
            true,
        );
        rendered += 1;
        max_textures = max_textures.max(p.texture_bytes());
        if now >= sample {
            maximum_rss = maximum_rss.max(crate::runtime::memory().0.unwrap_or(0));
            sample = now + Duration::from_secs(1);
        }
    }
    let report = serde_json::json!({
        "target": if crate::sdl::TV { "ARM webOS" } else { std::env::consts::OS },
        "workload": "local demo gallery scroll and switching with animated focus",
        "commit": env!("UXPHOTOS_COMMIT"), "backend": p.device.render_name, "width": w, "height": h,
        "test_seconds": started.elapsed().as_secs_f64(), "frames": rendered,
        "sdl_present_calls_per_second": rendered as f64 / started.elapsed().as_secs_f64(),
        "active_present_interval_mean_ms_recent_240": app.metrics.active_interval(),
        "draw_mean_ms_recent_240": app.metrics.draw_mean(), "present_call_mean_ms_recent_240": app.metrics.present_mean(),
        "frame_draw_and_present_mean_ms_recent_240": app.metrics.average(),
        "frame_draw_and_present_p95_ms_recent_240": app.metrics.p95(),
        "frames_over_16_67_ms": app.metrics.slow_frames,
        "peak_sampled_rss_kib": maximum_rss, "peak_estimated_photo_texture_bytes": max_textures
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    Ok(())
}
