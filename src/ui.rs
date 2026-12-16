mod discovery;
mod library;
mod settings;
mod setup;
mod viewer;

pub use discovery::map_rect;
use library::{library, sidebar};
use settings::{
    appearance_settings, diagnostics, gallery_appearance, settings, sidebar_appearance,
};
use setup::{connect, keyboard, splash, welcome};
use viewer::{video, viewer};

use crate::{
    app::{self, Action, App, Field, View},
    demo,
    geometry::Rect,
    model::{Collection, ImageKey, Kind, Quality, SortOrder, Space, Transition},
    paint::{Color, Painter, BLACK},
    synology::Error,
};
use std::time::Instant;

const START_X: f32 = 132.0;
const END_X: f32 = 1864.0;

pub fn draw(app: &mut App, p: &mut Painter, now: Instant, startup: bool) {
    let immersive = app.viewer.is_some() || app.video.is_some();
    let theme = if immersive {
        crate::appearance::Theme::Dark
    } else {
        app.theme
    };
    p.use_appearance(
        theme,
        app.settings.appearance,
        immersive,
        app.metrics.draws > 40 && app.metrics.average() > 25.0,
    );
    let colors = p.palette();
    let mut images = Vec::new();
    app.hits.clear();
    let clear = if app.video.as_ref().is_some_and(|v| v.transparent()) {
        [0, 0, 0, 0]
    } else if app.viewer.is_some() || app.video.is_some() {
        BLACK
    } else if app.settings.appearance.background == crate::appearance::Background::Solid {
        colors.solid
    } else {
        colors.bg
    };
    if crate::sdl::TV {
        p.device.cursor(
            app.viewer.as_ref().is_none_or(|v| v.showing_controls(now)) && app.video.is_none(),
        );
    }
    p.begin(clear);
    let splash_only = startup || app.setup.restoring;
    if !splash_only && !immersive && app.view != View::Pattern {
        p.backdrop();
    }
    if app.video.is_none() {
        p.clear_video();
    }
    if app.view != View::Map || app.video.is_some() || app.viewer.is_some() {
        p.clear_map();
    }
    if splash_only {
        splash(app, p);
    } else if app.video.is_some() {
        video(app, p, now);
    } else if app.viewer.is_some() {
        viewer(app, p, &mut images, now);
    } else {
        match app.view {
            View::Welcome => welcome(app, p, &mut images),
            View::Connect => connect(app, p, &mut images),
            View::Pair => setup::phone(app, p),
            View::Library => library(app, p, &mut images),
            View::Map => discovery::map(app, p, &mut images),
            View::Memories => discovery::memories(app, p, &mut images),
            View::Settings => settings(app, p),
            View::About => settings::about(app, p),
            View::Language => settings::languages(app, p),
            View::Appearance => appearance_settings(app, p),
            View::GalleryAppearance => gallery_appearance(app, p),
            View::PhotoInformation => settings::photo_information(app, p),
            View::SidebarAppearance => sidebar_appearance(app, p),
            View::Diagnostics => diagnostics(app, p),
            View::Pattern => {
                p.resolution_pattern();
                p.rounded(Rect::new(537.0, 506.0, 850.0, 70.0), 18, BLACK);
                let (w, h) = p.device.output();
                let label = format!(
                    "{} · {w} × {h}",
                    app.t("Measured framebuffer", "Izmerjena izrisna površina")
                );
                p.text_center(
                    &label,
                    Rect::new(537.0, 507.0, 850.0, 69.0),
                    34,
                    colors.text,
                );
                button(
                    app,
                    p,
                    Action::Back,
                    Rect::new(969.0, 918.0, 248.0, 64.0),
                    app.t("Back", "Nazaj"),
                    false,
                );
            }
        }
        if app.sidebar_visible() {
            sidebar(app, p);
        }
    }
    if app.sign_out_from.is_some() {
        sign_out(app, p);
    }
    if let Some(dialog) = app.privacy_dialog {
        privacy_dialog(app, p, dialog);
    }
    #[cfg(feature = "b7-unlock-dev")]
    let vault_gate = app.vault_gate();
    #[cfg(not(feature = "b7-unlock-dev"))]
    let vault_gate = false;
    if app.certificate_dialog.is_some() && !vault_gate {
        setup::certificate(app, p);
    }
    if app.support_open {
        support(app, p);
    }
    if app.sort_open {
        sort_menu(app, p);
    }
    if app.keyboard.is_some() {
        keyboard(app, p);
    }
    if let Some((en, sl)) = app.note {
        let message = app.t(en, sl);
        toast(p, message, false);
    } else if let Some(error) = app.error {
        if app.view != View::Connect && Some(error) != app.shelf.error {
            toast(p, app::error_text(app.settings.language, error), true);
        }
    }
    if app.settings.fps && app.viewer.is_none() && app.video.is_none() {
        let value = format!(
            "{:.1} ms · p95 {:.1} ms",
            app.metrics.average(),
            app.metrics.p95()
        );
        p.rounded(Rect::new(1514.0, 14.0, 335.0, 40.0), 8, BLACK);
        p.text_center(
            &value,
            Rect::new(1514.0, 14.0, 335.0, 40.0),
            22,
            colors.accent,
        );
    }
    app.image_jobs(p, &images);
}

