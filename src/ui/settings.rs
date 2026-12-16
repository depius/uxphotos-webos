use super::*;

pub(super) fn settings(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    let left = crate::sidebar::Sidebar::content_left(app.settings.sidebar);
    text(
        p,
        app.t("Settings", "Nastavitve"),
        left,
        70.0,
        crate::appearance::TITLE,
        colors.text,
    );
    let s = &app.settings;
    let language = app.settings.language;
    let on = |value| {
        if value {
            language.say("On", "Vklopljeno")
        } else {
            language.say("Off", "Izklopljeno")
        }
    };
    let layout = match s.columns {
        4 => app.t("Large", "Velika"),
        5 => app.t("Standard", "Običajna"),
        _ => app.t("Compact", "Kompaktna"),
    };
    let transition = match s.transition {
        Transition::Cut => app.t("Instant", "Takoj"),
        Transition::Crossfade => app.t("Crossfade", "Preliv"),
        Transition::Slide => app.t("Slide", "Zdrs"),
        Transition::Zoom => app.t("Slow zoom", "Počasna povečava"),
    };
    let options = [
        (app.t("Language", "Jezik"), s.language.name().into()),
        (app.t("Gallery density", "Gostota galerije"), layout.into()),
        (
            app.t("Photo quality", "Kakovost fotografij"),
            match s.photo_quality {
                crate::model::PhotoQuality::Auto => app.t("Auto", "Samodejno"),
                crate::model::PhotoQuality::Fast => app.t("Fast", "Hitro"),
                crate::model::PhotoQuality::High => app.t("High quality", "Visoka kakovost"),
                crate::model::PhotoQuality::Original => app.t("Original", "Izvirnik"),
            }
            .into(),
        ),
        (
            app.t("Default photo scaling", "Privzeta prilagoditev"),
            if s.fill {
                app.t("Fill", "Zapolni").into()
            } else {
                app.t("Fit", "Prilagodi").into()
            },
        ),
        (
            app.t("Slideshow interval", "Čas diaprojekcije"),
            format!("{} s", s.interval),
        ),
        (
            app.t("Slideshow transition", "Prehod diaprojekcije"),
            transition.into(),
        ),
        (
            app.t("Shuffle slideshow", "Premešaj diaprojekcijo"),
            on(s.random).into(),
        ),
        (
            app.t("Repeat slideshow", "Ponovi diaprojekcijo"),
            on(s.repeat).into(),
        ),
        (
            app.t("Show photo details", "Prikaži podatke fotografije"),
            on(s.metadata).into(),
        ),
        (
            app.t("Prefetch nearby photos", "Vnaprej naloži fotografije"),
            on(s.prefetch).into(),
        ),
        (
            app.t("Texture cache limit", "Omejitev predpomnilnika tekstur"),
            format!("{} MiB", s.texture_mib),
        ),
        (
            app.t("Frame-time overlay", "Prikaz časa izrisa"),
            on(s.fps).into(),
        ),
        (
            app.t("Idle photo frame", "Fotookvir ob nedejavnosti"),
            if s.frame_idle_minutes == 0 {
                on(false).into()
            } else {
                format!("{} min", s.frame_idle_minutes)
            },
        ),
    ];
    use crate::app::SettingsSection;
    use SettingsSection::*;
    let categories = Rect::new(left, 177., 326., 780.);
    p.glass(categories, crate::appearance::RADIUS_PANEL);
    for (index, section) in SettingsSection::ALL.into_iter().enumerate() {
        button(
            app,
            p,
            Action::SettingsSection(section),
            Rect::new(left + 16., 195. + index as f32 * 75., 294., 61.),
            section.label(app.settings.language),
            section == app.settings_section,
        );
    }
    let pane = Rect::new(left + 355., 177., END_X - left - 355., 780.);
    p.glass(pane, crate::appearance::RADIUS_PANEL);
    text(
        p,
        app.settings_section.label(app.settings.language),
        pane.x + 30.,
        207.,
        48,
        colors.text,
    );
    let row = |index: usize| Rect::new(pane.x + 29., 286. + index as f32 * 85., pane.w - 58., 67.);
    let setting = |app: &mut App, p: &mut Painter, i, index| {
        let (label, value) = &options[index];
        preference_row(app, p, Action::Setting(index), row(i), label, value);
    };
    match app.settings_section {
        General => {
            setting(app, p, 0, 0);
            let label = app.t("Display on restart", "Zaslon ob ponovnem zagonu");
            let value = app.settings.display_resolution.label(app.settings.language);
            preference_row(app, p, Action::DisplayResolution, row(1), label, value);
        }
        Appearance => {
            appearance_controls(app, p, pane);
        }
        Gallery => {
            setting(app, p, 0, 1);
            for (i, (label, value)) in gallery_options(app).into_iter().enumerate() {
                let value = on(value);
                preference_row(app, p, Action::GalleryOption(i), row(i + 1), label, value);
            }
            setting(app, p, 5, 9);
            setting(app, p, 6, 10);
        }
        Photo => {
            for (i, index) in [2, 3, 8].into_iter().enumerate() {
                setting(app, p, i, index);
            }
            let title = app.t("Photo information", "Podatki o fotografiji");
            button(app, p, Action::PhotoInformation, row(3), title, false);
        }
        Slideshow => {
            for (i, index) in [4, 5, 6, 7, 12].into_iter().enumerate() {
                setting(app, p, i, index);
            }
        }
        Video => {
            let value = on(app.settings.video_performance);
            let label = app.t("Video performance", "Zmogljivost videa");
            preference_row(app, p, Action::VideoPerformance, row(0), label, value);
        }
        Sidebar => {
            let language = app.settings.language;
            for (i, mode) in crate::model::SidebarMode::ALL.into_iter().enumerate() {
                let selected = mode == app.settings.sidebar;
                button(
                    app,
                    p,
                    Action::SidebarMode(mode),
                    row(i),
                    mode.label(language),
                    selected,
                );
            }
            text(
                p,
                app.t("Sidebar speed", "Hitrost stranske vrstice"),
                pane.x + 30.,
                547.,
                27,
                colors.muted,
            );
            for (i, speed) in crate::model::SidebarSpeed::ALL.into_iter().enumerate() {
                let selected = speed == app.settings.sidebar_speed;
                button(
                    app,
                    p,
                    Action::SidebarSpeed(speed),
                    row(i + 4),
                    speed.label(language),
                    selected,
                );
            }
        }
        Connection => {
            let connected = app.has_account();
            let demo = app.demo_mode;
            let identity = if demo {
                app.t("Demo library", "Predstavitvena knjižnica")
            } else if connected {
                &app.settings.username
            } else {
                app.t("Signed out", "Odjavljeni")
            };
            p.text(identity, pane.x + 34., 293., 37, colors.text, pane.w - 75.);
            if !demo && !app.settings.server.is_empty() {
                p.text(
                    &app.settings.server,
                    pane.x + 34.,
                    342.,
                    27,
                    colors.muted,
                    pane.w - 75.,
                );
                p.text(
                    &format!(
                        "{} · {}",
                        app.t("Remember me", "Zapomni si me"),
                        on(app.settings.remember)
                    ),
                    pane.x + 34.,
                    388.,
                    27,
                    colors.muted,
                    pane.w - 75.,
                );
            }
            if connected && !demo && crate::network::direct_lan(&app.settings.server).is_some() {
                p.text(
                    app.t("Direct LAN", "Neposredna povezava LAN"),
                    pane.x + 34.,
                    431.,
                    27,
                    colors.muted,
                    pane.w - 75.,
                );
            }
            let label = app.t("Connection settings", "Nastavitve povezave");
            button(app, p, Action::Configure, row(3), label, false);
            if connected {
                let label = if demo {
                    app.t("Exit demo", "Zapri predstavitev")
                } else {
                    app.t("Sign out", "Odjava")
                };
                button(app, p, Action::Logout, row(4), label, false);
            }
            if !app.settings.server.is_empty() {
                let pinned = crate::nas_tls::saved(&app.settings.server).is_some();
                let security = if crate::nas_tls::session_only(&app.settings.server) {
                    if pinned {
                        app.t(
                            "Certificate trusted until the app closes.",
                            "Potrdilo je zaupanja vredno do zaprtja aplikacije.",
                        )
                    } else {
                        app.t(
                            "Verify the NAS certificate for this app run.",
                            "Preverite potrdilo NAS za ta zagon aplikacije.",
                        )
                    }
                } else if pinned && connected && !demo {
                    app.t(
                        "HTTPS · Verified local certificate",
                        "HTTPS · Preverjeno lokalno potrdilo",
                    )
                } else if pinned {
                    app.t(
                        "HTTPS · Saved local certificate",
                        "HTTPS · Shranjeno lokalno potrdilo",
                    )
                } else if app.settings.server.starts_with("https://") {
                    app.t(
                        "HTTPS · Standard certificate verification",
                        "HTTPS · Običajno preverjanje potrdila",
                    )
                } else {
                    app.t("HTTP is unencrypted.", "Povezava HTTP ni šifrirana.")
                };
                p.text(security, pane.x + 34., 755., 27, colors.muted, pane.w - 75.);
                if pinned {
                    button(
                        app,
                        p,
                        Action::ViewCertificate,
                        row(6),
                        app.t("Trusted NAS certificate", "Zaupanja vredno potrdilo NAS"),
                        false,
                    );
                }
            }
        }
        Diagnostics => {
            let label = app.t("Diagnostics", "Diagnostika");
            button(app, p, Action::Diagnostic, row(0), label, false);
            setting(app, p, 1, 11);
            let value = on(app.settings.detailed_diagnostics);
            let label = app.t(
                "Detailed diagnostic logging",
                "Podrobno beleženje diagnostike",
            );
            preference_row(app, p, Action::DetailedDiagnostics, row(2), label, value);
            let label = app.t("Clear logs", "Izbriši dnevnike");
            button(app, p, Action::ClearLogs, row(3), label, false);
        }
        Privacy => {
            let label = app.t("Local only", "Samo lokalno");
            let value = if app.local_check_pending {
                app.t("Checking connection…", "Preverjanje povezave…")
            } else {
                on(app.settings.local_only)
            };
            preference_row(app, p, Action::LocalOnly, row(0), label, value);
            let label = app.t("Online maps", "Spletni zemljevidi");
            let value = if app.settings.local_only {
                app.t(
                    "Paused in Local only",
                    "Začasno ustavljeno v načinu Samo lokalno",
                )
            } else {
                on(app.settings.online_maps)
            };
            preference_row(app, p, Action::OnlineMaps, row(1), label, value);
            let label = app.t("Clear local cache", "Počisti lokalni predpomnilnik");
            button(app, p, Action::ClearCache, row(2), label, false);
            let label = app.t("Privacy information", "Informacije o zasebnosti");
            button(app, p, Action::PrivacyInformation, row(3), label, false);
        }
    }
}

