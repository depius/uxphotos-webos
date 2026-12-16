use crate::model::{Collection, ImageRef, Item, Kind, Space};
use crate::synology::{Page, PAGE_SIZE};
use std::sync::atomic::{AtomicBool, Ordering};

pub const PHOTOS: [&[u8]; 18] = [
    include_bytes!("../assets/demo/0.jpg"),
    include_bytes!("../assets/demo/1.jpg"),
    include_bytes!("../assets/demo/2.jpg"),
    include_bytes!("../assets/demo/3.jpg"),
    include_bytes!("../assets/demo/4.jpg"),
    include_bytes!("../assets/demo/5.jpg"),
    include_bytes!("../assets/demo/extra-1.jpg"),
    include_bytes!("../assets/demo/extra-2.jpg"),
    include_bytes!("../assets/demo/extra-3.jpg"),
    include_bytes!("../assets/demo/extra-4.jpg"),
    include_bytes!("../assets/demo/extra-5.jpg"),
    include_bytes!("../assets/demo/extra-6.jpg"),
    include_bytes!("../assets/demo/extra-7.jpg"),
    include_bytes!("../assets/demo/extra-8.jpg"),
    include_bytes!("../assets/demo/extra-9.jpg"),
    include_bytes!("../assets/demo/extra-10.jpg"),
    include_bytes!("../assets/demo/extra-11.jpg"),
    include_bytes!("../assets/demo/extra-12.jpg"),
];
const PORTRAIT_BASE: u8 = 128;
const FACE_PHOTOS: [&[u8]; 8] = [
    include_bytes!("../assets/demo/face-1.jpg"),
    include_bytes!("../assets/demo/face-2.jpg"),
    include_bytes!("../assets/demo/face-3.jpg"),
    include_bytes!("../assets/demo/face-4.jpg"),
    include_bytes!("../assets/demo/face-5.jpg"),
    include_bytes!("../assets/demo/face-6.jpg"),
    include_bytes!("../assets/demo/face-7.jpg"),
    include_bytes!("../assets/demo/face-8.jpg"),
];

pub fn image_bytes(index: u8) -> Option<&'static [u8]> {
    if index >= PORTRAIT_BASE {
        FACE_PHOTOS.get(usize::from(index - PORTRAIT_BASE)).copied()
    } else {
        PHOTOS.get(usize::from(index)).copied()
    }
}

const TITLES: [&str; 18] = [
    "First light",
    "Atlantic coast",
    "Through the woods",
    "City after dark",
    "Golden afternoon",
    "Alpine winter",
    "First snow",
    "A golden vineyard",
    "Evening at the harbor",
    "The boardwalk",
    "Museum in sunlight",
    "Playing by the sea",
    "Basalt shore",
    "Tea by the window",
    "The autumn river",
    "Twilight market",
    "A fox in the meadow",
    "Hill town at dusk",
];
const ALBUMS: [&str; PHOTOS.len()] = [
    "The Julian Alps",
    "Postcards from Portugal",
    "Quiet places",
    "Paris after dark",
    "Friends and family",
    "Winter above the clouds",
    "The first snowfall",
    "Tuscan vineyards",
    "Along the Adriatic",
    "Forest trails",
    "A day at the museum",
    "Dogs at the beach",
    "The south coast of Iceland",
    "Cabin weekends",
    "Autumn in the gorge",
    "Market evenings",
    "Wildlife close to home",
    "The hills of Tuscany",
];