const DONATION_URL: &str = "https://buymeacoffee.com/depius";

fn qr_code(p: &Painter, qr: &qrcodegen::QrCode, x: f32, y: f32, width: i32) {
    let size = qr.size();
    let scale = (width / (size + 8)).max(1);
    let span = ((size + 8) * scale) as f32;
    p.rect(Rect::new(x, y, span, span), [255, 255, 255, 255]);
    for row in 0..size {
        for column in 0..size {
            if qr.get_module(column, row) {
                p.rect(
                    Rect::new(
                        x + ((column + 4) * scale) as f32,
                        y + ((row + 4) * scale) as f32,
                        scale as f32,
                        scale as f32,
                    ),
                    BLACK,
                );
            }
        }
    }
}

fn support(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    app.hits.clear();
    p.rect(Rect::FULL, [0, 0, 0, 176]);
    let panel = Rect::new(398., 255., 1124., 548.);
    p.rounded(panel, crate::appearance::RADIUS_PANEL, colors.bg);
    p.glass(panel, crate::appearance::RADIUS_PANEL);
    p.donation_mark(Rect::new(456., 316., 39., 53.));
    p.text(
        app.t("Enjoying UxPhotos?", "Vam je všeč UxPhotos?"),
        517.,
        318.,
        46,
        colors.text,
        555.,
    );
    p.text(
        app.t(
            "Support development by buying me a coffee.",
            "Podprite razvoj in mi kupite kavo.",
        ),
        456.,
        399.,
        29,
        colors.muted,
        645.,
    );
    p.text(
        app.t(
            "Scan the QR code with your phone.",
            "Skenirajte QR kodo s telefonom.",
        ),
        456.,
        459.,
        29,
        colors.text,
        645.,
    );
    p.text(DONATION_URL, 456., 529., 27, colors.accent, 645.);
    p.text(
        app.t("Thank you for your support!", "Hvala za podporo!"),
        456.,
        590.,
        29,
        colors.text,
        645.,
    );
    p.donation_qr(Rect::new(1090., 321., 407., 407.));
    button(
        app,
        p,
        Action::Back,
        Rect::new(456., 681., 280., 61.),
        app.t("Close", "Zapri"),
        false,
    );
}

fn sign_out(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    app.hits.clear();
    p.rect(Rect::FULL, [0, 0, 0, 190]);
    p.glass(
        Rect::new(536.0, 347.0, 848.0, 371.0),
        crate::appearance::RADIUS_PANEL,
    );
    let (title, description) = if app.demo_mode {
        (
            app.t("Exit demo?", "Zaprem predstavitev?"),
            app.t(
                "Return to the connection screen.",
                "Vrni se na zaslon za povezavo.",
            ),
        )
    } else {
        (
            app.t("Sign out of Synology Photos?", "Odjava iz Synology Photos?"),
            app.t(
                "The remembered login on this TV will be removed.",
                "Zapomnjena prijava na tem TV-ju bo odstranjena.",
            ),
        )
    };
    p.text(title, 585.0, 408.0, 43, colors.text, 750.0);
    p.text(description, 585.0, 481.0, 27, colors.muted, 750.0);
    button(
        app,
        p,
        Action::Back,
        Rect::new(585.0, 584.0, 340.0, 66.0),
        app.t("Cancel", "Prekliči"),
        false,
    );
    let confirm = if app.demo_mode {
        app.t("Exit demo", "Zapri predstavitev")
    } else {
        app.t("Sign out", "Odjava")
    };
    button(
        app,
        p,
        Action::ConfirmSignOut,
        Rect::new(994.0, 584.0, 340.0, 66.0),
        confirm,
        false,
    );
}

