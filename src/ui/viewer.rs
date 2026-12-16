use super::*;

pub(super) fn viewer(app: &mut App, p: &mut Painter, images: &mut Vec<ImageKey>, now: Instant) {
    let colors = p.palette();
    let Some((item, keys)) = app.viewer_items() else {
        return;
    };
    let item = item.clone();
    p.photo_source = item.dimensions;
    p.photo_texture = None;
    images.extend(keys);
    let drawn = app.photo(p, images, now);
    let viewer = app.viewer.as_ref().unwrap();
    let controls = viewer.showing_controls(now);
    let info = viewer.info;
    let is_frame = viewer.slide.as_ref().is_some_and(|s| s.frame);
    let paused = viewer.slide.as_ref().is_some_and(|s| s.paused);
    let playing = viewer.slide.is_some() && !paused;
    let fill = viewer.fill;
    let zoom = viewer.zoom;
    if !drawn {
        let failed = item.image.is_none()
            || (!images.is_empty()
                && images
                    .iter()
                    .filter(|key| Some(&key.0) == item.image.as_ref())
                    .all(|key| app.work.failed.contains_key(key)));
        let label = if failed {
            app.t(
                "This photograph could not be opened.",
                "Te fotografije ni bilo mogoče odpreti.",
            )
        } else {
            app.t("Loading photograph…", "Nalaganje fotografije …")
        };
        p.text_center(
            label,
            Rect::new(465.0, 495.0, 990.0, 90.0),
            43,
            colors.muted,
        );
    }
    if info || controls {
        let date = app.settings.language.date(item.captured, true);
        let heading = if playing {
            if is_frame {
                app.t("PHOTO FRAME", "FOTOOKVIR")
            } else {
                app.t("SLIDESHOW", "DIAPROJEKCIJA")
            }
        } else if item.kind == Kind::Live {
            app.t("LIVE PHOTO · STILL", "LIVE PHOTO · FOTOGRAFIJA")
        } else {
            app.t("PHOTO VIEWER", "PREGLEDOVALNIK")
        };
        let names = (info && app.settings.show_filenames).then(|| filename_lines(p, &item.title));
        let extra = names
            .as_ref()
            .map_or(0.0, |names| names.len().saturating_sub(1) as f32 * 33.0);
        p.rounded(
            Rect::new(
                58.0,
                48.0,
                if info { 1288.0 } else { 579.0 },
                if info && (item.camera.is_some() || item.exposure.is_some()) {
                    265.0 + extra
                } else if info {
                    225.0 + extra
                } else {
                    144.0
                },
            ),
            18,
            [8, 12, 18, 224],
        );
        p.text(heading, 85.0, 68.0, 23, colors.accent, 530.0);
        if let Some(names) = names {
            for (index, line) in names.into_iter().enumerate() {
                p.text(
                    line,
                    83.0,
                    108.0 + index as f32 * 33.0,
                    30,
                    colors.text,
                    1232.0,
                );
            }
        } else if app.settings.show_filenames {
            p.text(&item.title, 83.0, 100.0, 50, colors.text, 526.0);
        }
        p.text(&date, 86.0, 157.0 + extra, 24, colors.text, 540.0);
        if info {
            let dims = item
                .dimensions
                .map_or_else(|| "—".into(), |(w, h)| format!("{w} × {h}"));
            let bytes = item.size.map_or_else(
                || "—".into(),
                |b| format!("{:.2} MiB", b as f64 / 1048576.0),
            );
            p.text(
                &format!("{dims}     {bytes}"),
                86.0,
                208.0 + extra,
                29,
                colors.muted,
                580.0,
            );
            let camera = item
                .camera
                .iter()
                .chain(item.exposure.iter())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("  ·  ");
            if !camera.is_empty() {
                p.text(&camera, 86.0, 249.0 + extra, 26, colors.muted, 1232.0);
            }
        }
    }
    let caption = app.settings.photo_caption;
    if caption.visible(viewer.slide.is_some(), controls) {
        let mut lines = Vec::new();
        if caption.date {
            if let Some(date) = item.captured.and_then(crate::explore::local_day) {
                lines.push((app.settings.language.capture_date(date), 36));
            }
        }
        if caption.time {
            if let Some(time) = item
                .captured
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            {
                lines.push((
                    time.with_timezone(&chrono::Local)
                        .format("%H:%M")
                        .to_string(),
                    26,
                ));
            }
        }
        if caption.location {
            if let Some(place) = item
                .geo
                .as_ref()
                .and_then(|geo| geo.description.as_ref().or(geo.label.as_ref()))
            {
                lines.push((place.clone(), 28));
            }
        }
        if caption.counter {
            let position = app.collection_position(viewer.index);
            lines.push((position.format(app.settings.language), 23));
        }
        let height = lines
            .iter()
            .map(|(_, size)| *size as f32 + 8.0)
            .sum::<f32>();
        let mut y = if controls { 905.0 } else { 1024.0 } - height;
        for (text, size) in lines {
            p.text(&text, 67.0, y + 2.0, size, [0, 0, 0, 245], 1160.0);
            p.text(&text, 65.0, y, size, colors.text, 1160.0);
            y += size as f32 + 8.0;
        }
    }
    if controls {
        let buttons: [(Action, String, f32); 8] = [
            (
                Action::Previous,
                app.t("Previous", "Prejšnja").to_owned(),
                161.0,
            ),
            (
                Action::Toggle,
                if playing {
                    app.t("Pause", "Premor").to_owned()
                } else if paused {
                    app.t("Resume", "Nadaljuj").to_owned()
                } else {
                    app.t("Slideshow", "Diaprojekcija").to_owned()
                },
                190.0,
            ),
            (Action::Next, app.t("Next", "Naslednja").to_owned(), 161.0),
            (
                Action::Fit,
                if fill {
                    app.t("Fill", "Zapolni")
                } else {
                    app.t("Fit", "Prilagodi")
                }
                .to_owned(),
                144.0,
            ),
            (
                Action::Zoom,
                format!("{} {:.1}×", app.t("Zoom", "Povečava"), zoom),
                214.0,
            ),
            (Action::Rotate, app.t("Rotate", "Zavrti").to_owned(), 164.0),
            (Action::Info, app.t("Details", "Podatki").to_owned(), 164.0),
            (
                Action::CloseViewer,
                app.t("Close", "Zapri").to_owned(),
                142.0,
            ),
        ];
        let actions = buttons
            .map(|(action, label, width)| (action, label, width, media_icon(action, playing)));
        media_toolbar(app, p, actions);
    }
}