fn preference_row(
    app: &mut App,
    p: &mut Painter,
    action: Action,
    rect: Rect,
    label: &str,
    value: &str,
) {
    let c = p.palette();
    if app.focus == action {
        p.focus_ring(rect, crate::appearance::RADIUS_CONTROL, c.panel_high);
    } else {
        p.glass(rect, crate::appearance::RADIUS_CONTROL);
    }
    p.text(label, rect.x + 20., rect.y + 20., 29, c.text, rect.w * 0.57);
    p.text(
        value,
        rect.x + rect.w * 0.61,
        rect.y + 21.,
        27,
        c.accent,
        rect.w * 0.39 - 15.,
    );
    app.hit(action, rect);
}

pub(super) fn about(app: &mut App, p: &mut Painter) {
    let c = p.palette();
    let radius = crate::appearance::RADIUS_PANEL;
    let x = crate::sidebar::Sidebar::content_left(app.settings.sidebar);
    let w = END_X - x;
    text(
        p,
        app::nav_name(app.settings.language, app::ABOUT_NAV),
        x,
        72.,
        crate::appearance::TITLE,
        c.text,
    );

    let header = Rect::new(x, 183., w, 157.);
    p.glass(header, radius);
    p.brand_mark(Rect::new(x + 33., 214., 94., 94.));
    p.rect(Rect::new(x + 153., 216., 1., 90.), c.edge);
    wordmark(p, x + 181., 208., 59, 255, false);

    let label_x = x + 31.;
    let value_x = x + 338.;
    let value_w = END_X - value_x - 30.;
    let rows = [
        (app.t("Version", "Različica"), env!("CARGO_PKG_VERSION")),
        (app.t("Developer", "Razvijalec"), "Matej Skuhala (@depius)"),
        (
            app.t("Description", "Opis"),
            app.t(
                "Independent Synology Photos client",
                "Neodvisen odjemalec za Synology Photos",
            ),
        ),
    ];
    for (i, (label, value)) in rows.into_iter().enumerate() {
        let y = 371. + 59. * i as f32;
        if i == 0 {
            p.rounded(Rect::new(x, y, w, 57.), 12, c.panel_high);
            p.rounded(Rect::new(x, y + 6., 4., 45.), 2, c.accent);
        }
        p.text(label, label_x, y + 10., 29, c.text, 278.);
        p.text(value, value_x, y + 10., 29, c.text, value_w);
        if i != 0 {
            p.rect(Rect::new(x + 5., y + 57., w - 10., 1.), c.edge);
        }
    }
    p.text(
        app.t("License / Notices", "Licenca in obvestila"),
        label_x,
        561.,
        29,
        c.text,
        278.,
    );
    for (i, notice) in [
        app.t(
            "UxPhotos · GPL-3.0-or-later · Based in part on PlxNative",
            "UxPhotos · GPL-3.0-or-later · Delno temelji na PlxNative",
        ),
        "FFmpeg 7.1.6 · GPL-3.0-or-later",
        "Lucide · ISC / Feather · MIT / DM Sans, Noto Sans · SIL OFL 1.1",
        "© OpenStreetMap contributors · ODbL / Natural Earth · Public domain",
        "SDL2 · zlib / SQLite · Public domain / qrcodegen · MIT",
    ]
    .into_iter()
    .enumerate()
    {
        p.text(notice, value_x, 562. + i as f32 * 33., 26, c.muted, value_w);
    }

    let banner = Rect::new(x, 758., w, 146.);
    if app.focus == Action::Support {
        p.focus_ring(banner, radius, c.panel_high);
    } else {
        p.glass(banner, radius);
    }
    p.donation_mark(Rect::new(x + 35., 784., 75., 93.));
    p.rect(Rect::new(x + 132., 795., 1., 73.), c.edge);
    p.text(
        app.t(
            "Enjoying UxPhotos? Buy me a coffee",
            "Vam je všeč UxPhotos? Kupite mi kavo",
        ),
        x + 160.,
        779.,
        34,
        c.text,
        w - 254.,
    );
    p.text(
        app.t(
            "Support development · UxPhotos is free and open source",
            "Podprite razvoj · UxPhotos je brezplačen in odprtokoden",
        ),
        x + 160.,
        838.,
        27,
        c.muted,
        w - 254.,
    );
    let chevron = (END_X - 38., banner.cy());
    p.line((chevron.0 - 10., chevron.1 - 11.), chevron, c.muted);
    p.line(chevron, (chevron.0 - 10., chevron.1 + 11.), c.muted);
    app.hit(Action::Support, banner);
    p.text(
        app.t("Privacy by design", "Zasebnost že v zasnovi"),
        x + 24.,
        928.,
        29,
        c.text,
        900.,
    );
    p.text(
        app.t("Open source · No telemetry, analytics, tracking, ads or automatic crash reports.",
            "Odprta koda · Brez telemetrije, analitike, sledenja, oglasov ali samodejnih poročil o zrušitvah."),
        x + 24., 968., 25, c.muted, 1115.,
    );
    button(
        app,
        p,
        Action::Back,
        Rect::new(1584., 951., 270., 63.),
        app.t("Back", "Nazaj"),
        false,
    );
}

