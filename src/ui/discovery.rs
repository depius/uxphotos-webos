use super::*;
use crate::explore::{MapDate, MapPanel};
use chrono::Datelike;

type Point = (f32, f32);
type RouteDash = (Point, Point, Point);

fn route_dashes(view: Rect, a: Point, b: Point, phase: &mut f32, output: &mut Vec<RouteDash>) {
    const DASH: f32 = 9.0;
    const PERIOD: f32 = 15.0;
    let delta = (b.0 - a.0, b.1 - a.1);
    let distance = delta.0.hypot(delta.1);
    if distance <= 0.001 || !distance.is_finite() {
        return;
    }
    let direction = (delta.0 / distance, delta.1 / distance);
    let offset = *phase;
    *phase = (offset + distance).rem_euclid(PERIOD);
    let (mut first, mut last) = (0.0f32, distance);
    // Clip before tessellating. A zoomed-out endpoint may project far beyond the viewport.
    let view = view.inset(-3.0);
    for (origin, step, low, high) in [
        (a.0, direction.0, view.x, view.x + view.w),
        (a.1, direction.1, view.y, view.y + view.h),
    ] {
        if step.abs() < f32::EPSILON {
            if origin < low || origin > high {
                return;
            }
        } else {
            let (low, high) = ((low - origin) / step, (high - origin) / step);
            first = first.max(low.min(high));
            last = last.min(low.max(high));
        }
    }
    let normal = (-direction.1, direction.0);
    let at = |t: f32| (a.0 + direction.0 * t, a.1 + direction.1 * t);
    let mut start = first - (first + offset).rem_euclid(PERIOD);
    while start < last {
        let end = (start + DASH).min(last);
        if end > first.max(start) {
            output.push((at(first.max(start)), at(end), normal));
        }
        start += PERIOD;
    }
}

#[cfg(test)]
#[test]
fn route_dash_phase_survives_turns_and_skips_offscreen_spans() {
    let view = Rect::new(0.0, 0.0, 150.0, 100.0);
    let (mut phase, mut result) = (0.0, Vec::new());
    route_dashes(view, (10.0, 10.0), (30.0, 10.0), &mut phase, &mut result);
    assert_eq!(result[0], ((10.0, 10.0), (19.0, 10.0), (0.0, 1.0)));
    assert_eq!(result[1].0, (25.0, 10.0));
    route_dashes(view, (30.0, 10.0), (30.0, 45.0), &mut phase, &mut result);
    assert_eq!(result[2], ((30.0, 10.0), (30.0, 14.0), (-1.0, 0.0)));
    assert_eq!(result[3].0, (30.0, 20.0));
    result.clear();
    route_dashes(
        view,
        (-1_000_000.0, 60.0),
        (1_000_000.0, 60.0),
        &mut phase,
        &mut result,
    );
    assert!((10..=12).contains(&result.len()));
    assert!(result.iter().all(|(a, b, _)| a.0 >= -3.0 && b.0 <= 153.0));
}

pub fn map_rect(app: &App) -> Rect {
    let left = crate::sidebar::Sidebar::content_left(app.settings.sidebar);
    Rect::new(left, 175.0, 1496.0 - left, 824.0)
}