fn privacy_dialog(app: &mut App, p: &mut Painter, dialog: crate::app::PrivacyDialog) {
    use crate::app::PrivacyDialog::*;
    let c = p.palette();
    app.hits.clear();
    p.rect(Rect::FULL, [0, 0, 0, 190]);
    p.glass(
        Rect::new(490., 300., 940., 450.),
        crate::appearance::RADIUS_PANEL,
    );
    let (title, first, second, confirm) = match dialog {
        Information => (
            app.t("Privacy by design", "Zasebnost že v zasnovi"),
            app.t(
                "UxPhotos is local-first and open source.",
                "UxPhotos je odprtokoden in zasnovan za lokalno uporabo.",
            ),
            app.t(
                "Online maps share the displayed tile area with the provider.",
                "Spletni zemljevidi ponudniku razkrijejo območje prikazanih ploščic.",
            ),
            None,
        ),
        LocalOnly => (
            app.t("Enable Local only?", "Vklopim način Samo lokalno?"),
            app.t(
                "UxPhotos checks your direct NAS connection before enabling it.",
                "UxPhotos pred vklopom preveri neposredno povezavo z NAS.",
            ),
            app.t(
                "Online maps pause. Other TV services are unaffected.",
                "Spletni zemljevidi se ustavijo. Druge storitve TV delujejo naprej.",
            ),
            Some(app.t("Check and enable", "Preveri in vklopi")),
        ),
        ClearCache => (
            app.t("Clear local cache?", "Počistim lokalni predpomnilnik?"),
            app.t(
                "Removes cached images, map tiles and the library index.",
                "Odstrani predpomnjene slike, ploščice zemljevida in kazalo knjižnice.",
            ),
            app.t(
                "UxPhotos downloads or rebuilds them as needed.",
                "UxPhotos jih po potrebi prenese ali znova ustvari.",
            ),
            Some(app.t("Clear local cache", "Počisti lokalni predpomnilnik")),
        ),
        ClearLogs => (
            app.t("Clear logs?", "Izbrišem dnevnike?"),
            app.t(
                "Deletes current and archived application and media logs.",
                "Izbriše trenutne in arhivirane dnevnike aplikacije in predvajanja.",
            ),
            app.t(
                "UxPhotos starts a fresh log immediately.",
                "UxPhotos takoj začne nov dnevnik.",
            ),
            Some(app.t("Clear logs", "Izbriši dnevnike")),
        ),
    };
    p.text(title, 540., 356., 46, c.text, 840.);
    p.text(first, 540., 451., 29, c.muted, 840.);
    p.text(second, 540., 498., 29, c.muted, 840.);
    button(
        app,
        p,
        Action::Back,
        Rect::new(540., 615., 340., 66.),
        if confirm.is_some() {
            app.t("Cancel", "Prekliči")
        } else {
            app.t("Close", "Zapri")
        },
        false,
    );
    if let Some(label) = confirm {
        button(
            app,
            p,
            Action::ConfirmPrivacy,
            Rect::new(1000., 615., 380., 66.),
            label,
            false,
        );
    }
}