fn media_icon(action: Action, playing: bool) -> Option<usize> {
    match action {
        Action::Previous => Some(19),
        Action::Next => Some(20),
        Action::Toggle => Some(if playing { 21 } else { 7 }),
        Action::Rotate | Action::VideoRotate(1) => Some(22),
        Action::VideoRotate(-1) => Some(24),
        Action::Fit | Action::Zoom => Some(23),
        Action::Info => Some(14),
        _ => None,
    }
}

fn media_toolbar<const N: usize>(
    app: &mut App,
    p: &mut Painter,
    buttons: [(Action, String, f32, Option<usize>); N],
) {
    let widths = buttons.each_ref().map(|(_, label, w, icon)| {
        if label.is_empty() {
            *w
        } else {
            (*w).max(p.text_width(label, 26) + if icon.is_some() { 67. } else { 40. })
        }
    });
    let (panel, boxes) = toolbar(widths);
    p.glass(panel, crate::appearance::RADIUS_PANEL);
    for ((action, label, _, icon), rect) in buttons.into_iter().zip(boxes) {
        draw_button(app, p, action, rect, &label, icon, action == Action::Toggle);
    }
}

fn toolbar<const N: usize>(widths: [f32; N]) -> (Rect, [Rect; N]) {
    const PAD: f32 = 20.0;
    const GAP: f32 = 13.0;
    let extras = 2.0 * PAD + (widths.len() - 1) as f32 * GAP;
    let controls: f32 = widths.iter().sum();
    let fit = ((1920.0 - 2.0 * 48.0 - extras) / controls).min(1.0);
    let width = extras + controls * fit;
    let panel = Rect::new((1920.0 - width) * 0.5, 929.0, width, 93.0);
    let mut x = panel.x + PAD;
    let boxes = widths.map(|width| {
        let rect = Rect::new(x, panel.y + 17.0, width * fit, 59.0);
        x += rect.w + GAP;
        rect
    });
    (panel, boxes)
}