pub(super) fn languages(app: &mut App, p: &mut Painter) {
    let c = p.palette();
    text(
        p,
        app.t("Language", "Jezik"),
        START_X,
        72.,
        crate::appearance::TITLE,
        c.text,
    );
    for (index, language) in crate::model::Language::ALL.into_iter().enumerate() {
        let x = START_X + (index % 3) as f32 * 562.;
        let y = 206. + (index / 3) as f32 * 128.;
        button(
            app,
            p,
            Action::ChooseLanguage(language),
            Rect::new(x, y, 526., 88.),
            language.name(),
            app.settings.language == language,
        );
    }
    button(
        app,
        p,
        Action::Back,
        Rect::new(1584., 951., 270., 63.),
        app.t("Back", "Nazaj"),
        false,
    );
}

pub(super) fn appearance_settings(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    text(
        p,
        app.t("Appearance", "Videz"),
        START_X,
        72.,
        crate::appearance::TITLE,
        colors.text,
    );
    let pane = Rect::new(START_X, 177., END_X - START_X, 780.);
    p.glass(pane, crate::appearance::RADIUS_PANEL);
    appearance_controls(app, p, pane);
    let label = app.t("Back", "Nazaj");
    button(
        app,
        p,
        Action::Back,
        Rect::new(1584., 976., 270., 54.),
        label,
        false,
    );
}

