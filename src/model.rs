use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Space {
    #[default]
    Personal,
    Shared,
    Received,
}
impl Space {
    pub const ALL: [Self; 3] = [Self::Personal, Self::Shared, Self::Received];

    pub fn prefix(self) -> &'static str {
        match self {
            Self::Personal | Self::Received => "SYNO.Foto",
            Self::Shared => "SYNO.FotoTeam",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Collection {
    Home,
    Timeline,
    Albums,
    OwnAlbums,
    ReceivedAlbums,
    People,
    Subjects,
    Places,
    Folders(Option<u64>),
    Favorites,
    Videos,
    Album(u64),
    Person(u64),
    Subject(u64),
    Place(u64),
    PlaceCountry(u64),
    PlaceRegion(u64, u64),
    FolderItems(u64),
}

impl Collection {
    pub fn sortable(self) -> bool {
        matches!(
            self,
            Self::Timeline
                | Self::Albums
                | Self::OwnAlbums
                | Self::ReceivedAlbums
                | Self::Favorites
                | Self::Videos
                | Self::Album(_)
                | Self::Person(_)
                | Self::Subject(_)
                | Self::Place(_)
                | Self::FolderItems(_)
        )
    }

    pub fn default_sort(self) -> SortOrder {
        match self {
            Self::Album(_) => SortOrder::Oldest,
            Self::FolderItems(_) => SortOrder::NameAsc,
            _ => SortOrder::Newest,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum SortOrder {
    Oldest,
    Newest,
    NameAsc,
    NameDesc,
}

impl SortOrder {
    pub const ALL: [Self; 4] = [Self::Oldest, Self::Newest, Self::NameAsc, Self::NameDesc];

    pub fn by_date(self) -> bool {
        matches!(self, Self::Oldest | Self::Newest)
    }

    pub fn direction(self) -> &'static str {
        if self == Self::Oldest {
            "asc"
        } else {
            "desc"
        }
    }

    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Oldest => language.say(
                "Date taken · Oldest first",
                "Datum zajema · Najstarejše najprej",
            ),
            Self::Newest => language.say(
                "Date taken · Newest first",
                "Datum zajema · Najnovejše najprej",
            ),
            Self::NameAsc => language.say("Filename · A to Z", "Ime datoteke · A–Ž"),
            Self::NameDesc => language.say("Filename · Z to A", "Ime datoteke · Ž–A"),
        }
    }

    pub fn arrange(self, items: Vec<Item>) -> Vec<Item> {
        let mut keyed: Vec<_> = items
            .into_iter()
            .map(|item| (item.title.to_lowercase(), item))
            .collect();
        keyed.sort_unstable_by(|(a, left), (b, right)| {
            let name = || natural_cmp(a.as_bytes(), b.as_bytes());
            let date = |descending| match (left.time, right.time) {
                (Some(a), Some(b)) if descending => b.cmp(&a),
                (Some(a), Some(b)) => a.cmp(&b),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            };
            (match self {
                Self::Oldest => date(false).then_with(name),
                Self::Newest => date(true).then_with(name),
                Self::NameAsc => name(),
                Self::NameDesc => name().reverse(),
            })
            .then_with(|| (left.kind as u8, left.id).cmp(&(right.kind as u8, right.id)))
        });
        keyed.into_iter().map(|(_, item)| item).collect()
    }
}

pub(crate) fn natural_cmp(mut left: &[u8], mut right: &[u8]) -> Ordering {
    while let (Some(a), Some(b)) = (left.first(), right.first()) {
        if a.is_ascii_digit() && b.is_ascii_digit() {
            let digits = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
            let (length_a, length_b) = (digits(left), digits(right));
            let (a, b) = (&left[..length_a], &right[..length_b]);
            let first_nonzero = |s: &[u8]| s.iter().position(|&n| n != b'0').unwrap_or(s.len());
            let (a, b) = (&a[first_nonzero(a)..], &b[first_nonzero(b)..]);
            let order = a.len().cmp(&b.len()).then_with(|| a.cmp(b));
            if order != Ordering::Equal {
                return order;
            }
            left = &left[length_a..];
            right = &right[length_b..];
        } else {
            let order = a.cmp(b);
            if order != Ordering::Equal {
                return order;
            }
            left = &left[1..];
            right = &right[1..];
        }
    }
    left.len().cmp(&right.len())
}

#[derive(Clone, Eq, Hash, PartialEq)]
pub struct Share {
    pub(crate) album: u64,
    pub(crate) code: Option<String>,
}
impl Drop for Share {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.code.zeroize();
    }
}
impl std::fmt::Debug for Share {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[share authorization]")
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum Kind {
    Photo,
    Video,
    Live,
    Album,
    Person,
    Subject,
    Place,
    PlaceCountry,
    PlaceRegion,
    Folder,
    FolderPhotos,
}
impl Kind {
    pub fn media(self) -> bool {
        matches!(self, Self::Photo | Self::Video | Self::Live)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CollectionPosition {
    pub current: usize,
    pub total: Option<usize>,
}

impl CollectionPosition {
    pub fn format(self, language: Language) -> String {
        match self.total {
            Some(total) => {
                let current = crate::localize::number(language, self.current as u64);
                let total = crate::localize::number(language, total as u64);
                format!("{current} {} {total}", language.say("of", "od"))
            }
            None => format!(
                "{} {}",
                self.current,
                language.say("· total unknown", "· skupno število ni znano")
            ),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Item {
    pub space: Space,
    pub id: u64,
    pub title: String,
    pub kind: Kind,
    pub time: Option<i64>,
    pub captured: Option<i64>,
    pub geo: Option<crate::explore::Location>,
    pub size: Option<u64>,
    pub dimensions: Option<(u32, u32)>,
    pub count: Option<u64>,
    pub owner: Option<String>,
    pub image: Option<ImageRef>,
    pub duration_ms: Option<u64>,
    pub video_codec: Option<String>,
    pub camera: Option<String>,
    pub exposure: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct ImageRef {
    pub space: Space,
    pub id: u64,
    pub cache_key: String,
    pub face: bool,
    pub demo: Option<u8>,
    pub cover: Option<Collection>,
    pub original_id: u64,
    #[serde(skip)]
    pub share: Option<Arc<Share>>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Quality {
    Card,
    Medium,
    Preview,
    Full,
}
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ImageKey(pub ImageRef, pub Quality);

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum PhotoQuality {
    #[default]
    Auto,
    Fast,
    High,
    Original,
}
impl PhotoQuality {
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Fast,
            Self::Fast => Self::High,
            Self::High => Self::Original,
            Self::Original => Self::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Language {
    #[default]
    #[serde(alias = "ZhCn", alias = "Ja")]
    En,
    Sl,
    De,
    Fr,
    It,
    Es,
    Pt,
    Nl,
    Pl,
    Cs,
    Hr,
    Hu,
    Ru,
}
impl Language {
    pub const ALL: [Self; 13] = [
        Self::En,
        Self::Sl,
        Self::De,
        Self::Fr,
        Self::It,
        Self::Es,
        Self::Pt,
        Self::Nl,
        Self::Pl,
        Self::Cs,
        Self::Hr,
        Self::Hu,
        Self::Ru,
    ];

    pub fn code(self) -> &'static str {
        [
            "en", "sl", "de", "fr", "it", "es", "pt", "nl", "pl", "cs", "hr", "hu", "ru",
        ][self as usize]
    }

    pub fn name(self) -> &'static str {
        [
            "English",
            "Slovenščina",
            "Deutsch",
            "Français",
            "Italiano",
            "Español",
            "Português",
            "Nederlands",
            "Polski",
            "Čeština",
            "Hrvatski",
            "Magyar",
            "Русский",
        ][self as usize]
    }

    pub fn say(self, en: &'static str, sl: &'static str) -> &'static str {
        match self {
            Self::En => en,
            Self::Sl => sl,
            other => crate::localize::translated(other, en),
        }
    }

    pub fn capture_date(self, date: chrono::NaiveDate) -> String {
        use chrono::Datelike;
        match self {
            Self::En => date.format("%B %-d, %Y").to_string(),
            Self::Sl => {
                let months = [
                    "januar",
                    "februar",
                    "marec",
                    "april",
                    "maj",
                    "junij",
                    "julij",
                    "avgust",
                    "september",
                    "oktober",
                    "november",
                    "december",
                ];
                format!(
                    "{}. {} {}",
                    date.day(),
                    months[date.month0() as usize],
                    date.year()
                )
            }
            other => crate::localize::date(other, date),
        }
    }

    pub fn photographs(self, count: u64) -> String {
        crate::localize::photographs(self, count)
    }

    pub fn date(self, time: Option<i64>, day: bool) -> String {
        let Some(date) = time.and_then(|t| chrono::DateTime::from_timestamp(t, 0)) else {
            return String::new();
        };
        match (self, day) {
            (Self::En, true) => date.format("%b %-d, %Y").to_string(),
            (Self::En, false) => date.format("%B %Y").to_string(),
            (Self::Sl, true) => date.format("%-d. %-m. %Y").to_string(),
            (Self::Sl, false) => {
                use chrono::Datelike;
                let months = [
                    "januar",
                    "februar",
                    "marec",
                    "april",
                    "maj",
                    "junij",
                    "julij",
                    "avgust",
                    "september",
                    "oktober",
                    "november",
                    "december",
                ];
                format!("{} {}", months[date.month0() as usize], date.year())
            }
            (other, true) => crate::localize::date(other, date.date_naive()),
            (other, false) => crate::localize::month(other, date.date_naive()),
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Transition {
    Cut,
    #[default]
    Crossfade,
    Slide,
    Zoom,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum SidebarMode {
    #[default]
    Auto,
    Expanded,
    Compact,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DisplayResolution {
    #[default]
    Auto,
    FullHd,
    Native4k,
}

impl DisplayResolution {
    pub fn label(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Auto, Language::Sl) => "Samodejno",
            (Self::Auto, _) => "Auto",
            (Self::FullHd, _) => "1080p",
            (Self::Native4k, _) => "Native 4K",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum SidebarSpeed {
    Instant,
    #[default]
    Fast,
    Normal,
}

impl SidebarSpeed {
    pub const ALL: [Self; 3] = [Self::Instant, Self::Fast, Self::Normal];
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Instant => language.say("Instant", "Takoj"),
            Self::Fast => language.say("Fast", "Hitro"),
            Self::Normal => language.say("Normal", "Običajno"),
        }
    }
}

impl SidebarMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Expanded, Self::Compact];
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Auto => language.say("Auto expand", "Samodejno razširi"),
            Self::Expanded => language.say("Always expanded", "Vedno razširjeno"),
            Self::Compact => language.say("Compact", "Strnjeno"),
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum CaptionVisibility {
    #[default]
    Always,
    Auto,
    Hidden,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
pub struct PhotoCaption {
    pub enabled: bool,
    pub date: bool,
    pub time: bool,
    pub location: bool,
    pub counter: bool,
    pub slideshow: bool,
    pub visibility: CaptionVisibility,
}
impl Default for PhotoCaption {
    fn default() -> Self {
        Self {
            enabled: true,
            date: true,
            time: false,
            location: true,
            counter: true,
            slideshow: false,
            visibility: CaptionVisibility::Always,
        }
    }
}
#[cfg(test)]
#[test]
fn persists_caption_preferences_and_formats_local_dates() {
    let c = PhotoCaption::default();
    assert!(c.visible(false, false));
    assert!(!c.visible(true, true));
    let settings = Settings {
        photo_caption: PhotoCaption {
            slideshow: true,
            visibility: CaptionVisibility::Auto,
            ..c
        },
        ..Settings::default()
    };
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert!(restored.photo_caption.visible(true, true));
    assert!(!restored.photo_caption.visible(true, false));
    let may = chrono::NaiveDate::from_ymd_opt(2024, 5, 4).unwrap();
    assert_eq!(Language::En.capture_date(may), "May 4, 2024");
    assert_eq!(Language::Sl.capture_date(may), "4. maj 2024");
    assert_eq!(Language::Sl.photographs(102), "102 fotografiji");
}
impl PhotoCaption {
    pub fn visible(self, slideshow: bool, controls: bool) -> bool {
        self.enabled
            && (!slideshow || self.slideshow)
            && match self.visibility {
                CaptionVisibility::Always => true,
                CaptionVisibility::Auto => controls,
                CaptionVisibility::Hidden => false,
            }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub schema_version: u32,
    pub server: String,
    pub username: String,
    pub remember: bool,
    pub forget_pending: bool,
    #[cfg(feature = "b7-unlock-dev")]
    pub encrypted_vault_expected: bool,
    pub trust_device: bool,
    pub space: Space,
    pub language: Language,
    pub columns: usize,
    pub interval: u64,
    pub transition: Transition,
    pub random: bool,
    pub repeat: bool,
    pub fill: bool,
    pub metadata: bool,
    pub photo_caption: PhotoCaption,
    pub prefetch: bool,
    pub fps: bool,
    pub video_performance: bool,
    pub local_only: bool,
    pub online_maps: bool,
    pub detailed_diagnostics: bool,
    pub place_grouping: crate::explore::PlaceGrouping,
    pub frame_idle_minutes: u64,
    pub photo_quality: PhotoQuality,
    pub display_resolution: DisplayResolution,
    pub texture_mib: usize,
    pub reduced_motion: bool,
    pub appearance: crate::appearance::Appearance,
    pub show_filenames: bool,
    pub show_capture_dates: bool,
    pub show_video_duration: bool,
    pub show_media_types: bool,
    pub sort_preferences: BTreeMap<String, SortOrder>,
    pub video_orientations: BTreeMap<String, u8>,
    pub sidebar: SidebarMode,
    pub sidebar_speed: SidebarSpeed,
    pub memories_home: bool,
    pub memories_enabled: bool,
    pub map_camera: Option<crate::explore::Camera>,
    pub map_scope: Option<Space>,
    pub memories_shared: bool,
    pub memories_videos: bool,
    pub hidden_memory_years: Vec<i32>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: Self::SCHEMA,
            server: String::new(),
            username: String::new(),
            remember: true,
            forget_pending: false,
            #[cfg(feature = "b7-unlock-dev")]
            encrypted_vault_expected: false,
            trust_device: true,
            space: Space::Personal,
            language: Language::En,
            columns: 5,
            interval: 5,
            transition: Transition::Crossfade,
            random: false,
            repeat: true,
            fill: false,
            metadata: false,
            photo_caption: PhotoCaption::default(),
            prefetch: true,
            fps: false,
            video_performance: false,
            local_only: false,
            online_maps: true,
            detailed_diagnostics: false,
            place_grouping: crate::explore::PlaceGrouping::default(),
            frame_idle_minutes: 0,
            photo_quality: PhotoQuality::Auto,
            display_resolution: DisplayResolution::Auto,
            texture_mib: 56,
            reduced_motion: false,
            appearance: crate::appearance::Appearance::default(),
            show_filenames: false,
            show_capture_dates: false,
            show_video_duration: true,
            show_media_types: true,
            sort_preferences: BTreeMap::new(),
            video_orientations: BTreeMap::new(),
            sidebar: SidebarMode::Expanded,
            sidebar_speed: SidebarSpeed::Fast,
            memories_home: true,
            memories_enabled: true,
            map_camera: None,
            map_scope: None,
            memories_shared: false,
            memories_videos: true,
            hidden_memory_years: Vec::new(),
        }
    }
}
impl Settings {
    pub const SCHEMA: u32 = 12;
    pub fn validate(&mut self) {
        self.schema_version = self.schema_version.max(Self::SCHEMA);
        self.appearance.validate();
        self.columns = self.columns.clamp(4, 6);
        self.interval = self.interval.clamp(3, 60);
        self.texture_mib = self.texture_mib.clamp(36, 96);
        self.frame_idle_minutes = self.frame_idle_minutes.min(120);
        self.hidden_memory_years.truncate(128);
        self.sort_preferences
            .retain(|key, _| key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()));
        while self.sort_preferences.len() > 96 {
            self.sort_preferences.pop_first();
        }
        self.video_orientations.retain(|key, turns| {
            key.len() == 64
                && key.bytes().all(|byte| byte.is_ascii_hexdigit())
                && (1..=3).contains(turns)
        });
        while self.video_orientations.len() > 256 {
            self.video_orientations.pop_first();
        }
    }
}

pub struct Slideshow {
    pub paused: bool,
    pub frame: bool,
    pub next: Option<Instant>,
    interval: Duration,
}
impl Slideshow {
    pub fn new(now: Instant, interval: u64, frame: bool) -> Self {
        Self {
            paused: false,
            frame,
            next: None,
            interval: Duration::from_secs(interval),
        }
        .reset(now)
    }
    pub fn reset(mut self, now: Instant) -> Self {
        self.arm(now);
        self
    }
    pub fn arm(&mut self, now: Instant) {
        self.next = (!self.paused).then_some(now + self.interval);
    }
    pub fn toggle(&mut self, now: Instant) {
        self.paused = !self.paused;
        self.arm(now);
    }
    pub fn due(&self, now: Instant) -> bool {
        self.next.is_some_and(|next| now >= next)
    }
}