// Illustrative locations for generated scenes, not original camera metadata.
// Places, Map and the viewer must agree even when a file is reused.
fn location(slot: usize) -> Option<crate::explore::Location> {
    let (id, lat, lon, city, country) = match slot {
        0 | 2 | 4 | 9 | 14 => (1, 46.37, 14.11, "Bled", "Slovenia"),
        1 | 11 => (2, 37.10, -8.67, "Lagos", "Portugal"),
        3 | 10 => (3, 48.86, 2.30, "Paris", "France"),
        5 | 6 | 13 => (4, 46.48, 13.78, "Kranjska Gora", "Slovenia"),
        7 | 17 => (5, 43.08, 11.68, "Pienza", "Italy"),
        8 => (6, 45.53, 13.57, "Piran", "Slovenia"),
        12 => (7, 63.42, -19.01, "Vik", "Iceland"),
        15 => (8, 43.32, 11.33, "Siena", "Italy"),
        16 => (9, 46.05, 14.51, "Ljubljana", "Slovenia"),
        _ => return None,
    };
    let mut point = crate::explore::Location::new(lat, lon, Some(format!("{city}, {country}")))?;
    point.geocoding_id = Some(id);
    point.city = Some(city.into());
    point.country = Some(country.into());
    Some(point)
}
const PEOPLE: [&str; 8] = [
    "Mara", "Leo", "Mei", "Samuel", "Anika", "Oskar", "Theo", "Nina",
];
const PERSON_BASE: u64 = 4;

const FOLDERS: [&str; 6] = ["2026", "2025", "Travel", "Weekends", "Family", "Archives"];
const BASE: i64 = 1_793_145_600;

pub fn image(number: u8) -> ImageRef {
    ImageRef {
        space: Space::Personal,
        id: number as u64,
        cache_key: String::new(),
        face: false,
        demo: Some(number),
        cover: None,
        original_id: number as u64,
        share: None,
    }
}

// The older country drill-down uses numeric geocoding IDs, not the
// grouping keys used by the indexed Places view. Use the same photo set.
fn places(space: Space, collection: Collection, offset: usize, faults: &AtomicBool) -> Page {
    const COUNTRIES: [&str; 5] = ["Slovenia", "Italy", "Portugal", "France", "Iceland"];
    let mut groups = std::collections::BTreeMap::new();
    for mut item in page(space, Collection::Timeline, 0, faults)
        .items
        .into_iter()
        .take(PHOTOS.len())
    {
        let Some(geo) = &item.geo else { continue };
        let Some(city) = geo.geocoding_id else {
            continue;
        };
        let Some(country) = COUNTRIES
            .iter()
            .position(|name| Some(*name) == geo.country.as_deref())
        else {
            continue;
        };
        let country_id = country as u64 + 1;
        let (kind, id, label) = match collection {
            Collection::Places => (Kind::PlaceCountry, country_id, COUNTRIES[country]),
            Collection::PlaceCountry(id) | Collection::PlaceRegion(id, _) if id == country_id => {
                (Kind::Place, city, geo.label.as_deref().unwrap_or_default())
            }
            Collection::Place(id) if id == city => {
                groups.insert(item.id, item);
                continue;
            }
            _ => continue,
        };
        item.title = label.to_owned();
        item.id = id;
        item.kind = kind;
        item.count = Some(0);
        let group = groups.entry(id).or_insert(item);
        group.count = group.count.map(|n| n + 1);
    }
    Page {
        total: Some(groups.len()),
        items: groups.into_values().skip(offset).collect(),
        next: None,
    }
}