pub(super) fn map(app: &mut App, p: &mut Painter, images: &mut Vec<ImageKey>) {
    let colors = p.palette();
    let viewport = map_rect(app);
    let left = viewport.x;
    text(
        p,
        app.t("Photo Map", "Zemljevid fotografij"),
        left,
        74.0,
        64,
        colors.text,
    );
    let active_scope = app
        .discovery
        .filters
        .album
        .or(app.discovery.filters.place)
        .map(|album| album.0)
        .or(app.discovery.scope);
    let scope = scope_text(app, active_scope);
    let (count, geo) = app.discovery.map_count;
    let filter = if app.map_album_title.is_empty() {
        scope
    } else {
        &app.map_album_title
    };
    let detail = format!(
        "{filter} · {} · {count} {} · {geo} {}",
        date_text(app, app.discovery.filters.date),
        app.t("items", "elementov"),
        app.t("geotagged", "z lokacijo")
    );
    let detail = if app.map_place_title.is_empty() {
        detail
    } else {
        format!("{} · {detail}", app.map_place_title)
    };
    p.text(&detail, left + 3.0, 144.0, 21, colors.muted, 1100.0);
    let tools = [
        (
            Action::MapScope,
            app.t("Library scope", "Obseg knjižnice"),
            175.0,
        ),
        (
            Action::MapPanel(MapPanel::Albums),
            app.t("Album", "Album"),
            105.0,
        ),
        (
            Action::MapPanel(MapPanel::Dates),
            app.t("Date", "Datum"),
            108.0,
        ),
        (Action::MapRoute, app.t("Travel route", "Potovanje"), 169.0),
        (
            Action::MapFit,
            app.t("Fit photographs", "Prilagodi prikaz"),
            200.0,
        ),
        (
            Action::MapReset,
            app.t("Reset filters", "Ponastavi filtre"),
            180.0,
        ),
        (Action::DiscoveryRefresh, app.t("Refresh", "Osveži"), 113.0),
    ];
    let mut x = 695.0;
    for (action, label, width) in tools {
        let active = matches!(action, Action::MapRoute) && app.discovery.filters.draw_route();
        button(
            app,
            p,
            action,
            Rect::new(x, 87.0, width, 51.0),
            label,
            active,
        );
        x += width + 10.0;
    }
    p.rect(viewport, [15, 30, 41, 255]);
    let visible = crate::tiles::viewport(app.discovery.camera, viewport);
    let fallback = visible.iter().any(|(tile, _)| !p.has_tile(*tile));
    if fallback {
        p.draw_world(app.discovery.camera, viewport);
    } else {
        p.clear_world();
    }
    p.device.clip(Some(viewport.into()));
    for (tile, dst) in visible {
        p.map_tile(tile, dst);
    }
    let mut dashes = Vec::new();
    for segment in &app.discovery.route {
        let camera = app.discovery.camera;
        let points = segment.iter().map(|(x, y)| camera.screen(viewport, *x, *y));
        let mut previous: Option<(f32, f32)> = None;
        let mut phase = 0.0;
        for point in points {
            if let Some((x, y)) = previous {
                if f64::from((point.0 - x).abs()) < camera.extent() * 0.5 {
                    route_dashes(viewport, (x, y), point, &mut phase, &mut dashes);
                } else {
                    phase = 0.0;
                }
            }
            previous = Some(point);
        }
    }
    // Draw the whole outline first so turns cannot cover the red stroke.
    for (width, color) in [(2isize, [255, 255, 255, 255]), (1, [227, 38, 54, 255])] {
        for &(start, end, normal) in &dashes {
            for offset in -width..=width {
                let (x, y) = (normal.0 * offset as f32, normal.1 * offset as f32);
                p.line((start.0 + x, start.1 + y), (end.0 + x, end.1 + y), color);
            }
        }
    }
    for segment in &app.discovery.route {
        for &(x, y) in [segment.first(), segment.last()].into_iter().flatten() {
            let (x, y) = app.discovery.camera.screen(viewport, x, y);
            p.rounded(Rect::new(x - 5.0, y - 5.0, 10.0, 10.0), 5, colors.text);
        }
    }
    p.device.clip(None);
    app.hit(Action::MapCanvas, viewport);
    if app.discovery.path.is_none() {
        app.discovery.markers = crate::explore::clusters(
            &app.discovery.items,
            app.discovery.scope,
            app.discovery.camera,
            viewport,
            app.discovery.filters,
        );
    }
    let selected = app.discovery.selected;
    for (index, marker) in app.discovery.markers.iter().enumerate() {
        let (x, y) = marker.position;
        let rect = Rect::new(x - 29.0, y - 29.0, 58.0, 58.0);
        let active = selected == Some(index)
            || app.focus == Action::MapCluster(index)
            || app.map_hover == Some(index);
        p.circle(
            rect.inset(-3.0),
            if active { colors.accent } else { BLACK },
            3,
        );
        p.circle(rect, colors.panel_high, 0);
        if let Some(key) = marker
            .members
            .first()
            .and_then(|&i| app.discovery.items[i].image.clone())
            .map(|key| ImageKey(key, Quality::Card))
        {
            if images.len() < 24 {
                p.circle_cover(&key, rect);
                images.push(key);
            }
        }
        if marker.count > 1 {
            p.rounded(Rect::new(x + 6.0, y + 3.0, 32.0, 24.0), 8, colors.accent);
            p.text_center(
                &marker.count.to_string(),
                Rect::new(x + 7.0, y + 3.0, 30.0, 24.0),
                17,
                BLACK,
            );
        }
        app.hits.push(app::Hit {
            action: Action::MapCluster(index),
            rect: rect.inset(-4.0),
        });
    }
    if app.focus == Action::MapCanvas {
        let (x, y) = (viewport.cx(), viewport.cy());
        p.line((x - 11.0, y), (x + 11.0, y), colors.text);
        p.line((x, y - 11.0), (x, y + 11.0), colors.text);
    }
    let message = if app.discovery.loading() {
        format!(
            "{} · {}",
            app.t("Indexing photographs…", "Indeksiranje fotografij …"),
            app.discovery.total
        )
    } else if if app.discovery.path.is_some() {
        app.discovery.fit.is_empty()
    } else {
        app.discovery
            .items
            .iter()
            .all(|i| i.geo.is_none() || app.discovery.scope.is_some_and(|scope| i.space != scope))
    } {
        if app.discovery.error.is_some() {
            app.t(
                "Location metadata is unavailable.",
                "Podatki o lokacijah niso na voljo.",
            )
            .to_owned()
        } else {
            app.t(
                "No location information for this scope.",
                "Za ta obseg ni podatkov o lokaciji.",
            )
            .to_owned()
        }
    } else if app.discovery.partial {
        app.t(
            "Index incomplete · showing available locations",
            "Indeks ni dokončan · prikazane so razpoložljive lokacije",
        )
        .to_owned()
    } else {
        String::new()
    };
    if !message.is_empty() {
        p.rounded(Rect::new(left + 16.0, 192.0, 518.0, 46.0), 8, colors.panel);
        p.text(&message, left + 30.0, 203.0, 23, colors.text, 490.0);
    }
    for (action, x, label) in [
        (Action::MapZoom(-1), 1358.0, "−"),
        (Action::MapZoom(1), 1422.0, "+"),
    ] {
        button(
            app,
            p,
            action,
            Rect::new(x, 922.0, 54.0, 54.0),
            label,
            false,
        );
    }
    let attribution = app
        .tiles
        .as_ref()
        .map_or("© OpenStreetMap contributors", |tiles| {
            tiles.attribution.as_str()
        });
    p.text(attribution, 1050.0, 1018.0, 21, colors.muted, 446.0);
    if fallback {
        let offline = app.tiles.as_ref().is_some_and(|tiles| tiles.unavailable);
        p.text(
            if offline {
                app.t(
                    "Detailed tiles unavailable · Natural Earth fallback",
                    "Podrobne ploščice niso na voljo · Natural Earth",
                )
            } else {
                app.t(
                    "Loading detail · Natural Earth fallback",
                    "Nalaganje podrobnosti · Natural Earth",
                )
            },
            left,
            1018.0,
            21,
            colors.muted,
            830.0,
        );
    }
    p.glass(
        Rect::new(1516.0, 175.0, 345.0, 824.0),
        crate::appearance::RADIUS_PANEL,
    );
    if app.map_panel != MapPanel::None {
        map_panel(app, p);
        return;
    }
    p.text(
        app.t("Photo locations", "Lokacije fotografij"),
        1540.0,
        208.0,
        29,
        colors.text,
        303.0,
    );
    if let Some(marker) = selected.and_then(|i| app.discovery.markers.get(i)) {
        let item = &app.discovery.items[marker.members[0]];
        let title = marker
            .location_label(&app.discovery.items)
            .unwrap_or(if marker.count > 1 {
                app.t("Multiple locations", "Več lokacij")
            } else {
                app.t("Location", "Lokacija")
            });
        p.text(title, 1540.0, 266.0, 33, colors.text, 290.0);
        let mut label = format!("{} · {}", marker.count, app.t("items", "elementi"));
        if let Some((lo, hi)) = marker.years(&app.discovery.items) {
            if lo == hi {
                label.push_str(&format!(" · {lo}"));
            } else {
                label.push_str(&format!(" · {lo}–{hi}"));
            }
        }
        p.text(&label, 1541.0, 324.0, 25, colors.muted, 286.0);
        if let Some(key) = item.image.clone().map(|key| ImageKey(key, Quality::Medium)) {
            let rect = Rect::new(1540.0, 374.0, 295.0, 177.0);
            p.cover(&key, rect, false, false, 255);
            p.mask_corners(rect, 12, colors.panel);
            images.push(key);
        }
        button(
            app,
            p,
            Action::MapOpen(false),
            Rect::new(1540.0, 582.0, 295.0, 62.0),
            app.t("Open photographs", "Odpri fotografije"),
            true,
        );
        button(
            app,
            p,
            Action::MapOpen(true),
            Rect::new(1540.0, 660.0, 295.0, 62.0),
            app.t("Start slideshow", "Začni diaprojekcijo"),
            false,
        );
    } else {
        p.text(
            app.t("Arrow keys pan the map.", "Puščice premikajo zemljevid."),
            1540.0,
            274.0,
            23,
            colors.muted,
            300.0,
        );
        if app.discovery.filters.route {
            p.text(
                if app.discovery.filters.draw_route() {
                    app.t(
                        "Lines connect photo locations.",
                        "Črte povezujejo lokacije posnetkov.",
                    )
                } else {
                    app.t(
                        "Choose an album, month or range.",
                        "Izberite album, mesec ali obdobje.",
                    )
                },
                1540.0,
                416.0,
                20,
                colors.accent,
                300.0,
            );
        }
        p.text(
            app.t("OK selects a location.", "OK izbere lokacijo."),
            1540.0,
            315.0,
            23,
            colors.muted,
            300.0,
        );
        p.text(
            app.t("Channel keys zoom.", "Tipki za kanale povečata prikaz."),
            1540.0,
            356.0,
            23,
            colors.muted,
            300.0,
        );
        if app.focus == Action::MapCanvas {
            p.text(
                app.t("Info focuses the filters.", "Info izbere filtre."),
                1540.0,
                391.0,
                20,
                colors.muted,
                300.0,
            );
        }
    }
    button(
        app,
        p,
        Action::Back,
        Rect::new(1540.0, 915.0, 295.0, 60.0),
        app.t("Back", "Nazaj"),
        false,
    );
}

