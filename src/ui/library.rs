use super::*;

use super::viewer::timecode;
pub(super) fn sidebar(app: &mut App, p: &mut Painter) {
    let colors = p.palette();
    let panel = app.sidebar.area();
    p.glass(panel, crate::appearance::RADIUS_PANEL);
    brand(p, 34.0, 42.0, 57.0, false);
    let reveal = ((app.sidebar.reveal() - 0.24) / 0.76).clamp(0.0, 1.0);
    let faded = |mut color: Color| {
        color[3] = (255.0 * reveal) as u8;
        color
    };
    if reveal > 0.0 {
        p.device.clip(Some(panel.inset(10.).into()));
        wordmark(p, 109.0, 40.0, 36, (255. * reveal) as u8, false);
        p.device.clip(None);
    }
    for (en, sl, top) in [
        ("LIBRARY", "KNJIŽNICA", 115.0),
        ("EXPLORE", "RAZISKUJ", 508.0),
        ("SHARING", "DELJENJE", 632.0),
        ("SYSTEM", "SISTEM", 756.0),
    ] {
        if reveal > 0.0 {
            p.text(
                app.t(en, sl),
                38.0,
                top,
                19,
                faded(colors.muted),
                panel.w - 48.0,
            );
        }
    }
    let mut tooltip = None;
    for (i, y) in [
        (0, 139.0),
        (1, 185.0),
        (2, 231.0),
        (3, 277.0),
        (app::PLACES_NAV, 323.0),
        (4, 369.0),
        (5, 415.0),
        (6, 461.0),
        (app::MAP_NAV, 535.0),
        (app::MEMORIES_NAV, 581.0),
        (app::SHARED_NAV, 659.0),
        (app::RECEIVED_NAV, 705.0),
        (8, 783.0),
        (app::ABOUT_NAV, 829.0),
        (usize::MAX, 947.0),
    ] {
        let rect = Rect::new(panel.x + 8.0, y, panel.w - 16.0, 43.0);
        let action = if i == usize::MAX {
            Action::SidebarLogout
        } else {
            Action::Nav(i)
        };
        let label = if i == usize::MAX {
            if app.demo_mode {
                app.t("Exit demo", "Zapri predstavitev")
            } else {
                app.t("Sign out", "Odjava")
            }
        } else {
            app::nav_name(app.settings.language, i)
        };
        let selected = app.focus == action;
        let hovered = app.sidebar.hovered == Some(action);
        let active = if app.view == View::Settings {
            i == 8
        } else {
            i == app.sidebar_nav()
        };
        if selected {
            p.focus_ring(rect, 13, colors.panel_high);
        } else if active || hovered {
            p.rounded(rect, 13, colors.panel_high);
        }
        if active {
            p.rounded(Rect::new(28.0, rect.y + 13.0, 3.0, 24.0), 2, colors.accent);
        }
        p.interface_icon(
            if i == usize::MAX { 16 } else { i },
            Rect::new(47., rect.cy() - 15., 30., 30.),
            if selected || active {
                colors.accent
            } else {
                colors.muted
            },
        );
        if reveal > 0.0 {
            p.text(
                label,
                96.0,
                rect.y + 7.0,
                29,
                faded(if selected || active || hovered {
                    colors.text
                } else {
                    colors.muted
                }),
                panel.x + panel.w - 105.0,
            );
        } else if app.settings.sidebar == crate::model::SidebarMode::Compact
            && (hovered || selected && app.sidebar.remote)
        {
            tooltip = Some((label, y));
        }
        app.hit(action, rect);
    }
    p.rect(
        Rect::new(panel.x + 15.0, 881.0, panel.w - 30.0, 1.0),
        colors.edge,
    );
    p.interface_icon(15, Rect::new(47., 902., 30., 30.), colors.info);
    if reveal > 0.0 {
        let account = if app.demo_mode {
            app.t("Demo library", "Predstavitvena knjižnica")
        } else if app.settings.username.is_empty() {
            app.t("Synology account", "Račun Synology")
        } else {
            &app.settings.username
        };
        p.text(
            account,
            96.0,
            904.0,
            25,
            faded(colors.text),
            panel.x + panel.w - 105.0,
        );
    }
    if let Some((label, y)) = tooltip {
        let rect = Rect::new(panel.x + panel.w + 8.0, y, 231.0, 50.0);
        p.rounded(rect, 9, colors.panel_high);
        p.text_center(label, rect.inset(12.0), 23, colors.text);
    }
}