fn sort_menu(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    app.hits.clear();
    p.rect(Rect::new(0.0, 0.0, 1920.0, 1080.0), [0, 0, 0, 180]);
    p.glass(
        Rect::new(610.0, 232.0, 700.0, 616.0),
        crate::appearance::RADIUS_PANEL,
    );
    text(
        p,
        app.t("Sort collection", "Razvrsti zbirko"),
        659.0,
        275.0,
        52,
        colors.text,
    );
    for (index, sort) in SortOrder::ALL.into_iter().enumerate() {
        let action = Action::SortChoice(Some(sort));
        let rect = Rect::new(659.0, 366.0 + index as f32 * 76.0, 602.0, 62.0);
        button(
            app,
            p,
            action,
            rect,
            sort.label(app.settings.language),
            false,
        );
        if sort == app.shelf.sort {
            p.rounded(
                Rect::new(rect.x + 25.0, rect.cy() - 6.0, 12.0, 12.0),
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
        Action::SortChoice(None),
        Rect::new(659.0, 685.0, 353.0, 62.0),
        app.t("Reset to default", "Ponastavi na privzeto"),
        false,
    );
    button(
        app,
        p,
        Action::Back,
        Rect::new(1033.0, 685.0, 228.0, 62.0),
        app.t("Back", "Nazaj"),
        false,
    );
}

fn toast(p: &mut Painter, message: &str, error: bool) {
    let colors = p.palette();
    let rect = Rect::new(359.0, 984.0, 1202.0, 58.0);
    p.rounded(
        rect,
        12,
        if error {
            colors.error_panel
        } else {
            colors.panel_high
        },
    );
    p.text_center(
        message,
        rect.inset(14.0),
        25,
        if error { colors.warning } else { colors.text },
    );
}

fn text(p: &mut Painter, value: &str, x: f32, y: f32, size: u16, color: Color) {
    p.text(value, x, y, size, color, (END_X - x).max(1.0));
}

fn button(app: &mut App, p: &mut Painter, action: Action, rect: Rect, label: &str, primary: bool) {
    draw_button(app, p, action, rect, label, None, primary);
}

fn icon_button(
    app: &mut App,
    p: &mut Painter,
    action: Action,
    rect: Rect,
    label: &str,
    icon: usize,
    primary: bool,
) {
    draw_button(app, p, action, rect, label, Some(icon), primary);
}

fn draw_button(
    app: &mut App,
    p: &mut Painter,
    action: Action,
    rect: Rect,
    label: &str,
    icon: Option<usize>,
    primary: bool,
) {
    let colors = p.palette();
    let selected = app.focus == action;
    let radius = crate::appearance::RADIUS_CONTROL;
    if selected {
        p.focus_ring(rect, radius, colors.panel_high);
    } else if primary {
        p.rounded(rect, radius, colors.accent);
    } else {
        p.glass(rect, radius);
    }
    let ink = if primary && !selected {
        colors.bg
    } else {
        colors.text
    };
    if let Some(icon) = icon.filter(|_| label.is_empty()) {
        p.interface_icon(
            icon,
            Rect::new(rect.cx() - 13., rect.cy() - 13., 26., 26.),
            ink,
        );
    } else if let Some(icon) = icon {
        let max_width = rect.w - 54.;
        let size = [26, 24, 22, 20]
            .into_iter()
            .find(|&size| p.text_width(label, size) <= max_width)
            .unwrap_or(20);
        let width = p.text_width(label, size).min(max_width);
        let x = rect.cx() - (width + 36.) * 0.5;
        p.interface_icon(icon, Rect::new(x, rect.cy() - 13., 26., 26.), ink);
        p.text_center(label, Rect::new(x + 36., rect.y, width, rect.h), size, ink);
    } else {
        let label_rect = rect.inset(13.);
        let size = if app.view == View::Connect {
            [crate::appearance::BODY, 24, 22, 20, 18]
                .into_iter()
                .find(|&size| p.text_width(label, size) <= label_rect.w)
                .unwrap_or(18)
        } else {
            crate::appearance::BODY
        };
        p.text_center(label, label_rect, size, ink);
    }
    app.hit(action, rect);
}

fn brand(p: &mut Painter, x: f32, y: f32, scale: f32, label: bool) {
    p.brand_mark(Rect::new(x, y, scale, scale));
    if label {
        wordmark(
            p,
            x + scale + 14.0,
            y - 3.0,
            (scale * 0.68) as u16,
            255,
            false,
        );
    }
}

fn wordmark(p: &mut Painter, x: f32, y: f32, size: u16, opacity: u8, centered: bool) {
    let colors = p.palette();
    let faded = |mut color: Color| {
        color[3] = opacity;
        color
    };
    let ux = p.text_width("Ux", size);
    let photos = p.text_width("Photos", size);
    p.text("Ux", x, y, size, faded(colors.text), ux + 2.);
    p.text("Photos", x + ux, y, size, faded(colors.accent), photos + 2.);
    let subtitle = "Native photo client";
    let subtitle_size = (size * 5 / 9).max(17);
    let width = p.text_width(subtitle, subtitle_size);
    p.text(
        subtitle,
        if centered {
            x + (ux + photos - width) / 2.
        } else {
            x
        },
        y + size as f32 + 3.,
        subtitle_size,
        faded(colors.muted),
        width + 2.,
    );
}