pub(super) fn timecode(ms: u64) -> String {
    let secs = ms / 1000;
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn filename_lines<'a>(p: &Painter, name: &'a str) -> Vec<&'a str> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (end, _) in name.char_indices() {
        if p.text_width(&name[start..end], 30) > 1200.0 {
            let last = name[start..end]
                .char_indices()
                .last()
                .map_or(0, |(index, _)| index);
            lines.push(&name[start..start + last]);
            start += last;
        }
    }
    lines.push(&name[start..]);
    lines
}

pub(super) fn video(app: &mut App, p: &mut Painter, now: Instant) {
    let colors = p.palette();
    let active = app.video.as_mut().unwrap();
    let turns = if active.can_rotate() {
        active.turns()
    } else {
        0
    };
    p.video_frame(active.frame.take(), turns, active.mirrored());
    let playback = app.video.as_ref().unwrap();
    let duration = playback.duration();
    let position = playback.position(now);
    let status = playback.failed();
    let ready = playback.ready();
    let paused = playback.paused();
    let details = playback.details;
    let visible = playback.showing_controls(now);
    if !ready || status.is_some() || playback.buffering {
        let message = status.map_or_else(
            || {
                if playback.buffering {
                    app.t("Buffering…", "Polnjenje medpomnilnika …")
                } else {
                    app.t("Opening video…", "Odpiranje videa …")
                }
            },
            |e| app::error_text(app.settings.language, e),
        );
        p.text_center(
            message,
            Rect::new(380.0, 461.0, 1160.0, 153.0),
            43,
            colors.muted,
        );
    }
    if visible && app.settings.video_performance {
        performance(app, p, playback.performance.as_ref());
    }
    if !visible {
        return;
    }
    if playback.video_only && ready {
        p.rounded(Rect::new(1170.0, 68.0, 675.0, 64.0), 12, colors.panel);
        p.text_center(
            app.t(
                "Video only · audio unavailable",
                "Samo video · zvok ni na voljo",
            ),
            Rect::new(1170.0, 68.0, 675.0, 64.0),
            25,
            colors.text,
        );
    }
    if details {
        let item = &playback.item;
        let names = filename_lines(p, &item.title);
        let height = 33.0 * names.len() as f32;
        p.rounded(
            Rect::new(57.0, 55.0, 1288.0, 145.0 + height),
            19,
            [8, 12, 18, 221],
        );
        let heading = app.t("VIDEO DETAILS", "PODATKI VIDEA");
        p.text(heading, 82.0, 78.0, 23, colors.accent, 1200.0);
        for (index, line) in names.into_iter().enumerate() {
            p.text(
                line,
                82.0,
                116.0 + index as f32 * 33.0,
                30,
                colors.text,
                1232.0,
            );
        }
        let mut metadata = vec![app.settings.language.date(item.captured, true)];
        metadata.extend(item.dimensions.map(|(w, h)| format!("{w} × {h}")));
        metadata.extend(
            item.size
                .map(|bytes| format!("{:.2} MiB", bytes as f64 / 1048576.0)),
        );
        metadata.extend(duration.map(timecode));
        metadata.extend(item.video_codec.clone());
        metadata.retain(|value| !value.is_empty());
        p.text(
            &metadata.join("  ·  "),
            82.0,
            140.0 + height,
            24,
            colors.muted,
            1232.0,
        );
    } else {
        p.rounded(Rect::new(57.0, 55.0, 875.0, 111.0), 19, [8, 12, 18, 221]);
        p.text(&playback.item.title, 82.0, 89.0, 51, colors.text, 821.0);
    }
    p.glass(
        Rect::new(400.0, 814.0, 1120.0, 105.0),
        crate::appearance::RADIUS_PANEL,
    );
    p.rounded(Rect::new(423.0, 841.0, 1074.0, 7.0), 3, colors.edge);
    if let Some(duration) = duration.filter(|d| *d > 0) {
        p.rounded(
            Rect::new(
                423.0,
                841.0,
                1074.0 * (position as f32 / duration as f32).clamp(0.0, 1.0),
                7.0,
            ),
            3,
            colors.accent,
        );
    }
    p.text(&timecode(position), 423.0, 870.0, 26, colors.text, 200.0);
    p.text(
        &duration.map_or("—".to_owned(), timecode),
        1412.0,
        870.0,
        26,
        colors.text,
        140.0,
    );
    if playback.native_orientation_unavailable() && !matches!(app.focus, Action::VideoRotate(_)) {
        let area = Rect::new(518., 750., 884., 48.);
        p.rounded(area, 12, [8, 12, 18, 230]);
        p.text_center(
            app.t(
                "This video has orientation metadata the TV cannot apply.",
                "TV ne more uporabiti podatka o usmerjenosti tega videa.",
            ),
            area.inset(6.),
            25,
            [247, 248, 249, 255],
        );
    }
    if let Action::VideoRotate(direction) = app.focus {
        let hint = if !playback.can_rotate() {
            app.t(
                "Rotation unavailable on this video backend",
                "Ta način predvajanja ne podpira vrtenja",
            )
        } else if direction == -1 {
            app.t("Rotate left", "Zavrti levo")
        } else {
            app.t("Rotate right", "Zavrti desno")
        };
        let area = Rect::new(688., 750., 544., 48.);
        p.rounded(area, 12, [8, 12, 18, 230]);
        p.text_center(hint, area.inset(6.), 25, [247, 248, 249, 255]);
    }
    let buttons = [
        (Action::Previous, "−10 s"),
        (
            Action::Toggle,
            if paused {
                app.t("Play", "Predvajaj")
            } else {
                app.t("Pause", "Premor")
            },
        ),
        (Action::Next, "+10 s"),
        (Action::VideoRotate(-1), ""),
        (Action::VideoRotate(1), ""),
        (Action::Info, app.t("Details", "Podrobnosti")),
        (Action::CloseViewer, app.t("Close", "Zapri")),
    ]
    .map(|(action, label)| {
        (
            action,
            label.to_owned(),
            if label.is_empty() { 65. } else { 174. },
            media_icon(action, !paused),
        )
    });
    media_toolbar(app, p, buttons);
}