pub(super) fn icon(p: &Painter, id: usize, x: f32, y: f32, color: Color) {
    p.interface_icon(id, Rect::new(x, y, 24., 24.), color);
}

fn toolbar_width(p: &Painter, label: &str) -> f32 {
    (p.text_width(label, 29) + 52.).clamp(128., 305.)
}

fn toolbar(app: &mut App, p: &mut Painter, right: f32, y: f32, actions: &[(Action, &str)]) -> f32 {
    let mut x = right;
    for (action, label) in actions.iter().rev() {
        let width = toolbar_width(p, label);
        x -= width;
        button(app, p, *action, Rect::new(x, y, width, 59.), label, false);
        x -= 12.;
    }
    x
}

pub(super) fn library(app: &mut App, p: &mut Painter, images: &mut Vec<ImageKey>) {
    let colors = p.palette();
    let left = crate::sidebar::Sidebar::content_left(app.settings.sidebar);
    if app.shelf.id == Collection::Home {
        home(app, p, images);
        return;
    }
    let title = if app.shelf.title.is_empty() && app.space != Space::Personal {
        app::nav_name(app.settings.language, app.sidebar_nav()).to_owned()
    } else if app.shelf.title.is_empty() {
        app::nav_name(app.settings.language, app.active).to_owned()
    } else {
        app.shelf.title.clone()
    };
    let eyebrow = if app.trail.is_empty() {
        app.t("PHOTO LIBRARY", "KNJIŽNICA FOTOGRAFIJ").to_owned()
    } else {
        let mut parts = vec![app::nav_name(app.settings.language, app.sidebar_nav()).to_owned()];
        parts.extend(
            app.trail
                .iter()
                .filter(|s| !s.title.is_empty())
                .map(|s| s.title.clone()),
        );
        parts.join("  /  ")
    };
    p.text(&eyebrow, left, 55.0, 23, colors.info, 920.0);
    let mut actions = Vec::with_capacity(3);
    if app.shelf.id.sortable() {
        let label = match app.shelf.sort {
            crate::model::SortOrder::Oldest => app.t("Sort · Oldest", "Razvrsti · Najstarejše"),
            crate::model::SortOrder::Newest => app.t("Sort · Newest", "Razvrsti · Najnovejše"),
            crate::model::SortOrder::NameAsc => app.t("Sort · A to Z", "Razvrsti · A–Ž"),
            crate::model::SortOrder::NameDesc => app.t("Sort · Z to A", "Razvrsti · Ž–A"),
        };
        actions.push((Action::Sort, label));
    }
    let search = if app.query.is_empty() {
        app.t("Search", "Iskanje").to_owned()
    } else {
        format!("⌕  {}", app.query)
    };
    actions.push((Action::Search, &search));
    if !app.trail.is_empty() || app.virtual_collection() {
        actions.push((Action::Back, app.t("Back", "Nazaj")));
    }
    let toolbar_left = toolbar(app, p, END_X, 96., &actions);
    p.text(
        &title,
        left,
        88.0,
        68,
        colors.text,
        toolbar_left - left - 12.,
    );
    let playable = app
        .shelf
        .items
        .iter()
        .any(|i| i.kind.media() && i.kind != Kind::Video)
        || matches!(app.shelf.id, Collection::Folders(Some(_)));
    let discovery = app.shelf.id == Collection::Places;
    if discovery {
        use crate::explore::PlaceGrouping;
        let destination = app::PLACES_NAV;
        button(
            app,
            p,
            Action::Nav(destination),
            Rect::new(left, 183., 195., 54.),
            app.t("Personal Space", "Osebni prostor"),
            app.space == Space::Personal,
        );
        button(
            app,
            p,
            Action::SharedTab(destination),
            Rect::new(left + 206., 183., 196., 54.),
            app.t("Shared Space", "Skupni prostor"),
            app.space == Space::Shared,
        );
        let modes = [
            PlaceGrouping::Countries,
            PlaceGrouping::Cities,
            PlaceGrouping::Detailed,
        ];
        for (i, grouping) in modes.into_iter().enumerate() {
            button(
                app,
                p,
                Action::PlaceGrouping(grouping),
                Rect::new(END_X - 600. + i as f32 * 202., 183., 196., 54.),
                grouping.label(app.settings.language),
                app.settings.place_grouping == grouping,
            );
        }
    }
    if app.space == Space::Shared && app.trail.is_empty() && !app.virtual_collection() && !discovery
    {
        for (column, nav) in [1, 4, 2, 6].into_iter().enumerate() {
            button(
                app,
                p,
                Action::SharedTab(nav),
                Rect::new(left + column as f32 * 171.0, 183.0, 157.0, 54.0),
                app::nav_name(app.settings.language, nav),
                app.active == nav,
            );
        }
    }
    let controls_x =
        if app.space == Space::Shared && app.trail.is_empty() && !app.virtual_collection() {
            left + 706.0
        } else {
            left
        };
    if app.active == 2
        && app.trail.is_empty()
        && app.space == Space::Personal
        && matches!(
            app.shelf.id,
            Collection::Albums | Collection::OwnAlbums | Collection::ReceivedAlbums
        )
    {
        let filters = [
            (Collection::Albums, app.t("All albums", "Vsi albumi")),
            (Collection::OwnAlbums, app.t("My albums", "Moji albumi")),
            (
                Collection::ReceivedAlbums,
                app.t("Shared with me", "Deljeno z mano"),
            ),
        ];
        let mut x = controls_x;
        for (filter, label) in filters {
            let width = (p.text_width(label, 30) + 52.).clamp(170., 310.);
            button(
                app,
                p,
                Action::AlbumFilter(filter),
                Rect::new(x, 183., width, 54.),
                label,
                app.shelf.id == filter,
            );
            x += width + 12.;
        }
    }
    if playable {
        button(
            app,
            p,
            Action::Slide,
            Rect::new(controls_x, 183.0, 202.0, 54.0),
            app.t("Play slideshow", "Diaprojekcija"),
            true,
        );
        button(
            app,
            p,
            Action::Frame,
            Rect::new(controls_x + 215.0, 183.0, 197.0, 54.0),
            app.t("Photo frame", "Fotookvir"),
            false,
        );
    }
    if matches!(app.shelf.id, Collection::Album(_) | Collection::Place(_)) {
        button(
            app,
            p,
            Action::AlbumMap,
            Rect::new(controls_x + 431.0, 183.0, 265.0, 54.0),
            app.t("View on map", "Prikaži na zemljevidu"),
            false,
        );
    }
    if app.timeline_grouped()
        && app.shelf.sort == crate::model::SortOrder::Newest
        && !app.shelf.items.is_empty()
        && app.space != Space::Shared
    {
        let dates = [
            (Action::JumpMonth, app.t("Older month", "Starejši mesec")),
            (Action::JumpYear, app.t("Older year", "Starejše leto")),
        ];
        toolbar(app, p, END_X, 183., &dates);
    }

    let years = app.gallery_years();
    let years_visible = years.len() >= 2;
    let rail_x = END_X - 80.;
    let end = if years_visible { rail_x - 22. } else { END_X };
    if !years_visible && app.gallery_year_indexing() {
        let label = app.t("Indexing years…", "Indeksiranje let …");
        let indexed = app
            .partial_gallery_years()
            .take(3)
            .map(|year| year.to_string())
            .collect::<Vec<_>>();
        let status = if indexed.is_empty() {
            label.into()
        } else {
            format!("{label}  {}", indexed.join(" · "))
        };
        p.text(&status, END_X - 370., 239., 21, colors.muted, 370.);
    }
    let columns = app.columns();
    let card_w = (end - left - (columns - 1) as f32 * 21.0) / columns as f32;
    let caption_height = match (app.settings.show_filenames, app.settings.show_capture_dates) {
        (false, false) => 0.0,
        (true, true) => 65.0,
        _ => 40.0,
    };
    let time_group = app.timeline_grouped();
    let card_h = if matches!(
        app.shelf.id,
        Collection::Albums | Collection::OwnAlbums | Collection::ReceivedAlbums
    ) || app.space == Space::Received && app.trail.is_empty()
    {
        148.
    } else if app.shelf.id.sortable() {
        (if time_group { 193.0 } else { 225.0 }) - caption_height
    } else if matches!(
        app.shelf.id,
        Collection::Subjects
            | Collection::Places
            | Collection::PlaceCountry(_)
            | Collection::PlaceRegion(_, _)
    ) {
        173.0
    } else {
        152.0
    };
    let rows = app.timeline_rows(app.shelf.top);
    let row_top = 268.0 + if time_group { 38.0 } else { 0.0 };
    if years_visible {
        let visible_rows = if rows.is_empty() { 3 } else { rows.len() };
        year_rail(
            app,
            p,
            &years,
            Rect::new(
                rail_x,
                row_top,
                80.,
                (visible_rows - 1) as f32 * 245. + card_h,
            ),
        );
    }
    if rows.is_empty() {
        empty(app, p, Rect::new(left, 285.0, END_X - left, 535.0));
    }
    let mut previous = String::new();
    for (row, slots) in rows.iter().enumerate() {
        let y = 268.0 + row as f32 * 245.0;
        if time_group {
            let mut month = app
                .settings
                .language
                .date(app.gallery_date(slots[0]), false);
            if month.is_empty() {
                month = app.t("Date unavailable", "Datum ni na voljo").to_owned();
            }
            if month != previous {
                p.text(&month, left, y, 28, colors.muted, 850.0);
                previous = month;
            }
        }
        for (col, &index) in slots.iter().enumerate() {
            let x = left + col as f32 * (card_w + 21.0);
            card(
                app,
                p,
                images,
                index,
                Rect::new(x, row_top + row as f32 * 245.0, card_w, card_h),
            );
        }
    }
    if !app.shelf.items.is_empty()
        && (app.shelf.items.len() > app.shelf.top + columns * 3
            || app.shelf.next.is_some()
            || app.shelf.total.is_some())
    {
        let status = if app.shelf.loading {
            app.t("Loading…", "Nalaganje …").to_owned()
        } else {
            format!(
                "{}  /  {}",
                app.shelf.offset + app.shelf.focus + 1,
                app.shelf.total.map_or_else(
                    || format!("{}+", app.shelf.offset + app.shelf.items.len()),
                    |total| total.to_string()
                )
            )
        };
        p.text(&status, 1650.0, 1017.0, 22, colors.muted, 212.0);
    }
    if !app.shelf.items.is_empty() && app.shelf.error.is_some() {
        button(
            app,
            p,
            Action::Retry,
            Rect::new(left, 1016.0, 238.0, 46.0),
            app.t("Retry next page", "Ponovi nalaganje"),
            false,
        );
    } else if !app.shelf.loading && app.shelf.next.is_some() && !app.query.is_empty() {
        button(
            app,
            p,
            Action::More,
            Rect::new(left, 1016.0, 238.0, 46.0),
            app.t("Load next page", "Naloži naslednjo stran"),
            false,
        );
    }
}