fn scope_text(app: &App, scope: Option<Space>) -> &'static str {
    match scope {
        None => app.t("All accessible", "Vse dostopno"),
        Some(Space::Personal) => app.t("Personal", "Osebno"),
        Some(Space::Shared) => app.t("Shared Space", "Skupni prostor"),
        Some(Space::Received) => app.t("Shared With Me", "Deljeno z menoj"),
    }
}

fn month_text(app: &App, year: i32, month: u32) -> String {
    let time = chrono::NaiveDate::from_ymd_opt(year, month, 1)
        .and_then(|date| date.and_hms_opt(12, 0, 0))
        .map(|d| d.and_utc().timestamp());
    app.settings.language.date(time, false)
}

fn date_text(app: &App, date: MapDate) -> String {
    match date {
        MapDate::All => app.t("All dates", "Vsi datumi").into(),
        MapDate::Year(year) => year.to_string(),
        MapDate::Month(year, month) => month_text(app, year, month),
        MapDate::Range(start, end) => format!(
            "{} – {}",
            app.settings.language.capture_date(start),
            app.settings.language.capture_date(end)
        ),
    }
}

fn map_panel(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    let panel = app.map_panel;
    let title = match panel {
        MapPanel::Albums => app.t("Album", "Album"),
        MapPanel::Dates | MapPanel::Months(_) => app.t("Capture date", "Datum nastanka"),
        MapPanel::Range => app.t("Date range", "Datumsko obdobje"),
        MapPanel::None => return,
    };
    p.text(title, 1540.0, 208.0, 30, colors.text, 302.0);
    let row =
        |app: &mut App, p: &mut Painter, action: Action, label: &str, y: f32, active: bool| {
            button(
                app,
                p,
                action,
                Rect::new(1540.0, y, 295.0, 54.0),
                label,
                active,
            );
        };
    match panel {
        MapPanel::Albums => {
            row(
                app,
                p,
                Action::MapAlbum(None),
                app.t("All albums", "Vsi albumi"),
                259.0,
                app.discovery.filters.album.is_none(),
            );
            for (index, album) in app.discovery.albums.clone().into_iter().enumerate() {
                let id = Some((album.scope, album.id));
                let y = 326.0 + index as f32 * 63.0;
                let area = Rect::new(1540.0, y, 295.0, 55.0);
                let action = Action::MapAlbum(id);
                let focused = app.focus == action;
                p.rounded(
                    area,
                    9,
                    if focused || app.discovery.filters.album == id {
                        colors.panel_high
                    } else {
                        colors.panel
                    },
                );
                p.text(
                    &album.title,
                    area.x + 13.0,
                    y + 6.0,
                    23,
                    if focused { colors.accent } else { colors.text },
                    269.0,
                );
                p.text(
                    scope_text(app, Some(album.scope)),
                    area.x + 13.0,
                    y + 32.0,
                    16,
                    colors.muted,
                    269.0,
                );
                app.hit(action, area);
            }
            pages(
                app,
                p,
                app.discovery.album_page,
                app.discovery.album_total,
                Action::MapAlbumPage(-1),
                Action::MapAlbumPage(1),
            );
        }
        MapPanel::Dates => {
            row(
                app,
                p,
                Action::MapDate(MapDate::All),
                app.t("All dates", "Vsi datumi"),
                259.0,
                app.discovery.filters.date == MapDate::All,
            );
            row(
                app,
                p,
                Action::MapPanel(MapPanel::Range),
                app.t("Date range", "Datumsko obdobje"),
                326.0,
                false,
            );
            let years = app
                .discovery
                .dates
                .iter()
                .map(|&(y, _)| y)
                .collect::<std::collections::BTreeSet<_>>();
            for (index, year) in years
                .iter()
                .rev()
                .skip(app.map_date_page * 7)
                .take(7)
                .enumerate()
            {
                row(
                    app,
                    p,
                    Action::MapDate(MapDate::Year(*year)),
                    &year.to_string(),
                    393.0 + index as f32 * 62.0,
                    false,
                );
            }
            let total = years.len().div_ceil(7) * 8;
            pages(
                app,
                p,
                app.map_date_page,
                total,
                Action::MapDatePage(-1),
                Action::MapDatePage(1),
            );
        }
        MapPanel::Months(year) => {
            row(
                app,
                p,
                Action::MapPanel(MapPanel::None),
                &format!("{} {year}", app.t("All of", "Vse leto")),
                259.0,
                true,
            );
            let months = app
                .discovery
                .dates
                .iter()
                .filter(|(y, _)| *y == year)
                .map(|(_, m)| *m)
                .collect::<Vec<_>>();
            for (index, month) in months
                .into_iter()
                .skip(app.map_date_page * 8)
                .take(8)
                .enumerate()
            {
                row(
                    app,
                    p,
                    Action::MapDate(MapDate::Month(year, month)),
                    &month_text(app, year, month),
                    326.0 + index as f32 * 63.0,
                    false,
                );
            }
            let count = app
                .discovery
                .dates
                .iter()
                .filter(|(y, _)| *y == year)
                .count();
            pages(
                app,
                p,
                app.map_date_page,
                count,
                Action::MapDatePage(-1),
                Action::MapDatePage(1),
            );
        }
        MapPanel::Range => {
            let (start, end) = app
                .map_range
                .unwrap_or((app.discovery.today, app.discovery.today));
            for (index, (label, date)) in [(app.t("From", "Od"), start), (app.t("To", "Do"), end)]
                .into_iter()
                .enumerate()
            {
                let y = 273.0 + index as f32 * 246.0;
                p.text(label, 1542.0, y, 24, colors.accent, 290.0);
                let fields = [
                    (app.t("Year", "Leto"), date.year()),
                    (app.t("Month", "Mesec"), date.month() as i32),
                    (app.t("Day", "Dan"), date.day() as i32),
                ];
                for (field, (label, value)) in fields.into_iter().enumerate() {
                    let y = y + 34.0 + field as f32 * 59.0;
                    p.text(label, 1544.0, y + 11.0, 22, colors.muted, 95.0);
                    for (dx, symbol, delta) in [(1650.0, "−", -1), (1788.0, "+", 1)] {
                        button(
                            app,
                            p,
                            Action::MapRangeStep(index, field, delta),
                            Rect::new(dx, y, 48.0, 47.0),
                            symbol,
                            false,
                        );
                    }
                    p.text_center(
                        &value.to_string(),
                        Rect::new(1703.0, y, 78.0, 47.0),
                        23,
                        colors.text,
                    );
                }
            }
            row(
                app,
                p,
                Action::MapRangeApply,
                app.t("Apply dates", "Uporabi datume"),
                785.0,
                true,
            );
        }
        MapPanel::None => (),
    }
    row(
        app,
        p,
        Action::MapPanel(MapPanel::None),
        app.t("Close filters", "Zapri filtre"),
        932.0,
        false,
    );
}