fn performance(app: &App, p: &mut Painter, stats: Option<&crate::video::Performance>) {
    let colors = p.palette();
    p.rounded(Rect::new(1200.0, 242.0, 650.0, 280.0), 16, [8, 12, 18, 239]);
    p.text(
        if !crate::sdl::TV && stats.is_some() {
            app.t(
                "Video performance · ARM fixture",
                "Zmogljivost videa · test ARM",
            )
        } else {
            app.t("Video performance", "Zmogljivost videa")
        },
        1225.0,
        258.0,
        31,
        colors.accent,
        600.0,
    );
    let Some(s) = stats else {
        p.text(
            if crate::sdl::TV {
                app.t(
                    "Waiting for playback metrics",
                    "Čakanje na podatke predvajanja",
                )
            } else {
                app.t(
                    "Windows preview · native metrics unavailable",
                    "Predogled Windows · brez podatkov TV",
                )
            },
            1225.0,
            307.0,
            24,
            colors.text,
            600.0,
        );
        return;
    };
    let lines = if let Some(software) = &s.software {
        [
            format!("FFmpeg · {} · {} × {}", s.codec, s.width, s.height),
            format!(
                "{:.1} {} · {} {}",
                software.decoded_fps_milli as f64 / 1000.,
                app.t("decoded fps", "dekodirane sl/s"),
                software.presented,
                app.t("submitted", "poslanih")
            ),
            format!(
                "{:.2} / {:.2} ms {}",
                software.decode_mean_us as f64 / 1000.,
                software.decode_p95_us as f64 / 1000.,
                app.t("decode mean / p95", "dekodiranje povp. / p95")
            ),
            format!(
                "{:.2} / {:.2} ms {}",
                software.conversion_mean_us as f64 / 1000.,
                p.video_upload_us as f64 / 1000.,
                app.t("convert / upload", "pretvorba / prenos")
            ),
            format!(
                "{} / {} {}",
                software.dropped,
                software.audio_underruns,
                app.t("drops / audio underruns", "izpusti / prekinitve zvoka")
            ),
            software.clock_delta_ms.map_or_else(
                || app.t("Monotonic video clock", "Ura videa").to_owned(),
                |d| format!("SDL PCM · {d} ms A/V"),
            ),
        ]
    } else {
        [
            format!(
                "{} · {} · {} × {} · {:.2} {}",
                s.container,
                s.codec,
                s.width,
                s.height,
                s.fps_milli as f64 / 1000.,
                app.t("source fps", "sl/s vira")
            ),
            if s.remote {
                format!(
                    "{:.1} MiB/s · {} {} · {} {}",
                    s.bytes_per_sec as f64 / 1048576.,
                    s.requests_per_sec,
                    app.t("requests/s", "zahtev/s"),
                    s.requests,
                    app.t("total", "skupaj")
                )
            } else {
                app.t("Embedded file", "Vdelana datoteka").to_owned()
            },
            format!(
                "{} ms {} · {} {} · {:.1} MiB",
                s.buffered_ms,
                app.t("buffered", "v medpomnilniku"),
                s.packets,
                app.t("packets", "paketov"),
                s.queued as f64 / 1048576.
            ),
            format!(
                "{} / {} {} · {} {}",
                s.accepted_packets[0],
                s.accepted_packets[1],
                app.t("video/audio sent", "video/zvok poslan"),
                s.underruns,
                app.t("underruns", "prekinitve")
            ),
            format!(
                "{} / {} {} · {:.0} MiB RSS",
                s.network_retries,
                s.feed_retries,
                app.t("HTTP / Feed retries", "ponovitev HTTP / Feed"),
                s.rss_kib as f64 / 1024.
            ),
            app.t("Presented fps unavailable", "Hitrost prikaza ni na voljo")
                .to_owned(),
        ]
    };
    for (index, line) in lines.iter().enumerate() {
        p.text(
            line,
            1225.0,
            303.0 + index as f32 * 33.0,
            24,
            colors.text,
            600.0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_contains_controls_with_safe_margins_and_localized_widths() {
        for widths in [[161., 190., 161., 144., 214., 164., 164., 142.], [260.; 8]] {
            let (panel, buttons) = toolbar(widths);
            assert!((panel.cx() - 960.0).abs() < 0.01);
            assert!(panel.x >= 47.99);
            for button in buttons {
                assert!(button.x >= panel.x + 19.99 && button.y >= panel.y + 16.99);
                assert!(button.x + button.w <= panel.x + panel.w - 19.99);
                assert!(button.y + button.h <= panel.y + panel.h - 16.99);
            }
        }
    }
}