fn year_rail(app: &mut App, p: &mut Painter, years: &[i32], bounds: Rect) {
    const ARROW: f32 = 34.;
    const MIN_ROW: f32 = 42.;
    const PAD: f32 = 5.;
    let colors = p.palette();
    let overflow = years.len() as f32 * MIN_ROW > bounds.h - PAD * 2.;
    let arrow_space = if overflow { ARROW } else { 0. };
    let available = bounds.h - (PAD + arrow_space) * 2.;
    let capacity = ((available / MIN_ROW) as usize).max(1).min(years.len());
    let row_h = if overflow {
        available / capacity as f32
    } else {
        (available / capacity as f32).min(49.)
    };
    let height = row_h * capacity as f32 + (PAD + arrow_space) * 2.;
    let start = app.layout_gallery_years(years, capacity);
    let current = app.current_gallery_year();
    p.glass(Rect::new(bounds.x, bounds.y, bounds.w, height), 17);
    if overflow {
        for (direction, y, enabled) in [
            (-1, bounds.y + PAD, start > 0),
            (
                1,
                bounds.y + height - PAD - ARROW,
                start + capacity < years.len(),
            ),
        ] {
            let rect = Rect::new(bounds.x + PAD, y, bounds.w - PAD * 2., ARROW);
            let (x, y) = (rect.cx(), rect.cy());
            let tip = (x, y + 4. * direction as f32);
            let shoulder = y - 4. * direction as f32;
            let color = if enabled { colors.text } else { colors.muted };
            p.line((x - 8., shoulder), tip, color);
            p.line(tip, (x + 8., shoulder), color);
            app.hit(Action::GalleryYearScroll(direction), rect);
        }
    }
    for (index, &year) in years.iter().skip(start).take(capacity).enumerate() {
        let action = Action::GalleryYear(year);
        let rect = Rect::new(
            bounds.x + PAD,
            bounds.y + PAD + arrow_space + index as f32 * row_h + 2.,
            bounds.w - PAD * 2.,
            row_h - 4.,
        );
        let active = current == Some(year);
        if active {
            p.rounded(rect, 13, colors.accent);
        }
        if app.focus == action {
            p.focus_ring(
                rect,
                13,
                if active {
                    colors.accent
                } else {
                    colors.panel_high
                },
            );
        }
        p.text_center(
            &year.to_string(),
            rect.inset(3.),
            25,
            if active { colors.bg } else { colors.text },
        );
        app.hit(action, rect);
    }
}