fn pages(app: &mut App, p: &mut Painter, page: usize, total: usize, prev: Action, next: Action) {
    let colors = p.palette();
    if page > 0 {
        button(
            app,
            p,
            prev,
            Rect::new(1540.0, 837.0, 84.0, 52.0),
            "‹",
            false,
        );
    }
    if (page + 1) * 8 < total {
        button(
            app,
            p,
            next,
            Rect::new(1751.0, 837.0, 84.0, 52.0),
            "›",
            false,
        );
    }
    if total > 8 {
        p.text_center(
            &format!("{} / {}", page + 1, total.div_ceil(8)),
            Rect::new(1625.0, 837.0, 126.0, 52.0),
            21,
            colors.muted,
        );
    }
}

fn years_ago(app: &App, year: i32) -> String {
    let years = app.discovery.today.year() - year;
    if app.settings.language == crate::model::Language::Sl {
        match years {
            1 => "Pred enim letom".into(),
            2 => "Pred dvema letoma".into(),
            years => format!("Pred {years} leti"),
        }
    } else if years == 1 {
        app.t("1 year ago", "Pred enim letom").into()
    } else {
        app.t("{years} years ago", "Pred {years} leti")
            .replace("{years}", &years.to_string())
    }
}

fn memory_card(
    app: &mut App,
    p: &mut Painter,
    images: &mut Vec<ImageKey>,
    year: i32,
    rect: Rect,
    compact: bool,
) {
    let colors = p.palette();
    let Some(members) = app.discovery.years.get(&year) else {
        return;
    };
    let art = if compact {
        Rect::new(rect.x, rect.y, rect.w * 0.52, rect.h)
    } else {
        Rect::new(rect.x, rect.y, rect.w, rect.h - 102.0)
    };
    let action = Action::Memory(year, false);
    let active = app.focus == action;
    p.rounded(
        rect.inset(-3.0),
        15,
        if active { colors.accent } else { colors.panel },
    );
    p.rounded(rect, 12, colors.panel_high);
    let cover = members
        .iter()
        .filter_map(|&i| app.discovery.items.get(i))
        .filter(|item| item.image.is_some())
        .min_by_key(|item| {
            (
                item.kind == Kind::Video,
                item.dimensions.is_none_or(|(w, h)| h > w),
                item.id,
            )
        });
    if let Some(key) = cover
        .and_then(|item| item.image.clone())
        .map(|key| ImageKey(key, Quality::Medium))
    {
        p.cover(&key, art, false, false, 255);
        images.push(key);
    }
    let counts = format!(
        "{} · {}",
        year,
        app.discovery
            .counts
            .get(&year)
            .copied()
            .unwrap_or(members.len())
    );
    let (x, y, w) = if compact {
        (art.x + art.w + 14.0, rect.y + 24.0, rect.w - art.w - 18.0)
    } else {
        (rect.x + 14.0, rect.y + rect.h - 90.0, rect.w - 26.0)
    };
    p.text(&years_ago(app, year), x, y, 29, colors.text, w);
    p.text(&counts, x, y + 35.0, 22, colors.muted, w);
    app.hit(action, rect);
    if !compact {
        button(
            app,
            p,
            Action::Memory(year, true),
            Rect::new(rect.x + rect.w - 282.0, rect.y + rect.h - 63.0, 146.0, 46.0),
            app.t("Play", "Predvajaj"),
            false,
        );
        button(
            app,
            p,
            Action::HideMemory(year),
            Rect::new(rect.x + rect.w - 126.0, rect.y + rect.h - 63.0, 112.0, 46.0),
            app.t("Hide", "Skrij"),
            false,
        );
    }
}