fn appearance_controls(app: &mut App, p: &mut Painter, pane: Rect) {
    use crate::appearance::{Background, Glass, Theme};
    let c = p.palette();
    let s = app.settings.appearance;
    let language = app.settings.language;
    let x = pane.x + 29.;
    let width = pane.w - 58.;
    let position = |y, i: usize, n: usize| {
        let w = (width - (n - 1) as f32 * 15.) / n as f32;
        Rect::new(x + i as f32 * (w + 15.), y, w, 53.)
    };
    for (label, y) in [
        (app.t("Theme", "Tema"), 276.),
        (app.t("Background", "Ozadje"), 374.),
        (app.t("Glass effects", "Stekleni učinki"), 472.),
    ] {
        text(p, label, x, y, 27, c.text);
    }
    for (i, theme) in Theme::ALL.into_iter().enumerate() {
        button(
            app,
            p,
            Action::Theme(theme),
            position(306., i, 3),
            theme.label(language),
            theme == s.theme,
        );
    }
    for (i, background) in [Background::Gradient, Background::Solid]
        .into_iter()
        .enumerate()
    {
        button(
            app,
            p,
            Action::Background(background),
            position(404., i, 2),
            background.label(language),
            background == s.background,
        );
    }
    for (i, glass) in Glass::ALL.into_iter().enumerate() {
        button(
            app,
            p,
            Action::Glass(glass),
            position(502., i, 4),
            glass.label(language),
            glass == s.glass,
        );
    }
    let half = (width - 100.) * 0.5;
    for (i, (blur, label, value)) in [
        (
            false,
            app.t("Glass opacity", "Neprosojnost stekla"),
            s.opacity,
        ),
        (true, app.t("Blur strength", "Moč zameglitve"), s.blur),
    ]
    .into_iter()
    .enumerate()
    {
        let left = x + i as f32 * (half + 22.);
        text(p, label, left, 582., 27, c.text);
        button(
            app,
            p,
            Action::GlassLevel(blur, -5),
            Rect::new(left, 617., 58., 52.),
            "−",
            false,
        );
        button(
            app,
            p,
            Action::GlassLevel(blur, 5),
            Rect::new(left + half - 58., 617., 58., 52.),
            "+",
            false,
        );
        p.text_center(
            &format!("{value}%"),
            Rect::new(left + 60., 617., half - 120., 52.),
            29,
            c.text,
        );
    }
    if s.theme == Theme::Auto {
        for (i, (light, label, time)) in [
            (true, app.t("Light starts", "Svetla od"), s.light_start),
            (false, app.t("Dark starts", "Temna od"), s.dark_start),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 700. + i as f32 * 60.;
            text(p, label, x, y + 12., 29, c.text);
            button(
                app,
                p,
                Action::AppearanceTime(light, -1),
                Rect::new(x + width * 0.36, y, 58., 50.),
                "−",
                false,
            );
            button(
                app,
                p,
                Action::AppearanceTime(light, 1),
                Rect::new(x + width * 0.62, y, 58., 50.),
                "+",
                false,
            );
            p.text_center(
                &format!("{:02}:{:02}", time / 60, time % 60),
                Rect::new(x + width * 0.36 + 58., y, width * 0.26 - 58., 50.),
                28,
                c.text,
            );
        }
    }
    let label = app.t("Reduced motion", "Manj gibanja");
    let enabled = app.settings.reduced_motion;
    button(
        app,
        p,
        Action::ReducedMotion,
        Rect::new(x, 851., width * 0.53, 64.),
        label,
        enabled,
    );
    p.appearance_preview(Rect::new(x + width - 249., 712., 249., 203.));
}