fn home(app: &mut App, p: &mut Painter, images: &mut Vec<ImageKey>) {
    use crate::appearance::{RADIUS_PANEL, TITLE};
    let c = p.palette();
    let left = crate::sidebar::Sidebar::content_left(app.settings.sidebar);
    let memories = app.settings.memories_home && !app.discovery.years.is_empty();
    text(p, app.t("Home", "Domov"), left, 57., TITLE, c.text);
    let hero = app
        .shelf
        .items
        .iter()
        .enumerate()
        .find(|(_, item)| matches!(item.kind, Kind::Photo | Kind::Live) && item.image.is_some())
        .and_then(|(index, item)| Some((Action::Card(index), item.image.clone()?)));
    let memory = memories
        .then(|| {
            app.discovery
                .years
                .iter()
                .rev()
                .find_map(|(&year, members)| {
                    members
                        .iter()
                        .filter_map(|&index| app.discovery.items.get(index))
                        .find_map(|item| {
                            item.image
                                .as_ref()
                                .filter(|_| matches!(item.kind, Kind::Photo | Kind::Live))
                                .map(|image| (Action::FeaturedMemory(year, false), image.clone()))
                        })
                })
        })
        .flatten();
    let hero = memory.or(hero);
    let area = Rect::new(left, 144., END_X - left, if memories { 280. } else { 400. });
    if let Some((action, reference)) = hero {
        let key = ImageKey(reference, Quality::Preview);
        if app.focus == action {
            p.rounded(area.inset(-3.), RADIUS_PANEL + 3, c.accent);
        }
        p.rounded(area, RADIUS_PANEL, c.panel);
        p.rounded_cover(&key, area, RADIUS_PANEL, false);
        app.hit(action, area);
        images.push(key);
    } else {
        p.rounded(area, RADIUS_PANEL, c.panel);
        empty(app, p, area);
    }
    if memories {
        super::discovery::home_cards(app, p, images, left, 443.);
    }
    let recent = if memories { 634. } else { 573. };
    text(
        p,
        app.t("Recently added", "Nedavno dodano"),
        left,
        recent,
        43,
        c.text,
    );
    let w = (END_X - left - 84.) / 5.;
    let h = if app.settings.show_filenames || app.settings.show_capture_dates {
        129.
    } else {
        151.
    };
    let indices: Vec<_> = (app.shelf.top..app.shelf.items.len())
        .filter(|&i| app.visible_index(i))
        .take(5)
        .collect();
    for (column, index) in indices.into_iter().enumerate() {
        card(
            app,
            p,
            images,
            index,
            Rect::new(left + column as f32 * (w + 21.), recent + 54., w, h),
        );
    }
    let support = Rect::new(END_X - 114., 916., 114., 114.);
    let right = support.x - 36.;
    let actions = [
        (
            Action::HomeNav(3),
            3,
            app::nav_name(app.settings.language, 3),
        ),
        (
            Action::HomeNav(app::PLACES_NAV),
            app::PLACES_NAV,
            app::nav_name(app.settings.language, app::PLACES_NAV),
        ),
        (Action::Slide, 7, app.t("Play slideshow", "Diaprojekcija")),
        (Action::Frame, 18, app.t("Photo frame", "Fotookvir")),
        (
            Action::HomeNav(1),
            1,
            app.t("Open timeline", "Odpri časovnico"),
        ),
    ];
    let gap = 14.;
    let w = (right - left - 4. * gap) / 5.;
    for (column, (action, icon, label)) in actions.into_iter().enumerate() {
        icon_button(
            app,
            p,
            action,
            Rect::new(left + column as f32 * (w + gap), 955., w, 75.),
            label,
            icon,
            false,
        );
    }
    if app.focus == Action::Support {
        p.focus_ring(support.inset(-3.), 16, c.bg);
    }
    p.donation_tile(support, 13);
    app.hit(Action::Support, support);
    if app.error == Some(Error::Network) {
        button(
            app,
            p,
            Action::Retry,
            Rect::new(right - 270., 882., 270., 54.),
            app.t("Retry", "Poskusi znova"),
            false,
        );
    }
}