pub fn page(space: Space, collection: Collection, offset: usize, faults: &AtomicBool) -> Page {
    let (count, collection_kind, step, shift) = match collection {
        Collection::Home | Collection::Timeline => (12_000, None, 1, 0),
        Collection::Albums => (240, Some(Kind::Album), 1, 0),
        Collection::OwnAlbums | Collection::ReceivedAlbums => {
            unreachable!("album filter is resolved by the source")
        }
        Collection::People => (PEOPLE.len(), Some(Kind::Person), 1, PERSON_BASE),
        Collection::Person(id) => (1, Some(Kind::Photo), 1, id),
        Collection::Subjects => (6, Some(Kind::Subject), 1, 0),
        Collection::Places
        | Collection::PlaceCountry(_)
        | Collection::PlaceRegion(_, _)
        | Collection::Place(_) => return places(space, collection, offset, faults),
        Collection::Folders(parent) => (6, Some(Kind::Folder), 1, parent.unwrap_or(0) + 1),
        Collection::Favorites => (120, None, 5, 1),
        Collection::Videos => (160, None, 11, 10),
        Collection::Album(id) if space == Space::Received => (256, None, 1, id),
        Collection::Subject(id) => (27 - id as usize % 6, None, 1, id),
        Collection::Album(id) | Collection::FolderItems(id) => (165, None, 1, id),
    };
    let end = count.min(offset + PAGE_SIZE);
    let mut items = Vec::new();
    if let Collection::Folders(Some(id)) = collection {
        if offset == 0 {
            items.push(Item {
                space,
                id,
                title: String::new(),
                kind: Kind::FolderPhotos,
                time: None,
                captured: None,
                geo: None,
                size: None,
                dimensions: None,
                count: None,
                owner: None,
                image: None,
                duration_ms: None,
                video_codec: None,
                camera: None,
                exposure: None,
            });
        }
    }
    for i in offset..end {
        let id = (i as u64).wrapping_mul(step).wrapping_add(shift);
        let kind = collection_kind.unwrap_or(if id % 11 == 10 {
            Kind::Video
        } else if id % 67 == 17 {
            Kind::Live
        } else {
            Kind::Photo
        });
        let raw_slot = id as usize % PHOTOS.len();
        // The combined Albums view interleaves personal and received covers.
        // On the first gallery page the video at ID 10 already shows the coast.
        let slot = match kind {
            Kind::Album if space == Space::Received => (raw_slot + PHOTOS.len() / 2) % PHOTOS.len(),
            Kind::Video => 1,
            Kind::Photo if id == 1 => 10,
            _ => raw_slot,
        };
        let person = match collection {
            Collection::People | Collection::Person(_) => id
                .checked_sub(PERSON_BASE)
                .and_then(|index| (index < PEOPLE.len() as u64).then_some(index as usize)),
            _ => None,
        };
        let name = match kind {
            Kind::Album => ALBUMS[slot],
            Kind::Folder => FOLDERS[i % 6],
            Kind::Video => "Atlantic coast",
            Kind::Person => person.map_or("Demo portrait", |i| PEOPLE[i]),
            Kind::Subject => [
                "Coastlines",
                "Mountains",
                "Architecture",
                "Night skies",
                "Gardens",
                "Travel",
            ][i % 6],
            _ => person.map_or(TITLES[slot], |i| PEOPLE[i]),
        };
        let title = if i < PHOTOS.len() || matches!(kind, Kind::Folder | Kind::Person) {
            name.to_owned()
        } else {
            format!("{name} · {}", i / PHOTOS.len() + 1)
        };
        let omitted = faults.load(Ordering::Relaxed) && i % 11 == 7;
        let reference = (!omitted).then(|| {
            let mut reference = image(if let Some(index) = person {
                PORTRAIT_BASE + index as u8
            } else if faults.load(Ordering::Relaxed) && i % 17 == 9 {
                255
            } else {
                slot as u8
            });
            reference.face = kind == Kind::Person;
            reference
        });
        let taken = if collection == Collection::Videos {
            (i < 155).then_some(BASE - (i as i64 / 12) * 2_678_400)
        } else {
            Some(BASE - (i as i64 / 6) * 86_400)
        };
        items.push(Item {
            space,
            id,
            title,
            kind,
            time: taken,
            captured: taken,
            geo: if kind.media() && person.is_none() {
                location(slot)
            } else {
                None
            },
            count: match kind {
                Kind::Album if space == Space::Received => Some(256),
                Kind::Person => Some(1),
                Kind::Subject => Some(27 - id % 6),
                _ => (!kind.media()).then_some((i % 64 + 9) as u64),
            },
            owner: (space == Space::Received && kind == Kind::Album).then(|| "Demo account".into()),
            size: kind.media().then_some(414_890 + i as u64 * 13),
            dimensions: kind.media().then_some(if kind == Kind::Video {
                (1280, 720)
            } else if person.is_some() {
                (256, 256)
            } else {
                match slot {
                    4 => (332, 442),
                    12 | 17 => (354, 198),
                    6..18 => (354, 354),
                    _ => (590, 442),
                }
            }),
            image: reference,
            duration_ms: (kind == Kind::Video).then_some(7_000),
            video_codec: (kind == Kind::Video).then(|| "H.264".into()),
            camera: None,
            exposure: None,
        });
    }
    Page {
        items,
        next: (end < count).then_some(end),
        total: Some(count),
    }
}