pub(super) fn home_cards(
    app: &mut App,
    p: &mut Painter,
    images: &mut Vec<ImageKey>,
    left: f32,
    top: f32,
) {
    let colors = p.palette();
    let years: Vec<_> = app.discovery.years.keys().rev().take(3).copied().collect();
    if years.is_empty() {
        return;
    }
    text(
        p,
        app.t("On This Day", "Na današnji dan"),
        left,
        top,
        38,
        colors.text,
    );
    let width = (END_X - left - 32.0) / 3.0;
    for (i, year) in years.into_iter().enumerate() {
        memory_card(
            app,
            p,
            images,
            year,
            Rect::new(left + i as f32 * (width + 16.0), top + 49.0, width, 122.0),
            true,
        );
    }
    button(
        app,
        p,
        Action::Nav(app::MEMORIES_NAV),
        Rect::new(1650.0, top, 204.0, 44.0),
        app.t("All memories", "Vsi spomini"),
        false,
    );
}

pub(super) fn memories(app: &mut App, p: &mut Painter, images: &mut Vec<ImageKey>) {
    let colors = p.palette();
    let left = crate::sidebar::Sidebar::content_left(app.settings.sidebar);
    text(p, app.t("Memories", "Spomini"), left, 74.0, 68, colors.text);
    text(
        p,
        app.t("On This Day", "Na današnji dan"),
        left,
        166.0,
        33,
        colors.info,
    );
    let options = [
        (
            app.t("Show on Home", "Prikaži na Domov"),
            app.settings.memories_home,
        ),
        (
            app.t("Include shared", "Vključi deljene"),
            app.settings.memories_shared,
        ),
        (
            app.t("Include videos", "Vključi videe"),
            app.settings.memories_videos,
        ),
    ];
    for (i, (label, value)) in options.into_iter().enumerate() {
        let label = format!(
            "{label} · {}",
            if value {
                app.t("On", "Da")
            } else {
                app.t("Off", "Ne")
            }
        );
        button(
            app,
            p,
            Action::MemoryOption(i),
            Rect::new(817.0 + i as f32 * 259.0, 139.0, 246.0, 50.0),
            &label,
            false,
        );
    }
    button(
        app,
        p,
        Action::DiscoveryRefresh,
        Rect::new(1602.0, 139.0, 252.0, 50.0),
        app.t("Refresh", "Osveži"),
        false,
    );
    button(
        app,
        p,
        Action::MemoryOption(4),
        Rect::new(1602.0, 77.0, 252.0, 50.0),
        if app.settings.memories_enabled {
            app.t("Disable memories", "Izklopi spomine")
        } else {
            app.t("Enable memories", "Vklopi spomine")
        },
        false,
    );
    let years: Vec<_> = app
        .discovery
        .years
        .keys()
        .rev()
        .skip(app.discovery.memory_page * 6)
        .take(6)
        .copied()
        .collect();
    if years.is_empty() {
        let label = if !app.settings.memories_enabled {
            app.t("Memories are turned off.", "Spomini so izklopljeni.")
        } else if app.discovery.loading() {
            app.t("Looking for memories…", "Iskanje spominov …")
        } else if app.discovery.error.is_some() {
            app.t(
                "Unable to refresh memories.",
                "Spominov ni bilo mogoče osvežiti.",
            )
        } else {
            app.t("No memories for this date.", "Za ta datum ni spominov.")
        };
        p.text(label, left, 289.0, 40, colors.muted, 1000.0);
    }
    let width = (END_X - left - 38.0) / 3.0;
    for (index, year) in years.into_iter().enumerate() {
        memory_card(
            app,
            p,
            images,
            year,
            Rect::new(
                left + (index % 3) as f32 * (width + 19.0),
                235.0 + (index / 3) as f32 * 365.0,
                width,
                332.0,
            ),
            false,
        );
    }
    if app.discovery.partial {
        p.text(
            app.t(
                "Index incomplete · more memories may appear",
                "Indeks ni dokončan · morda bo več spominov",
            ),
            left,
            972.0,
            24,
            colors.muted,
            470.0,
        );
    }
    if app.discovery.years.len() > 6 {
        let page = app.discovery.memory_page;
        if page > 0 {
            button(
                app,
                p,
                Action::MemoryPage(-1),
                Rect::new(964.0, 967.0, 180.0, 54.0),
                app.t("Newer years", "Novejša leta"),
                false,
            );
        }
        if (page + 1) * 6 < app.discovery.years.len() {
            button(
                app,
                p,
                Action::MemoryPage(1),
                Rect::new(1160.0, 967.0, 180.0, 54.0),
                app.t("Older years", "Starejša leta"),
                false,
            );
        }
    }
    if !app.settings.hidden_memory_years.is_empty() {
        button(
            app,
            p,
            Action::MemoryOption(3),
            Rect::new(1590.0, 967.0, 266.0, 54.0),
            app.t("Show hidden years", "Prikaži skrita leta"),
            false,
        );
    }
}