fn empty(app: &mut App, p: &mut Painter, rect: Rect) {
    let colors = p.palette();
    let (label, color) = if let Some(error) = app.shelf.error {
        (
            app::error_text(app.settings.language, error),
            colors.warning,
        )
    } else if app.shelf.id == Collection::Places && (app.discovery.loading() || app.shelf.loading) {
        (
            app.t(
                "Indexing photo locations…",
                "Indeksiranje lokacij fotografij …",
            ),
            colors.muted,
        )
    } else if app.shelf.loading {
        (
            app.t("Opening your library…", "Odpiranje knjižnice …"),
            colors.muted,
        )
    } else if !app.query.is_empty() {
        (
            app.t(
                "No matching titles in the loaded photos.",
                "Med naloženimi fotografijami ni zadetkov.",
            ),
            colors.muted,
        )
    } else if app.shelf.id == Collection::Places {
        (
            app.t(
                "No photos with location data in this space.",
                "V tem prostoru ni fotografij s podatki o lokaciji.",
            ),
            colors.muted,
        )
    } else if (app.space == Space::Received || app.shelf.id == Collection::ReceivedAlbums)
        && app.trail.is_empty()
    {
        (
            app.t(
                "No albums have been shared with this account.",
                "S tem računom ni bil deljen noben album.",
            ),
            colors.muted,
        )
    } else {
        (
            app.t("This collection is empty.", "Ta zbirka je prazna."),
            colors.muted,
        )
    };
    p.text_center(
        label,
        Rect::new(rect.x + 16.0, rect.cy() - 43.0, rect.w - 32.0, 64.0),
        35,
        color,
    );
    if matches!(
        app.shelf.error,
        Some(Error::Network | Error::Invalid | Error::Dsm(801))
    ) {
        button(
            app,
            p,
            Action::Retry,
            Rect::new(rect.cx() - 140.0, rect.cy() + 48.0, 280.0, 62.0),
            app.t("Retry", "Poskusi znova"),
            false,
        );
    }
}