#[cfg(test)]
#[test]
fn demo_people_have_distinct_portraits_and_matching_items() {
    let faults = AtomicBool::new(false);
    let list = page(Space::Personal, Collection::People, 0, &faults);
    assert_eq!(list.items.len(), FACE_PHOTOS.len());
    let mut previous: Vec<&[u8]> = Vec::new();
    for person in list.items {
        let face = person.image.unwrap();
        assert!(face.face);
        let reference = face.demo.unwrap();
        let bytes = image_bytes(reference).unwrap();
        assert!(!previous.contains(&bytes));
        previous.push(bytes);
        let related = page(Space::Personal, Collection::Person(person.id), 0, &faults);
        assert_eq!(related.items.len(), 1);
        assert_eq!(related.items[0].kind, Kind::Photo);
        assert_eq!(
            related.items[0].image.as_ref().unwrap().demo,
            Some(reference)
        );
    }
    assert!(image_bytes(255).is_none());
}

#[cfg(test)]
#[test]
fn demo_video_metadata_matches_the_reused_coast_clip() {
    let list = page(
        Space::Personal,
        Collection::Videos,
        0,
        &AtomicBool::new(false),
    );
    let clip = &list.items[0];
    assert_eq!(clip.title, "Atlantic coast");
    assert_eq!(clip.kind, Kind::Video);
    assert_eq!(clip.dimensions, Some((1280, 720)));
    assert_eq!(clip.duration_ms, Some(7_000));
    assert_eq!(clip.image.as_ref().and_then(|image| image.demo), Some(1));
}

#[cfg(test)]
#[test]
fn demo_leading_rows_are_distinct_and_places_follow_the_photo() {
    let faults = AtomicBool::new(false);
    let read = |space, collection| page(space, collection, 0, &faults).items;
    let unique = |items: &[Item]| {
        items
            .iter()
            .map(|item| item.image.as_ref().unwrap().demo.unwrap())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };
    let mut covers = Vec::new();
    for space in [Space::Personal, Space::Received] {
        covers.extend(read(space, Collection::Albums).into_iter().take(9));
    }
    assert_eq!(unique(&covers), PHOTOS.len());
    let timeline = read(Space::Personal, Collection::Timeline);
    assert_eq!(unique(&timeline[..18]), PHOTOS.len());
    assert_eq!(
        timeline[3].geo.as_ref().unwrap().city.as_deref(),
        Some("Paris")
    );
    assert_eq!(
        timeline[10].geo.as_ref().unwrap().country.as_deref(),
        Some("Portugal")
    );
    let memories = crate::explore::demo_at(chrono::Local::now().date_naive(), Space::Personal);
    for (memory, photo) in memories.iter().zip(timeline) {
        assert_eq!(
            memory.geo.as_ref().unwrap().project(),
            photo.geo.as_ref().unwrap().project()
        );
    }
}

#[cfg(test)]
#[test]
fn demo_country_drill_down_contains_only_matching_city_photos() {
    let faults = AtomicBool::new(false);
    let read = |collection| page(Space::Personal, collection, 0, &faults).items;
    let mut total = 0;
    for country in read(Collection::Places) {
        let cities = read(Collection::PlaceCountry(country.id));
        assert!(!cities.is_empty());
        for city in cities {
            let photos = read(Collection::Place(city.id));
            assert_eq!(city.count, Some(photos.len() as u64));
            for photo in photos {
                let geo = photo.geo.unwrap();
                assert_eq!(geo.geocoding_id, Some(city.id));
                assert_eq!(geo.label.as_ref(), Some(&city.title));
                assert_eq!(geo.country.as_ref(), Some(&country.title));
                total += 1;
            }
        }
    }
    assert_eq!(total, PHOTOS.len());
}