pub(super) fn sidebar_appearance(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    text(
        p,
        app.t("Settings / Appearance", "Nastavitve / Videz"),
        START_X,
        63.0,
        25,
        colors.info,
    );
    text(
        p,
        app.t("Sidebar", "Stranska vrstica"),
        START_X,
        100.0,
        68,
        colors.text,
    );
    for (index, mode) in crate::model::SidebarMode::ALL.into_iter().enumerate() {
        let rect = Rect::new(START_X, 225.0 + index as f32 * 98.0, 610.0, 76.0);
        let action = Action::SidebarMode(mode);
        button(
            app,
            p,
            action,
            rect,
            mode.label(app.settings.language),
            false,
        );
        if mode == app.settings.sidebar {
            p.rounded(
                Rect::new(rect.x + 29.0, rect.cy() - 6.0, 12.0, 12.0),
                6,
                if app.focus == action {
                    colors.bg
                } else {
                    colors.accent
                },
            );
        }
    }
    let speed_x = START_X + 680.0;
    text(
        p,
        app.t("Sidebar speed", "Hitrost stranske vrstice"),
        speed_x,
        173.0,
        27,
        colors.muted,
    );
    for (index, speed) in crate::model::SidebarSpeed::ALL.into_iter().enumerate() {
        let rect = Rect::new(speed_x, 225.0 + index as f32 * 98.0, 475.0, 76.0);
        let action = Action::SidebarSpeed(speed);
        button(
            app,
            p,
            action,
            rect,
            speed.label(app.settings.language),
            false,
        );
        if speed == app.settings.sidebar_speed {
            p.rounded(
                Rect::new(rect.x + 29.0, rect.cy() - 6.0, 12.0, 12.0),
                6,
                if app.focus == action {
                    colors.bg
                } else {
                    colors.accent
                },
            );
        }
    }
    button(
        app,
        p,
        Action::Back,
        Rect::new(START_X, 550.0, 229.0, 65.0),
        app.t("Back", "Nazaj"),
        false,
    );
}