fn folder_icon(p: &Painter, area: Rect) {
    let w = (area.w * 0.47).min(area.h * 1.05).min(151.);
    let h = w * 0.68;
    let x = area.cx() - w / 2.;
    let y = area.cy() - h / 2.;
    p.rounded(Rect::new(x, y, w * 0.49, h * 0.41), 10, [60, 127, 211, 255]);
    p.rounded(
        Rect::new(x, y + h * 0.19, w, h * 0.81),
        13,
        [121, 186, 239, 255],
    );
    p.rounded(
        Rect::new(x + 2., y + h * 0.30, w - 4., h * 0.69),
        11,
        [87, 155, 225, 255],
    );
    p.rounded(
        Rect::new(x + 11., y + h * 0.31, w - 22., 2.),
        1,
        [177, 220, 248, 255],
    );
}

fn card(app: &mut App, p: &mut Painter, images: &mut Vec<ImageKey>, index: usize, rect: Rect) {
    let colors = p.palette();
    let item = &app.shelf.items[index];
    let action = Action::Card(index);
    let selected = app.focus == action;
    let kind = item.kind;
    let title = if kind == Kind::FolderPhotos {
        app.t("Photos in this folder", "Fotografije v tej mapi")
            .to_owned()
    } else if item.title.trim().is_empty() {
        app.t("Untitled", "Brez naslova").to_owned()
    } else if kind == Kind::Folder {
        item.title
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(&item.title)
            .to_owned()
    } else {
        item.title.clone()
    };
    let count = item.count;
    let duration = item.duration_ms;
    let reference = item.image.clone();
    if kind == Kind::Person {
        let diameter = rect.h.min((rect.w - 24.0).max(84.0));
        let portrait = Rect::new(rect.cx() - diameter * 0.5, rect.y, diameter, diameter);
        if selected {
            p.circle(portrait.inset(-4.0), colors.accent, 4);
        }
        p.circle(portrait, colors.panel_high, 0);
        if let Some(reference) = reference {
            let key = ImageKey(reference, Quality::Card);
            if !p.circle_cover(&key, portrait) {
                icon(
                    p,
                    6,
                    portrait.cx() - 13.0,
                    portrait.cy() - 13.0,
                    colors.muted,
                );
            }
            images.push(key);
        }
        p.text_center(
            &title,
            Rect::new(rect.x, portrait.y + diameter + 10.0, rect.w, 34.0),
            29,
            colors.text,
        );
        if let Some(count) = count {
            p.text_center(
                &app.settings.language.photographs(count),
                Rect::new(rect.x, portrait.y + diameter + 46.0, rect.w, 28.0),
                22,
                colors.muted,
            );
        }
        app.hit(action, Rect::new(rect.x, rect.y, rect.w, diameter + 76.0));
        return;
    }
    let scale = if selected && !app.settings.reduced_motion {
        let animation = (app.focus_since.elapsed().as_secs_f32() * 9.0).min(1.0);
        1.0 + 0.033 * animation
    } else {
        1.0
    };
    let rect = rect.scaled(scale);
    let image_area = rect;
    if selected {
        p.rounded(image_area.inset(-4.0), 14, colors.accent);
    }
    p.rounded(image_area, 11, colors.panel_high);
    if matches!(kind, Kind::Folder | Kind::FolderPhotos) {
        folder_icon(p, image_area);
    } else if let Some(reference) = reference {
        let key = ImageKey(reference, Quality::Card);
        let portrait = app.shelf.id == Collection::Timeline;
        let drawn = if selected {
            p.rounded_cover(&key, image_area, 11, portrait)
        } else {
            p.cover(&key, image_area, false, portrait, 255)
        };
        if drawn {
            if !selected {
                p.mask_corners(image_area, 11, colors.bg);
            }
        } else if kind == Kind::Album {
            icon(
                p,
                2,
                image_area.cx() - 12.,
                image_area.cy() - 12.,
                colors.muted,
            );
        } else if app.work.failed.contains_key(&key) {
            p.text_center(
                app.t("Preview unavailable", "Predogled ni na voljo"),
                image_area,
                21,
                colors.muted,
            );
        } else {
            let bar = Rect::new(image_area.cx() - 28.0, image_area.cy() - 2.0, 56.0, 4.0);
            p.rounded(bar, 2, colors.edge);
        }
        images.push(key);
    } else {
        icon(
            p,
            2,
            image_area.cx() - 12.0,
            image_area.cy() - 12.0,
            colors.info,
        );
    }
    if kind == Kind::Video && app.settings.show_video_duration {
        if let Some(duration) = duration {
            let time = timecode(duration);
            let box_ = Rect::new(rect.x + rect.w - 95.0, rect.y + rect.h - 39.0, 83.0, 28.0);
            p.rounded(box_, 6, [0, 0, 0, 205]);
            p.text_center(&time, box_, 20, crate::appearance::DARK.text);
        }
    }
    if matches!(kind, Kind::Live | Kind::Video) && app.settings.show_media_types {
        p.rounded(
            Rect::new(rect.x + 9.0, rect.y + 9.0, 86.0, 30.0),
            6,
            [0, 0, 0, 205],
        );
        p.text_center(
            if kind == Kind::Live {
                "Live"
            } else {
                app.t("Video", "Video")
            },
            Rect::new(rect.x + 9.0, rect.y + 9.0, 86.0, 30.0),
            22,
            colors.text,
        );
    }
    if kind.media() {
        let mut bottom = rect.y + rect.h;
        if app.settings.show_filenames {
            p.text(&title, rect.x, bottom + 8.0, 26, colors.text, rect.w);
            bottom += 32.0;
        }
        if app.settings.show_capture_dates {
            let date = app.settings.language.date(item.captured, true);
            if !date.is_empty() {
                p.text(&date, rect.x, bottom + 8.0, 21, colors.muted, rect.w);
                bottom += 27.0;
            }
        }
        app.hit(action, Rect::new(rect.x, rect.y, rect.w, bottom - rect.y));
        return;
    }
    let subtitle = if kind == Kind::Album && app.shelf.items[index].space == Space::Received {
        let owner = app.shelf.items[index].owner.as_ref().map_or_else(
            || app.t("Shared album", "Deljeni album").to_owned(),
            |name| format!("{} {name}", app.t("Shared from", "Delil:")),
        );
        count.map_or_else(
            || owner.clone(),
            |n| format!("{} · {owner}", app.settings.language.photographs(n)),
        )
    } else if kind == Kind::Place {
        count
            .map(|n| app.settings.language.photographs(n))
            .unwrap_or_default()
    } else if let Some(count) = count {
        format!("{count} {}", app.t("items", "elementov"))
    } else {
        String::new()
    };
    let title_rect = Rect::new(rect.x, rect.y + rect.h + 10., rect.w, 29.);
    let title_break = if kind == Kind::Album && p.text_width(&title, 28) > rect.w {
        let mut fitted = 0;
        let mut word = 0;
        for (index, ch) in title.char_indices() {
            if p.text_width(&title[..index + ch.len_utf8()], 28) > rect.w {
                break;
            }
            fitted = index + ch.len_utf8();
            if ch.is_whitespace() {
                word = index;
            }
        }
        Some(if word > 0 { word } else { fitted })
    } else {
        None
    };
    p.text(
        title_break.map_or(&title, |index| &title[..index]),
        title_rect.x,
        title_rect.y,
        28,
        colors.text,
        title_rect.w,
    );
    if let Some(index) = title_break {
        p.text(
            title[index..].trim_start(),
            rect.x,
            title_rect.y + 28.,
            28,
            colors.text,
            rect.w,
        );
    }
    let extra = if title_break.is_some() { 27. } else { 0. };
    if !subtitle.is_empty() {
        p.text(
            &subtitle,
            rect.x,
            rect.y + rect.h + 41.0 + extra,
            21,
            colors.muted,
            rect.w,
        );
    }
    app.hit(
        action,
        Rect::new(rect.x, rect.y, rect.w, rect.h + 65.0 + extra),
    );
}