fn gallery_options(app: &App) -> [(&'static str, bool); 4] {
    [
        (
            app.t("Show filenames", "Prikaži imena datotek"),
            app.settings.show_filenames,
        ),
        (
            app.t("Show capture dates", "Prikaži datume zajema"),
            app.settings.show_capture_dates,
        ),
        (
            app.t("Show video duration", "Prikaži trajanje videov"),
            app.settings.show_video_duration,
        ),
        (
            app.t("Show media type indicators", "Prikaži oznake vrste vsebine"),
            app.settings.show_media_types,
        ),
    ]
}

pub(super) fn gallery_appearance(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    text(
        p,
        app.t("Settings / Appearance", "Nastavitve / Videz"),
        START_X,
        63.0,
        25,
        colors.info,
    );
    text(
        p,
        app.t("Gallery", "Galerija"),
        START_X,
        100.0,
        68,
        colors.text,
    );
    let options = gallery_options(app);
    for (index, (label, enabled)) in options.into_iter().enumerate() {
        let rect = Rect::new(START_X, 225.0 + index as f32 * 113.0, 970.0, 87.0);
        let action = Action::GalleryOption(index);
        let selected = action == app.focus;
        p.rounded(
            rect,
            12,
            if selected {
                colors.panel_high
            } else {
                colors.panel
            },
        );
        p.text(
            label,
            rect.x + 27.0,
            rect.y + 28.0,
            32,
            if selected { colors.accent } else { colors.text },
            681.0,
        );
        let value = if enabled {
            app.t("On", "Vklopljeno")
        } else {
            app.t("Off", "Izklopljeno")
        };
        p.text(
            value,
            rect.x + 725.0,
            rect.y + 29.0,
            29,
            if enabled { colors.accent } else { colors.muted },
            220.0,
        );
        app.hit(action, rect);
    }
    button(
        app,
        p,
        Action::PhotoInformation,
        Rect::new(START_X, 704.0, 480.0, 61.0),
        app.t("Photo information", "Podatki o fotografiji"),
        false,
    );
    button(
        app,
        p,
        Action::Back,
        Rect::new(START_X, 794.0, 221.0, 61.0),
        app.t("Back", "Nazaj"),
        false,
    );
}

pub(super) fn photo_information(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    use crate::model::CaptionVisibility;
    text(
        p,
        app.t("Photo information", "Podatki o fotografiji"),
        START_X,
        100.0,
        68,
        colors.text,
    );
    let c = app.settings.photo_caption;
    let on = |enabled| {
        if enabled {
            app.t("On", "Vklopljeno")
        } else {
            app.t("Off", "Izklopljeno")
        }
    };
    let entries = [
        (
            app.t("Show photo information", "Prikaži podatke o fotografiji"),
            on(c.enabled),
        ),
        (app.t("Capture date", "Datum nastanka"), on(c.date)),
        (app.t("Capture time", "Čas nastanka"), on(c.time)),
        (app.t("Location", "Lokacija"), on(c.location)),
        (app.t("Photo counter", "Števec fotografij"), on(c.counter)),
        (
            app.t("Show during slideshow", "Prikaži med diaprojekcijo"),
            on(c.slideshow),
        ),
        (
            app.t("Visibility", "Vidnost"),
            match c.visibility {
                CaptionVisibility::Always => app.t("Always visible", "Vedno vidno"),
                CaptionVisibility::Auto => app.t("Auto-hide", "Samodejno skrij"),
                CaptionVisibility::Hidden => app.t("Hidden", "Skrito"),
            },
        ),
    ];
    for (index, (label, value)) in entries.into_iter().enumerate() {
        let rect = Rect::new(START_X, 211.0 + index as f32 * 90.0, 1040.0, 73.0);
        let action = Action::PhotoOption(index);
        p.rounded(
            rect,
            12,
            if app.focus == action {
                colors.panel_high
            } else {
                colors.panel
            },
        );
        p.text(label, rect.x + 24.0, rect.y + 18.0, 32, colors.text, 660.0);
        p.text(
            value,
            rect.x + 700.0,
            rect.y + 20.0,
            28,
            colors.accent,
            300.0,
        );
        app.hit(action, rect);
    }
    button(
        app,
        p,
        Action::Back,
        Rect::new(START_X, 868.0, 221.0, 61.0),
        app.t("Back", "Nazaj"),
        false,
    );
}

pub(super) fn diagnostics(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    let (w, h) = p.device.output();
    let platform = crate::platform::environment();
    text(
        p,
        app.t("Diagnostics", "Diagnostika"),
        START_X,
        70.0,
        69,
        colors.text,
    );
    let gpu = if p.device.gpu.is_empty() {
        p.device.render_name.clone()
    } else {
        p.device.gpu.clone()
    };
    let egl = if p.device.egl.is_empty() {
        "—"
    } else {
        &p.device.egl
    };
    let (rss, peak) = crate::runtime::memory();
    let health = crate::runtime::health();
    let status_text = |available| {
        if available {
            app.t("Available", "Na voljo")
        } else {
            app.t("Unavailable", "Ni na voljo")
        }
    };
    let value_or_dash = |value: String| {
        if value.is_empty() {
            "—".into()
        } else {
            value
        }
    };
    let unavailable = "—".to_owned();
    let stats = [
        (
            app.t("Version / build", "Različica / izdaja"),
            format!(
                "{} / {}",
                env!("CARGO_PKG_VERSION"),
                env!("UXPHOTOS_COMMIT")
            ),
        ),
        (
            app.t(
                "Persistent TV state / previous exit",
                "Trajna shramba TV / prejšnji izhod",
            ),
            if crate::sdl::TV {
                format!(
                    "{} / {}",
                    status_text(health.durable_state),
                    if !health.durable_state {
                        "—"
                    } else if health.previous_unclean {
                        app.t("No clean exit recorded", "Čist izhod ni zabeležen")
                    } else {
                        app.t(
                            "No pending exit marker",
                            "Brez oznake nezaključenega izhoda",
                        )
                    }
                )
            } else {
                "—".into()
            },
        ),
        (
            app.t("Startup checkpoint", "Korak zagona"),
            health.startup.into(),
        ),
        (
            app.t("Firmware / generation", "Sistemska različica / generacija"),
            format!(
                "{} / {}",
                platform.release.as_deref().unwrap_or("—"),
                platform.generation.as_deref().unwrap_or("—")
            ),
        ),
        (
            app.t("Native runtime", "Izvorno izvajanje"),
            format!(
                "{} · {}",
                platform.runtime,
                platform.kernel.as_deref().unwrap_or("—")
            ),
        ),
        (
            app.t("Firmware evidence", "Vir različice sistema"),
            platform.release_source.into(),
        ),
        (
            app.t("FFmpeg / software codecs", "FFmpeg / programski kodeki"),
            format!("{} · MPEG-4 Part 2 / MJPEG", crate::legacy::version()),
        ),
        (
            app.t("Media library files", "Datoteke medijskih knjižnic"),
            platform.library_hint.clone(),
        ),
        (
            app.t("Sidebar mode / speed", "Način in hitrost stranske vrstice"),
            format!(
                "{} / {}",
                app.settings.sidebar.label(app.settings.language),
                app.settings.sidebar_speed.label(app.settings.language)
            ),
        ),
        (
            app.t("Phone pairing", "Prijava s telefonom"),
            app.settings
                .language
                .say(
                    app.phone_status.diagnostic(),
                    app.phone_status.label(crate::model::Language::Sl),
                )
                .to_owned(),
        ),
        (
            app.t(
                "Indexed media / GPS / state",
                "Indeksirani posnetki / GPS / stanje",
            ),
            format!(
                "{} / {} / {}",
                if app.demo_mode {
                    app.discovery.items.len()
                } else {
                    app.discovery.total
                },
                if app.demo_mode {
                    app.discovery
                        .items
                        .iter()
                        .filter(|item| item.geo.is_some())
                        .count()
                } else {
                    app.discovery.geographic
                },
                if app.demo_mode {
                    app.t("Demo", "Predstavitev")
                } else if app.discovery.loading() {
                    app.t("Indexing", "Indeksiranje")
                } else if app.discovery.partial {
                    app.t("Partial", "Delno")
                } else if app.discovery.refreshed.is_some() {
                    app.t("Complete", "Dokončano")
                } else {
                    "—"
                }
            ),
        ),
        (
            app.t(
                "Memories / date / refresh age",
                "Spomini / datum / čas od osvežitve",
            ),
            format!(
                "{} / {} / {}",
                app.discovery.counts.values().sum::<usize>(),
                app.discovery.today,
                app.discovery
                    .refreshed
                    .map_or_else(|| "—".into(), |at| format!("{} s", at.elapsed().as_secs()))
            ),
        ),
        (
            app.t("SDL / video driver", "SDL / grafični gonilnik"),
            format!("{} / {}", p.device.version, p.device.driver),
        ),
        ("GPU", format!("{} / {gpu}", p.device.render_name)),
        (
            app.t(
                "Window / logical / advertised 4K",
                "Okno / logična površina / način 4K",
            ),
            format!(
                "{} / 1920 × 1080 / {}",
                p.device
                    .window_size()
                    .map_or_else(|| "—".into(), |(w, h)| format!("{w} × {h}")),
                status_text(p.device.uhd_mode_exposed)
            ),
        ),
        (
            "EGL",
            p.device
                .egl_surface
                .map_or_else(|| egl.to_owned(), |(w, h)| format!("{egl} / {w} × {h}")),
        ),
        (
            app.t(
                "Framebuffer / max texture",
                "Izrisna površina / največja tekstura",
            ),
            format!(
                "{w} × {h}  /  {} × {}",
                p.device.max_texture.0, p.device.max_texture.1
            ),
        ),
        (
            app.t("GL viewport / UHD drawable", "Območje GL / ločljivost UHD"),
            format!(
                "{} / {}",
                p.device
                    .gl_viewport()
                    .map_or_else(|| "—".into(), |[x, y, w, h]| format!("{x},{y} {w} × {h}")),
                status_text(p.device.native_uhd())
            ),
        ),
        (
            app.t(
                "Last photo source / decoded texture",
                "Izvor / tekstura zadnje fotografije",
            ),
            format!(
                "{} / {}",
                p.photo_source
                    .map_or_else(|| "—".into(), |(w, h)| format!("{w} × {h}")),
                p.photo_texture
                    .map_or_else(|| "—".into(), |(w, h)| format!("{w} × {h}"))
            ),
        ),
        (
            app.t("Present calls / above 16.67 ms", "Prikazi / nad 16,67 ms"),
            format!("{} / {}", app.metrics.draws, app.metrics.slow_frames),
        ),
        (
            app.t("Draw / present call mean", "Povprečje izrisa / prikaza"),
            format!(
                "{:.2} ms / {:.2} ms",
                app.metrics.draw_mean(),
                app.metrics.present_mean()
            ),
        ),
        (
            app.t("Texture allocations, estimated", "Teksture, ocena"),
            format!(
                "{} · {:.1} MiB",
                p.texture_count(),
                p.texture_bytes() as f64 / 1048576.0
            ),
        ),
        (
            app.t(
                "Last image decode / GPU upload",
                "Zadnje dekodiranje / prenos v GPU",
            ),
            format!(
                "{:.2} ms / {:.2} ms",
                app.metrics.decode_ms, p.last_upload_ms
            ),
        ),
        (
            app.t("Last API request / errors", "Zadnja zahteva API / napake"),
            format!("{:.0} ms / {}", app.metrics.api_ms, app.metrics.errors),
        ),
        (
            app.t("RSS / peak RSS", "RSS / največji RSS"),
            if let (Some(rss), Some(peak)) = (rss, peak) {
                format!("{rss} / {peak} KiB")
            } else {
                unavailable
            },
        ),
        (
            app.t("Available system memory", "Prosti sistemski pomnilnik"),
            crate::runtime::available_memory().map_or_else(|| "—".into(), |kb| format!("{kb} KiB")),
        ),
        (
            app.t(
                "Media backend / last result",
                "Predvajalnik / zadnji rezultat",
            ),
            format!(
                "{} / {}",
                if crate::sdl::TV {
                    if health.backend.is_empty() {
                        app.t("Detected on playback", "Zazna se ob predvajanju")
                    } else {
                        &health.backend
                    }
                } else {
                    "FFmpeg"
                },
                value_or_dash(health.media_result)
            ),
        ),
        (
            app.t("Last media stage", "Zadnji korak predvajanja"),
            value_or_dash(health.media_stage),
        ),
        (
            app.t(
                "Starfish Load / loaded / playing",
                "Starfish Load / naloženo / predvaja",
            ),
            format!(
                "{} · {} / {}",
                value_or_dash(health.media_load),
                status_text(health.media_loaded),
                status_text(health.media_playing)
            ),
        ),
        (
            app.t("Last native Feed result", "Zadnji izvorni rezultat Feed"),
            value_or_dash(health.media_feed),
        ),
        (
            app.t("Last native callback", "Zadnji izvorni povratni klic"),
            value_or_dash(health.media_callback),
        ),
        (
            app.t("Luna registration", "Registracija Luna"),
            value_or_dash(health.luna),
        ),
        (
            app.t("Session / saved credential", "Seja / shranjena prijava"),
            format!(
                "{} / {}",
                if app.demo_mode {
                    app.t("Demo", "Predstavitev")
                } else {
                    status_text(app.has_account())
                },
                status_text(app.protected_login())
            ),
        ),
        (
            app.t("Last session renewal", "Zadnja obnovitev seje"),
            health
                .renewed_at
                .and_then(|seconds| chrono::DateTime::from_timestamp(seconds as i64, 0))
                .map_or_else(
                    || "—".into(),
                    |date| date.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
                ),
        ),
        (
            app.t(
                "Team library / incoming albums",
                "Skupni prostor / deljeni albumi",
            ),
            format!(
                "{} / {}",
                scope_label(app, Space::Shared),
                scope_label(app, Space::Received)
            ),
        ),
        (
            app.t("Last DSM error", "Zadnja napaka DSM"),
            value_or_dash(health.last_api_error),
        ),
        (
            app.t("SQLite index size", "Velikost indeksa SQLite"),
            format!("{} KiB", app.discovery.bytes / 1024),
        ),
        (
            app.t("NAS check", "Preizkus NAS"),
            if app.health_pending {
                app.t("Checking…", "Preverjanje …").into()
            } else {
                match app.health_check {
                    Some(Ok(())) if app.demo_mode => app
                        .t(
                            "Demo library ready",
                            "Predstavitvena knjižnica je pripravljena",
                        )
                        .into(),
                    Some(Ok(())) if app.has_account() => app
                        .t("Connected. Session valid.", "Povezano. Seja je veljavna.")
                        .into(),
                    Some(Ok(())) => app
                        .t(
                            "NAS reachable. Sign in to check the session.",
                            "NAS je dosegljiv. Prijavite se za preizkus seje.",
                        )
                        .into(),
                    Some(Err(error)) => app::error_text(app.settings.language, error).into(),
                    None => "—".into(),
                }
            },
        ),
    ];
    p.rounded(
        Rect::new(START_X, 169.0, END_X - START_X, 734.0),
        16,
        colors.panel,
    );
    let rows = stats.len().div_ceil(2);
    for (i, (label, value)) in stats.iter().enumerate() {
        let line_height = 684.0 / rows as f32;
        let x = START_X + 24.0 + (i / rows) as f32 * 862.0;
        let y = 192.0 + (i % rows) as f32 * line_height;
        p.text(label, x, y, 21, colors.muted, 337.0);
        p.text(value, x + 341.0, y, 21, colors.text, 478.0);
        p.rect(Rect::new(x, y + line_height - 5.0, 821.0, 1.0), colors.edge);
    }
    button(
        app,
        p,
        Action::Pattern,
        Rect::new(START_X, 937.0, 325.0, 65.0),
        app.t("Run pixel test", "Preizkusi slikovne pike"),
        true,
    );
    button(
        app,
        p,
        Action::HealthCheck,
        Rect::new(START_X + 340.0, 937.0, 296.0, 65.0),
        app.t("Check NAS and session", "Preveri NAS in sejo"),
        false,
    );
    button(
        app,
        p,
        Action::Back,
        Rect::new(START_X + 651.0, 937.0, 196.0, 65.0),
        app.t("Back", "Nazaj"),
        false,
    );
    button(
        app,
        p,
        Action::VideoPerformance,
        Rect::new(START_X + 1263.0, 937.0, 427.0, 65.0),
        if app.settings.video_performance {
            app.t("Video metrics · on", "Podatki videa · vklop")
        } else {
            app.t("Video metrics · off", "Podatki videa · izklop")
        },
        app.settings.video_performance,
    );
}

fn scope_label(app: &App, space: Space) -> &'static str {
    match app.scope_status(space) {
        Some(Ok(())) => app.t("Available", "Na voljo"),
        None => app.t("Unchecked", "Nepreverjeno"),
        Some(Err(Error::Dsm(801))) => app.t("Unavailable (801)", "Ni na voljo (801)"),
        Some(Err(_)) => app.t("Check failed", "Preverjanje ni uspelo"),
    }
}
