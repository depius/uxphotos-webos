use crate::{
    appearance::{Glass, Theme},
    geometry::Rect,
    model::{
        Collection, DisplayResolution, ImageKey, ImageRef, Item, Kind, Language, PhotoQuality,
        Quality, Settings, SidebarMode, SidebarSpeed, Slideshow, SortOrder, Space, Transition,
    },
    paint::{Painter, Photo},
    sdl::{self, Event, Key},
    synology::{Error, Page},
    work::{PageQuery, Reply, Request, Source, Work},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

pub const NAV: [&str; 15] = [
    "Home",
    "Timeline",
    "Albums",
    "People",
    "Folders",
    "Favorites",
    "Videos",
    "Slideshow",
    "Settings",
    "Shared Space",
    "Shared With Me",
    "Map",
    "Memories",
    "Places",
    "About",
];
const NAV_SL: [&str; 15] = [
    "Domov",
    "Časovnica",
    "Albumi",
    "Osebe",
    "Mape",
    "Priljubljeno",
    "Videi",
    "Diaprojekcija",
    "Nastavitve",
    "Skupni prostor",
    "Deljeno z menoj",
    "Zemljevid",
    "Spomini",
    "Kraji",
    "O aplikaciji",
];
pub const SHARED_NAV: usize = 9;
pub const RECEIVED_NAV: usize = 10;
pub const MAP_NAV: usize = 11;
pub const MEMORIES_NAV: usize = 12;
pub const PLACES_NAV: usize = 13;
pub const ABOUT_NAV: usize = 14;
const SIDEBAR_ORDER: [usize; 14] = [
    0,
    1,
    2,
    3,
    PLACES_NAV,
    4,
    5,
    6,
    MAP_NAV,
    MEMORIES_NAV,
    SHARED_NAV,
    RECEIVED_NAV,
    8,
    ABOUT_NAV,
];
const MAX_ITEMS: usize = 840;
const FRAME_IDLE: Duration = Duration::from_secs(3);

pub fn nav_name(language: Language, nav: usize) -> &'static str {
    if nav == ABOUT_NAV {
        language.say("About", "O aplikaciji")
    } else {
        language.say(NAV[nav], NAV_SL[nav])
    }
}

fn collection(nav: usize) -> Collection {
    match nav {
        0 => Collection::Home,
        1 => Collection::Timeline,
        2 => Collection::Albums,
        3 => Collection::People,
        PLACES_NAV => Collection::Places,
        4 => Collection::Folders(None),
        5 => Collection::Favorites,
        6 => Collection::Videos,
        7 => Collection::Timeline,
        _ => Collection::Home,
    }
}

fn scope_home(space: Space) -> usize {
    match space {
        Space::Personal => 0,
        Space::Shared => 1,
        Space::Received => 2,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Welcome,
    Connect,
    Library,
    Settings,
    About,
    Language,
    Appearance,
    GalleryAppearance,
    PhotoInformation,
    SidebarAppearance,
    Diagnostics,
    Pattern,
    Map,
    Memories,
    Pair,
}

#[derive(Debug, PartialEq, Eq)]
enum StartupRoute {
    Welcome,
    Connect,
    Restore,
}

impl StartupRoute {
    fn for_settings(settings: &Settings, can_restore: bool) -> Self {
        if settings.forget_pending || settings.server.is_empty() {
            Self::Welcome
        } else if settings.remember && can_restore {
            Self::Restore
        } else {
            Self::Connect
        }
    }
}

struct PendingIdentity {
    server: String,
    user: String,
    map_camera: Option<crate::explore::Camera>,
    map_scope: Option<Space>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsSection {
    #[default]
    General,
    Appearance,
    Gallery,
    Photo,
    Slideshow,
    Video,
    Sidebar,
    Connection,
    Privacy,
    Diagnostics,
}

impl SettingsSection {
    pub const ALL: [Self; 10] = [
        Self::General,
        Self::Appearance,
        Self::Gallery,
        Self::Photo,
        Self::Slideshow,
        Self::Video,
        Self::Sidebar,
        Self::Connection,
        Self::Privacy,
        Self::Diagnostics,
    ];

    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::General => language.say("General", "Splošno"),
            Self::Appearance => language.say("Appearance", "Videz"),
            Self::Gallery => language.say("Gallery", "Galerija"),
            Self::Photo => language.say("Photo viewer", "Pregledovalnik fotografij"),
            Self::Slideshow => language.say("Slideshow", "Diaprojekcija"),
            Self::Video => language.say("Video playback", "Predvajanje videa"),
            Self::Sidebar => language.say("Sidebar", "Stranska vrstica"),
            Self::Connection => language.say("Connection", "Povezava"),
            Self::Privacy => language.say("Privacy & Security", "Zasebnost in varnost"),
            Self::Diagnostics => language.say("Diagnostics", "Diagnostika"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PrivacyDialog {
    Information,
    LocalOnly,
    ClearCache,
    ClearLogs,
}

pub struct CertificateDialog {
    pub address: String,
    pub certificate: crate::nas_tls::Certificate,
    pub verifying: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Host,
    Protocol,
    Port,
    User,
    Password,
    Code,
    Search,
    #[cfg(feature = "b7-unlock-dev")]
    VaultNew,
    #[cfg(feature = "b7-unlock-dev")]
    VaultConfirm,
    #[cfg(feature = "b7-unlock-dev")]
    VaultUnlock,
    #[cfg(feature = "b7-unlock-dev")]
    VaultLegacy,
}
impl Field {
    pub(crate) fn is_vault_pin(self) -> bool {
        #[cfg(feature = "b7-unlock-dev")]
        return matches!(
            self,
            Self::VaultNew | Self::VaultConfirm | Self::VaultUnlock
        );
        #[cfg(not(feature = "b7-unlock-dev"))]
        false
    }
    fn is_vault(self) -> bool {
        #[cfg(feature = "b7-unlock-dev")]
        return matches!(
            self,
            Self::VaultNew | Self::VaultConfirm | Self::VaultUnlock | Self::VaultLegacy
        );
        #[cfg(not(feature = "b7-unlock-dev"))]
        false
    }
}

#[cfg(feature = "b7-unlock-dev")]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum VaultUi {
    Off,
    Checking,
    Available,
    Locked,
    Converting,
    Working,
    Unavailable,
    Open,
}
#[cfg(feature = "b7-unlock-dev")]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum VaultOperation {
    CreatePin,
    OpenPin,
    ReadLegacy,
    ConvertLegacy,
}
#[cfg(feature = "b7-unlock-dev")]
enum VaultResult {
    Checked(Option<PathBuf>, crate::encrypted_vault::Status),
    Legacy(std::io::Result<Arc<crate::encrypted_vault::Vault>>),
    Opened(
        std::io::Result<(Arc<crate::session::Store>, bool)>,
        VaultOperation,
    ),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Configure,
    #[cfg(feature = "b7-unlock-dev")]
    Vault,
    InspectCertificate,
    ViewCertificate,
    ConfirmCertificate,
    RetrySession,
    RetryForget,
    TemporarySignIn,
    OpenConnectionSettings,
    LocalOnly,
    OnlineMaps,
    PrivacyInformation,
    DetailedDiagnostics,
    ClearCache,
    ClearLogs,
    ConfirmPrivacy,
    Demo,
    Field(Field),
    Test,
    Login,
    Remember,
    SaveCertificate,
    TrustDevice,
    Cancel,
    Nav(usize),
    HomeNav(usize),
    Card(usize),
    SharedTab(usize),
    PlaceGrouping(crate::explore::PlaceGrouping),
    Slide,
    Frame,
    Search,
    Sort,
    SortChoice(Option<SortOrder>),
    AlbumFilter(Collection),
    Appearance,
    Theme(Theme),
    Glass(Glass),
    AppearanceTime(bool, i16),
    Background(crate::appearance::Background),
    GlassLevel(bool, i16),
    GalleryAppearance,
    GalleryOption(usize),
    PhotoInformation,
    PhotoOption(usize),
    SidebarAppearance,
    SidebarMode(SidebarMode),
    SidebarSpeed(SidebarSpeed),
    DisplayResolution,
    More,
    Retry,
    Back,
    Setting(usize),
    SettingsSection(SettingsSection),
    Support,
    ReducedMotion,
    ChooseLanguage(Language),
    Diagnostic,
    VideoPerformance,
    HealthCheck,
    Pattern,
    Logout,
    SidebarLogout,
    ConfirmSignOut,
    JumpYear,
    GalleryYear(i32),
    GalleryYearScroll(i32),
    JumpMonth,
    Keyboard(usize),
    Previous,
    Next,
    Toggle,
    Fit,
    Zoom,
    Rotate,
    VideoRotate(i8),
    Info,
    CloseViewer,
    MapCanvas,
    AlbumMap,
    MapPanel(crate::explore::MapPanel),
    MapAlbum(Option<(Space, u64)>),
    MapAlbumPage(i32),
    MapDate(crate::explore::MapDate),
    MapDatePage(i32),
    MapRangeStep(usize, usize, i32),
    MapRangeApply,
    MapRoute,
    MapReset,
    MapFit,
    MapCluster(usize),
    MapScope,
    MapZoom(i32),
    MapOpen(bool),
    Memory(i32, bool),
    FeaturedMemory(i32, bool),
    HideMemory(i32),
    DiscoveryRefresh,
    MemoryOption(usize),
    MemoryPage(i32),
    PhoneSignIn,
    PhoneRegenerate,
    ManualSignIn,
}

#[derive(Clone, Copy)]
pub struct Hit {
    pub action: Action,
    pub rect: Rect,
}

pub struct Shelf {
    pub id: Collection,
    pub title: String,
    pub items: Vec<Item>,
    pub offset: usize,
    pub next: Option<usize>,
    pub total: Option<usize>,
    pub loading: bool,
    pub error: Option<Error>,
    pub focus: usize,
    pub top: usize,
    pub selected: Action,
    pub sort: SortOrder,
    pending_selection: Option<(Space, Kind, u64)>,
    pending_column: Option<usize>,
    column_anchor: Option<usize>,
    scope_override: Option<Space>,
    year_plan: Option<crate::library_index::Years>,
    year_requested: Option<Instant>,
    indexed_years: Option<crate::library_index::Filter>,
    preceding: Option<usize>,
    year_start: usize,
    year_capacity: usize,
    year_synced: Option<i32>,
    year_pointer: bool,
    year_arrow: Option<(i32, Instant)>,
}
impl Shelf {
    fn new(id: Collection, title: String) -> Self {
        Self {
            id,
            title,
            items: Vec::new(),
            offset: 0,
            next: Some(0),
            total: None,
            loading: false,
            error: None,
            focus: 0,
            top: 0,
            selected: Action::Slide,
            sort: id.default_sort(),
            pending_selection: None,
            pending_column: None,
            column_anchor: None,
            scope_override: None,
            year_plan: None,
            year_requested: None,
            indexed_years: None,
            preceding: None,
            year_start: 0,
            year_capacity: 1,
            year_synced: None,
            year_pointer: false,
            year_arrow: None,
        }
    }
    fn add(&mut self, mut page: Page) {
        self.next = page.next;
        self.total = page.total.or(self.total);
        let identity = |item: &Item| (item.space, item.kind, item.id);
        let mut existing: HashSet<_> = self.items.iter().map(identity).collect();
        page.items.retain(|item| existing.insert(identity(item)));
        crate::runtime::log(
            "pagination",
            &format!(
                "Appended {} items. More={}",
                page.items.len(),
                self.next.is_some()
            ),
        );
        self.items.append(&mut page.items);
        if self.next.is_none() {
            self.total = Some(self.offset + self.items.len());
        }
        self.loading = false;
        self.error = None;
    }

    fn trim_before(&mut self, remove: usize) {
        self.items.drain(..remove);
        self.offset += remove;
        self.focus -= remove;
        self.top = self.top.saturating_sub(remove);
        if let Action::Card(index) = self.selected {
            self.selected = Action::Card(index.saturating_sub(remove));
        }
    }

    fn prepend(&mut self, offset: usize, mut page: Page) -> usize {
        let identity = |item: &Item| (item.space, item.kind, item.id);
        let mut existing: HashSet<_> = self.items.iter().map(identity).collect();
        page.items.retain(|item| existing.insert(identity(item)));
        let added = page.items.len();
        page.items.append(&mut self.items);
        self.items = page.items;
        self.offset = offset;
        self.top += added;
        self.focus += added;
        if let Action::Card(index) = self.selected {
            self.selected = Action::Card(index + added);
        }
        if self.items.len() > MAX_ITEMS && self.focus < MAX_ITEMS / 2 {
            self.items.truncate(MAX_ITEMS);
            self.next = Some(self.offset + self.items.len());
        }
        self.loading = false;
        self.error = None;
        added
    }
}

pub struct Setup {
    pub host: String,
    pub https: bool,
    pub port: String,
    pub user: String,
    pub password: Zeroizing<String>,
    pub otp: Zeroizing<String>,
    pub needs_otp: bool,
    pub trust_device: bool,
    pub busy: bool,
    pub tested: bool,
    confirm_http: bool,
    pub certificate_issue: Option<crate::nas_tls::Issue>,
    sign_in_after_trust: bool,
    pub remember: bool,
    remember_prompt: Option<(String, String)>,
    remember_consent: Option<(String, String)>,
    pub save_certificate: bool,
    pub temporary_certificate: bool,
    pub restoring: bool,
}
impl Setup {
    fn from_settings(settings: &Settings) -> Self {
        let url = crate::synology::server(&settings.server).ok();
        let host = url
            .as_ref()
            .and_then(|url| url.host_str())
            .unwrap_or("")
            .to_owned();
        let https = url.as_ref().is_none_or(|url| url.scheme() == "https");
        let port = url
            .as_ref()
            .and_then(|url| url.port_or_known_default())
            .unwrap_or(if https { 5001 } else { 5000 })
            .to_string();
        Self {
            host,
            https,
            port,
            user: settings.username.clone(),
            password: Zeroizing::default(),
            otp: Zeroizing::default(),
            needs_otp: false,
            trust_device: false,
            busy: false,
            tested: false,
            confirm_http: false,
            certificate_issue: None,
            sign_in_after_trust: false,
            remember: false,
            remember_prompt: None,
            remember_consent: None,
            save_certificate: false,
            temporary_certificate: false,
            restoring: false,
        }
    }

    pub fn address(&self) -> Result<String, Error> {
        let port = self
            .port
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or(Error::Address)?;
        let host = self.host.trim();
        if host.is_empty() || host.contains(['/', '?', '#', '@', '\\']) {
            return Err(Error::Address);
        }
        let host = if host.parse::<std::net::Ipv6Addr>().is_ok() {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let value = format!(
            "{}://{host}:{port}/",
            if self.https { "https" } else { "http" }
        );
        crate::synology::server(&value).map(|url| url.to_string())
    }

    fn consent_scope(&self) -> Option<(String, String)> {
        if self.user.trim().is_empty() {
            return None;
        }
        Some((self.address().ok()?, self.user.clone()))
    }

    pub fn can_request_remember(&self) -> bool {
        !self.busy && self.consent_scope().is_some()
    }

    pub fn remember_prompt(&self) -> bool {
        self.remember_prompt.is_some() && self.remember_prompt == self.consent_scope()
    }

    fn consent_remember(&mut self) {
        let scope = self.consent_scope();
        if self.remember_prompt() {
            self.remember_consent = self.remember_prompt.take();
            self.remember = true;
            self.confirm_http |= !self.https;
        } else {
            self.remember_prompt = scope;
        }
    }

    fn reset_identity(&mut self) {
        self.remember = false;
        self.remember_prompt = None;
        self.remember_consent = None;
        self.trust_device = false;
        self.needs_otp = false;
        self.otp = Zeroizing::default();
        self.password = Zeroizing::default();
        self.confirm_http = false;
    }

    pub fn can_review_local_certificate(&self) -> bool {
        self.https
            && self
                .address()
                .is_ok_and(|address| crate::nas_tls::can_enroll(&address))
    }

    pub fn warn_http_sign_in(&self) -> bool {
        !self.https && self.confirm_http && self.remember_consent.is_none()
    }

    fn reset_transport(&mut self) {
        self.tested = false;
        self.confirm_http = false;
        self.cancel_certificate();
        self.certificate_issue = None;
        self.temporary_certificate = false;
    }

    fn acknowledge_transport(&mut self, address: &str) -> bool {
        address.starts_with("https://") || std::mem::replace(&mut self.confirm_http, true)
    }

    fn offer_certificate(&mut self, error: Error) -> bool {
        let Error::Tls(issue) = error else {
            return false;
        };
        if !issue.can_review()
            || !self
                .address()
                .is_ok_and(|address| crate::nas_tls::can_enroll(&address))
        {
            return false;
        }
        self.certificate_issue = Some(issue);
        true
    }

    fn cancel_certificate(&mut self) {
        crate::nas_tls::cancel_review();
        self.sign_in_after_trust = false;
    }
}

const LETTERS: &str = "1234567890qwertyuiopasdfghjkl-zxcvbnmčšž";
const SYMBOLS: &str = "1234567890!@#$%^&*()[]{}<>?/\\_=+.,:;'\"~|";
pub const KEY_START: usize = 40;
pub const KEY_DONE: usize = 44;
pub const KEY_CANCEL: usize = 45;

pub struct Keyboard {
    pub field: Field,
    pub text: Zeroizing<String>,
    pub caps: bool,
    pub special: bool,
    pub visible: bool,
    pub before: Action,
}
impl Keyboard {
    pub fn value(&self) -> String {
        if self.field.is_vault() || (self.field == Field::Password && !self.visible) {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.to_string()
        }
    }
    pub fn letter(&self, i: usize) -> Option<char> {
        let c = if self.special { SYMBOLS } else { LETTERS }
            .chars()
            .nth(i)?;
        Some(if self.caps {
            c.to_uppercase().next().unwrap_or(c)
        } else {
            c
        })
    }
    pub fn append(&mut self, value: &str) {
        let cap = if self.field.is_vault_pin() {
            4
        } else if self.field == Field::Port {
            5
        } else if self.field == Field::Code {
            10
        } else {
            255
        };
        let digits_only =
            self.field.is_vault_pin() || matches!(self.field, Field::Port | Field::Code);
        for c in value
            .chars()
            .filter(|c| !c.is_control() && (!digits_only || c.is_ascii_digit()))
        {
            if self.text.len() + c.len_utf8() > cap {
                break;
            }
            self.text.push(c);
        }
    }
}

pub struct Viewer {
    pending_steps: i32,
    pub index: usize,
    pub previous: Option<ImageKey>,
    pub current: Option<ImageKey>,
    pub changed: Instant,
    requested: Instant,
    direction: i32,
    pub controls: Option<Instant>,
    mode: ViewerMode,
    pub fill: bool,
    pub zoom: f32,
    pub pan: (f32, f32),
    pub rotation: u8,
    pub info: bool,
    pub slide: Option<Slideshow>,
    seen: VecDeque<usize>,
    rng: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewerMode {
    Browse,
    Toolbar,
    Pan,
}

impl Viewer {
    pub fn showing_controls(&self, now: Instant) -> bool {
        self.controls.is_some_and(|t| now < t)
    }
    pub fn motion(&self, settings: &Settings, now: Instant) -> bool {
        self.previous.is_some()
            && !settings.reduced_motion
            && now.duration_since(self.changed) < Duration::from_millis(380)
            || self
                .slide
                .as_ref()
                .is_some_and(|s| !s.paused && settings.transition == Transition::Zoom)
    }
}

#[derive(Default)]
pub struct Metrics {
    frames: VecDeque<(f64, f64)>,
    active_intervals: VecDeque<f64>,
    last_active_present: Option<Instant>,
    pub draws: u64,
    pub idle_draws: u64,
    pub slow_frames: u64,
    pub decode_ms: f64,
    pub elapsed: f64,
    pub input_ms: f64,
    pub api_ms: f64,
    pub errors: u64,
    pub sharp_ms: u64,
}
impl Metrics {
    pub fn frame(&mut self, draw: f64, present: f64, completed: Instant, active: bool) {
        if self.frames.len() == 240 {
            self.frames.pop_front();
        }
        self.frames.push_back((draw, present));
        self.draws += 1;
        self.idle_draws += u64::from(!active);
        self.slow_frames += u64::from(draw + present > 16.667);
        if active {
            if let Some(previous) = self.last_active_present {
                let interval = completed.duration_since(previous).as_secs_f64() * 1000.0;
                if interval <= 250.0 {
                    if self.active_intervals.len() == 240 {
                        self.active_intervals.pop_front();
                    }
                    self.active_intervals.push_back(interval);
                }
            }
            self.last_active_present = Some(completed);
        } else {
            self.last_active_present = None;
        }
    }
    pub fn average(&self) -> f64 {
        self.draw_mean() + self.present_mean()
    }
    pub fn draw_mean(&self) -> f64 {
        self.frames.iter().map(|(draw, _)| draw).sum::<f64>() / self.frames.len().max(1) as f64
    }
    pub fn present_mean(&self) -> f64 {
        self.frames.iter().map(|(_, present)| present).sum::<f64>()
            / self.frames.len().max(1) as f64
    }
    pub fn active_interval(&self) -> Option<f64> {
        (!self.active_intervals.is_empty())
            .then(|| self.active_intervals.iter().sum::<f64>() / self.active_intervals.len() as f64)
    }
    pub fn p95(&self) -> f64 {
        let mut values: Vec<_> = self
            .frames
            .iter()
            .map(|(draw, present)| draw + present)
            .collect();
        values.sort_by(f64::total_cmp);
        values.get(values.len() * 95 / 100).copied().unwrap_or(0.0)
    }
}

pub struct App {
    pub settings: Settings,
    pub setup: Setup,
    pub view: View,
    pub active: usize,
    pub demo_mode: bool,
    pub space: Space,
    spaces: [bool; 3],
    scope_errors: [Option<Error>; 3],
    pub shelf: Shelf,
    pub trail: Vec<Shelf>,
    roots: HashMap<(Space, usize), Shelf>,
    pub focus: Action,
    pub hits: Vec<Hit>,
    pub keyboard: Option<Keyboard>,
    pub viewer: Option<Viewer>,
    pub video: Option<crate::video::Playback>,
    pub note: Option<(&'static str, &'static str)>,
    pub error: Option<Error>,
    pub query: String,
    pub settings_section: SettingsSection,
    pub theme: Theme,
    appearance_sample: Instant,
    pub dirty: bool,
    pub suspended: bool,
    pub fullscreen: bool,
    pub exit: bool,
    pub exit_reason: &'static str,
    pub sidebar: crate::sidebar::Sidebar,
    pub sign_out_from: Option<Action>,
    pub privacy_dialog: Option<PrivacyDialog>,
    pub certificate_dialog: Option<CertificateDialog>,
    pub local_check_pending: bool,
    pub support_open: bool,
    pub sort_open: bool,
    retry_scope: bool,
    pub metrics: Metrics,
    pub last_input: Instant,
    pub focus_since: Instant,
    pub start: Instant,
    pub load_start: Option<Instant>,
    memory_sample: Instant,
    memory_low: bool,
    memory_recovery: Option<Instant>,
    pub uhd_photo: bool,
    settings_path: PathBuf,
    #[cfg(feature = "b7-unlock-dev")]
    pub vault_ui: VaultUi,
    #[cfg(feature = "b7-unlock-dev")]
    vault_path: Option<PathBuf>,
    #[cfg(feature = "b7-unlock-dev")]
    vault_mode: Option<crate::encrypted_vault::Mode>,
    #[cfg(feature = "b7-unlock-dev")]
    vault_legacy: Option<Arc<crate::encrypted_vault::Vault>>,
    #[cfg(feature = "b7-unlock-dev")]
    vault_job: Option<std::thread::JoinHandle<VaultResult>>,
    #[cfg(feature = "b7-unlock-dev")]
    vault_new: Option<Zeroizing<String>>,
    login_store: Option<Arc<crate::session::Store>>,
    login_probe: Option<std::thread::JoinHandle<Option<Arc<crate::session::Store>>>>,
    startup_safe: bool,
    pending_identity: Option<PendingIdentity>,
    startup_untouched: bool,
    pub session_recovery: bool,
    page_retry_after: Option<Instant>,
    pub health_check: Option<Result<(), Error>>,
    pub health_pending: bool,
    pub work: Work,
    source: Option<Arc<Source>>,
    pub discovery: crate::explore::Discovery,
    places_refresh: bool,
    pub map_panel: crate::explore::MapPanel,
    pub map_album_title: String,
    pub map_place_title: String,
    pub map_date_page: usize,
    pub map_range: Option<(chrono::NaiveDate, chrono::NaiveDate)>,
    map_from_album: bool,
    map_drag: Option<(i32, i32, bool)>,
    map_saved_at: Option<Instant>,
    pub map_hover: Option<usize>,
    pub tiles: Option<crate::tiles::Tiles>,
    pub map_fitted: bool,
    virtual_shelf: Option<(View, Shelf)>,
    virtual_index: Option<crate::library_index::Filter>,
    indexed_autoplay: Option<bool>,
    index_cleanup: Option<std::thread::JoinHandle<()>>,
    pub phone: Option<crate::pairing::Session>,
    pub phone_status: crate::pairing::Status,
    pub phone_seconds: Option<u64>,
    phone_address: Option<String>,
    phone_pending: Option<PhonePending>,
    splash: Arc<Source>,
    pub frame_started: bool,
    slide_advance_pending: bool,
}
struct PhonePending {
    server: String,
    user: String,
    remember: bool,
    trust_device: bool,
    result: std::sync::mpsc::SyncSender<Result<(), Error>>,
    deadline: Instant,
}

impl App {
    #[cfg(test)]
    pub fn new(settings_path: PathBuf, fullscreen: bool) -> Self {
        Self::with_settings(settings_path, fullscreen, Settings::default())
    }

    pub fn with_settings(settings_path: PathBuf, fullscreen: bool, mut settings: Settings) -> Self {
        settings.validate();
        // The production LS2/DB8 probe starts only after SDL presents its first frame.
        #[cfg(feature = "b7-unlock-dev")]
        let use_vault = crate::encrypted_vault::USE_VAULT_AUTH;
        #[cfg(not(feature = "b7-unlock-dev"))]
        let use_vault = false;
        if use_vault {
            settings.trust_device = false;
        }
        let login_store = if crate::sdl::TV || use_vault {
            None
        } else {
            crate::session::Store::new(&settings_path)
        };
        if !cfg!(test) {
            crate::network::apply(&settings);
            crate::runtime::detailed_logging(settings.detailed_diagnostics);
        }
        #[cfg(feature = "b7-unlock-dev")]
        if use_vault && settings.encrypted_vault_expected {
            crate::nas_tls::require_encrypted();
        }
        let setup = Setup::from_settings(&settings);
        let start = Instant::now();
        let mut sidebar = crate::sidebar::Sidebar::new(start);
        sidebar.tune(settings.sidebar, false, true, start, settings.sidebar_speed);
        let theme = settings.appearance.now();
        Self {
            settings,
            setup,
            settings_path,
            #[cfg(feature = "b7-unlock-dev")]
            vault_ui: if use_vault {
                VaultUi::Checking
            } else {
                VaultUi::Off
            },
            #[cfg(feature = "b7-unlock-dev")]
            vault_path: None,
            #[cfg(feature = "b7-unlock-dev")]
            vault_mode: None,
            #[cfg(feature = "b7-unlock-dev")]
            vault_legacy: None,
            #[cfg(feature = "b7-unlock-dev")]
            vault_job: None,
            #[cfg(feature = "b7-unlock-dev")]
            vault_new: None,
            login_store,
            login_probe: None,
            startup_safe: false,
            pending_identity: None,
            startup_untouched: true,
            session_recovery: false,
            page_retry_after: None,
            health_check: None,
            health_pending: false,
            fullscreen,
            view: View::Welcome,
            active: 0,
            demo_mode: false,
            space: Space::Personal,
            spaces: [false; 3],
            scope_errors: [None; 3],
            shelf: Shelf::new(Collection::Home, String::new()),
            trail: Vec::new(),
            roots: HashMap::new(),
            focus: Action::Configure,
            hits: Vec::new(),
            keyboard: None,
            viewer: None,
            video: None,
            note: None,
            error: None,
            query: String::new(),
            settings_section: SettingsSection::General,
            theme,
            appearance_sample: start,
            dirty: true,
            suspended: false,
            exit: false,
            exit_reason: "normal",
            sidebar,
            sign_out_from: None,
            privacy_dialog: None,
            certificate_dialog: None,
            local_check_pending: false,
            support_open: false,
            sort_open: false,
            retry_scope: false,
            metrics: Metrics::default(),
            last_input: start,
            focus_since: start,
            start,
            load_start: None,
            memory_sample: start,
            memory_low: crate::sdl::TV
                && crate::runtime::available_memory().is_some_and(|kb| kb < 165 * 1024),
            memory_recovery: None,
            uhd_photo: false,
            work: Work::new(),
            source: None,
            discovery: crate::explore::Discovery::new(),
            places_refresh: false,
            map_panel: crate::explore::MapPanel::None,
            map_album_title: String::new(),
            map_place_title: String::new(),
            map_date_page: 0,
            map_range: None,
            map_from_album: false,
            map_drag: None,
            map_saved_at: None,
            map_hover: None,
            tiles: None,
            map_fitted: false,
            virtual_shelf: None,
            virtual_index: None,
            indexed_autoplay: None,
            index_cleanup: None,
            phone: None,
            phone_status: crate::pairing::Status::Disabled,
            phone_seconds: None,
            phone_address: None,
            phone_pending: None,
            splash: Arc::new(Source::Demo(AtomicBool::new(false))),
            frame_started: false,
            slide_advance_pending: false,
        }
    }

    pub fn t(&self, en: &'static str, sl: &'static str) -> &'static str {
        self.settings.language.say(en, sl)
    }
    pub fn has_account(&self) -> bool {
        self.source.is_some()
    }

    pub fn virtual_collection(&self) -> bool {
        self.virtual_shelf.is_some()
    }

    pub fn sidebar_visible(&self) -> bool {
        self.has_account()
            && matches!(
                self.view,
                View::Library | View::Settings | View::Map | View::Memories | View::About
            )
            && self.viewer.is_none()
            && self.video.is_none()
            && self.keyboard.is_none()
            && !self.sort_open
            && self.sign_out_from.is_none()
            && !self.suspended
    }

    fn leave_sidebar(&mut self) {
        self.sidebar.dismiss();
        if self.view == View::Settings {
            self.focus(Action::SettingsSection(self.settings_section));
        } else if self.view == View::About {
            self.focus(Action::Support);
        } else if self.view == View::Map {
            self.focus(Action::MapCanvas);
        } else if self.view == View::Memories {
            let first = self
                .discovery
                .years
                .last_key_value()
                .map(|(year, _)| Action::Memory(*year, false));
            self.focus(first.unwrap_or(Action::DiscoveryRefresh));
        } else if let Action::Card(index) = self.shelf.selected {
            if self.visible_index(index) && index < self.shelf.items.len() {
                self.select_card(index);
            } else {
                self.focus(Action::Search);
            }
        } else if let Some(index) =
            (self.shelf.top..self.shelf.items.len()).find(|&index| self.visible_index(index))
        {
            self.select_card(index);
        } else {
            self.focus(Action::Search);
        }
    }
    pub fn sidebar_nav(&self) -> usize {
        match self
            .virtual_shelf
            .as_ref()
            .map_or(self.view, |(view, _)| *view)
        {
            View::About => return ABOUT_NAV,
            View::Settings => return 8,
            View::Map => return MAP_NAV,
            View::Memories => return MEMORIES_NAV,
            _ => (),
        }
        match self.space {
            Space::Personal => self.active,
            Space::Shared => SHARED_NAV,
            Space::Received => RECEIVED_NAV,
        }
    }

    pub fn scope_status(&self, space: Space) -> Option<Result<(), Error>> {
        let index = space as usize;
        if let Some(error) = self.scope_errors[index] {
            Some(Err(error))
        } else {
            self.spaces[index].then_some(Ok(()))
        }
    }

    pub fn protected_login(&self) -> bool {
        self.source.as_deref().is_some_and(
            |source| matches!(source, Source::Nas(client) if client.remember_available),
        )
    }
    pub fn visible_index(&self, index: usize) -> bool {
        self.query.is_empty()
            || self.shelf.items.get(index).is_some_and(|item| {
                item.title
                    .to_lowercase()
                    .contains(&self.query.to_lowercase())
            })
    }

    pub fn collection_position(&self, index: usize) -> crate::model::CollectionPosition {
        use crate::model::CollectionPosition;
        if self.query.is_empty() {
            CollectionPosition {
                current: self.shelf.offset + index + 1,
                total: self
                    .shelf
                    .total
                    .filter(|&total| total > self.shelf.offset + index),
            }
        } else {
            let current = (0..=index).filter(|&i| self.visible_index(i)).count();
            let total = (self.shelf.offset == 0 && self.shelf.next.is_none()).then(|| {
                (0..self.shelf.items.len())
                    .filter(|&i| self.visible_index(i))
                    .count()
            });
            CollectionPosition { current, total }
        }
    }

    pub fn timeline_rows(&self, top: usize) -> Vec<Vec<usize>> {
        self.gallery_rows(top, 3)
    }

    pub fn gallery_date(&self, index: usize) -> Option<i64> {
        let item = &self.shelf.items[index];
        if self.shelf.id == Collection::Videos {
            item.captured
        } else {
            item.time
        }
    }

    fn year_filter(&self) -> Option<crate::library_index::Filter> {
        use crate::library_index::Filter;
        if self.view != View::Library || !self.shelf.sort.by_date() || !self.query.is_empty() {
            return None;
        }
        let scope = self.collection_space();
        self.virtual_index.or_else(|| match self.shelf.id {
            Collection::Timeline | Collection::Videos => Some(Filter::Gallery {
                scope,
                album: 0,
                videos: self.shelf.id == Collection::Videos,
            }),
            Collection::Album(album) => Some(Filter::Gallery {
                scope,
                album,
                videos: false,
            }),
            Collection::Place(id) => Some(Filter::Place { scope, id }),
            _ => None,
        })
    }

    fn item_year(&self, index: usize) -> Option<i32> {
        use chrono::Datelike;
        let item = self.shelf.items.get(index)?;
        let timestamp = if self.virtual_index.is_some()
            || matches!(self.shelf.id, Collection::Place(_) | Collection::Videos)
        {
            item.captured
        } else {
            item.time
        };
        timestamp
            .and_then(crate::explore::local_day)
            .map(|day| day.year())
    }

    pub fn gallery_years(&self) -> Vec<i32> {
        if self.view != View::Library
            || !self.shelf.sort.by_date()
            || !self.query.is_empty()
            || !matches!(
                self.shelf.id,
                Collection::Timeline
                    | Collection::Videos
                    | Collection::Album(_)
                    | Collection::Place(_)
                    | Collection::Person(_)
                    | Collection::Favorites
                    | Collection::Subject(_)
                    | Collection::FolderItems(_)
            )
        {
            return Vec::new();
        }
        if let Some(plan) = self.shelf.year_plan.as_ref().filter(|plan| plan.complete) {
            return plan.starts.iter().map(|(year, _)| *year).collect();
        }
        if self.shelf.offset != 0 || self.shelf.next.is_some() {
            return Vec::new();
        }
        let mut years: Vec<_> = (0..self.shelf.items.len())
            .filter_map(|i| self.item_year(i))
            .collect();
        years.sort_unstable();
        years.dedup();
        if self.shelf.sort == SortOrder::Newest {
            years.reverse();
        }
        years
    }

    pub fn gallery_year_indexing(&self) -> bool {
        self.year_filter().is_some()
            && self.discovery.loading()
            && self
                .shelf
                .year_plan
                .as_ref()
                .is_none_or(|plan| !plan.complete)
    }

    pub fn partial_gallery_years(&self) -> impl Iterator<Item = i32> + '_ {
        self.shelf
            .year_plan
            .iter()
            .filter(|plan| !plan.complete)
            .flat_map(|plan| plan.starts.iter().map(|(year, _)| *year))
    }

    pub fn current_gallery_year(&self) -> Option<i32> {
        self.item_year(self.shelf.top).or({
            if let Action::GalleryYear(year) = self.focus {
                Some(year)
            } else {
                None
            }
        })
    }

    fn gallery_year_start(&self, total: usize) -> usize {
        self.shelf
            .year_start
            .min(total.saturating_sub(self.shelf.year_capacity))
    }

    fn step_year_arrow(&mut self, direction: i32) {
        let total = self.gallery_years().len();
        let start = self.gallery_year_start(total);
        self.shelf.year_start = start
            .saturating_add_signed(direction as isize)
            .min(total.saturating_sub(self.shelf.year_capacity));
        self.dirty |= self.shelf.year_start != start;
    }

    fn reveal_gallery_year(&mut self, years: &[i32], year: i32) {
        let Some(index) = years.iter().position(|&y| y == year) else {
            return;
        };
        self.shelf.year_start = self
            .gallery_year_start(years.len())
            .clamp(index.saturating_sub(self.shelf.year_capacity - 1), index);
    }

    pub fn layout_gallery_years(&mut self, years: &[i32], capacity: usize) -> usize {
        let capacity_changed = self.shelf.year_capacity != capacity;
        self.shelf.year_capacity = capacity;
        if !self.shelf.year_pointer {
            let current = self.current_gallery_year();
            if capacity_changed || current != self.shelf.year_synced {
                self.shelf.year_synced = current;
                let year = if let Action::GalleryYear(year) = self.focus {
                    Some(year)
                } else {
                    current
                };
                if let Some(year) = year {
                    self.reveal_gallery_year(years, year);
                }
            }
        }
        self.gallery_year_start(years.len())
    }

    fn point_at_year(&mut self, action: Option<Action>, now: Instant) {
        self.shelf.year_pointer = matches!(
            action,
            Some(Action::GalleryYear(_) | Action::GalleryYearScroll(_))
        );
        if let Some(Action::GalleryYearScroll(direction)) = action {
            if self
                .shelf
                .year_arrow
                .is_none_or(|(pointed, _)| pointed != direction)
            {
                self.shelf.year_arrow = Some((direction, now + Duration::from_millis(300)));
            }
        } else {
            self.shelf.year_arrow = None;
        }
    }

    fn repeat_year_arrow(&mut self, now: Instant) {
        if let Some((direction, at)) = self.shelf.year_arrow.filter(|&(_, at)| at <= now) {
            self.step_year_arrow(direction);
            self.shelf.year_arrow = Some((direction, at.max(now) + Duration::from_millis(180)));
        }
    }

    fn select_year(&mut self, year: i32) {
        if let Some(offset) = self
            .shelf
            .year_plan
            .as_ref()
            .filter(|plan| plan.complete)
            .and_then(|plan| plan.starts.iter().find(|(value, _)| *value == year))
            .map(|&(_, offset)| offset)
        {
            self.reset_request();
            self.shelf.items.clear();
            self.shelf.top = 0;
            self.shelf.focus = 0;
            self.shelf.selected = Action::Card(0);
            self.shelf.offset = offset;
            self.shelf.next = Some(offset);
            self.shelf.total = None;
            self.shelf.error = None;
            self.shelf.indexed_years = self.year_filter();
            crate::runtime::log("gallery", &format!("Year jump year={year} offset={offset}"));
            self.focus(Action::Card(0));
            self.fetch();
        } else if let Some(first) =
            (0..self.shelf.items.len()).find(|&index| self.item_year(index) == Some(year))
        {
            self.shelf.top = first;
            self.shelf.focus = first;
            self.shelf.selected = Action::Card(first);
            self.focus(Action::Card(first));
        }
    }

    fn gallery_rows(&self, top: usize, limit: usize) -> Vec<Vec<usize>> {
        let mut rows: Vec<Vec<usize>> = Vec::with_capacity(3);
        let mut group = None;
        let grouped = self.timeline_grouped();
        for index in (top..self.shelf.items.len()).filter(|index| self.visible_index(*index)) {
            let month = grouped
                .then(|| self.gallery_date(index).and_then(crate::explore::local_day))
                .flatten()
                .map(|date| {
                    use chrono::Datelike;
                    (date.year(), date.month())
                });
            if rows.last().is_none_or(|row| row.len() >= self.columns()) || group != month {
                if rows.len() == limit {
                    break;
                }
                rows.push(Vec::with_capacity(self.columns()));
                group = month;
            }
            rows.last_mut().unwrap().push(index);
        }
        rows
    }

    pub fn timeline_grouped(&self) -> bool {
        matches!(self.shelf.id, Collection::Timeline | Collection::Videos)
            && self.shelf.sort.by_date()
    }

    fn preference_key(&self, space: Space, id: impl std::fmt::Debug) -> String {
        let context = format!(
            "{:?}:{:?}:{space:?}:{id:?}",
            self.settings.server, self.settings.username
        );
        let hash = ring::digest::digest(&ring::digest::SHA256, context.as_bytes());
        use std::fmt::Write;
        hash.as_ref()
            .iter()
            .fold(String::with_capacity(64), |mut encoded, byte| {
                let _ = write!(encoded, "{byte:02x}");
                encoded
            })
    }

    fn new_shelf(&self, space: Space, id: Collection, title: String) -> Shelf {
        let mut shelf = Shelf::new(id, title);
        if !self.demo_mode && id.sortable() {
            if let Some(sort) = self
                .settings
                .sort_preferences
                .get(&self.preference_key(space, id))
            {
                shelf.sort = *sort;
            }
        }
        shelf
    }

    fn collection_space(&self) -> Space {
        self.shelf.scope_override.unwrap_or(self.space)
    }

    fn change_sort(&mut self, choice: Option<SortOrder>) {
        self.sort_open = false;
        let id = self.shelf.id;
        let sort = choice.unwrap_or_else(|| id.default_sort());
        if self.virtual_index.is_some() {
            if self.shelf.sort != sort {
                self.reset_request();
                let mut next = Shelf::new(id, std::mem::take(&mut self.shelf.title));
                next.total = self.shelf.total;
                next.sort = sort;
                self.shelf = next;
                self.fetch();
            }
            self.focus(Action::Sort);
            return;
        }
        if self.virtual_shelf.is_some() {
            self.shelf.items = sort.arrange(std::mem::take(&mut self.shelf.items));
            self.shelf.sort = sort;
            self.shelf.focus = 0;
            self.shelf.top = 0;
            self.shelf.selected = Action::Card(0);
            self.focus(Action::Sort);
            return;
        }
        if !self.demo_mode {
            let key = self.preference_key(self.collection_space(), id);
            if choice.is_none() {
                self.settings.sort_preferences.remove(&key);
            } else {
                if self.settings.sort_preferences.len() >= 96
                    && !self.settings.sort_preferences.contains_key(&key)
                {
                    self.settings.sort_preferences.pop_first();
                }
                self.settings.sort_preferences.insert(key, sort);
            }
            self.save();
        }
        self.focus(Action::Sort);
        if self.shelf.sort != sort {
            let selection = self
                .shelf
                .items
                .get(self.shelf.focus)
                .map(|item| (item.space, item.kind, item.id));
            self.reset_request();
            let mut shelf = Shelf::new(id, std::mem::take(&mut self.shelf.title));
            shelf.sort = sort;
            shelf.pending_selection = selection;
            shelf.scope_override = self.shelf.scope_override;
            shelf.total = self.shelf.total;
            self.shelf = shelf;
            self.fetch();
        }
    }
    pub fn demo(&mut self, faults: bool, painter: &mut Painter) {
        let source = Arc::new(Source::Demo(AtomicBool::new(faults)));
        self.open_source(source, [true; 3], [None, None, None], true, painter);
    }

    fn open_source(
        &mut self,
        source: Arc<Source>,
        spaces: [bool; 3],
        first_pages: [Option<Result<Page, Error>>; 3],
        demo: bool,
        painter: &mut Painter,
    ) {
        self.work.invalidate_page();
        self.work.clear_images();
        painter.trim(0);
        self.source = Some(source);
        self.discovery = crate::explore::Discovery::new();
        self.map_panel = crate::explore::MapPanel::None;
        self.map_album_title.clear();
        self.map_place_title.clear();
        self.map_from_album = false;
        self.map_fitted = false;
        if !demo && !self.temporary_login() {
            let directory = self
                .settings_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."));
            self.discovery.path = Some(crate::library_index::path(
                directory,
                &self.settings.server,
                &self.settings.username,
            ));
            if let Some(camera) = self
                .settings
                .map_camera
                .and_then(crate::explore::Camera::validated)
            {
                self.discovery.camera = camera;
                self.map_fitted = true;
            }
            self.discovery.scope = self.settings.map_scope;
        }
        self.work.thumbnail_account(self.discovery.path.as_deref());
        self.virtual_shelf = None;
        self.virtual_index = None;
        self.indexed_autoplay = None;
        self.demo_mode = demo;
        self.spaces = spaces;
        self.scope_errors = [None; 3];
        self.space = Space::ALL
            .into_iter()
            .filter(|space| spaces[*space as usize])
            .min_by_key(|space| {
                (
                    matches!(first_pages[*space as usize], Some(Err(_))),
                    *space != self.settings.space,
                )
            })
            .unwrap_or_default();
        self.roots.clear();
        self.trail.clear();
        self.active = scope_home(self.space);
        self.shelf = Shelf::new(collection(self.active), String::new());
        for (space, page) in Space::ALL.into_iter().zip(first_pages) {
            if let Some(page) = page {
                let nav = scope_home(space);
                let mut shelf = Shelf::new(collection(nav), String::new());
                match page {
                    Ok(page) => shelf.add(page),
                    Err(error) => shelf.error = Some(error),
                }
                if space == self.space {
                    self.shelf = shelf;
                } else {
                    self.roots.insert((space, nav), shelf);
                }
            }
        }
        self.view = View::Library;
        self.setup.busy = false;
        self.error = None;
        self.note = None;
        self.focus(Action::Nav(self.sidebar_nav()));
        if self.shelf.items.is_empty() {
            self.fetch();
        }
        if self.settings.memories_enabled && self.settings.memories_home || demo {
            self.refresh_discovery(false);
        }
    }

    fn save(&self) {
        self.persist_settings();
    }

    fn persist_settings(&self) -> bool {
        let original = self.pending_identity.as_ref().map(|identity| {
            let mut settings = self.settings.clone();
            settings.server.clone_from(&identity.server);
            settings.username.clone_from(&identity.user);
            settings.map_camera = identity.map_camera;
            settings.map_scope = identity.map_scope;
            settings
        });
        let result = crate::runtime::save_settings(
            &self.settings_path,
            original.as_ref().unwrap_or(&self.settings),
        );
        crate::runtime::log(
            "session",
            &format!(
                "Settings save result={:?}",
                result.as_ref().err().map(std::io::Error::kind)
            ),
        );
        result.is_ok()
    }

    fn clear_cache(&mut self, painter: &mut Painter) {
        self.tiles = None;
        painter.clear_map();
        painter.trim(0);
        self.work.clear_images();
        let index = self.discovery.path.clone();
        if let Some(cleanup) = self.discovery.clear() {
            self.index_cleanup = Some(cleanup);
        }
        self.discovery = crate::explore::Discovery::new();
        self.discovery.path = index;
        self.settings.map_camera = None;
        self.settings.map_scope = None;
        self.map_fitted = false;
        self.save();
        let result = self
            .settings_path
            .parent()
            .map(|directory| std::fs::remove_dir_all(directory.join("map-tiles")));
        let thumbnails = self
            .settings_path
            .parent()
            .map(|directory| self.work.clear_thumbnails(directory));
        if thumbnails.is_some_and(|result| result.is_err())
            || result.is_some_and(|result| {
                result.is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
            })
        {
            self.note(
                "Some cached files could not be cleared.",
                "Nekaterih datotek predpomnilnika ni bilo mogoče izbrisati.",
            );
        } else {
            self.note("Local cache cleared.", "Lokalni predpomnilnik je počiščen.");
        }
    }

    pub fn store_map_camera(&mut self) {
        if self.map_saved_at.take().is_some()
            && !self.demo_mode
            && self.has_account()
            && self.map_fitted
        {
            self.settings.map_camera = Some(self.discovery.camera);
            self.settings.map_scope = self.discovery.scope;
            self.save();
        }
    }

    fn stop_phone(&mut self) {
        self.phone_address = None;
        if self.phone_pending.take().is_some() {
            self.work.invalidate_page();
        }
        self.phone = None;
        self.phone_seconds = None;
    }

    fn start_phone(&mut self) {
        if self.has_account() || self.suspended || self.setup.busy {
            return;
        }
        if !self.phone_sign_in_available() {
            return;
        }
        self.stop_phone();
        self.error = None;
        self.session_recovery = false;
        self.view = View::Connect;
        let Some(address) = self.setup.address().ok().filter(|_| self.setup.https) else {
            self.focus(Action::Field(if self.setup.https {
                Field::Host
            } else {
                Field::Protocol
            }));
            self.note(
                "Enter the NAS HTTPS address before pairing.",
                "Pred povezovanjem vnesite naslov HTTPS strežnika NAS.",
            );
            return;
        };
        self.phone_address = Some(address.clone());
        self.setup.cancel_certificate();
        self.setup.busy = self.work.send(Request::Test(address));
        if !self.setup.busy {
            self.phone_address = None;
            self.error = Some(Error::Network);
        }
        crate::runtime::log("pairing", "Verifying NAS HTTPS before pairing");
        self.dirty = true;
    }

    pub fn phone_sign_in_available(&self) -> bool {
        !self.settings.forget_pending
            && !self.settings.local_only
            && self
                .settings_path
                .parent()
                .is_some_and(crate::pairing::configured)
    }

    fn open_phone(&mut self) {
        self.view = View::Pair;
        use crate::pairing::{Session, SetupIssue, Status};
        self.phone_status = match self
            .settings_path
            .parent()
            .ok_or(SetupIssue::Missing)
            .and_then(|directory| {
                Session::start(
                    directory,
                    self.settings.language,
                    !self.vault_auth() || self.can_save_login(),
                )
            }) {
            Ok(session) => {
                self.phone = Some(session);
                Status::Waiting
            }
            Err(issue) => {
                let status = Status::Unavailable(issue);
                crate::runtime::log("pairing", status.diagnostic());
                status
            }
        };
        self.focus(Action::ManualSignIn);
    }

    fn check_phone(&mut self, now: Instant) {
        use crate::pairing::{Event, Status};
        let remaining = self
            .phone
            .as_ref()
            .map(|session| session.seconds_remaining(now));
        if remaining != self.phone_seconds {
            self.phone_seconds = remaining;
            self.dirty = true;
        }
        if remaining == Some(0) && self.phone_pending.is_none() {
            self.stop_phone();
            self.phone_status = Status::Expired;
        }
        if self
            .phone_pending
            .as_ref()
            .is_some_and(|pending| now >= pending.deadline)
        {
            self.stop_phone();
            self.phone_status = Status::Expired;
            self.dirty = true;
        }
        while let Some(event) = self.phone.as_ref().and_then(|phone| phone.event()) {
            self.dirty = true;
            match event {
                Event::Phone => self.phone_status = Status::Phone,
                Event::Expired => {
                    self.stop_phone();
                    self.phone_status = Status::Expired;
                }
                Event::Login(login) => {
                    let Some(server) = self.phone_address.clone() else {
                        let _ = login.result.try_send(Err(Error::Cancelled));
                        self.stop_phone();
                        break;
                    };
                    self.work.invalidate_page();
                    let remember =
                        login.remember && (!crate::sdl::TV || server.starts_with("https://"));
                    let trust_device = !self.vault_auth()
                        && remember
                        && login.trust_device
                        && self.can_save_login()
                        && server.starts_with("https://");
                    let ticket = if remember {
                        self.login_store.as_ref().and_then(|store| {
                            if self.vault_auth() {
                                store.consented_ticket(&server, &login.user)
                            } else {
                                Some(store.login_ticket(login.save_password || !crate::sdl::TV))
                            }
                        })
                    } else {
                        None
                    };
                    let user = login.user.clone();
                    if self.work.send(Request::Phone {
                        server: server.clone(),
                        user: login.user,
                        password: login.password,
                        otp: login.otp,
                        trust: trust_device,
                        ticket,
                    }) {
                        self.phone_status = Status::Connecting;
                        self.phone_pending = Some(PhonePending {
                            server,
                            user,
                            remember,
                            trust_device,
                            result: login.result,
                            deadline: now + Duration::from_secs(31),
                        });
                    } else {
                        let _ = login.result.try_send(Err(Error::Network));
                        self.phone_status = Status::Failed(Error::Network);
                        self.phone = None;
                    }
                }
            }
        }
    }

    // Recover account identity only when ordinary settings have no identity at all.
    // Never replace a different account, endpoint, or explicit sign-out preference.
    fn recover_login_identity(settings: &mut Settings, store: Option<&Arc<crate::session::Store>>) {
        if !settings.forget_pending && settings.server.is_empty() && settings.username.is_empty() {
            if let Some(saved) = store
                .filter(|s| s.exists())
                .and_then(|s| s.ticket().load().ok())
            {
                settings.server.clone_from(&saved.session.address);
                settings.username.clone_from(&saved.session.username);
                settings.remember = true;
                settings.trust_device = !saved.session.device_id.is_empty();
            }
        }
    }

    pub fn vault_auth(&self) -> bool {
        #[cfg(feature = "b7-unlock-dev")]
        if crate::encrypted_vault::USE_VAULT_AUTH || self.vault_ui != VaultUi::Off {
            return true;
        }
        false
    }

    pub fn can_use_saved_password(&self) -> bool {
        self.vault_auth() && self.remembered_setup() && !self.settings.forget_pending
    }

    #[cfg(feature = "b7-unlock-dev")]
    pub fn vault_gate(&self) -> bool {
        matches!(
            self.vault_ui,
            VaultUi::Checking
                | VaultUi::Working
                | VaultUi::Locked
                | VaultUi::Converting
                | VaultUi::Unavailable
        )
    }

    #[cfg(feature = "b7-unlock-dev")]
    pub(crate) fn vault_needs_old_phrase(&self) -> bool {
        self.vault_mode == Some(crate::encrypted_vault::Mode::Passphrase)
    }

    #[cfg(feature = "b7-unlock-dev")]
    pub fn can_create_vault(&self) -> bool {
        self.vault_ui == VaultUi::Available
            && self.vault_path.is_some()
            && matches!(self.view, View::Connect)
            && !self.setup.busy
            && !self.settings.forget_pending
            && !self.has_account()
            && self.login_store.is_none()
            && crate::nas_tls::can_create_encrypted()
    }

    #[cfg(feature = "b7-unlock-dev")]
    fn block_vault(&mut self) {
        crate::runtime::log("session", "Startup route=EncryptedVaultLocked");
        self.vault_ui = VaultUi::Unavailable;
        self.vault_new = None;
        self.vault_legacy = None;
        self.login_probe.take();
        self.login_store = None;
        crate::nas_tls::require_encrypted();
        self.view = View::Welcome;
        self.dirty = true;
    }

    #[cfg(feature = "b7-unlock-dev")]
    fn check_vault(&mut self) {
        use crate::encrypted_vault::{location, status, Status};
        if self.vault_job.is_some() {
            return;
        }
        let settings = self.settings_path.clone();
        let expected =
            self.settings.encrypted_vault_expected || crate::nas_tls::is_encrypted_locked();
        self.vault_job = std::thread::Builder::new()
            .name("uxphotos-vault-check".into())
            .spawn(move || {
                let path = location(&settings);
                let state = match &path {
                    Some(p) => match status(p) {
                        Status::Absent if expected => Status::Unavailable,
                        state => state,
                    },
                    None if expected => Status::Unavailable,
                    None => Status::Absent,
                };
                VaultResult::Checked(path, state)
            })
            .ok();
        if self.vault_job.is_none() {
            self.block_vault();
        }
    }

    #[cfg(feature = "b7-unlock-dev")]
    fn open_vault(&mut self, secret: Zeroizing<String>, operation: VaultOperation) {
        use VaultOperation::{ConvertLegacy, CreatePin, OpenPin, ReadLegacy};
        let allowed = match operation {
            CreatePin => self.can_create_vault(),
            OpenPin => self.vault_ui == VaultUi::Locked && !self.vault_needs_old_phrase(),
            ReadLegacy => self.vault_ui == VaultUi::Locked && self.vault_needs_old_phrase(),
            ConvertLegacy => self.vault_ui == VaultUi::Converting && self.vault_legacy.is_some(),
        };
        if !allowed || self.vault_job.is_some() {
            return;
        }
        let Some(path) = self.vault_path.clone() else {
            self.block_vault();
            return;
        };
        let legacy = self.vault_legacy.take();
        self.login_probe.take();
        self.vault_ui = VaultUi::Working;
        self.setup.otp = Zeroizing::default();
        self.error = None;
        self.note = None;
        self.dirty = true;
        self.view = View::Welcome;
        crate::nas_tls::require_encrypted();
        self.vault_job = std::thread::Builder::new()
            .name("uxphotos-vault-open".into())
            .spawn(move || {
                use crate::encrypted_vault as disk;
                if operation == ReadLegacy {
                    return VaultResult::Legacy(disk::open_legacy(path, &secret));
                }
                let result = (|| {
                    let (vault, synced) = match operation {
                        CreatePin => (disk::create_pin(path, &secret)?, true),
                        OpenPin => (disk::open_pin(path, &secret)?, true),
                        ConvertLegacy => legacy
                            .ok_or(std::io::ErrorKind::NotFound)?
                            .rekey_pin(&secret)?,
                        ReadLegacy => unreachable!(),
                    };
                    drop(secret);
                    let store = crate::session::Store::encrypted(vault.clone())?;
                    crate::nas_tls::activate_encrypted(vault)?;
                    Ok((store, synced))
                })();
                VaultResult::Opened(result, operation)
            })
            .ok();
        if self.vault_job.is_none() {
            self.block_vault();
        }
    }

    #[cfg(feature = "b7-unlock-dev")]
    fn poll_vault(&mut self, painter: &mut Painter, now: Instant) {
        if !self.vault_job.as_ref().is_some_and(|job| job.is_finished()) {
            return;
        }
        let Some(done) = self.vault_job.take().and_then(|job| job.join().ok()) else {
            self.block_vault();
            return;
        };
        self.dirty = true;
        match done {
            VaultResult::Checked(path, state) => {
                self.vault_path = path;
                use crate::encrypted_vault::Status;
                match state {
                    Status::Locked(mode) => {
                        crate::runtime::log("session", "Startup route=EncryptedVaultLocked");
                        crate::nas_tls::require_encrypted();
                        self.vault_mode = Some(mode);
                        self.vault_ui = VaultUi::Locked;
                        self.view = View::Welcome;
                        self.focus(Action::Vault);
                        if !self.vault_needs_old_phrase() {
                            self.keyboard(Field::VaultUnlock, painter);
                        }
                    }
                    Status::Unavailable => self.block_vault(),
                    Status::Absent if self.settings.encrypted_vault_expected => self.block_vault(),
                    Status::Absent => {
                        self.vault_ui = if self.vault_path.is_some() {
                            VaultUi::Available
                        } else {
                            VaultUi::Off
                        };
                        // This build does not adopt a DB8 or other legacy session.
                        self.startup(self.startup_safe);
                    }
                }
            }
            VaultResult::Legacy(Ok(vault)) => {
                self.vault_legacy = Some(vault);
                self.vault_ui = VaultUi::Converting;
                self.focus(Action::Vault);
                self.keyboard(Field::VaultNew, painter);
            }
            VaultResult::Legacy(Err(_)) => {
                self.vault_ui = VaultUi::Locked;
                self.focus(Action::Vault);
                self.note(
                    "Cannot unlock. Check your old passphrase.",
                    "Odklep ni uspel. Preverite staro geselno frazo.",
                );
            }
            VaultResult::Opened(Err(_), operation) => {
                if operation == VaultOperation::CreatePin {
                    if !self.settings.encrypted_vault_expected
                        && self.vault_path.as_ref().is_some_and(|p| {
                            crate::encrypted_vault::status(p)
                                == crate::encrypted_vault::Status::Absent
                        })
                        && crate::nas_tls::cancel_encrypted_creation()
                    {
                        self.vault_ui = VaultUi::Off;
                        self.setup.remember = false;
                        self.setup.remember_consent = None;
                        self.view = View::Connect;
                        self.focus(if self.certificate_dialog.is_some() {
                            Action::Back
                        } else {
                            Action::Login
                        });
                        self.note(
                            "Storage unavailable. Sign in without saving.",
                            "Shramba ni dostopna. Prijavite se brez shranjevanja.",
                        );
                        return;
                    }
                    self.block_vault();
                    self.note(
                        "Vault setup did not finish. Close and reopen UxPhotos.",
                        "Shramba ni pripravljena. Zaprite in znova odprite UxPhotos.",
                    );
                } else if operation == VaultOperation::ConvertLegacy {
                    // If the storage error was at the commit point, determine
                    // which authenticated format is present on the next launch.
                    self.block_vault();
                    self.note(
                        "PIN change did not finish. Close and reopen UxPhotos.",
                        "Sprememba PIN-a ni končana. Znova odprite UxPhotos.",
                    );
                } else {
                    self.vault_ui = VaultUi::Locked;
                    self.focus(Action::Vault);
                    self.note(
                        "Cannot unlock. Check your PIN.",
                        "Odklep ni uspel. Preverite PIN.",
                    );
                }
            }
            VaultResult::Opened(Ok((store, synced)), operation) => {
                if !self.settings.encrypted_vault_expected {
                    self.settings.encrypted_vault_expected = true;
                    if !self.persist_settings() {
                        self.block_vault();
                        self.note(
                            "Could not save vault preferences. Close and reopen UxPhotos.",
                            "Nastavitve shrambe niso shranjene. Znova odprite UxPhotos.",
                        );
                        return;
                    }
                }
                self.vault_mode = Some(crate::encrypted_vault::Mode::Pin);
                self.vault_ui = VaultUi::Open;
                self.login_store = Some(store);
                crate::nas_tls::finish_encrypted_unlock();
                self.error = None;
                self.note = None;
                if operation == VaultOperation::CreatePin {
                    self.view = View::Connect;
                    self.setup.temporary_certificate = false;
                    if self.certificate_dialog.is_some() {
                        // Save and check the exact pin reviewed before vault setup.
                        self.act(Action::ConfirmCertificate, painter, now);
                    } else {
                        self.focus(Action::Login);
                    }
                } else {
                    Self::recover_login_identity(&mut self.settings, self.login_store.as_ref());
                    self.setup = Setup::from_settings(&self.settings);
                    if !cfg!(test) {
                        crate::network::apply(&self.settings);
                    }
                    self.startup_untouched = true;
                    self.startup(self.startup_safe);
                }
                if !synced {
                    self.note(
                        "Could not confirm PIN on disk. Reopen UxPhotos to check.",
                        "Zapisa PIN-a ni bilo mogoče potrditi. Znova odprite UxPhotos in preverite.",
                    );
                }
            }
        }
    }

    pub fn first_frame_presented(&mut self) {
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_ui == VaultUi::Checking {
            self.check_vault();
            return;
        }
        if matches!(self.view, View::Welcome | View::Connect) {
            self.probe_login_store();
        }
    }

    fn probe_login_store(&mut self) {
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_auth() {
            return;
        }
        if !crate::sdl::TV || self.login_store.is_some() || self.login_probe.is_some() {
            return;
        }
        let path = self.settings_path.clone();
        // DB8 may start after the application. Do not block SDL or loop on an ACL denial.
        self.login_probe = std::thread::Builder::new()
            .name("uxphotos-login-store".into())
            .spawn(move || {
                crate::nas_tls::warm_trust();
                for delay in [0, 1, 4] {
                    std::thread::sleep(Duration::from_secs(delay));
                    if let Some(store) = crate::session::Store::new(&path) {
                        return Some(store);
                    }
                }
                None
            })
            .ok();
    }

    fn accept_login_store(&mut self, store: Arc<crate::session::Store>) {
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_auth() {
            return;
        }
        self.login_store = Some(store);
        crate::nas_tls::login_backend_ready();
        self.dirty = true;
        // A late result must not replace a draft, interrupt a running sign-in,
        // or bypass safe startup. It still enables storage for the next attempt.
        if !self.startup_untouched
            || self.setup.busy
            || self.suspended
            || !matches!(self.view, View::Welcome | View::Connect)
        {
            return;
        }
        Self::recover_login_identity(&mut self.settings, self.login_store.as_ref());
        self.setup = Setup::from_settings(&self.settings);
        if !cfg!(test) {
            crate::network::apply(&self.settings);
        }
        self.startup(self.startup_safe);
    }

    pub fn startup(&mut self, safe_start: bool) {
        self.startup_safe = safe_start;
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_gate() {
            self.view = View::Welcome;
            self.focus(Action::Vault);
            return;
        }
        let remembered = self
            .login_store
            .as_ref()
            .is_some_and(|store| store.exists());
        let explicit_http = self.vault_auth() && !self.setup.https;
        let route =
            StartupRoute::for_settings(&self.settings, remembered && !safe_start && !explicit_http);
        crate::runtime::log("session", &format!("Startup route={route:?}"));
        match route {
            StartupRoute::Welcome => self.welcome(),
            StartupRoute::Connect => {
                self.view = View::Connect;
                self.focus(Action::Field(if self.setup.user.is_empty() {
                    Field::User
                } else {
                    Field::Password
                }));
            }
            StartupRoute::Restore => self.restore_session(),
        }
        if !self.vault_auth()
            && crate::sdl::TV
            && !crate::runtime::tv_persistent_path(&self.settings_path)
        {
            self.note(
                "Private storage is unavailable. Changes may be lost when the TV restarts.",
                "Zasebna shramba ni na voljo. Ob ponovnem zagonu televizorja se lahko spremembe izgubijo.",
            );
        } else if !self.vault_auth()
            && crate::runtime::recovered_permissions()
            && !self.settings.server.is_empty()
        {
            self.note(
                "TV storage permissions changed. Check the NAS address before signing in.",
                "Dovoljenja shrambe televizorja so se spremenila. Pred prijavo preverite naslov NAS.",
            );
        }
        if safe_start
            && !explicit_http
            && remembered
            && self.settings.remember
            && !self.settings.server.is_empty()
        {
            self.session_recovery = true;
            self.note(
                "Safe start. Retry the saved connection when ready.",
                "Varni zagon. Ko ste pripravljeni, znova poskusite vzpostaviti shranjeno povezavo.",
            );
        }
    }

    fn welcome(&mut self) {
        self.view = View::Welcome;
        self.session_recovery = false;
        self.focus(if self.settings.forget_pending {
            Action::RetryForget
        } else {
            Action::Configure
        });
    }

    fn restore_session(&mut self) {
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_gate() {
            return;
        }
        if self.setup.busy
            || self.settings.forget_pending
            || !self.settings.remember
            || self.settings.server.is_empty()
        {
            return;
        }
        self.view = View::Connect;
        self.focus(Action::Field(if self.setup.needs_otp {
            Field::Code
        } else {
            Field::Password
        }));
        let Some(store) = &self.login_store else {
            return;
        };
        let ticket = store.ticket();
        self.session_recovery = false;
        self.error = None;
        self.note = None;
        self.setup.busy = self.work.send(Request::Resume {
            server: self.settings.server.clone(),
            user: self.settings.username.clone(),
            ticket,
            trust_device: !self.vault_auth() && self.settings.trust_device,
            otp: std::mem::take(&mut self.setup.otp),
        });
        self.setup.restoring = self.setup.busy;
        self.setup.tested = false;
        self.session_recovery = !self.setup.busy;
        self.load_start = self.setup.busy.then(Instant::now);
        if self.setup.busy {
            crate::runtime::checkpoint("Saved login validation queued");
        }
        crate::runtime::log("session", "Validating remembered DSM session");
    }

    fn forget_session(&mut self) -> bool {
        let result = if let Some(store) = &self.login_store {
            store.forget_for(&self.settings.server, &self.settings.username)
        } else {
            // A failed startup probe does not prove there is nothing to delete.
            self.login_probe.take();
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            let result = if crate::native_db8::installed() {
                crate::native_db8::forget_login_for(
                    self.settings.server.clone(),
                    self.settings.username.clone(),
                )
                .map(|_| ())
            } else {
                Ok(())
            };
            #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
            let result: std::io::Result<()> = Ok(());
            result
        };
        if let Err(error) = result {
            crate::runtime::log(
                "auth",
                &format!(
                    "Login removal unconfirmed {}",
                    crate::runtime::error_code(&error)
                ),
            );
            self.removal_warning();
            false
        } else {
            true
        }
    }

    fn saved_login_possible(&self) -> bool {
        self.source.as_deref().is_some_and(|source| {
            matches!(source, Source::Nas(client) if client.storage_failed && client.may_have_saved_login())
        }) || Self::requires_login_removal(
            self.login_store.as_ref().map_or(self.settings.remember, |store| store.exists_for(&self.settings.server, &self.settings.username)),
            &self.settings.server,
            &self.settings.username,
        )
    }

    fn suppress_resume(&mut self) {
        self.startup_untouched = false;
        self.settings.forget_pending |= self.saved_login_possible();
        self.settings.remember = false;
        self.settings.trust_device = false;
    }

    fn requires_login_removal(evidence: bool, server: &str, user: &str) -> bool {
        evidence && !server.is_empty() && !user.trim().is_empty()
    }

    pub fn temporary_login(&self) -> bool {
        self.pending_identity.is_some()
    }

    fn open_temporary_login(&mut self) {
        if !self.settings.forget_pending || self.has_account() || self.temporary_login() {
            return;
        }
        self.startup_untouched = false;
        self.pending_identity = Some(PendingIdentity {
            server: self.settings.server.clone(),
            user: self.settings.username.clone(),
            map_camera: self.settings.map_camera,
            map_scope: self.settings.map_scope,
        });
        self.error = None;
        self.setup = Setup::from_settings(&self.settings);
        self.setup.remember = false;
        self.setup.trust_device = false;
        self.view = View::Connect;
        self.focus(Action::Field(Field::Host));
    }

    fn end_temporary_login(&mut self) {
        if let Some(identity) = self.pending_identity.take() {
            self.settings.server = identity.server;
            self.settings.username = identity.user;
            self.settings.map_camera = identity.map_camera;
            self.settings.map_scope = identity.map_scope;
            self.settings.remember = false;
            crate::nas_tls::clear_temporary();
            if !cfg!(test) {
                crate::network::apply(&self.settings);
            }
        }
    }

    fn retry_forget(&mut self) {
        if !self.settings.forget_pending || self.has_account() || self.temporary_login() {
            return;
        }
        let address = &self.settings.server;
        let username = &self.settings.username;
        let result = if let Some(store) = &self.login_store {
            store.forget_for(address, username)
        } else {
            self.login_probe.take();
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            let result =
                crate::native_db8::forget_login_for(address.clone(), username.clone()).map(|_| ());
            #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
            let result = Err(std::io::ErrorKind::NotConnected.into());
            result
        };
        if let Err(error) = result {
            crate::runtime::log(
                "auth",
                &format!(
                    "Signed out locally; login removal pending {}",
                    crate::runtime::error_code(&error)
                ),
            );
            self.dirty = true;
            return;
        }
        self.settings.forget_pending = false;
        if !self.persist_settings() {
            // Do not permit a newer sign-in while a durable retry intent could
            // still exist on disk, even after the old account has been deleted.
            self.settings.forget_pending = true;
            self.note(
                "Could not save preferences.",
                "Nastavitev ni bilo mogoce shraniti.",
            );
            return;
        }
        self.welcome();
        crate::runtime::log(
            "session",
            "Explicit sign-out complete; saved connection only",
        );
    }

    fn removal_warning(&mut self) {
        self.note(
            "Could not confirm removal of the saved sign-in. Retry sign-out.",
            "Izbrisa shranjene prijave ni bilo mogoče potrditi. Znova izberite odjavo.",
        );
    }

    fn report_login_storage(&mut self, preferences_saved: bool) {
        if self.settings.remember && !self.protected_login() && !self.remembered_setup() {
            self.note(
                "Remember Me could not access private storage.",
                "Zapomnitev prijave potrebuje zasebno shrambo.",
            );
        } else if !preferences_saved {
            self.note(
                "Could not save preferences.",
                "Nastavitev ni bilo mogoče shraniti.",
            );
        }
    }

    pub fn login_store_unavailable(&self) -> bool {
        self.login_store.is_none() && self.login_probe.is_none()
    }

    pub fn remembered_setup(&self) -> bool {
        self.settings.remember
            && self.setup.user == self.settings.username
            && self.setup.address().as_deref() == Ok(self.settings.server.as_str())
            && (self.protected_login()
                || self.login_store.as_ref().is_some_and(|store| {
                    store.exists_for(&self.settings.server, &self.settings.username)
                }))
    }

    pub fn show_http_login_notice(&self) -> bool {
        if self.vault_auth() {
            return !self.setup.https;
        }
        let automatic = self.startup_untouched
            && self.settings.remember
            && self.setup.user == self.settings.username
            && self.setup.address().as_deref() == Ok(self.settings.server.as_str());
        !(self.setup.https || self.setup.restoring || automatic)
    }

    pub fn can_save_login(&self) -> bool {
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_gate() {
            return false;
        }
        !self.settings.forget_pending && self.login_store.is_some()
    }

    pub fn can_choose_remember(&self) -> bool {
        !self.settings.forget_pending
            && self.setup.can_request_remember()
            && (self.can_save_login() || self.vault_auth())
    }

    pub fn focus(&mut self, action: Action) {
        if self.focus != action {
            self.shelf.pending_column = None;
            self.shelf.column_anchor = None;
            self.focus = action;
            self.focus_since = Instant::now();
            self.dirty = true;
        }
    }

    pub fn note(&mut self, en: &'static str, sl: &'static str) {
        self.note = Some((en, sl));
        self.dirty = true;
    }

    pub fn hit(&mut self, action: Action, rect: Rect) {
        self.hits.push(Hit { action, rect });
    }

    fn reset_request(&mut self) {
        self.work.invalidate_page();
        if let Some(viewer) = &mut self.viewer {
            viewer.pending_steps = 0;
        }
        self.local_check_pending = false;
        self.shelf.pending_column = None;
        self.shelf.preceding = None;
        self.shelf.year_arrow = None;
        self.shelf.year_pointer = false;
        self.shelf.loading = false;
        self.load_start = None;
        self.error = None;
        self.page_retry_after = None;
        self.health_pending = false;
        self.retry_scope = false;
    }

    fn fetch(&mut self) {
        self.fetch_window(false);
    }

    fn fetch_window(&mut self, preceding: bool) -> bool {
        if self.suspended || self.shelf.loading || self.shelf.error.is_some() {
            return false;
        }
        let indexed = self.virtual_index.or(self.shelf.indexed_years);
        let offset = if preceding {
            (self.shelf.offset > 0
                && (self.viewer.is_some() || indexed.is_some() && self.discovery.path.is_some()))
            .then(|| self.shelf.offset.saturating_sub(crate::library_index::PAGE))
        } else {
            self.shelf.next
        };
        let (Some(source), Some(offset)) = (&self.source, offset) else {
            return false;
        };
        let request = if let (Some(filter), Some(path)) = (indexed, self.discovery.path.as_ref()) {
            Request::Indexed {
                path: path.clone(),
                source: source.clone(),
                filter,
                sort: self.shelf.sort,
                offset,
                before: preceding.then_some(self.shelf.offset),
            }
        } else {
            Request::Page {
                source: source.clone(),
                index: self.discovery.path.clone(),
                grouping: self.settings.place_grouping,
                query: PageQuery {
                    collection: self.shelf.id,
                    space: self.collection_space(),
                    offset,
                    sort: self.shelf.sort,
                    retry_scope: self.retry_scope,
                },
            }
        };
        if self.work.send(request) {
            self.retry_scope = false;
            crate::runtime::log(
                "gallery",
                &format!(
                    "Requested {} page scope={:?} offset={offset}",
                    if preceding { "previous" } else { "next" },
                    self.space
                ),
            );
            self.shelf.preceding = preceding.then_some(offset);
            self.shelf.loading = true;
            self.load_start = Some(Instant::now());
            true
        } else {
            false
        }
    }

    pub fn route(&mut self, nav: usize) {
        let nav = if nav == 7 { 1 } else { nav };
        if let Some((_, previous)) = self.virtual_shelf.take() {
            self.reset_request();
            self.virtual_index = None;
            self.indexed_autoplay = None;
            self.shelf = previous;
        }
        if matches!(nav, MAP_NAV | MEMORIES_NAV) {
            if !self.has_account() {
                return;
            }
            self.view = if nav == MAP_NAV {
                View::Map
            } else {
                View::Memories
            };
            self.map_drag = None;
            self.map_panel = crate::explore::MapPanel::None;
            self.map_from_album = false;
            self.discovery.filters.place = None;
            self.discovery.filters.subject = None;
            self.map_place_title.clear();
            self.refresh_discovery(false);
            self.leave_sidebar();
            self.dirty = true;
            return;
        }
        if matches!(nav, 8 | ABOUT_NAV) {
            self.view = if nav == 8 {
                View::Settings
            } else {
                View::About
            };
            self.focus(Action::Nav(nav));
            self.dirty = true;
            return;
        }
        match nav {
            SHARED_NAV => self.route_in(Space::Shared, scope_home(Space::Shared), Action::Nav(nav)),
            RECEIVED_NAV => self.route_in(
                Space::Received,
                scope_home(Space::Received),
                Action::Nav(nav),
            ),
            _ => self.route_in(Space::Personal, nav, Action::Nav(nav)),
        }
    }

    fn refresh_discovery(&mut self, force: bool) {
        if self
            .index_cleanup
            .as_ref()
            .is_some_and(|job| !job.is_finished())
        {
            return;
        }
        self.index_cleanup = None;
        if let Some(source) = &self.source {
            self.discovery.start(source.clone(), force);
            if self.demo_mode {
                self.discovery.recalculate(&self.settings);
            }
        }
    }

    fn map_filters_changed(&mut self, now: Instant) {
        self.discovery.selected = None;
        self.discovery.markers.clear();
        self.discovery.fit.clear();
        self.discovery.route.clear();
        self.discovery.map_count = (0, 0);
        self.map_hover = None;
        self.map_fitted = false;
        self.map_saved_at = Some(now);
    }

    fn select_map_album(&mut self, album: Option<(Space, u64)>, title: String, now: Instant) {
        if self.discovery.filters.album != album {
            self.discovery.cancel();
        }
        self.discovery.filters.album = album;
        self.map_album_title = title;
        self.map_panel = crate::explore::MapPanel::None;
        self.map_filters_changed(now);
        self.refresh_discovery(false);
    }

    fn discovery_collection(
        &mut self,
        origin: View,
        title: String,
        members: &[usize],
        slide: bool,
        now: Instant,
    ) {
        let items = self.discovery.collection(members);
        if items.is_empty() {
            return;
        }
        self.reset_request();
        let mut next = Shelf::new(Collection::Timeline, title);
        next.total = Some(items.len());
        next.items = items;
        next.next = None;
        next.sort = SortOrder::Oldest;
        self.virtual_shelf = Some((origin, std::mem::replace(&mut self.shelf, next)));
        self.query.clear();
        self.view = View::Library;
        self.focus(Action::Card(0));
        self.shelf.selected = Action::Card(0);
        if slide {
            self.slideshow(false, now);
        }
    }

    fn indexed_collection(
        &mut self,
        origin: View,
        title: String,
        filter: crate::library_index::Filter,
        count: usize,
        slide: bool,
    ) {
        self.reset_request();
        let mut next = Shelf::new(Collection::Timeline, title);
        next.total = Some(count);
        next.sort = SortOrder::Oldest;
        next.selected = Action::Card(0);
        self.virtual_shelf = Some((origin, std::mem::replace(&mut self.shelf, next)));
        self.virtual_index = Some(filter);
        self.indexed_autoplay = (slide || (origin == View::Map && count == 1)).then_some(slide);
        self.query.clear();
        self.view = View::Library;
        self.focus(Action::Card(0));
        self.fetch();
    }

    fn route_in(&mut self, space: Space, nav: usize, focus: Action) {
        let entering = self.view != View::Library || space != self.space || nav != self.active;
        if self.view != View::Library
            || space != self.space
            || nav != self.active
            || !self.trail.is_empty()
        {
            self.reset_request();
            while let Some(parent) = self.trail.pop() {
                self.shelf = parent;
            }
            if self.has_account() && (self.space != space || self.active != nav) {
                let next = self
                    .roots
                    .remove(&(space, nav))
                    .unwrap_or_else(|| self.new_shelf(space, collection(nav), String::new()));
                self.roots.insert(
                    (self.space, self.active),
                    std::mem::replace(&mut self.shelf, next),
                );
            }
            self.query.clear();
        }
        if space != self.space && !self.demo_mode {
            self.settings.space = space;
            self.save();
        }
        self.space = space;
        self.active = nav;
        self.view = View::Library;
        self.focus(focus);
        self.dirty = true;
        if entering && nav == PLACES_NAV && self.has_account() {
            self.shelf = self.new_shelf(space, Collection::Places, String::new());
            self.places_refresh = false;
            self.refresh_discovery(false);
        }
        if self.shelf.items.is_empty() {
            self.fetch();
        }
    }

    fn child(&mut self, id: Collection, title: String, total: Option<u64>) {
        self.child_in(self.collection_space(), id, title, total);
    }

    fn child_in(&mut self, scope: Space, id: Collection, title: String, total: Option<u64>) {
        if self.trail.len() >= 16 {
            return;
        }
        self.reset_request();
        let mut next = self.new_shelf(scope, id, title);
        next.scope_override = (scope != self.space).then_some(scope);
        next.total = total.and_then(|total| usize::try_from(total).ok());
        self.trail.push(std::mem::replace(&mut self.shelf, next));
        self.query.clear();
        self.focus(Action::Back);
        self.fetch();
    }

    pub fn open_item(&mut self, index: usize, now: Instant) {
        let Some(item) = self.shelf.items.get(index).cloned() else {
            return;
        };
        self.shelf.focus = index;
        self.shelf.selected = Action::Card(index);
        match item.kind {
            Kind::Album => self.child_in(
                item.space,
                Collection::Album(item.id),
                item.title,
                item.count,
            ),
            Kind::Person => self.child(Collection::Person(item.id), item.title, item.count),
            Kind::Subject => self.child(Collection::Subject(item.id), item.title, item.count),
            Kind::Place => self.child(Collection::Place(item.id), item.title, item.count),
            Kind::PlaceCountry => self.child(Collection::PlaceCountry(item.id), item.title, None),
            Kind::PlaceRegion => {
                if let Collection::PlaceCountry(country) = self.shelf.id {
                    self.child(Collection::PlaceRegion(country, item.id), item.title, None);
                }
            }
            Kind::Folder => self.child(Collection::Folders(Some(item.id)), item.title, None),
            Kind::FolderPhotos => self.child(
                Collection::FolderItems(item.id),
                self.shelf.title.clone(),
                None,
            ),
            Kind::Video => self.open_video(item),
            _ => self.open_photo(index, false, false, now),
        }
    }

    fn open_video(&mut self, item: Item) {
        self.discovery.cancel();
        crate::runtime::log("video", "Video card selected");
        let Some(source) = self.source.clone() else {
            return;
        };
        let key = self.preference_key(item.space, item.id);
        match crate::video::Playback::open(source, item) {
            Ok(mut playback) => {
                if !self.demo_mode {
                    playback.manual_turns = self
                        .settings
                        .video_orientations
                        .get(&key)
                        .copied()
                        .unwrap_or(0);
                }
                self.work.clear_wanted();
                self.video = Some(playback);
                self.focus(Action::Toggle);
                self.dirty = true;
            }
            Err(error) => {
                crate::runtime::log("video", &format!("Playback could not open ({error:?})"));
                self.error = Some(error);
                self.dirty = true;
            }
        }
    }

    fn open_photo(&mut self, index: usize, slide: bool, frame: bool, now: Instant) {
        self.discovery.cancel();
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(77, |d| d.as_nanos() as u64)
            .max(1);
        self.viewer = Some(Viewer {
            pending_steps: 0,
            index,
            previous: None,
            current: None,
            changed: now,
            requested: now,
            direction: 1,
            controls: (!frame).then_some(now + FRAME_IDLE),
            mode: ViewerMode::Browse,
            fill: self.settings.fill,
            zoom: 1.0,
            pan: (0.0, 0.0),
            rotation: 0,
            info: self.settings.metadata && !frame,
            slide: slide.then(|| Slideshow::new(now, self.settings.interval, frame)),
            seen: VecDeque::from([index]),
            rng: seed,
        });
        self.focus(Action::Card(index));
        self.dirty = true;
    }

    fn slideshow(&mut self, frame: bool, now: Instant) {
        if self
            .shelf
            .items
            .iter()
            .any(|item| item.kind == Kind::FolderPhotos)
        {
            let id = self.shelf.items[0].id;
            self.child(Collection::FolderItems(id), self.shelf.title.clone(), None);
            self.slide_advance_pending = true;
            self.frame_started = frame;
            return;
        }
        let indices: Vec<_> = self
            .shelf
            .items
            .iter()
            .enumerate()
            .filter(|(i, item)| {
                self.visible_index(*i)
                    && item.kind.media()
                    && item.kind != Kind::Video
                    && item.image.is_some()
            })
            .map(|(i, _)| i)
            .collect();
        let index = if frame || self.settings.random {
            let random = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos() as usize);
            indices.get(random % indices.len().max(1)).copied()
        } else {
            indices
                .iter()
                .copied()
                .find(|i| *i >= self.shelf.focus)
                .or_else(|| indices.first().copied())
        };
        match index {
            Some(index) => {
                crate::runtime::log(
                    "slideshow",
                    if frame {
                        "Photo frame started"
                    } else {
                        "Slideshow started"
                    },
                );
                self.open_photo(index, true, frame, now);
            }
            None => self.note(
                "Open a collection with photos to start.",
                "Za začetek odprite zbirko fotografij.",
            ),
        }
    }

    fn advance(&mut self, dir: i32, now: Instant) {
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        if viewer.pending_steps != 0 {
            viewer.pending_steps = (viewer.pending_steps + dir).clamp(-32, 32);
            if let Some(slide) = &mut viewer.slide {
                slide.arm(now);
            }
            return;
        }
        let original = viewer.index;
        let is_slide = viewer.slide.is_some();
        let random =
            viewer.slide.as_ref().is_some_and(|s| s.frame) || (is_slide && self.settings.random);
        let items = &self.shelf.items;
        let query = self.query.to_lowercase();
        let eligible = |i: usize| {
            let item = &items[i];
            item.kind.media()
                && item.kind != Kind::Video
                && item.image.is_some()
                && (query.is_empty() || item.title.to_lowercase().contains(&query))
        };
        let len = items.len();
        let mut target;
        if random && dir > 0 {
            viewer.rng ^= viewer.rng << 13;
            viewer.rng ^= viewer.rng >> 7;
            viewer.rng ^= viewer.rng << 17;
            let start = viewer.rng as usize % len.max(1);
            target = (0..len)
                .map(|n| (start + n) % len)
                .find(|i| eligible(*i) && !viewer.seen.contains(i));
            if target.is_none() && self.settings.repeat {
                viewer.seen.clear();
                target = (0..len)
                    .map(|n| (start + n) % len)
                    .find(|i| eligible(*i) && *i != original);
            }
        } else if random {
            viewer.seen.pop_back();
            target = viewer.seen.pop_back();
        } else if dir > 0 {
            target = (original + 1..len).find(|i| eligible(*i));
            if target.is_none() && self.shelf.next.is_none() && self.settings.repeat && is_slide {
                target = (0..original).find(|i| eligible(*i));
            }
        } else {
            target = (0..original).rev().find(|i| eligible(*i));
        }

        if let Some(index) = target {
            let old = viewer.current.take();
            // Manual navigation is a cut. Slideshow transitions own at most one outgoing image.
            viewer.previous = if is_slide { old } else { None };
            viewer.index = index;
            viewer.changed = now;
            viewer.requested = now;
            viewer.direction = dir;
            viewer.rotation = 0;
            viewer.pan = (0.0, 0.0);
            if viewer.seen.len() == 96 {
                viewer.seen.pop_front();
            }
            viewer.seen.push_back(index);
            self.dirty = true;
            crate::runtime::log(
                "transition",
                if is_slide {
                    "Slideshow moved to another photo"
                } else {
                    "Manual photo selection changed"
                },
            );
        }
        if let Some(slide) = viewer.slide.as_mut() {
            if target.is_none()
                && dir > 0
                && (self.shelf.next.is_none() || random)
                && !self.settings.repeat
            {
                slide.paused = true;
            }
            slide.arm(now);
        }
        if target.is_none() && !random {
            let has_page = if dir > 0 {
                self.shelf.next.is_some()
            } else {
                self.shelf.offset > 0
            };
            if has_page && (self.shelf.loading || self.fetch_window(dir < 0)) {
                if let Some(viewer) = &mut self.viewer {
                    viewer.pending_steps = dir;
                }
            }
        }
    }

    fn resume_photo_navigation(&mut self, now: Instant) {
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        let steps = std::mem::take(&mut viewer.pending_steps);
        for _ in 0..steps.unsigned_abs() {
            self.advance(steps.signum(), now);
        }
    }

    fn photo_wheel(&mut self, steps: i32, now: Instant) -> bool {
        if self.viewer.is_none() {
            return false;
        }
        for _ in 0..steps.unsigned_abs().min(32) {
            self.advance(-steps.signum(), now);
        }
        true
    }

    fn close_viewer(&mut self) {
        if let Some(viewer) = self.viewer.take() {
            self.shelf.focus = viewer.index;
            self.shelf.selected = Action::Card(viewer.index);
        }
        if self.video.take().is_some() {
            crate::runtime::log("video", "Leaving video. Gallery restored");
        }
        self.slide_advance_pending = false;
        if matches!(self.shelf.selected, Action::Card(_)) {
            self.focus(self.shelf.selected);
            self.reveal();
        } else {
            self.focus(Action::Nav(self.sidebar_nav()));
        }
        self.dirty = true;
    }

    fn keyboard(&mut self, field: Field, painter: &Painter) {
        let value = match field {
            Field::Host => self.setup.host.clone(),
            Field::Port => self.setup.port.clone(),
            Field::User => self.setup.user.clone(),
            Field::Password => self.setup.password.to_string(),
            Field::Code => self.setup.otp.to_string(),
            Field::Search => self.query.clone(),
            #[cfg(feature = "b7-unlock-dev")]
            Field::VaultNew | Field::VaultConfirm | Field::VaultUnlock | Field::VaultLegacy => {
                String::new()
            }
            Field::Protocol => return,
        };
        self.keyboard = Some(Keyboard {
            field,
            text: Zeroizing::new(value),
            caps: false,
            special: false,
            visible: field != Field::Password && !field.is_vault(),
            before: self.focus,
        });
        painter.device.text_entry(true);
        self.focus(Action::Keyboard(usize::from(field.is_vault_pin())));
    }

    fn end_keyboard(&mut self, apply: bool, painter: &Painter) {
        let Some(kb) = self.keyboard.take() else {
            return;
        };
        #[cfg(feature = "b7-unlock-dev")]
        if apply && kb.field.is_vault_pin() && !crate::encrypted_vault::valid_pin(&kb.text) {
            self.keyboard = Some(kb);
            self.note("Enter all four digits.", "Vnesite vse štiri številke.");
            return;
        }
        painter.device.text_entry(false);
        #[cfg(feature = "b7-unlock-dev")]
        if kb.field.is_vault() {
            self.focus(kb.before);
            self.dirty = true;
            if !apply {
                self.vault_new = None;
                self.note = None;
                if self.vault_ui == VaultUi::Converting {
                    self.vault_legacy = None;
                    self.vault_ui = VaultUi::Locked;
                    self.focus(Action::Vault);
                } else if matches!(kb.field, Field::VaultNew | Field::VaultConfirm)
                    && self.certificate_dialog.is_none()
                {
                    self.setup.remember = false;
                    self.setup.remember_consent = None;
                }
                return;
            }
            match kb.field {
                Field::VaultNew
                    if self.vault_ui == VaultUi::Converting || self.can_create_vault() =>
                {
                    self.vault_new = Some(kb.text);
                    self.keyboard(Field::VaultConfirm, painter);
                }
                Field::VaultConfirm => {
                    let first = self.vault_new.take();
                    if first
                        .as_deref()
                        .is_some_and(|p| p.as_str() == kb.text.as_str())
                    {
                        let operation = if self.vault_ui == VaultUi::Converting {
                            VaultOperation::ConvertLegacy
                        } else {
                            VaultOperation::CreatePin
                        };
                        self.open_vault(kb.text, operation);
                    } else {
                        self.note(
                            "PINs did not match. Nothing was changed.",
                            "PIN-a se ne ujemata. Nič ni spremenjeno.",
                        );
                        self.keyboard(Field::VaultNew, painter);
                    }
                }
                Field::VaultUnlock => self.open_vault(kb.text, VaultOperation::OpenPin),
                Field::VaultLegacy => self.open_vault(kb.text, VaultOperation::ReadLegacy),
                _ => {}
            }
            return;
        }
        if apply {
            match kb.field {
                Field::Host => {
                    self.setup.host = kb.text.to_string();
                    self.setup.reset_identity();
                    self.setup.save_certificate = false;
                    self.note = None;
                    self.setup.reset_transport();
                    self.session_recovery = false;
                    self.error = None;
                }
                Field::Port => {
                    self.setup.port = kb.text.to_string();
                    self.setup.reset_identity();
                    self.setup.save_certificate = false;
                    self.note = None;
                    self.setup.reset_transport();
                    self.session_recovery = false;
                    self.error = None;
                }
                Field::User => {
                    self.setup.user = kb.text.to_string();
                    self.setup.reset_identity();
                    self.error = None;
                    self.note = None;
                    self.session_recovery = false;
                }
                Field::Password => {
                    self.setup.password = kb.text;
                    self.error = None;
                    self.note = None;
                }
                Field::Code => {
                    self.setup.otp = kb.text;
                    self.error = None;
                    self.note = None;
                }
                Field::Search => {
                    self.query = kb.text.to_string();
                    self.shelf.top = 0;
                }
                #[cfg(feature = "b7-unlock-dev")]
                Field::VaultNew | Field::VaultConfirm | Field::VaultUnlock | Field::VaultLegacy => {
                    unreachable!()
                }
                Field::Protocol => {}
            }
        }
        self.focus(kb.before);
        self.dirty = true;
    }

    fn edit_key(&mut self, i: usize, painter: &Painter) {
        let Some(kb) = &mut self.keyboard else {
            return;
        };
        if kb.field.is_vault_pin() && i <= 9 {
            kb.append(&"0123456789"[i..=i]);
            self.note = None;
            self.dirty = true;
            return;
        }
        if kb.field.is_vault_pin() && !matches!(i, 43 | KEY_DONE | KEY_CANCEL) {
            return;
        }
        match i {
            0..=39 => {
                if let Some(ch) = kb.letter(i) {
                    let mut buf = [0; 4];
                    kb.append(ch.encode_utf8(&mut buf));
                }
            }
            40 => kb.caps = !kb.caps,
            41 => kb.special = !kb.special,
            42 => kb.append(" "),
            43 => {
                kb.text.pop();
            }
            KEY_DONE => self.end_keyboard(true, painter),
            KEY_CANCEL => self.end_keyboard(false, painter),
            46 => kb.visible = !kb.visible,
            _ => {}
        }
        self.dirty = true;
    }

    fn begin_auth(&mut self, login: bool) {
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_gate() {
            return;
        }
        if self.setup.busy {
            return;
        }
        let address = match self.setup.address() {
            Ok(address) => address,
            Err(err) => {
                self.error = Some(err);
                self.dirty = true;
                return;
            }
        };
        if !crate::network::nas_allowed(&address) {
            self.error = Some(Error::LocalOnly);
            self.dirty = true;
            return;
        }
        let saved_password = self.setup.password.is_empty() && self.can_use_saved_password();
        if login
            && (self.setup.user.trim().is_empty()
                || (self.setup.password.is_empty() && !saved_password))
        {
            self.note(
                "Enter the DSM username and password.",
                "Vnesite uporabniško ime in geslo DSM.",
            );
            return;
        }
        if login
            && self.setup.needs_otp
            && (self.setup.otp.len() != 6 || !self.setup.otp.bytes().all(|b| b.is_ascii_digit()))
        {
            self.note(
                "Enter a fresh six-digit DSM verification code.",
                "Vnesite svežo šestmestno potrditveno kodo DSM.",
            );
            self.focus(Action::Field(Field::Code));
            return;
        }
        if login && !self.vault_auth() && !self.setup.acknowledge_transport(&address) {
            self.error = None;
            self.note = None;
            self.dirty = true;
            return;
        }
        if login && saved_password {
            self.restore_session();
            return;
        }
        self.phone_address = None;
        self.error = None;
        self.note = None;
        self.setup.tested = false;
        self.setup.remember_prompt = None;
        self.setup.restoring = false;
        self.session_recovery = false;
        self.work.invalidate_page();
        self.local_check_pending = false;
        let request = if login {
            let ticket = self.login_ticket(&address);
            Request::Login {
                server: address,
                user: self.setup.user.clone(),
                password: self.setup.password.clone(),
                otp: std::mem::take(&mut self.setup.otp),
                trust: !self.vault_auth()
                    && self.setup.needs_otp
                    && self.setup.trust_device
                    && ticket.is_some(),
                ticket,
            }
        } else {
            Request::Test(address)
        };
        self.setup.busy = self.work.send(request);
        if !self.setup.busy {
            self.error = Some(Error::Network);
        }
        self.load_start = self.setup.busy.then(Instant::now);
        self.dirty = true;
    }

    fn disable_remember(&mut self) -> bool {
        if !self.forget_session() {
            return false;
        }
        self.settings.remember = false;
        self.settings.trust_device = false;
        self.session_recovery = false;
        if !self.persist_settings() {
            self.note(
                "Could not save preferences.",
                "Nastavitev ni bilo mogoce shraniti.",
            );
        }
        true
    }

    fn login_ticket(&self, address: &str) -> Option<crate::session::Ticket> {
        if !(self.has_login_consent(address) || self.can_use_saved_password()) {
            return None;
        }
        self.login_store
            .as_ref()?
            .consented_ticket(address, &self.setup.user)
    }

    fn has_login_consent(&self, address: &str) -> bool {
        self.can_save_login()
            && self.setup.remember
            && self
                .setup
                .remember_consent
                .as_ref()
                .is_some_and(|(endpoint, user)| endpoint == address && *user == self.setup.user)
    }

    pub fn can_remember_device(&self) -> bool {
        !self.vault_auth()
            && self.setup.needs_otp
            && !self.setup.busy
            && self
                .setup
                .address()
                .is_ok_and(|address| self.has_login_consent(&address))
    }

    pub fn certificate_session_only(&self, address: &str) -> bool {
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_auth() {
            return self.temporary_login()
                || (self.vault_ui != VaultUi::Open && !self.can_create_vault());
        }
        self.temporary_login()
            || crate::nas_tls::session_only(address)
            || (!self.setup.save_certificate && crate::nas_tls::saved(address).is_none())
    }

    pub fn can_inspect_certificate(&self) -> bool {
        self.view == View::Connect
            && !self.setup.busy
            && (self.setup.save_certificate
                || self.setup.certificate_issue.is_some()
                || matches!(self.error, Some(Error::Tls(issue)) if issue.can_review()))
            && self
                .setup
                .address()
                .is_ok_and(|address| crate::nas_tls::can_enroll(&address))
    }

    fn inspect_certificate(&mut self) {
        if self.can_inspect_certificate() {
            if let Ok(address) = self.setup.address() {
                self.session_recovery = false;
                self.setup.busy = self.work.send(Request::InspectCertificate(address));
                self.dirty = true;
            }
        }
    }

    fn disconnect(&mut self, painter: &mut Painter, forget: bool) {
        self.stop_phone();
        self.session_recovery = false;
        // The caller handles explicit credential deletion before disconnect.
        // Automatic expiry is handled by AccountClient's generation-bound ticket.
        self.reset_request();
        if let Some(cleanup) = self.discovery.clear() {
            self.index_cleanup = Some(cleanup);
        }
        self.discovery = crate::explore::Discovery::new();
        if forget {
            self.settings.map_camera = None;
            self.settings.map_scope = None;
        }
        self.map_saved_at = None;
        self.tiles = None;
        self.virtual_shelf = None;
        self.virtual_index = None;
        self.indexed_autoplay = None;
        let temporary = self.temporary_login();
        self.end_temporary_login();
        if !self.demo_mode {
            self.save();
        }
        self.work.clear_images();
        self.work.thumbnail_account(None);
        if let Some(source) = self.source.take() {
            self.work.send(Request::Logout(source));
        }
        self.viewer = None;
        self.video = None;
        self.roots.clear();
        self.trail.clear();
        self.shelf = Shelf::new(Collection::Home, String::new());
        self.query.clear();
        self.spaces = [false; 3];
        self.scope_errors = [None; 3];
        self.demo_mode = false;
        self.setup = Setup::from_settings(&self.settings);
        painter.trim(0);
        if temporary {
            self.welcome();
        } else {
            self.view = View::Connect;
            self.focus(Action::Field(Field::Host));
        }
        self.dirty = true;
    }

    fn back(&mut self, painter: &mut Painter) {
        #[cfg(feature = "b7-unlock-dev")]
        if self.keyboard.as_ref().is_some_and(|kb| kb.field.is_vault()) {
            self.end_keyboard(false, painter);
            return;
        }
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_gate() {
            if self.keyboard.is_some() {
                self.end_keyboard(false, painter);
            } else if self.vault_ui != VaultUi::Working {
                self.exit_reason = "back-at-vault";
                self.exit = true;
            }
            return;
        }
        if let Some(dialog) = self.certificate_dialog.take() {
            self.phone_address = None;
            self.setup.cancel_certificate();
            self.focus(if dialog.verifying {
                Action::InspectCertificate
            } else {
                Action::ViewCertificate
            });
            self.dirty = true;
            return;
        }
        if let Some(dialog) = self.privacy_dialog.take() {
            self.focus(match dialog {
                PrivacyDialog::Information => Action::PrivacyInformation,
                PrivacyDialog::LocalOnly => Action::LocalOnly,
                PrivacyDialog::ClearCache => Action::ClearCache,
                PrivacyDialog::ClearLogs => Action::ClearLogs,
            });
            self.dirty = true;
            return;
        }
        if self.support_open {
            self.support_open = false;
            self.focus(Action::Support);
            self.dirty = true;
            return;
        }
        if let Some(action) = self.sign_out_from.take() {
            self.focus(action);
            self.dirty = true;
            return;
        }
        if self.sort_open {
            self.sort_open = false;
            self.focus(Action::Sort);
            self.dirty = true;
            return;
        }
        if self.keyboard.is_some() {
            self.end_keyboard(false, painter);
            return;
        }
        if self.viewer.is_some() || self.video.is_some() {
            self.close_viewer();
            if self
                .virtual_shelf
                .as_ref()
                .is_some_and(|(view, _)| *view == View::Map)
                && self.shelf.total == Some(1)
            {
                self.back(painter);
            }
            return;
        }
        if matches!(self.focus, Action::GalleryYear(_)) && self.view == View::Library {
            self.focus(if self.shelf.items.is_empty() {
                Action::Search
            } else {
                Action::Card(self.shelf.focus)
            });
            return;
        }
        if self.sidebar_visible() && self.sidebar.remote {
            self.leave_sidebar();
            return;
        }
        match self.view {
            View::Pair => {
                self.stop_phone();
                self.view = View::Connect;
                self.focus(Action::PhoneSignIn);
            }
            View::Map if self.map_panel != crate::explore::MapPanel::None => {
                self.map_panel = crate::explore::MapPanel::None;
                self.focus(Action::MapPanel(crate::explore::MapPanel::Albums));
            }
            View::Map if self.map_from_album => {
                self.map_from_album = false;
                self.view = View::Library;
                self.focus(Action::AlbumMap);
            }
            View::Map if self.focus == Action::MapCanvas => {
                self.focus(Action::MapPanel(crate::explore::MapPanel::Albums));
            }
            View::Map | View::Memories => self.route(0),
            View::Welcome => {
                self.exit_reason = "back-at-welcome";
                self.exit = true;
            }
            View::Pattern => {
                self.view = View::Diagnostics;
                self.focus(Action::Pattern);
            }
            View::Diagnostics => {
                self.view = View::Settings;
                self.focus(Action::Diagnostic);
            }
            View::GalleryAppearance => {
                self.view = View::Settings;
                self.focus(Action::GalleryAppearance);
            }
            View::Appearance => {
                self.view = View::Settings;
                self.focus(Action::Appearance);
            }
            View::About => {
                self.view = View::Library;
                self.focus(Action::Nav(self.sidebar_nav()));
            }
            View::Language => {
                self.view = View::Settings;
                self.focus(Action::Setting(0));
            }
            View::PhotoInformation => {
                self.view = View::Settings;
                self.settings_section = SettingsSection::Photo;
                self.focus(Action::PhotoInformation);
            }
            View::SidebarAppearance => {
                self.view = View::Settings;
                self.focus(Action::SidebarAppearance);
            }
            View::Settings if self.has_account() => {
                self.view = View::Library;
                self.focus(Action::Nav(self.sidebar_nav()));
            }
            View::Settings => {
                self.view = View::Welcome;
                self.focus(Action::Configure);
            }
            View::Connect => {
                self.stop_phone();
                self.reset_request();
                self.setup.busy = false;
                self.setup.restoring = false;
                self.session_recovery = false;
                self.setup.reset_transport();
                self.setup.reset_identity();
                self.setup.save_certificate = false;
                self.error = None;
                if self.has_account() {
                    self.view = View::Settings;
                    self.focus(Action::Logout);
                } else {
                    self.end_temporary_login();
                    self.welcome();
                }
            }
            View::Library if !self.query.is_empty() => {
                self.query.clear();
                self.focus(Action::Search);
            }
            View::Library => {
                if let Some((origin, shelf)) = self.virtual_shelf.take() {
                    self.reset_request();
                    self.virtual_index = None;
                    self.indexed_autoplay = None;
                    self.shelf = shelf;
                    self.view = origin;
                    if origin == View::Library {
                        self.focus(Action::Nav(0));
                    } else {
                        self.leave_sidebar();
                    }
                } else if let Some(parent) = self.trail.pop() {
                    self.reset_request();
                    self.shelf = parent;
                    self.focus(self.shelf.selected);
                    self.reveal();
                } else if self.active != 0 {
                    self.route(0);
                } else if self.focus != Action::Nav(0) {
                    self.focus(Action::Nav(0));
                } else if self.demo_mode {
                    self.disconnect(painter, false);
                    self.welcome();
                } else {
                    self.exit_reason = "back-at-home";
                    self.exit = true;
                }
            }
        }
        self.dirty = true;
    }

    pub fn columns(&self) -> usize {
        match self.shelf.id {
            Collection::Home => 5,
            Collection::Subjects
            | Collection::Places
            | Collection::PlaceCountry(_)
            | Collection::PlaceRegion(_, _) => 4,
            _ => self.settings.columns,
        }
    }

    fn prune_shelf(&mut self) {
        if self.shelf.items.len() <= MAX_ITEMS || self.shelf.focus <= MAX_ITEMS / 2 {
            return;
        }
        let remove = self
            .gallery_rows(0, usize::MAX)
            .into_iter()
            .map(|row| row[0])
            .find(|&index| index >= MAX_ITEMS / 3)
            .filter(|&index| index <= self.shelf.focus)
            .unwrap_or(MAX_ITEMS / 3);
        self.shelf.trim_before(remove);
    }

    fn reveal(&mut self) {
        let index = self.shelf.focus;
        let count = if self.shelf.id == Collection::Home {
            1
        } else {
            3
        };
        let rows = self.gallery_rows(0, usize::MAX);
        if let Some(target) = rows.iter().position(|row| row.contains(&index)) {
            let top = rows.partition_point(|row| row[0] < self.shelf.top);
            if target < top {
                self.shelf.top = rows[target][0];
            } else if target >= top + count {
                self.shelf.top = rows[target + 1 - count][0];
            }
        }
        if index + self.columns() * 4 >= self.shelf.items.len() {
            self.fetch();
        }
    }

    fn jump(&mut self, year: bool, direction: i32) {
        let group = |item: &Item| {
            use chrono::Datelike;
            item.time
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|d| (d.year(), if year { 0 } else { d.month() }))
        };
        let idx = self.shelf.focus;
        let Some(base) = self.shelf.items.get(idx).and_then(group) else {
            return;
        };
        let target = if direction >= 0 {
            (idx + 1..self.shelf.items.len())
                .find(|i| self.shelf.items.get(*i).and_then(group) != Some(base))
        } else {
            (0..idx)
                .rev()
                .find(|i| self.shelf.items.get(*i).and_then(group) != Some(base))
        };
        if let Some(target) = target {
            self.select_card(target);
        } else if self.shelf.next.is_some() {
            self.fetch();
            self.note(
                "Load the next page to browse older dates.",
                "Naložite naslednjo stran za starejše datume.",
            );
        }
    }

    fn select_card(&mut self, index: usize) {
        self.shelf.focus = index;
        self.shelf.selected = Action::Card(index);
        self.focus(Action::Card(index));
        self.reveal();
    }

    fn move_gallery(&mut self, index: usize, dx: i32, dy: i32) -> bool {
        let rows = self.gallery_rows(0, usize::MAX);
        let Some((ordinal, column)) = rows.iter().enumerate().find_map(|(i, row)| {
            row.iter()
                .position(|&item| item == index)
                .map(|col| (i, col))
        }) else {
            return false;
        };
        if dy == 0 {
            if let Some(next) = column
                .checked_add_signed(dx as isize)
                .and_then(|col| rows[ordinal].get(col))
            {
                self.select_card(*next);
            } else if dx < 0 && self.sidebar_visible() {
                self.focus(Action::Nav(self.sidebar_nav()));
                self.sidebar.remote = true;
            } else if dx > 0 {
                let years = self.gallery_years();
                if years.len() >= 2 {
                    if let Some(year) = self
                        .current_gallery_year()
                        .filter(|year| years.contains(year))
                    {
                        self.focus(Action::GalleryYear(year));
                    } else {
                        self.focus(Action::GalleryYear(years[0]));
                    }
                }
            }
            return true;
        }
        let anchor = self.shelf.column_anchor.unwrap_or(column);
        let Some(next) = ordinal.checked_add_signed(dy as isize) else {
            if self.fetch_window(true) {
                self.shelf.pending_column = Some(anchor);
                return true;
            }
            return self.shelf.preceding.is_some();
        };
        if let Some(row) = rows.get(next) {
            self.select_card(row[anchor.min(row.len() - 1)]);
            self.shelf.column_anchor = Some(anchor);
        } else if self.shelf.next.is_some() {
            self.shelf.pending_column = Some(anchor);
            self.fetch();
        }
        true
    }

    fn setting(&mut self, index: usize, painter: &mut Painter) {
        let s = &mut self.settings;
        match index {
            0 => {
                self.view = View::Language;
                self.focus(Action::ChooseLanguage(self.settings.language));
                return;
            }
            1 => s.columns = if s.columns >= 6 { 4 } else { s.columns + 1 },
            2 => s.photo_quality = s.photo_quality.next(),
            3 => s.fill = !s.fill,
            4 => {
                let intervals = [3, 5, 10, 15, 30, 60];
                s.interval = intervals.into_iter().find(|x| *x > s.interval).unwrap_or(3);
            }
            5 => {
                s.transition = match s.transition {
                    Transition::Cut => Transition::Crossfade,
                    Transition::Crossfade => Transition::Slide,
                    Transition::Slide => Transition::Zoom,
                    Transition::Zoom => Transition::Cut,
                }
            }
            6 => s.random = !s.random,
            7 => s.repeat = !s.repeat,
            8 => s.metadata = !s.metadata,
            9 => s.prefetch = !s.prefetch,
            10 => {
                s.texture_mib = if s.texture_mib >= 88 {
                    36
                } else {
                    (s.texture_mib + 16).min(96)
                };
                painter.trim(s.texture_mib << 20);
            }
            11 => s.fps = !s.fps,
            12 => {
                s.frame_idle_minutes = [0, 5, 15, 30, 60]
                    .into_iter()
                    .find(|x| *x > s.frame_idle_minutes)
                    .unwrap_or(0)
            }
            _ => return,
        }
        self.save();
        self.dirty = true;
    }

    pub fn act(&mut self, action: Action, painter: &mut Painter, now: Instant) {
        self.startup_untouched = false;
        #[cfg(feature = "b7-unlock-dev")]
        if self.vault_gate() {
            match action {
                Action::Vault if self.vault_ui == VaultUi::Locked && self.keyboard.is_none() => {
                    self.note = None;
                    let field = if self.vault_needs_old_phrase() {
                        Field::VaultLegacy
                    } else {
                        Field::VaultUnlock
                    };
                    self.keyboard(field, painter);
                }
                Action::Vault
                    if self.vault_ui == VaultUi::Converting && self.keyboard.is_none() =>
                {
                    self.keyboard(Field::VaultNew, painter);
                }
                Action::Keyboard(i)
                    if self.keyboard.as_ref().is_some_and(|kb| kb.field.is_vault()) =>
                {
                    self.edit_key(i, painter)
                }
                Action::Back | Action::Cancel => self.back(painter),
                _ => {}
            }
            return;
        }
        if self.settings.forget_pending {
            let allowed = if self.temporary_login() {
                !matches!(
                    action,
                    Action::Remember
                        | Action::TrustDevice
                        | Action::SaveCertificate
                        | Action::ViewCertificate
                        | Action::PhoneSignIn
                        | Action::PhoneRegenerate
                        | Action::RetrySession
                        | Action::RetryForget
                )
            } else {
                matches!(
                    action,
                    Action::RetryForget | Action::TemporarySignIn | Action::Back | Action::Cancel
                )
            };
            if !allowed {
                return;
            }
        }
        if self.certificate_dialog.is_some()
            && self.keyboard.is_none()
            && !matches!(
                action,
                Action::ConfirmCertificate | Action::Back | Action::Cancel
            )
        {
            return;
        }
        if self.privacy_dialog.is_some()
            && !matches!(
                action,
                Action::ConfirmPrivacy | Action::Back | Action::Cancel
            )
        {
            return;
        }
        if self.support_open && !matches!(action, Action::Back | Action::Cancel) {
            return;
        }
        if self.sign_out_from.is_some()
            && !matches!(
                action,
                Action::ConfirmSignOut | Action::Back | Action::Cancel
            )
        {
            return;
        }
        if self.keyboard.is_some() && !matches!(action, Action::Keyboard(_) | Action::Back) {
            return;
        }
        if self.sort_open
            && !matches!(
                action,
                Action::SortChoice(_) | Action::Back | Action::Cancel
            )
        {
            return;
        }
        if let Action::GalleryYearScroll(direction) = action {
            self.step_year_arrow(direction);
            self.shelf.year_arrow = Some((direction, now + Duration::from_millis(300)));
            return;
        }
        self.note = None;
        self.focus(action);
        match action {
            #[cfg(feature = "b7-unlock-dev")]
            Action::Vault => {
                if self.can_create_vault() {
                    self.vault_new = None;
                    self.keyboard(Field::VaultNew, painter);
                }
            }
            Action::InspectCertificate => self.inspect_certificate(),
            Action::ViewCertificate => {
                if let Some(certificate) = crate::nas_tls::saved(&self.settings.server) {
                    self.certificate_dialog = Some(CertificateDialog {
                        address: self.settings.server.clone(),
                        certificate,
                        verifying: false,
                    });
                    self.focus(Action::Back);
                }
            }
            Action::ConfirmCertificate => {
                #[cfg(feature = "b7-unlock-dev")]
                if self
                    .certificate_dialog
                    .as_ref()
                    .is_some_and(|d| d.verifying)
                    && self.can_create_vault()
                {
                    self.vault_new = None;
                    self.keyboard(Field::VaultNew, painter);
                    return;
                }
                if let Some(dialog) = self.certificate_dialog.take() {
                    let pending = std::mem::take(&mut self.setup.sign_in_after_trust);
                    let pairing =
                        self.phone_address.take().as_deref() == Some(dialog.address.as_str());
                    if dialog.verifying
                        && (self.view != View::Connect
                            || self.setup.address().as_deref() != Ok(dialog.address.as_str()))
                    {
                        return;
                    }
                    let replaces = crate::nas_tls::saved(&dialog.address).is_some();
                    let temporary =
                        dialog.verifying && self.certificate_session_only(&dialog.address);
                    let first_temporary_enrollment = temporary && !replaces;
                    let same_endpoint = crate::synology::server(&dialog.address)
                        .ok()
                        .zip(crate::synology::server(&self.settings.server).ok())
                        .is_some_and(|(from, to)| from.origin() == to.origin());
                    // A certificate change must not replay old credentials to a changed peer.
                    // Enrolling a first pin never requires saving or deleting a login.
                    let invalidates_login =
                        same_endpoint && replaces && self.saved_login_possible();
                    if invalidates_login && !self.forget_session() {
                        self.setup.sign_in_after_trust = pending;
                        self.certificate_dialog = Some(dialog);
                        return;
                    }
                    let save = if temporary {
                        crate::nas_tls::save_temporary(&dialog.address, dialog.certificate.clone())
                    } else {
                        crate::nas_tls::save(
                            &dialog.address,
                            dialog.verifying.then(|| dialog.certificate.clone()),
                        )
                    };
                    if save.is_ok() {
                        if invalidates_login {
                            self.settings.remember = false;
                            self.settings.trust_device = false;
                            if dialog.verifying {
                                let draft = std::mem::replace(
                                    &mut self.setup,
                                    Setup::from_settings(&self.settings),
                                );
                                self.disconnect(painter, true);
                                self.setup = draft;
                            } else {
                                self.disconnect(painter, true);
                            }
                        }
                        self.error = None;
                        self.note = None;
                        self.setup.reset_transport();
                        self.setup.temporary_certificate = temporary;
                        self.setup.save_certificate = false;
                        self.session_recovery = same_endpoint
                            && first_temporary_enrollment
                            && self.settings.remember
                            && self.setup.user == self.settings.username
                            && self
                                .login_store
                                .as_ref()
                                .is_some_and(|store| store.exists());
                        self.focus(if self.session_recovery {
                            Action::RetrySession
                        } else if self.view == View::Connect {
                            Action::Test
                        } else {
                            Action::Configure
                        });
                        if dialog.verifying && pairing {
                            self.start_phone();
                        } else if dialog.verifying && pending {
                            self.begin_auth(true);
                        }
                    } else if dialog.verifying
                        && !temporary
                        && crate::nas_tls::session_only(&dialog.address)
                    {
                        // The durable save failed. Reopen with the session-only disclosure and
                        // require a separate remote action; never authenticate on this failure.
                        self.setup.sign_in_after_trust = pending;
                        if pairing {
                            self.phone_address = Some(dialog.address.clone());
                        }
                        self.setup.save_certificate = false;
                        self.certificate_dialog = Some(dialog);
                        self.focus(Action::Back);
                    } else {
                        self.setup.sign_in_after_trust = false;
                        self.setup.save_certificate = false;
                        self.error = Some(Error::Tls(crate::nas_tls::Issue::TrustStore));
                    }
                }
            }
            Action::RetrySession => self.restore_session(),
            Action::RetryForget => self.retry_forget(),
            Action::TemporarySignIn => self.open_temporary_login(),
            Action::OpenConnectionSettings => {
                self.view = View::Settings;
                self.settings_section = SettingsSection::Connection;
                self.error = None;
                self.focus(Action::Configure);
            }
            Action::Configure => {
                self.probe_login_store();
                self.view = View::Connect;
                self.error = None;
                self.focus(Action::Field(Field::Host));
            }
            Action::Demo => self.demo(false, painter),
            Action::PhoneSignIn | Action::PhoneRegenerate => self.start_phone(),
            Action::ManualSignIn => {
                self.stop_phone();
                self.view = View::Connect;
                self.focus(Action::Field(Field::Host));
            }
            Action::Field(Field::Protocol) if !self.setup.busy => {
                let old = if self.setup.https { "5001" } else { "5000" };
                self.setup.https = !self.setup.https;
                if self.setup.port == old {
                    self.setup.port = if self.setup.https { "5001" } else { "5000" }.into();
                }
                self.setup.reset_identity();
                self.setup.reset_transport();
                self.setup.save_certificate = false;
                self.session_recovery = false;
                self.error = None;
                self.note = None;
            }
            Action::Field(field) => {
                if !self.setup.busy && !field.is_vault() {
                    self.keyboard(field, painter);
                }
            }
            Action::Test => {
                self.probe_login_store();
                self.setup.cancel_certificate();
                self.setup.confirm_http =
                    self.setup.remember_consent.is_some() && !self.setup.https;
                self.begin_auth(false);
            }
            Action::Login => self.begin_auth(true),
            Action::Remember if !self.setup.busy => {
                self.error = None;
                self.note = None;
                let remembered = self.remembered_setup();
                if self.setup.remember || remembered {
                    if remembered && !self.disable_remember() {
                        return;
                    }
                    self.setup.remember = false;
                    self.setup.remember_prompt = None;
                    self.setup.remember_consent = None;
                    self.setup.trust_device = false;
                    self.setup.confirm_http = false;
                } else if self.can_choose_remember() {
                    #[cfg(feature = "b7-unlock-dev")]
                    if self.vault_auth() {
                        if self.can_save_login() || self.can_create_vault() {
                            self.setup.remember_consent = self.setup.consent_scope();
                            self.setup.remember = true;
                            if self.can_create_vault() {
                                self.vault_new = None;
                                self.keyboard(Field::VaultNew, painter);
                            }
                        } else {
                            self.note(
                                "Storage unavailable. Sign in without saving.",
                                "Shramba ni dostopna. Prijavite se brez shranjevanja.",
                            );
                        }
                        return;
                    }
                    self.setup.consent_remember();
                }
            }
            Action::Remember => {}
            Action::SaveCertificate => {
                if self.setup.https && !self.setup.busy && !self.temporary_login() {
                    if let Ok(address) = self.setup.address() {
                        if let Some(certificate) = crate::nas_tls::saved(&address) {
                            self.certificate_dialog = Some(CertificateDialog {
                                address,
                                certificate,
                                verifying: false,
                            });
                            self.focus(Action::Back);
                        } else if self.setup.can_review_local_certificate()
                            && !crate::nas_tls::session_only(&address)
                        {
                            self.setup.save_certificate = !self.setup.save_certificate;
                            if self.setup.save_certificate {
                                self.inspect_certificate();
                            }
                        }
                    }
                }
            }
            Action::TrustDevice => {
                if self.can_remember_device() {
                    self.setup.trust_device = !self.setup.trust_device;
                }
            }
            Action::Cancel | Action::Back => self.back(painter),
            Action::Nav(nav) | Action::HomeNav(nav) => self.route(nav),
            Action::Card(index) => self.open_item(index, now),
            Action::SharedTab(nav) => self.route_in(Space::Shared, nav, Action::SharedTab(nav)),
            Action::PlaceGrouping(grouping) => {
                if self.shelf.id == Collection::Places && self.settings.place_grouping != grouping {
                    self.settings.place_grouping = grouping;
                    if !self.demo_mode {
                        self.save();
                    }
                    self.reset_request();
                    self.roots.retain(|(_, nav), _| *nav != PLACES_NAV);
                    self.shelf = self.new_shelf(self.space, Collection::Places, String::new());
                    self.focus(action);
                    self.fetch();
                }
            }
            Action::Slide => self.slideshow(false, now),
            Action::Frame => self.slideshow(true, now),
            Action::Search => self.keyboard(Field::Search, painter),
            Action::Sort if self.shelf.id.sortable() => {
                self.sort_open = true;
                self.focus(Action::SortChoice(Some(self.shelf.sort)));
            }
            Action::Sort => {}
            Action::SortChoice(choice) => self.change_sort(choice),
            Action::AlbumFilter(list) => {
                if self.shelf.id != list
                    && self.active == 2
                    && self.space == Space::Personal
                    && self.trail.is_empty()
                    && matches!(
                        list,
                        Collection::Albums | Collection::OwnAlbums | Collection::ReceivedAlbums
                    )
                {
                    self.reset_request();
                    let sort = self.shelf.sort;
                    self.shelf = self.new_shelf(self.space, list, String::new());
                    self.shelf.sort = sort;
                    self.fetch();
                }
            }
            Action::More => self.fetch(),
            Action::Retry => {
                self.retry_scope = self.shelf.error == Some(Error::Dsm(801));
                self.error = None;
                self.shelf.error = None;
                self.fetch_window(self.shelf.preceding.is_some());
            }
            Action::SettingsSection(section) => {
                self.settings_section = section;
                self.sidebar.dismiss();
                self.focus(action);
            }
            Action::LocalOnly if self.settings.local_only => {
                self.settings.local_only = false;
                crate::network::apply(&self.settings);
                self.save();
            }
            Action::LocalOnly if !self.local_check_pending => {
                self.privacy_dialog = Some(PrivacyDialog::LocalOnly);
                self.focus(Action::Back);
            }
            Action::LocalOnly => {}
            Action::OnlineMaps => {
                self.settings.online_maps = !self.settings.online_maps;
                crate::network::apply(&self.settings);
                self.tiles = None;
                painter.clear_map();
                self.save();
            }
            Action::DetailedDiagnostics => {
                self.settings.detailed_diagnostics = !self.settings.detailed_diagnostics;
                crate::runtime::detailed_logging(self.settings.detailed_diagnostics);
                self.save();
            }
            Action::PrivacyInformation | Action::ClearCache | Action::ClearLogs => {
                self.privacy_dialog = Some(match action {
                    Action::PrivacyInformation => PrivacyDialog::Information,
                    Action::ClearCache => PrivacyDialog::ClearCache,
                    _ => PrivacyDialog::ClearLogs,
                });
                self.focus(Action::Back);
            }
            Action::ConfirmPrivacy => match self.privacy_dialog.take() {
                Some(PrivacyDialog::LocalOnly) => {
                    self.focus(Action::LocalOnly);
                    self.local_check_pending = self
                        .work
                        .send(Request::LocalCheck(self.settings.server.clone()));
                }
                Some(PrivacyDialog::ClearCache) => {
                    self.focus(Action::ClearCache);
                    self.clear_cache(painter);
                }
                Some(PrivacyDialog::ClearLogs) => {
                    self.focus(Action::ClearLogs);
                    if crate::runtime::clear_logs().is_ok() {
                        self.note("Logs cleared.", "Dnevniki so izbrisani.");
                    } else {
                        self.note(
                            "Some logs could not be cleared.",
                            "Nekaterih dnevnikov ni bilo mogoče izbrisati.",
                        );
                    }
                }
                _ => {}
            },
            Action::Setting(index) => self.setting(index, painter),
            Action::ReducedMotion => {
                self.settings.reduced_motion = !self.settings.reduced_motion;
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::Support => {
                if self.view == View::About
                    || self.view == View::Library && self.shelf.id == Collection::Home
                {
                    self.support_open = true;
                    self.focus(Action::Back);
                }
            }
            Action::ChooseLanguage(language) => {
                self.settings.language = language;
                self.save();
            }
            Action::Appearance => {
                self.view = View::Appearance;
                self.focus(Action::Theme(self.settings.appearance.theme));
            }
            Action::Theme(theme) => {
                self.settings.appearance.theme = theme;
                self.theme = self.settings.appearance.now();
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::Glass(glass) => {
                self.settings.appearance.glass = glass;
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::AppearanceTime(light, step) => {
                self.settings.appearance.step(light, step);
                self.theme = self.settings.appearance.now();
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::Background(value) => {
                self.settings.appearance.background = value;
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::GlassLevel(blur, delta) => {
                let style = &mut self.settings.appearance;
                if blur {
                    style.blur = (i16::from(style.blur) + delta).clamp(0, 100) as u8;
                } else {
                    style.opacity = (i16::from(style.opacity) + delta).clamp(15, 100) as u8;
                }
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::GalleryAppearance => {
                self.view = View::GalleryAppearance;
                self.focus(Action::GalleryOption(0));
            }
            Action::SidebarAppearance => {
                self.view = View::SidebarAppearance;
                self.focus(Action::SidebarMode(self.settings.sidebar));
            }
            Action::SidebarMode(mode) => {
                self.settings.sidebar = mode;
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::SidebarSpeed(speed) => {
                self.settings.sidebar_speed = speed;
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::DisplayResolution => {
                self.settings.display_resolution = match self.settings.display_resolution {
                    DisplayResolution::Auto => DisplayResolution::FullHd,
                    DisplayResolution::FullHd if painter.device.uhd_mode_exposed => {
                        DisplayResolution::Native4k
                    }
                    _ => DisplayResolution::Auto,
                };
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::GalleryOption(index) => {
                let option = match index {
                    0 => &mut self.settings.show_filenames,
                    1 => &mut self.settings.show_capture_dates,
                    2 => &mut self.settings.show_video_duration,
                    _ => &mut self.settings.show_media_types,
                };
                *option = !*option;
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::PhotoInformation => {
                self.view = View::PhotoInformation;
                self.focus(Action::PhotoOption(0));
            }
            Action::PhotoOption(index) => {
                use crate::model::CaptionVisibility;
                let caption = &mut self.settings.photo_caption;
                match index {
                    0 => caption.enabled = !caption.enabled,
                    1 => caption.date = !caption.date,
                    2 => caption.time = !caption.time,
                    3 => caption.location = !caption.location,
                    4 => caption.counter = !caption.counter,
                    5 => caption.slideshow = !caption.slideshow,
                    _ => {
                        caption.visibility = match caption.visibility {
                            CaptionVisibility::Always => CaptionVisibility::Auto,
                            CaptionVisibility::Auto => CaptionVisibility::Hidden,
                            CaptionVisibility::Hidden => CaptionVisibility::Always,
                        }
                    }
                }
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::Diagnostic => {
                self.view = View::Diagnostics;
                self.focus(Action::Pattern);
            }
            Action::VideoPerformance => {
                self.settings.video_performance = !self.settings.video_performance;
                self.save();
            }
            Action::Pattern => {
                self.view = View::Pattern;
                self.focus(Action::Back);
            }
            Action::HealthCheck if !self.health_pending => {
                self.health_check = None;
                self.health_pending = self.work.send(Request::Health(
                    self.source.clone(),
                    self.settings.server.clone(),
                ));
            }
            Action::HealthCheck => {}
            Action::Logout | Action::SidebarLogout => {
                self.sign_out_from = Some(action);
                self.focus(Action::Back);
            }
            Action::ConfirmSignOut => {
                if self.sign_out_from.take().is_some() {
                    let pending = self.settings.forget_pending;
                    if !self.demo_mode && !pending {
                        self.suppress_resume();
                    }
                    // Clears gallery, local credentials and active work before waiting
                    // for DB8; disconnect also attempts to save suppression first.
                    self.disconnect(painter, true);
                    self.welcome();
                    if !pending {
                        self.retry_forget();
                    }
                }
            }
            Action::JumpYear => self.jump(true, 1),
            Action::GalleryYear(year) => self.select_year(year),
            Action::GalleryYearScroll(_) => unreachable!(),
            Action::JumpMonth => self.jump(false, 1),
            Action::Keyboard(i) => self.edit_key(i, painter),
            Action::Previous => {
                if let Some(video) = &mut self.video {
                    video.seek(-10);
                } else {
                    self.advance(-1, now);
                }
            }
            Action::Next => {
                if let Some(video) = &mut self.video {
                    video.seek(10);
                } else {
                    self.advance(1, now);
                }
            }
            Action::Toggle => {
                if let Some(video) = &mut self.video {
                    video.toggle(now);
                }
                if let Some(viewer) = &mut self.viewer {
                    if let Some(slide) = &mut viewer.slide {
                        slide.toggle(now);
                    } else {
                        viewer.slide = Some(Slideshow::new(now, self.settings.interval, false));
                    }
                }
            }
            Action::Fit => {
                if let Some(viewer) = &mut self.viewer {
                    viewer.fill = !viewer.fill;
                }
            }
            Action::Zoom => {
                if let Some(viewer) = &mut self.viewer {
                    viewer.zoom = if viewer.zoom >= 2.5 {
                        1.0
                    } else {
                        viewer.zoom + 0.5
                    };
                    viewer.pan = (0.0, 0.0);
                    if viewer.zoom > 1.0 {
                        viewer.mode = ViewerMode::Pan;
                        viewer.controls = None;
                    }
                }
            }
            Action::Rotate => {
                if let Some(viewer) = &mut self.viewer {
                    viewer.rotation = (viewer.rotation + 1) % 4;
                }
            }
            Action::VideoRotate(direction) => {
                if let Some(playback) = self.video.as_mut().filter(|v| v.can_rotate()) {
                    playback.manual_turns =
                        (playback.manual_turns as i8 + direction).rem_euclid(4) as u8;
                    let (space, id, turns) =
                        (playback.item.space, playback.item.id, playback.manual_turns);
                    if !self.demo_mode {
                        let key = self.preference_key(space, id);
                        if turns == 0 {
                            self.settings.video_orientations.remove(&key);
                        } else {
                            self.settings.video_orientations.insert(key, turns);
                        }
                        self.settings.validate();
                        self.save();
                    }
                }
            }
            Action::Info => {
                if let Some(video) = &mut self.video {
                    video.details = !video.details;
                }
                if let Some(viewer) = &mut self.viewer {
                    viewer.info = !viewer.info;
                }
            }
            Action::CloseViewer => self.close_viewer(),
            Action::DiscoveryRefresh => self.refresh_discovery(true),
            Action::AlbumMap => {
                if matches!(
                    self.shelf.id,
                    Collection::Album(_) | Collection::Place(_) | Collection::Subject(_)
                ) {
                    self.view = View::Map;
                    self.map_from_album = true;
                    self.discovery.filters.date = crate::explore::MapDate::All;
                    self.discovery.cancel();
                    self.discovery.filters.place = None;
                    self.discovery.filters.subject = None;
                    self.map_place_title.clear();
                    let scope = self.collection_space();
                    match self.shelf.id {
                        Collection::Place(id) => {
                            self.discovery.filters.place = Some((scope, id));
                            self.map_place_title = self.shelf.title.clone();
                            self.select_map_album(None, String::new(), now);
                        }
                        Collection::Subject(id) => {
                            let generation = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .map_or(0, |time| (time.as_nanos() as u64) & i64::MAX as u64);
                            self.discovery.filters.subject = Some((scope, id, generation));
                            self.map_place_title = self.shelf.title.clone();
                            self.select_map_album(None, String::new(), now);
                        }
                        Collection::Album(id) => {
                            self.select_map_album(Some((scope, id)), self.shelf.title.clone(), now);
                        }
                        _ => unreachable!(),
                    }
                    self.focus(Action::MapCanvas);
                }
            }
            Action::MapPanel(panel) => {
                self.map_panel = if self.map_panel == panel {
                    crate::explore::MapPanel::None
                } else {
                    panel
                };
                if self.map_panel == crate::explore::MapPanel::Range && self.map_range.is_none() {
                    self.map_range = Some((self.discovery.today, self.discovery.today));
                }
                self.map_date_page = 0;
            }
            Action::MapAlbum(album) => {
                let title = self
                    .discovery
                    .albums
                    .iter()
                    .find(|row| Some((row.scope, row.id)) == album)
                    .map_or_else(String::new, |row| row.title.clone());
                self.select_map_album(album, title, now);
                self.focus(Action::MapCanvas);
            }
            Action::MapAlbumPage(delta) => {
                self.discovery.album_page = self
                    .discovery
                    .album_page
                    .saturating_add_signed(delta as isize)
                    .min(self.discovery.album_total.div_ceil(8).saturating_sub(1));
            }
            Action::MapDatePage(delta) => {
                self.map_date_page = self.map_date_page.saturating_add_signed(delta as isize);
            }
            Action::MapDate(date) => {
                self.discovery.filters.date = date;
                self.map_panel = match date {
                    crate::explore::MapDate::Year(year) => crate::explore::MapPanel::Months(year),
                    _ => crate::explore::MapPanel::None,
                };
                self.map_filters_changed(now);
            }
            Action::MapRangeStep(endpoint, field, delta) => {
                use chrono::{Days, Months};
                let dates = self
                    .map_range
                    .get_or_insert((self.discovery.today, self.discovery.today));
                let date = if endpoint == 0 {
                    &mut dates.0
                } else {
                    &mut dates.1
                };
                let changed = match (field, delta > 0) {
                    (0, true) => date.checked_add_months(Months::new(12)),
                    (0, false) => date.checked_sub_months(Months::new(12)),
                    (1, true) => date.checked_add_months(Months::new(1)),
                    (1, false) => date.checked_sub_months(Months::new(1)),
                    (_, true) => date.checked_add_days(Days::new(1)),
                    (_, false) => date.checked_sub_days(Days::new(1)),
                };
                if let Some(changed) = changed {
                    *date = changed;
                }
            }
            Action::MapRangeApply => {
                if let Some((a, b)) = self.map_range {
                    self.act(
                        Action::MapDate(crate::explore::MapDate::Range(a.min(b), a.max(b))),
                        painter,
                        now,
                    );
                }
            }
            Action::MapRoute => {
                self.discovery.filters.route = !self.discovery.filters.route;
                self.discovery.route.clear();
            }
            Action::MapReset => {
                self.discovery.filters = crate::explore::MapFilters::default();
                self.map_place_title.clear();
                self.discovery.scope = None;
                self.map_range = None;
                self.select_map_album(None, String::new(), now);
            }
            Action::MapScope => {
                self.discovery.scope = match self.discovery.scope {
                    None => Some(Space::Personal),
                    Some(Space::Personal) => Some(Space::Shared),
                    Some(Space::Shared) => Some(Space::Received),
                    Some(Space::Received) => None,
                };
                self.select_map_album(None, String::new(), now);
            }
            Action::MapFit => {
                self.map_fitted = false;
                self.map_saved_at = Some(now);
            }
            Action::MapZoom(delta) => {
                self.discovery.camera.zoom(delta);
                self.discovery.selected = None;
                self.map_fitted = true;
                self.map_saved_at = Some(now);
                self.focus(Action::MapCanvas);
            }
            Action::MapCluster(index) => {
                self.discovery.selected = self.discovery.markers.get(index).map(|_| index);
                self.focus(Action::MapCanvas);
                self.act(Action::MapOpen(false), painter, now);
            }
            Action::MapCanvas => {
                if self.discovery.selected.is_some() {
                    self.act(Action::MapOpen(false), painter, now);
                } else {
                    let rect = crate::ui::map_rect(self);
                    self.discovery.selected = self
                        .discovery
                        .markers
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            let distance = |pos: (f32, f32)| {
                                (pos.0 - rect.cx()).powi(2) + (pos.1 - rect.cy()).powi(2)
                            };
                            distance(a.position).total_cmp(&distance(b.position))
                        })
                        .map(|(index, _)| index);
                    if self.discovery.selected.is_some() {
                        self.act(Action::MapOpen(false), painter, now);
                    }
                }
            }
            Action::MapOpen(slide) => {
                if let Some(cluster) = self
                    .discovery
                    .selected
                    .and_then(|index| self.discovery.markers.get(index))
                {
                    let title = cluster
                        .location_label(&self.discovery.items)
                        .unwrap_or(self.t("Photo locations", "Lokacije fotografij"))
                        .to_owned();
                    if let Some(filter) = cluster.filter {
                        self.indexed_collection(View::Map, title, filter, cluster.count, slide);
                        return;
                    }
                    let members = cluster.members.clone();
                    self.discovery_collection(View::Map, title, &members, slide, now);
                    if !slide && self.view == View::Library && self.shelf.total == Some(1) {
                        self.open_item(0, now);
                    }
                }
            }
            Action::Memory(year, slide) | Action::FeaturedMemory(year, slide) => {
                if let Some(members) = self.discovery.years.get(&year).cloned() {
                    let title = format!("{} · {year}", self.t("On This Day", "Na današnji dan"));
                    if self.discovery.path.is_some() {
                        use chrono::Datelike;
                        let filter = crate::library_index::Filter::Calendar {
                            year,
                            month: self.discovery.today.month(),
                            day: self.discovery.today.day(),
                            shared: self.settings.memories_shared
                                && self.discovery.sharing_validated,
                            videos: self.settings.memories_videos,
                        };
                        self.indexed_collection(
                            self.view,
                            title,
                            filter,
                            self.discovery.counts[&year],
                            slide,
                        );
                    } else {
                        self.discovery_collection(self.view, title, &members, slide, now);
                    }
                }
            }
            Action::HideMemory(year) => {
                if self.settings.hidden_memory_years.len() < 128
                    && !self.settings.hidden_memory_years.contains(&year)
                {
                    self.settings.hidden_memory_years.push(year);
                }
                self.discovery.recalculate(&self.settings);
                self.focus(Action::DiscoveryRefresh);
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::MemoryOption(index) => {
                match index {
                    0 => self.settings.memories_home = !self.settings.memories_home,
                    1 => self.settings.memories_shared = !self.settings.memories_shared,
                    2 => self.settings.memories_videos = !self.settings.memories_videos,
                    4 => self.settings.memories_enabled = !self.settings.memories_enabled,
                    _ => self.settings.hidden_memory_years.clear(),
                }
                self.discovery.recalculate(&self.settings);
                if !self.demo_mode {
                    self.save();
                }
            }
            Action::MemoryPage(delta) => {
                self.discovery.memory_page = self
                    .discovery
                    .memory_page
                    .saturating_add_signed(delta as isize)
                    .min(self.discovery.years.len().div_ceil(6).saturating_sub(1));
            }
        }
        self.dirty = true;
    }

    fn directional(&mut self, dx: i32, dy: i32) {
        if self.support_open {
            return;
        }
        if let Action::GalleryYear(year) = self.focus {
            if dx < 0 {
                self.focus(if self.shelf.items.is_empty() {
                    Action::Search
                } else {
                    Action::Card(self.shelf.focus)
                });
            } else if dy != 0 {
                let years = self.gallery_years();
                if let Some(next) = years
                    .iter()
                    .position(|&value| value == year)
                    .and_then(|current| current.checked_add_signed(dy as isize))
                    .and_then(|index| years.get(index))
                {
                    self.focus(Action::GalleryYear(*next));
                    self.reveal_gallery_year(&years, *next);
                }
            }
            return;
        }
        if self.view == View::Map && self.focus == Action::MapCanvas {
            self.discovery
                .camera
                .pan(f64::from(dx) * 112.0, f64::from(dy) * 112.0);
            self.discovery.selected = None;
            self.map_saved_at = Some(Instant::now());
            self.map_fitted = true;
            self.dirty = true;
            return;
        }
        if self.sidebar_visible()
            && dx == 1
            && matches!(self.focus, Action::Nav(_) | Action::SidebarLogout)
        {
            self.leave_sidebar();
            return;
        }
        if self.sidebar_visible() && dy != 0 {
            if self.focus == Action::SidebarLogout {
                self.sidebar.remote = true;
                if dy < 0 {
                    self.focus(Action::Nav(ABOUT_NAV));
                }
                return;
            }
            if let Action::Nav(nav) = self.focus {
                self.sidebar.remote = true;
                if let Some(position) = SIDEBAR_ORDER.iter().position(|&item| item == nav) {
                    if let Some(next) = position
                        .checked_add_signed(dy as isize)
                        .and_then(|index| SIDEBAR_ORDER.get(index))
                    {
                        self.focus(Action::Nav(*next));
                    } else if dy > 0 {
                        self.focus(Action::SidebarLogout);
                    }
                    return;
                }
            }
        }
        if self.view == View::Library
            && self.shelf.id != Collection::Home
            && self.keyboard.is_none()
            && self.viewer.is_none()
            && self.video.is_none()
        {
            if let Action::Card(index) = self.focus {
                if self.move_gallery(index, dx, dy) {
                    return;
                }
            }
        }
        let origins = self
            .hits
            .iter()
            .find(|hit| hit.action == self.focus)
            .map(|hit| hit.rect);
        let Some(from) = origins else {
            if let Some(first) = self.hits.first() {
                self.focus(first.action);
            }
            return;
        };
        let best = self
            .hits
            .iter()
            .filter_map(|hit| {
                let x = hit.rect.cx() - from.cx();
                let y = hit.rect.cy() - from.cy();
                let along = x * dx as f32 + y * dy as f32;
                let off = (x * dy as f32 + y * dx as f32).abs();
                (along > 10.0).then_some((along + off * 2.4 + off * off / along, hit.action))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, Action::Card(index))) = best {
            self.select_card(index);
        } else if let Some((_, action)) = best {
            if matches!(action, Action::Nav(_) | Action::SidebarLogout) && self.sidebar_visible() {
                self.sidebar.remote = true;
            }
            self.focus(action);
        }
    }

    fn viewer_key(&mut self, key: Key, now: Instant) -> bool {
        let Some(viewer) = &mut self.viewer else {
            return false;
        };
        if viewer.mode == ViewerMode::Toolbar && !viewer.showing_controls(now) {
            viewer.mode = ViewerMode::Browse;
        }
        match (viewer.mode, key) {
            (ViewerMode::Browse, Key::Left | Key::Right) => {
                self.advance(if key == Key::Left { -1 } else { 1 }, now);
            }
            (ViewerMode::Browse | ViewerMode::Pan, Key::Ok | Key::Down)
                if viewer.mode != ViewerMode::Pan || key == Key::Ok =>
            {
                viewer.mode = ViewerMode::Toolbar;
                viewer.controls = Some(now + FRAME_IDLE);
                self.focus(Action::Toggle);
            }
            (ViewerMode::Toolbar | ViewerMode::Pan, Key::Back) | (ViewerMode::Toolbar, Key::Up) => {
                viewer.mode = ViewerMode::Browse;
                viewer.controls = None;
                let index = viewer.index;
                self.focus(Action::Card(index));
            }
            (ViewerMode::Toolbar, Key::Left | Key::Right) => {
                viewer.controls = Some(now + FRAME_IDLE);
                self.directional(if key == Key::Left { -1 } else { 1 }, 0);
            }
            (ViewerMode::Toolbar, Key::Down) => viewer.controls = Some(now + FRAME_IDLE),
            (ViewerMode::Toolbar, Key::Ok) => {
                viewer.controls = Some(now + FRAME_IDLE);
                return false;
            }
            (ViewerMode::Pan, Key::Up | Key::Down | Key::Left | Key::Right) => {
                let limit = (viewer.zoom - 1.0) * 490.0;
                match key {
                    Key::Left => viewer.pan.0 = (viewer.pan.0 + 95.0).min(limit),
                    Key::Right => viewer.pan.0 = (viewer.pan.0 - 95.0).max(-limit),
                    Key::Up => viewer.pan.1 = (viewer.pan.1 + 76.0).min(limit),
                    _ => viewer.pan.1 = (viewer.pan.1 - 76.0).max(-limit),
                }
            }
            (ViewerMode::Browse, Key::Up) => {}
            _ => return false,
        }
        self.dirty = true;
        true
    }

    fn key(&mut self, key: Key, repeat: bool, painter: &mut Painter, now: Instant) {
        if repeat
            && !matches!(
                key,
                Key::Up | Key::Down | Key::Left | Key::Right | Key::Delete
            )
        {
            return;
        }
        if let Some(video) = &mut self.video {
            match key {
                Key::Up => {
                    video.hide_controls();
                    self.dirty = true;
                    return;
                }
                Key::Down | Key::Ok if !video.showing_controls(now) => {
                    video.show_controls(now);
                    self.focus(Action::Toggle);
                    self.dirty = true;
                    return;
                }
                Key::Down | Key::Ok | Key::Left | Key::Right | Key::Info => {
                    video.show_controls(now)
                }
                _ => (),
            }
        }
        if self.viewer_key(key, now) {
            return;
        }
        let editing = self.keyboard.is_some();
        match key {
            Key::Ok => self.act(self.focus, painter, now),
            Key::Back | Key::Stop => self.back(painter),
            Key::Play if !editing => {
                if self.viewer.is_some() || self.video.is_some() {
                    self.act(Action::Toggle, painter, now);
                } else if self.view == View::Library {
                    self.act(Action::Slide, painter, now);
                } else if self.view == View::Map {
                    self.act(Action::MapOpen(true), painter, now);
                }
            }
            Key::Prev | Key::Next if !editing => {
                let dir = if key == Key::Prev { -1 } else { 1 };
                if self.viewer.is_some() || self.video.is_some() {
                    self.act(
                        if dir == -1 {
                            Action::Previous
                        } else {
                            Action::Next
                        },
                        painter,
                        now,
                    );
                } else if self.view == View::Map {
                    self.act(Action::MapZoom(dir), painter, now);
                } else if self.view == View::Library {
                    if self.timeline_grouped() {
                        self.jump(false, dir);
                    } else {
                        self.scroll(dir * 3);
                    }
                }
            }
            Key::Info if self.viewer.is_some() || self.video.is_some() => {
                self.act(Action::Info, painter, now)
            }
            Key::Info if self.view == View::Map => {
                self.focus(Action::MapPanel(crate::explore::MapPanel::Albums))
            }
            Key::Delete if editing => {
                if let Some(kb) = &mut self.keyboard {
                    kb.text.pop();
                }
                self.dirty = true;
            }
            Key::Search
                if self.view == View::Library && self.viewer.is_none() && self.video.is_none() =>
            {
                self.act(Action::Search, painter, now)
            }
            Key::Fullscreen if !sdl::TV => {
                self.fullscreen = !self.fullscreen;
                painter.device.fullscreen(self.fullscreen);
                self.dirty = true;
            }
            Key::Up | Key::Down | Key::Left | Key::Right => {
                let (dx, dy) = match key {
                    Key::Up => (0, -1),
                    Key::Down => (0, 1),
                    Key::Left => (-1, 0),
                    _ => (1, 0),
                };
                self.directional(dx, dy);
            }
            _ => {}
        }
    }

    fn scroll(&mut self, direction: i32) {
        if self.view != View::Library
            || self.shelf.items.is_empty()
            || self.viewer.is_some()
            || self.keyboard.is_some()
        {
            return;
        }
        if self.virtual_index.or(self.shelf.indexed_years).is_some() {
            self.move_gallery(self.shelf.focus, 0, direction.signum());
            return;
        }
        let step = if self.shelf.id == Collection::Home {
            1
        } else {
            self.columns() as i32
        };
        let target = (self.shelf.focus as i32 + direction * step)
            .clamp(0, self.shelf.items.len().saturating_sub(1) as i32);
        self.select_card(target as usize);
    }

    pub fn handle(&mut self, event: Event, painter: &mut Painter, now: Instant) {
        match event {
            Event::Quit(reason) => {
                self.exit_reason = reason;
                self.exit = true;
            }
            Event::Background => {
                #[cfg(feature = "b7-unlock-dev")]
                if self.keyboard.as_ref().is_some_and(|kb| kb.field.is_vault()) {
                    self.end_keyboard(false, painter);
                }
                if !self.suspended {
                    crate::runtime::log("lifecycle", "Application entered background");
                    self.suspended = true;
                    self.stop_phone();
                    if self.view == View::Pair {
                        self.phone_status = crate::pairing::Status::Expired;
                    }
                    self.discovery.cancel();
                    self.store_map_camera();
                    painter.clear_map();
                    self.reset_request();
                    self.work.clear_wanted();
                    painter.trim(16 << 20);
                    if self.video.is_some() {
                        self.close_viewer();
                    }
                    if let Some(slide) = self.viewer.as_mut().and_then(|v| v.slide.as_mut()) {
                        slide.next = None;
                    }
                    if self.setup.busy {
                        self.setup.busy = false;
                        if std::mem::take(&mut self.setup.restoring) {
                            self.session_recovery = true;
                        }
                        self.note(
                            "Connection paused. You can try again.",
                            "Povezava je prekinjena. Poskusite znova.",
                        );
                    }
                }
            }
            Event::Foreground if self.suspended => {
                crate::runtime::log("lifecycle", "Application entered foreground");
                self.suspended = false;
                if let Some(slide) = self.viewer.as_mut().and_then(|v| v.slide.as_mut()) {
                    slide.arm(now);
                }
                if self.view == View::Library && self.shelf.items.is_empty() {
                    self.fetch();
                }
                self.dirty = true;
            }
            Event::Expose | Event::Foreground => self.dirty = true,
            Event::Key(scan, sym, repeat) => {
                self.startup_untouched = false;
                self.last_input = now;
                self.point_at_year(None, now);
                self.key(
                    sdl::key(scan, sym, self.keyboard.is_some()),
                    repeat,
                    painter,
                    now,
                );
            }
            Event::Text(text) => {
                if let Some(kb) = &mut self.keyboard {
                    kb.append(&text);
                    self.dirty = true;
                }
            }
            Event::Wheel(y) => {
                if y != 0 {
                    self.last_input = now;
                    if !self.photo_wheel(y, now) {
                        if self.view == View::Map {
                            self.act(Action::MapZoom(y.signum()), painter, now);
                        } else {
                            self.scroll(-y);
                        }
                    }
                }
            }
            Event::Drag(x, y) if self.view == View::Map => {
                self.last_input = now;
                let viewport = crate::ui::map_rect(self);
                if let Some((old_x, old_y, moved)) = self.map_drag {
                    if moved || (x - old_x).abs() + (y - old_y).abs() >= 4 {
                        self.discovery
                            .camera
                            .pan(f64::from(old_x - x), f64::from(old_y - y));
                        self.discovery.selected = None;
                        self.map_saved_at = Some(now);
                        self.map_fitted = true;
                        self.map_drag = Some((x, y, true));
                        self.dirty = true;
                    }
                } else if viewport.contains(x as f32, y as f32) {
                    self.map_drag = Some((x, y, false));
                }
            }
            Event::Motion(x, y) | Event::Drag(x, y) | Event::Click(x, y) => {
                self.last_input = now;
                let click = matches!(event, Event::Click(..));
                if self.view == View::Map && !click {
                    let hover = self.discovery.markers.iter().position(|marker| {
                        (marker.position.0 - x as f32).powi(2)
                            + (marker.position.1 - y as f32).powi(2)
                            <= 34.0 * 34.0
                    });
                    self.dirty |= self.map_hover != hover;
                    self.map_hover = hover;
                }
                if click && self.map_drag.take().is_some_and(|(_, _, moved)| moved) {
                    return;
                }
                let last_hover = self.sidebar.hovered;
                if self.sidebar_visible()
                    && self
                        .sidebar
                        .pointer(x as f32, y as f32, now, self.settings.sidebar_speed)
                {
                    self.point_at_year(None, now);
                    let hovered = self
                        .hits
                        .iter()
                        .rev()
                        .find(|hit| {
                            matches!(hit.action, Action::Nav(_) | Action::SidebarLogout)
                                && hit.rect.contains(x as f32, y as f32)
                        })
                        .map(|hit| hit.action);
                    if hovered != self.sidebar.hovered {
                        self.sidebar.hovered = hovered;
                        self.dirty = true;
                    }
                    if click {
                        self.sidebar.remote = false;
                        if let Some(action) = hovered {
                            self.act(action, painter, now);
                        }
                    }
                    return;
                }
                self.dirty |= last_hover != self.sidebar.hovered;
                if self.sidebar.hovered.take().is_some() {
                    self.dirty = true;
                }
                if self.sidebar_visible() {
                    self.sidebar.remote = false;
                }
                if let Some(video) = &mut self.video {
                    if click || y >= 790 {
                        let was_visible = video.showing_controls(now);
                        video.show_controls(now);
                        self.dirty = true;
                        if !was_visible {
                            return;
                        }
                    }
                }
                if let Some(viewer) = &mut self.viewer {
                    if (click || y >= 900) && !viewer.showing_controls(now) {
                        viewer.controls = Some(now + FRAME_IDLE);
                        self.dirty = true;
                        return;
                    }
                    if viewer.showing_controls(now) && y >= 900 {
                        viewer.controls = Some(now + FRAME_IDLE);
                    }
                }
                let action = self
                    .hits
                    .iter()
                    .rev()
                    .find(|hit| hit.rect.contains(x as f32, y as f32))
                    .map(|hit| hit.action);
                self.point_at_year(action, now);
                if let Some(action) = action {
                    if click {
                        if let Some(viewer) = &mut self.viewer {
                            viewer.mode = ViewerMode::Toolbar;
                            viewer.controls = Some(now + FRAME_IDLE);
                            self.focus(action);
                        }
                        self.act(action, painter, now);
                    } else if self.viewer.is_none()
                        && !matches!(action, Action::GalleryYearScroll(_))
                    {
                        self.focus(action);
                        if let Action::Card(index) = action {
                            self.shelf.focus = index;
                            self.shelf.selected = action;
                        }
                    }
                }
            }
        }
    }

    pub fn update(&mut self, painter: &mut Painter, now: Instant) {
        #[cfg(feature = "b7-unlock-dev")]
        {
            if !self.suspended {
                self.poll_vault(painter, now);
            }
            if self.vault_gate() {
                return;
            }
        }
        if !self.suspended
            && self
                .login_probe
                .as_ref()
                .is_some_and(|job| job.is_finished())
        {
            self.dirty = true;
            let result = self.login_probe.take().and_then(|job| job.join().ok());
            if let Some(store) = result.flatten() {
                self.accept_login_store(store);
            }
        }
        if self.view == View::Library
            && self.viewer.is_none()
            && self.video.is_none()
            && !self.suspended
        {
            self.repeat_year_arrow(now);
        }
        if self.settings.appearance.theme == Theme::Auto
            && now.saturating_duration_since(self.appearance_sample) >= Duration::from_secs(1)
        {
            self.appearance_sample = now;
            let theme = self.settings.appearance.now();
            self.dirty |= self.theme != theme;
            self.theme = theme;
        }
        if !self.suspended {
            let viewport = (self.view == View::Map && self.viewer.is_none())
                .then(|| crate::ui::map_rect(self));
            let places = self.view == View::Library && self.shelf.id == Collection::Places;
            let visible = self
                .index_cleanup
                .as_ref()
                .is_none_or(|job| job.is_finished())
                && self.video.is_none()
                && self.viewer.is_none()
                && (viewport.is_some()
                    || self.view == View::Memories
                    || places
                    || self.view == View::Library
                        && self.active == 0
                        && self.virtual_index.is_none()
                        && self.settings.memories_home);
            if let (false, Some(filter), Some(source), Some(path)) = (
                self.demo_mode,
                self.year_filter(),
                self.source.as_ref(),
                self.discovery.path.clone(),
            ) {
                let mut selection = self.discovery.filters;
                if let crate::library_index::Filter::Gallery { scope, album, .. } = filter {
                    selection.album = (album != 0).then_some((scope, album));
                    selection.place = None;
                    selection.subject = None;
                }
                self.discovery
                    .start_filtered(source.clone(), false, selection);
                let refresh = self
                    .shelf
                    .year_plan
                    .as_ref()
                    .is_none_or(|plan| !plan.complete)
                    || self
                        .discovery
                        .refreshed
                        .zip(self.shelf.year_requested)
                        .is_some_and(|(done, asked)| done > asked);
                if refresh
                    && self
                        .shelf
                        .year_requested
                        .is_none_or(|since| now.duration_since(since) >= Duration::from_secs(3))
                    && path.is_file()
                    && self.work.send(Request::GalleryYears {
                        path,
                        filter,
                        sort: self.shelf.sort,
                    })
                {
                    self.shelf.year_requested = Some(now);
                }
            } else if visible && !self.demo_mode {
                self.refresh_discovery(false);
            }
            if self.view == View::Library
                && self.shelf.indexed_years.is_some()
                && self.shelf.items.is_empty()
                && !self.shelf.loading
                && self.shelf.next.is_some()
                && self.shelf.error.is_none()
            {
                self.fetch();
            }
            let previous_scan = self.discovery.refreshed;
            self.dirty |=
                self.discovery
                    .update(&self.settings, self.source.as_ref(), visible, viewport);
            if places && !self.demo_mode && self.discovery.refreshed != previous_scan {
                self.places_refresh = true;
            }
            if places
                && self.places_refresh
                && !self.shelf.loading
                && self.shelf.items.is_empty()
                && self.shelf.error.is_none()
            {
                self.places_refresh = false;
                self.shelf.next = Some(0);
                self.fetch();
            }
            self.check_phone(now);
        }
        if self.video.is_some() {
            painter.trim(8 << 20);
        }
        if self.view == View::Map
            && !self.suspended
            && self.video.is_none()
            && self.viewer.is_none()
        {
            let rect = crate::ui::map_rect(self);
            if !self.map_fitted {
                let camera = crate::explore::Camera::fit_points(self.discovery.fit.clone(), rect);
                if let Some(camera) = camera {
                    self.discovery.camera = camera;
                    self.map_fitted = true;
                    self.map_saved_at = Some(now);
                }
            }
            let is_new = self.tiles.is_none();
            let directory = self
                .settings_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."));
            let tiles = self
                .tiles
                .get_or_insert_with(|| crate::tiles::Tiles::new(directory, self.demo_mode));
            let unavailable = tiles.unavailable;
            for _ in 0..4 {
                let Some((tile, image)) = tiles.take() else {
                    break;
                };
                painter.upload_tile(tile, &image);
                self.dirty = true;
            }
            let wanted = crate::tiles::viewport(self.discovery.camera, rect);
            tiles.ask(&wanted, |key| painter.has_tile(key));
            self.dirty |= is_new || unavailable != tiles.unavailable;
            let photo_budget = self.photo_texture_budget(painter);
            if painter.texture_bytes() > photo_budget {
                painter.trim(photo_budget);
            }
        } else if let Some(tiles) = self.tiles.take() {
            crate::runtime::log(
                "map",
                &format!(
                    "Closed map resident_tiles={} pending={} detailed_unavailable={}",
                    painter.tile_count(),
                    tiles.pending(),
                    tiles.unavailable
                ),
            );
            painter.clear_map();
        }
        if self
            .map_saved_at
            .is_some_and(|when| now.saturating_duration_since(when) >= Duration::from_secs(1))
        {
            self.store_map_camera();
        }
        self.dirty |= self.sidebar.tune(
            self.settings.sidebar,
            self.sidebar_visible(),
            self.settings.reduced_motion,
            now,
            self.settings.sidebar_speed,
        );
        self.metrics.elapsed = now.duration_since(self.start).as_secs_f64();
        if now.saturating_duration_since(self.memory_sample) >= Duration::from_secs(1) {
            self.memory_sample = now;
            let available = crate::runtime::available_memory();
            let rss = crate::runtime::memory().0;
            let pressured = available.is_some_and(|kb| kb < 165 * 1024)
                || rss.is_some_and(|kb| kb > 170 * 1024);
            let recovered =
                available.is_none_or(|kb| kb >= 210 * 1024) && rss.is_none_or(|kb| kb < 145 * 1024);
            if self.memory_low && recovered {
                self.memory_recovery.get_or_insert(now);
            } else {
                self.memory_recovery = None;
            }
            let low = crate::sdl::TV
                && (pressured
                    || self.memory_low
                        && self.memory_recovery.is_none_or(|since| {
                            now.saturating_duration_since(since) < Duration::from_secs(12)
                        }));
            if low != self.memory_low {
                self.memory_low = low;
                if low {
                    painter.trim(self.photo_texture_budget(painter));
                }
                crate::runtime::log(
                    "memory",
                    &format!(
                        "{} available_kib={available:?} rss_kib={rss:?}",
                        if low {
                            "Reduced image budget under memory pressure"
                        } else {
                            "Restored normal image budget"
                        }
                    ),
                );
                self.dirty = true;
            }
            if (self.metrics.elapsed as u64).is_multiple_of(10) {
                crate::runtime::log("performance", &format!("present_calls={} inactive_calls={} draw_mean_ms={:.2} present_call_mean_ms={:.2} total_p95_ms={:.2} above_16_67_ms={} active_interval_mean_ms={:?} textures={} cache={}/{}",
                    self.metrics.draws, self.metrics.idle_draws, self.metrics.draw_mean(), self.metrics.present_mean(),
                    self.metrics.p95(), self.metrics.slow_frames, self.metrics.active_interval(),
                    painter.texture_bytes(), self.work.cache_hits, self.work.cache_requests));
                let (disk, nas) = self.work.image_io();
                crate::runtime::log("cache", &format!(
                    "gpu_hits={} demand={} decoded_cpu_hits=0 disk_thumbnail_hits={disk} nas_image_jobs={nas}",
                    self.work.cache_hits, self.work.cache_requests
                ));
            }
        }
        self.dirty |= self.work.retry_visible(now);
        while let Ok((id, reply)) = self.work.reply.try_recv() {
            if id != self.work.generation.load(Ordering::Acquire) {
                if let Reply::Phone(Ok(phone)) = reply {
                    self.work.send(Request::Logout(phone.account.source));
                }
                continue;
            }
            if let Some(start) = self.load_start.take() {
                self.metrics.api_ms = start.elapsed().as_secs_f64() * 1000.0;
            }
            self.dirty = true;
            match reply {
                Reply::Phone(result) => {
                    let Some(pending) = self.phone_pending.take() else {
                        if let Ok(phone) = result {
                            self.work.send(Request::Logout(phone.account.source));
                        }
                        continue;
                    };
                    match result {
                        Ok(mut phone) => {
                            if self.settings.server != pending.server
                                || self.settings.username != pending.user
                            {
                                self.settings.map_camera = None;
                                self.settings.map_scope = None;
                            }
                            self.settings.server = pending.server;
                            self.settings.username = pending.user;
                            self.settings.remember = pending.remember;
                            if crate::sdl::TV {
                                self.settings.trust_device = pending.trust_device;
                            }
                            let mut saved = self.vault_auth() || self.persist_settings();
                            let mut removed = true;
                            if let Some((ticket, password)) = phone.remembered.take() {
                                if saved || crate::sdl::TV {
                                    if let Some(Source::Nas(client)) =
                                        Arc::get_mut(&mut phone.account.source)
                                    {
                                        client.remember_login(ticket, &password);
                                    }
                                }
                            } else if !pending.remember
                                && (!self.vault_auth() || self.login_store.is_some())
                            {
                                removed = self.forget_session();
                            }
                            if self.vault_auth() {
                                self.settings.remember = matches!(&*phone.account.source, Source::Nas(client) if client.remember_available);
                                saved = self.persist_settings();
                            }
                            self.setup = Setup::from_settings(&self.settings);
                            let spaces = phone
                                .account
                                .first_pages
                                .each_ref()
                                .map(|page| matches!(page, Some(Ok(_))));
                            self.open_source(
                                phone.account.source,
                                spaces,
                                phone.account.first_pages,
                                false,
                                painter,
                            );
                            self.report_login_storage(saved);
                            if !removed {
                                self.removal_warning();
                            } else if self.vault_auth()
                                && pending.remember
                                && !self.settings.remember
                            {
                                self.note(
                                    "Storage unavailable. Sign in without saving.",
                                    "Shramba ni dostopna. Prijavite se brez shranjevanja.",
                                );
                            }
                            let _ = pending.result.try_send(Ok(()));
                            self.phone_status = crate::pairing::Status::Complete;
                        }
                        Err(error) => {
                            let _ = pending.result.try_send(Err(error));
                            self.phone_status = crate::pairing::Status::Failed(error);
                        }
                    }
                    self.phone = None;
                }
                Reply::Health(result) => {
                    self.health_pending = false;
                    self.health_check = Some(result);
                }
                Reply::LocalCheck(address, result) => {
                    self.local_check_pending = false;
                    if result.is_ok() && address == self.settings.server {
                        self.settings.local_only = true;
                        if self.persist_settings() {
                            crate::network::apply(&self.settings);
                            self.stop_phone();
                            self.tiles = None;
                            painter.clear_map();
                            self.note("Local only is on.", "Način Samo lokalno je vklopljen.");
                        } else {
                            self.settings.local_only = false;
                            self.note(
                                "Could not save preferences.",
                                "Nastavitev ni bilo mogoče shraniti.",
                            );
                        }
                    } else {
                        self.note(
                            "Configure a reachable local NAS IP in Connection first.",
                            "Najprej v nastavitvah povezave nastavite dosegljivi lokalni IP NAS.",
                        );
                    }
                }
                Reply::Test(result) => {
                    self.setup.busy = false;
                    self.setup.tested = result.is_ok();
                    let pairing = self.phone_address.as_ref().is_some_and(|address| {
                        self.view == View::Connect
                            && self.setup.address().as_deref() == Ok(address.as_str())
                    });
                    if let Err(error) = result {
                        let may_review = self.setup.offer_certificate(error);
                        self.fail(error, painter);
                        if may_review
                            && matches!(error, Error::Tls(issue) if issue.can_start_review())
                            && self.can_inspect_certificate()
                        {
                            // A new Test supersedes any earlier failed sign-in attempt.
                            self.setup.cancel_certificate();
                            self.inspect_certificate();
                        } else {
                            self.phone_address = None;
                        }
                    } else {
                        self.setup.certificate_issue = None;
                        if !pairing
                            && !self.has_account()
                            && !self.settings.forget_pending
                            && self.settings.server.is_empty()
                        {
                            if let Ok(address) = self.setup.address() {
                                self.settings.server = address;
                                self.settings.username.clone_from(&self.setup.user);
                                self.settings.remember = false;
                                if !self.persist_settings() {
                                    self.note(
                                        "Could not save preferences.",
                                        "Nastavitev ni bilo mogoče shraniti.",
                                    );
                                }
                            }
                        }
                        if pairing && self.phone_sign_in_available() {
                            self.open_phone();
                        } else {
                            self.phone_address = None;
                        }
                    }
                }
                Reply::Certificate(address, result) => {
                    self.setup.busy = false;
                    if self.view == View::Connect
                        && self.setup.address().is_ok_and(|current| current == address)
                    {
                        match result {
                            Ok(certificate) => {
                                self.certificate_dialog = Some(CertificateDialog {
                                    address,
                                    certificate,
                                    verifying: true,
                                });
                                self.focus(Action::Back);
                            }
                            Err(error) => self.fail(error, painter),
                        }
                    }
                }
                Reply::Login(result) => {
                    self.setup.busy = false;
                    let restoring = std::mem::take(&mut self.setup.restoring);
                    if restoring {
                        crate::runtime::log(
                            "startup",
                            &format!(
                                "Saved login restoration ms={:.2} outcome={:?}",
                                self.metrics.api_ms,
                                result.as_ref().err()
                            ),
                        );
                        crate::runtime::checkpoint(if result.is_ok() {
                            "Saved login restored"
                        } else {
                            "Saved login requires retry or sign-in"
                        });
                    }
                    match result {
                        Ok(mut account) => {
                            let mut saved = true;
                            let mut remember_failed = false;
                            if !restoring {
                                let address =
                                    self.setup.address().expect("validated sign-in address");
                                if self.settings.server != address
                                    || self.settings.username != self.setup.user
                                {
                                    self.settings.map_camera = None;
                                    self.settings.map_scope = None;
                                    if let Some(cleanup) = self.discovery.clear() {
                                        self.index_cleanup = Some(cleanup);
                                    }
                                }
                                let keep_saved = self.remembered_setup();
                                self.settings.server = address;
                                self.settings.username.clone_from(&self.setup.user);
                                let remember = self.setup.remember || account.remembered.is_some();
                                self.settings.remember = keep_saved;
                                self.settings.trust_device &= keep_saved;
                                crate::network::apply(&self.settings);
                                if let Some((ticket, password)) = account.remembered.take() {
                                    if let Some(Source::Nas(client)) =
                                        Arc::get_mut(&mut account.source)
                                    {
                                        client.remember_login(ticket, &password);
                                        self.settings.remember = client.remember_available;
                                        self.settings.trust_device =
                                            self.settings.remember && self.setup.trust_device;
                                    }
                                }
                                remember_failed = remember && !self.settings.remember;
                                self.setup.remember = self.settings.remember;
                                saved = self.persist_settings();
                            }
                            let source = account.source;
                            let spaces = account
                                .first_pages
                                .each_ref()
                                .map(|page| matches!(page, Some(Ok(_))));
                            if let Some(old) = self.source.take() {
                                self.work.send(Request::Logout(old));
                            }
                            self.setup.password = Zeroizing::default();
                            self.setup.remember_prompt = None;
                            self.setup.remember_consent = None;
                            self.setup.needs_otp = false;
                            self.setup.otp = Zeroizing::default();
                            self.open_source(source, spaces, account.first_pages, false, painter);
                            crate::runtime::log(
                                "session",
                                if restoring && !self.vault_auth() {
                                    "Remembered session validated"
                                } else {
                                    "DSM session established"
                                },
                            );
                            self.error = None;
                            self.note = None;
                            self.report_login_storage(saved);
                            if remember_failed {
                                if self.vault_auth() {
                                    self.note(
                                        "Storage unavailable. Sign in without saving.",
                                        "Shramba ni dostopna. Prijavite se brez shranjevanja.",
                                    );
                                } else {
                                    self.note(
                                        "Private sign-in storage is unavailable. Test connection to retry.",
                                        "Zasebna shramba za prijavo ni na voljo. Za ponovni poskus preizkusite povezavo.",
                                    );
                                }
                            }
                        }
                        Err(error) => {
                            if self.view == View::Connect && self.setup.offer_certificate(error) {
                                self.fail(error, painter);
                                if !restoring && error != Error::Tls(crate::nas_tls::Issue::Changed)
                                {
                                    self.setup.sign_in_after_trust = true;
                                    self.inspect_certificate();
                                } else {
                                    self.setup.cancel_certificate();
                                    self.focus(Action::InspectCertificate);
                                }
                                continue;
                            }
                            if restoring
                                && matches!(
                                    error,
                                    Error::Network
                                        | Error::Dns
                                        | Error::ConnectTimeout
                                        | Error::Refused
                                )
                            {
                                self.session_recovery = true;
                            }
                            if error.needs_code() {
                                self.setup.needs_otp = true;
                                self.setup.otp = Zeroizing::default();
                                self.focus(Action::Field(
                                    if self.setup.password.is_empty()
                                        && !self.can_use_saved_password()
                                    {
                                        Field::Password
                                    } else {
                                        Field::Code
                                    },
                                ));
                            } else {
                                self.setup.password = Zeroizing::default();
                                self.setup.needs_otp = false;
                                self.setup.trust_device = false;
                            }
                            self.fail(error, painter);
                        }
                    }
                }
                Reply::GalleryYears(filter, sort, result) => {
                    if self.year_filter() == Some(filter) && self.shelf.sort == sort {
                        if let Ok(plan) = result {
                            let elapsed = self.shelf.year_requested.map(|asked| {
                                now.saturating_duration_since(asked).as_secs_f64() * 1000.0
                            });
                            crate::runtime::log("gallery", &format!("Year plan seconds_since_entry={:.2} request_ms={elapsed:?} complete={} years={}", self.metrics.elapsed, plan.complete, plan.starts.len()));
                            self.shelf.year_plan = Some(plan);
                            self.dirty = true;
                        }
                    }
                }
                Reply::Page(result) => {
                    self.shelf.loading = false;
                    let preceding = self.shelf.preceding.take();
                    match result {
                        Ok(mut page) => {
                            if let Some(offset) = preceding {
                                page.items.truncate(self.shelf.offset - offset);
                                let added = self.shelf.prepend(offset, page);
                                if let Some(viewer) = &mut self.viewer {
                                    viewer.index += added;
                                    viewer
                                        .seen
                                        .retain(|index| *index + added < self.shelf.items.len());
                                    viewer.seen.iter_mut().for_each(|index| *index += added);
                                }
                                if matches!(self.focus, Action::Card(_)) {
                                    let anchor = self.shelf.pending_column.take();
                                    self.focus(Action::Card(self.shelf.focus));
                                    if let Some(anchor) = anchor.filter(|_| added != 0) {
                                        self.shelf.column_anchor = Some(anchor);
                                        self.move_gallery(self.shelf.focus, 0, -1);
                                    }
                                }
                                self.resume_photo_navigation(now);
                                continue;
                            }
                            if self.virtual_index.is_none() {
                                self.spaces[self.space as usize] = true;
                            }
                            if self.virtual_index.is_none() && self.trail.is_empty() {
                                self.scope_errors[self.space as usize] = None;
                            }
                            let old_offset = self.shelf.offset;
                            if let Some(viewer) = &self.viewer {
                                self.shelf.focus = viewer.index;
                            }
                            self.shelf.add(page);
                            self.prune_shelf();
                            if !self.shelf.items.is_empty() {
                                match self.indexed_autoplay.take() {
                                    Some(true) => self.slideshow(false, now),
                                    Some(false) => self.open_item(0, now),
                                    None => (),
                                }
                            } else if self.indexed_autoplay.is_some() && self.shelf.next.is_some() {
                                self.fetch();
                            }
                            if let Some(identity) = self.shelf.pending_selection {
                                if let Some(index) =
                                    self.shelf.items.iter().position(|item| {
                                        (item.space, item.kind, item.id) == identity
                                    })
                                {
                                    self.shelf.pending_selection = None;
                                    self.shelf.focus = index;
                                    self.shelf.selected = Action::Card(index);
                                    self.reveal();
                                    if self.focus == Action::Sort {
                                        self.focus(Action::Card(index));
                                    }
                                } else if self.shelf.next.is_none() {
                                    self.shelf.pending_selection = None;
                                }
                            }
                            let removed = self.shelf.offset - old_offset;
                            if let Some(anchor) = self.shelf.pending_column.take() {
                                self.shelf.column_anchor = Some(anchor);
                                self.move_gallery(self.shelf.focus, 0, 1);
                            } else if removed > 0 && matches!(self.focus, Action::Card(_)) {
                                self.focus(Action::Card(self.shelf.focus));
                            }
                            if let Some(viewer) = &mut self.viewer {
                                viewer.index -= removed;
                                viewer.seen.retain(|index| *index >= removed);
                                viewer.seen.iter_mut().for_each(|index| *index -= removed);
                            }
                            if self.slide_advance_pending {
                                self.slide_advance_pending = false;
                                if self.viewer.is_some() {
                                    self.advance(1, now);
                                } else {
                                    self.slideshow(self.frame_started, now);
                                }
                            }
                            self.resume_photo_navigation(now);
                        }
                        Err(error) => {
                            if self.virtual_index.is_none()
                                && self.trail.is_empty()
                                && matches!(
                                    self.shelf.id,
                                    Collection::Home | Collection::Timeline | Collection::Albums
                                )
                            {
                                self.scope_errors[self.space as usize] = Some(error);
                            }
                            self.shelf.error = Some(error);
                            self.shelf.preceding = preceding;
                            if let Some(viewer) = &mut self.viewer {
                                viewer.pending_steps = 0;
                            }
                            if error == Error::Network {
                                self.page_retry_after = Some(now + Duration::from_secs(30));
                            }
                            self.fail(error, painter);
                        }
                    }
                }
            }
        }
        for _ in 0..3 {
            let Some(reply) = self.work.next_image() else {
                break;
            };
            if self.suspended {
                continue;
            }
            match reply.result {
                Ok(image) => {
                    self.metrics.decode_ms = reply.decode_ms;
                    let start = Instant::now();
                    if painter
                        .upload_image(
                            reply.key.clone(),
                            &image,
                            self.photo_texture_budget(painter),
                        )
                        .is_err()
                    {
                        self.metrics.errors += 1;
                        self.work.failed.insert(reply.key, (Error::Image, now));
                    } else {
                        if matches!(self.view, View::Welcome | View::Connect)
                            && reply.key.0 == crate::demo::image(0)
                        {
                            crate::runtime::log(
                                "startup",
                                &format!(
                                    "Welcome artwork decode_ms={:.2} upload_ms={:.2}",
                                    reply.decode_ms,
                                    start.elapsed().as_secs_f64() * 1000.0
                                ),
                            );
                        }
                        crate::runtime::log(
                            "texture",
                            &format!(
                                "Uploaded {:?} photo texture {}x{} bytes {} in {:.1} ms",
                                reply.key.1,
                                image.width(),
                                image.height(),
                                image.as_raw().len(),
                                start.elapsed().as_secs_f64() * 1000.0
                            ),
                        );
                    }
                    self.dirty = true;
                }
                Err(error) if error.requires_sign_in() => {
                    self.fail(error, painter);
                }
                Err(Error::Cancelled) => {}
                Err(_) => {
                    self.metrics.errors += 1;
                    self.dirty = true;
                }
            }
        }
        if self.suspended {
            return;
        }
        if self.view == View::Library && self.page_retry_after.is_some_and(|at| at <= now) {
            self.page_retry_after = None;
            self.shelf.error = None;
            self.error = None;
            self.fetch_window(self.shelf.preceding.is_some());
        }
        if self.shelf.items.is_empty() && self.view == View::Library {
            self.fetch();
        }
        if self
            .viewer
            .as_ref()
            .and_then(|v| v.slide.as_ref())
            .is_some_and(|s| s.due(now))
        {
            self.advance(1, now);
        }
        if let Some(viewer) = &mut self.viewer {
            if viewer.controls.is_some_and(|t| t <= now) {
                viewer.controls = None;
                if viewer.mode == ViewerMode::Toolbar {
                    viewer.mode = ViewerMode::Browse;
                }
                self.dirty = true;
            }
        }
        if let Some(video) = &mut self.video {
            if video.tick(now) | video.expire_controls(now) {
                self.dirty = true;
            }
        }
        if let Some(error) = self.video.as_ref().and_then(|video| video.failed()) {
            self.close_viewer();
            if error.requires_sign_in() {
                self.fail(error, painter);
            }
            let en = error_text(Language::En, error);
            let sl = error_text(Language::Sl, error);
            self.note(en, sl);
        }
        if self.viewer.is_none()
            && self.video.is_none()
            && self.keyboard.is_none()
            && self.view == View::Library
            && self.settings.frame_idle_minutes > 0
            && !self.frame_started
            && now.duration_since(self.last_input).as_secs()
                >= self.settings.frame_idle_minutes * 60
        {
            self.frame_started = true;
            self.slideshow(true, now);
        }
        if now.duration_since(self.last_input) < Duration::from_secs(10) && self.viewer.is_none() {
            self.frame_started = false;
        }
    }

    fn fail(&mut self, error: Error, painter: &mut Painter) {
        self.metrics.errors += 1;
        if error.requires_sign_in()
            && self
                .source
                .as_ref()
                .is_some_and(|source| matches!(&**source, Source::Nas(_)))
            && self.view != View::Connect
        {
            self.disconnect(painter, !error.needs_code());
            self.setup.needs_otp = error.needs_code();
            crate::runtime::log("auth", "Interactive sign-in required");
        }
        self.error = Some(error);
        self.dirty = true;
    }

    pub fn image_jobs(&mut self, painter: &Painter, keys: &[ImageKey]) {
        let source = if self.view == View::Welcome || self.view == View::Connect {
            Some(&self.splash)
        } else {
            self.source.as_ref()
        };
        if let Some(source) = source.filter(|_| self.video.is_none()) {
            let (width, height) = painter.device.output();
            let zoom_original = self.settings.photo_quality == PhotoQuality::Original
                && self.viewer.as_ref().is_some_and(|viewer| viewer.zoom > 1.0);
            let limit = if zoom_original && !self.memory_low {
                3840
            } else {
                width
                    .max(height)
                    .clamp(1, if self.memory_low { 1920 } else { 3840 })
            };
            self.work.schedule(
                source,
                keys,
                |key| painter.contains(key),
                painter
                    .device
                    .max_texture
                    .0
                    .min(painter.device.max_texture.1)
                    .max(1) as u32,
                limit as u32,
                self.memory_low,
            );
        } else {
            self.work.clear_wanted();
        }
    }

    fn photo_texture_budget(&self, painter: &Painter) -> usize {
        let allowance = (if self.memory_low {
            36
        } else {
            self.settings.texture_mib
        }) << 20;
        allowance.saturating_sub(painter.map_texture_bytes())
    }

    pub fn viewer_items(&self) -> Option<(&Item, Vec<ImageKey>)> {
        let viewer = self.viewer.as_ref()?;
        let item = self.shelf.items.get(viewer.index)?;
        let mut keys = Vec::new();
        if let Some(current) = &item.image {
            keys.extend(self.quality_keys(current));
        }
        if self.settings.prefetch && !self.memory_low {
            let originals = self.uhd_photo
                || matches!(
                    self.settings.photo_quality,
                    PhotoQuality::High | PhotoQuality::Original
                );
            let ahead_count = if originals { 1 } else { 2 };
            let behind_count = usize::from(!originals);
            let eligible = |index: usize| {
                self.shelf
                    .items
                    .get(index)
                    .filter(|item| {
                        item.kind.media() && item.kind != Kind::Video && self.visible_index(index)
                    })
                    .and_then(|item| item.image.as_ref())
            };
            let ahead = (viewer.index + 1..self.shelf.items.len()).filter_map(eligible);
            let behind = (0..viewer.index).rev().filter_map(eligible);
            let nearby: Vec<_> = if viewer.direction > 0 {
                ahead
                    .take(ahead_count)
                    .chain(behind.take(behind_count))
                    .collect()
            } else {
                behind
                    .take(ahead_count)
                    .chain(ahead.take(behind_count))
                    .collect()
            };
            for image in nearby {
                let quality = if self.settings.photo_quality == PhotoQuality::Fast {
                    Quality::Medium
                } else {
                    Quality::Preview
                };
                keys.push(ImageKey(image.clone(), quality));
            }
        }
        if let Some(previous) = &viewer.previous {
            keys.push(previous.clone());
        }
        Some((item, keys))
    }

    fn quality_keys(&self, image: &ImageRef) -> Vec<ImageKey> {
        let image_key = |quality| ImageKey(image.clone(), quality);
        if image.demo.is_some() {
            return vec![image_key(Quality::Preview)];
        }
        let quality = match self.settings.photo_quality {
            PhotoQuality::Fast => Quality::Medium,
            PhotoQuality::High | PhotoQuality::Original if !self.memory_low => Quality::Full,
            PhotoQuality::Auto if self.uhd_photo && !self.memory_low => Quality::Full,
            _ => Quality::Preview,
        };
        let preview = image_key(Quality::Preview);
        let mut keys = vec![if quality >= Quality::Preview
            && !self.work.failed.contains_key(&preview)
        {
            preview
        } else {
            image_key(Quality::Medium)
        }];
        if quality == Quality::Full {
            let full = image_key(Quality::Full);
            if !self.work.failed.contains_key(&full) {
                keys.push(full);
            }
        }
        keys
    }

    pub fn photo(&mut self, painter: &mut Painter, keys: &[ImageKey], now: Instant) -> bool {
        let Some(viewer) = &mut self.viewer else {
            return false;
        };
        let reference = self
            .shelf
            .items
            .get(viewer.index)
            .and_then(|i| i.image.as_ref());
        let candidate = keys
            .iter()
            .filter(|key| Some(&key.0) == reference && painter.contains(key))
            .max_by_key(|key| key.1)
            .cloned();
        if candidate.is_some() && candidate != viewer.current {
            if viewer.current.is_none() {
                viewer.changed = now;
                if let Some(slide) = &mut viewer.slide {
                    slide.arm(now);
                }
                self.metrics.sharp_ms =
                    now.saturating_duration_since(viewer.requested).as_millis() as u64;
                crate::runtime::log(
                    "viewer",
                    &format!("Photo display ready in {} ms", self.metrics.sharp_ms),
                );
            } else {
                viewer.previous = None;
            }
            viewer.current = candidate;
        }
        let elapsed = now.duration_since(viewer.changed).as_secs_f32();
        let transition = if self.settings.reduced_motion || viewer.slide.is_none() {
            Transition::Cut
        } else {
            self.settings.transition
        };
        let fraction = if transition == Transition::Cut {
            1.0
        } else {
            (elapsed / 0.38).min(1.0)
        };
        let sliding = transition == Transition::Slide && viewer.slide.is_some();
        let moving = transition == Transition::Zoom && viewer.slide.is_some();
        let zoom = if moving {
            viewer.zoom + (elapsed / self.settings.interval as f32).clamp(0.0, 1.0) * 0.055
        } else {
            viewer.zoom
        };
        let previous = viewer
            .previous
            .as_ref()
            .filter(|_| fraction < 1.0 || viewer.current.is_none());
        let mut drawn = false;
        if let Some(previous) = previous {
            drawn |= painter.photo(
                previous,
                Photo {
                    fill: viewer.fill,
                    zoom: viewer.zoom,
                    pan: (if sliding { -1920.0 * fraction } else { 0.0 }, 0.0),
                    turns: viewer.rotation,
                    alpha: 255,
                },
            );
        } else {
            viewer.previous = None;
        }
        if let Some(current) = &viewer.current {
            let pan = (
                viewer.pan.0
                    + if sliding && drawn {
                        1920.0 * (1.0 - fraction)
                    } else {
                        0.0
                    },
                viewer.pan.1,
            );
            drawn |= painter.photo(
                current,
                Photo {
                    fill: viewer.fill,
                    zoom,
                    pan,
                    turns: viewer.rotation,
                    alpha: if sliding || !drawn {
                        255
                    } else {
                        (fraction * 255.0) as u8
                    },
                },
            );
        }
        drawn
    }
}

pub fn error_text(language: Language, error: Error) -> &'static str {
    let (en, sl) = match error {
        Error::Address => (
            "Check the NAS address and port.",
            "Preverite naslov in vrata NAS-a.",
        ),
        Error::LocalOnly => (
            "Local only allows the configured local NAS address. Check Privacy & Security.",
            "Način Samo lokalno dovoljuje nastavljeni lokalni naslov NAS. Preverite Zasebnost in varnost.",
        ),
        Error::Dns => ("The NAS hostname could not be resolved.", "Imena gostitelja NAS ni bilo mogoče razrešiti."),
        Error::Refused => ("The NAS refused the connection. Check the port.", "NAS je zavrnil povezavo. Preverite vrata."),
        Error::ConnectTimeout => ("The NAS connection timed out.", "Povezava z NAS je potekla."),
        Error::HttpProtocol => ("The server sent an invalid HTTP response.", "Strežnik je poslal neveljaven odgovor HTTP."),
        Error::Tls(issue) => {
            use crate::nas_tls::Issue::*;
            match issue {
                Untrusted => ("The NAS certificate issuer is untrusted.", "Izdajatelj potrdila NAS ni zaupanja vreden."),
                Name => ("The NAS certificate does not match this address.", "Potrdilo NAS se ne ujema s tem naslovom."),
                NoIpSan => ("The NAS certificate has no IP address in its identity.", "Potrdilo NAS v identiteti nima naslova IP."),
                Expired => ("The NAS certificate has expired.", "Potrdilo NAS je poteklo."),
                NotYetValid => ("The NAS certificate is not yet valid.", "Potrdilo NAS še ni veljavno."),
                Changed => ("The NAS certificate has changed. Verify the replacement.", "Potrdilo NAS se je spremenilo. Preverite novo potrdilo."),
                TrustStore => ("The saved NAS certificate trust could not be accessed.", "Dostop do shranjenega zaupanja potrdilu NAS ni uspel."),
                ReviewRequired => ("Verify the NAS certificate for this app run.", "Preverite potrdilo NAS za ta zagon aplikacije."),
                Invalid => ("The NAS certificate failed validation.", "Preverjanje veljavnosti potrdila NAS ni uspelo."),
                Der => ("The NAS sent a malformed certificate.", "NAS je poslal nepravilno oblikovano potrdilo."),
                Signature => ("The NAS certificate signature is invalid or unsupported.", "Podpis potrdila NAS je neveljaven ali nepodprt."),
                NoCertificate => ("The NAS did not present a certificate.", "NAS ni predstavil potrdila."),
                Version => ("The NAS and UxPhotos could not agree on a TLS version.", "NAS in UxPhotos nista našla skupne različice TLS."),
                Handshake => ("HTTPS negotiation failed. Check the HTTPS port.", "Pogajanje HTTPS ni uspelo. Preverite vrata HTTPS."),
            }
        }
        Error::Credentials => (
            "DSM rejected the username or password.",
            "DSM je zavrnil uporabniško ime ali geslo.",
        ),
        Error::Otp => (
            "DSM requires a verification code.",
            "DSM zahteva potrditveno kodo.",
        ),
        Error::WrongOtp => (
            "DSM rejected the verification code.",
            "DSM je zavrnil potrditveno kodo.",
        ),
        Error::SetupMfa => (
            "DSM policy requires a verification code. Configure OTP in DSM if needed.",
            "Pravilnik DSM zahteva potrditveno kodo. Po potrebi nastavite OTP v DSM.",
        ),
        Error::AccountDisabled => (
            "This DSM account is disabled.",
            "Ta račun DSM je onemogočen.",
        ),
        Error::BlockedIp => (
            "DSM blocked this device's IP address.",
            "DSM je blokiral naslov IP te naprave.",
        ),
        Error::PasswordChange => (
            "Change the DSM password before signing in here.",
            "Pred prijavo spremenite geslo DSM.",
        ),
        Error::Expired | Error::SessionTimeout => (
                "The session ended. Sign in again.",
                "Seja je potekla. Prijavite se znova.",
        ),
        Error::SavedLogin(issue) => match issue {
            crate::session::Issue::Missing => ("The saved login is missing. Sign in again.", "Shranjena prijava manjka. Prijavite se znova."),
            crate::session::Issue::Permission => ("Private login storage denied access. Sign in again.", "Zasebna shramba je zavrnila dostop. Prijavite se znova."),
            crate::session::Issue::Decryption => ("The saved login could not be decrypted. Sign in again.", "Shranjene prijave ni bilo mogoče dešifrirati. Prijavite se znova."),
            crate::session::Issue::Invalid => ("The saved login is invalid. Sign in again.", "Shranjena prijava je neveljavna. Prijavite se znova."),
            crate::session::Issue::Unavailable => ("Saved login storage is unavailable. Sign in again.", "Shramba prijav ni na voljo. Prijavite se znova."),
        },
        Error::Permission => (
            "This account cannot open this collection.",
            "Ta račun ne more odpreti te zbirke.",
        ),
        Error::Unsupported => (
            "This feature is unavailable on the current server or device.",
            "Ta funkcija v trenutnem strežniku ali napravi ni na voljo.",
        ),
        Error::SortLimit => (
            "This collection exceeds the filename sort limit. Choose a date order.",
            "Zbirka je prevelika za razvrščanje po imenu. Izberite vrstni red po datumu.",
        ),
        Error::Invalid => (
            "The server returned an unexpected response.",
            "Strežnik je vrnil nepričakovan odgovor.",
        ),
        Error::Image => (
            "This photograph could not be opened.",
            "Te fotografije ni bilo mogoče odpreti.",
        ),
        Error::MediaPayload => (
            "DSM did not return a readable original video.",
            "DSM ni vrnil berljivega izvirnega videa.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::VideoBackend => (
            "The TV could not play this video. The gallery is still available.",
            "Televizor ni mogel predvajati videa. Galerija je še vedno na voljo.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::VideoInitialization => (
            "The TV player could not initialize.",
            "TV-predvajalnika ni bilo mogoče zagnati.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::MediaIdUnavailable | Error::MediaIdRegistration => (
            "The TV could not register the video pipeline.",
            "TV ni mogel registrirati video predvajalnika.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::VideoWindowConfiguration => (
            "The TV could not position the video plane.",
            "TV ni mogel postaviti video površine.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::PresentationTimeout => (
            "The TV loaded the video but did not report a frame.",
            "TV je naložil video, vendar ni sporočil slike.",
        ),
        Error::VideoTimeout => (
            "The TV player did not respond in time.",
            "TV-predvajalnik se ni odzval pravočasno.",
        ),
        Error::LegacyCodec => (
            "This video codec has no compatible decoder on this TV.",
            "Za ta video kodek na tem TV-ju ni združljivega dekodirnika.",
        ),
        Error::LegacyLimit => (
            "This legacy video needs more decoding power than the software player allows.",
            "Ta starejši video zahteva več moči za dekodiranje, kot jo dopušča programski predvajalnik.",
        ),
        Error::LegacyResolution => (
            "This legacy video's resolution exceeds the software player's limits.",
            "Ločljivost tega starejšega videa presega omejitve programskega predvajalnika.",
        ),
        Error::LegacyRate => (
            "The software player needs a known frame rate between 1 and 30 frames per second.",
            "Programski predvajalnik zahteva znano hitrost med 1 in 30 sličicami na sekundo.",
        ),
        Error::LegacyPerformance => (
            "Playback stopped after sustained frame loss on this TV.",
            "Predvajanje se je ustavilo zaradi daljšega izpuščanja sličic na tem TV-ju.",
        ),
        Error::LegacyMedia => (
            "The player could not read or decode this legacy recording.",
            "Predvajalnik ne more prebrati ali dekodirati tega starejšega posnetka.",
        ),
        Error::LegacyAudio => (
            "The software player lost its audio output.",
            "Programski predvajalnik je izgubil zvočni izhod.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::VideoLoadTimeout => (
            "The TV accepted the stream but did not complete media loading.",
            "TV je sprejel tok, vendar nalaganje medija ni bilo končano.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::VideoFeedTimeout => (
            "The TV player did not accept the first video packets.",
            "TV-predvajalnik ni sprejel prvih video paketov.",
        ),
        #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
        Error::MediaFragmented => ("Fragmented MP4 playback is unavailable.", "Predvajanje razdrobljenega MP4 ni na voljo."),
        #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
        Error::MediaSampleDescription => ("This video uses unsupported MP4 sample descriptions.", "Ta video uporablja nepodprte opise vzorcev MP4."),
        #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
        Error::NativeVideoCodec => ("This video codec is unavailable on the native player.", "Ta video kodek v izvornem predvajalniku ni na voljo."),
        #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
        Error::MediaContainer => (
            "This media container has no compatible playback path.",
            "Za ta zapis medija ni združljivega predvajalnika.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::VideoUnavailable => (
            "This TV does not expose a compatible native player.",
            "Ta TV ne ponuja združljivega izvornega predvajalnika.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::VideoRecovery => (
            "Video is paused for this launch after an interrupted media session.",
            "Video je pri tem zagonu začasno izklopljen zaradi prekinjene seje.",
        ),
        #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
        Error::VideoProfile => (
            "This video's codec profile or frame rate is outside the native player's range.",
            "Profil kodeka ali hitrost sličic ni v območju izvornega predvajalnika.",
        ),
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        Error::VideoExit => (
            "The TV player closed unexpectedly.",
            "TV-predvajalnik se je nepričakovano zaprl.",
        ),
        Error::Dsm(101 | 120) => (
            "DSM rejected this album request.",
            "DSM je zavrnil zahtevo za album.",
        ),
        Error::Dsm(609) => (
            "This album is no longer available.",
            "Ta album ni več na voljo.",
        ),
        Error::Dsm(801) => (
            "Shared Space is off or this account lacks access.",
            "Skupni prostor je izklopljen ali račun nima dostopa.",
        ),
        Error::Dsm(803) => (
            "This account cannot open this Shared Space folder.",
            "Ta račun ne more odpreti te mape v skupnem prostoru.",
        ),
        Error::Network => (
            "The NAS did not respond. Check the connection and retry.",
            "NAS se ni odzval. Preverite povezavo in poskusite znova.",
        ),
        Error::Cancelled => ("Request cancelled.", "Zahteva preklicana."),
        Error::Dsm(_) => (
            "DSM could not complete this request.",
            "DSM ni mogel dokončati zahteve.",
        ),
    };
    language.say(en, sl)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "b7-unlock-dev")]
    #[test]
    fn vault_ui_lock_prevents_nas_routes_and_login_storage() {
        let mut app = App::new(PathBuf::from("settings.json"), false);
        app.vault_ui = VaultUi::Locked;
        app.login_store = None;
        app.startup(false);
        app.begin_auth(true);
        app.restore_session();
        app.probe_login_store();
        assert_eq!(app.view, View::Welcome);
        assert_eq!(app.focus, Action::Vault);
        assert!(!app.setup.busy && !app.can_save_login() && !app.can_create_vault());
        assert!(app.login_probe.is_none());
        app.vault_ui = VaultUi::Available;
        app.setup.host = "fixture.invalid".into();
        app.setup.user = "fixture".into();
        app.setup.https = false;
        assert!(app.can_choose_remember());
        assert!(app.show_http_login_notice());
        assert!(!app.can_save_login());
    }

    #[cfg(all(feature = "b7-unlock-dev", windows))]
    #[test]
    #[ignore = "requires SDL2.dll alongside the test executable"]
    fn http_connect_with_remember_unlock_and_explicit_relaunch() {
        use crate::{auth::tests::Fixture, encrypted_vault as disk};
        const CHILD: &str = "UXPHOTOS_TEST_VAULT_CONNECT_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "app::tests::http_connect_with_remember_unlock_and_explicit_relaunch",
                ])
                .env(CHILD, "1")
                .env("SDL_VIDEODRIVER", "dummy")
                .env("SDL_RENDER_DRIVER", "software")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        let nas = Fixture::new();
        let root = &nas.directory;
        let settings = root.join("settings.json");
        let path = root.join(disk::FILE_NAME);
        assert!(crate::runtime::private_directory(root));
        crate::nas_tls::init_encrypted(&settings);
        let device =
            crate::sdl::Device::start(false, true, crate::model::DisplayResolution::FullHd, false)
                .unwrap();
        let mut painter = Painter::new(device).unwrap();
        fn wait(app: &mut App, painter: &mut Painter, done: impl Fn(&App) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !done(app) && Instant::now() < deadline {
                app.update(painter, Instant::now());
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                done(app),
                "Connect UI did not settle: {:?} {:?}",
                app.error,
                app.vault_ui
            );
        }
        fn start(app: &mut App, painter: &mut Painter) {
            app.vault_ui = VaultUi::Checking;
            app.login_store = None;
            app.startup(false);
            crate::ui::draw(app, painter, Instant::now(), false);
            painter.present();
            app.first_frame_presented();
            wait(app, painter, |app| app.vault_ui != VaultUi::Checking);
        }
        fn press(app: &mut App, painter: &mut Painter, scan: i32) {
            app.handle(
                crate::sdl::lg_first_press_fixture(scan),
                painter,
                Instant::now(),
            );
        }
        fn click_key(app: &mut App, painter: &mut Painter, key: usize) {
            crate::ui::draw(app, painter, Instant::now(), false);
            let hit = app
                .hits
                .iter()
                .find(|h| h.action == Action::Keyboard(key))
                .unwrap();
            app.handle(
                Event::Click(hit.rect.cx() as i32, hit.rect.cy() as i32),
                painter,
                Instant::now(),
            );
        }
        fn enter_pin(app: &mut App, painter: &mut Painter, field: Field) {
            let keyboard = app.keyboard.as_ref().unwrap();
            assert_eq!(keyboard.field, field);
            assert!(keyboard.text.is_empty());
            crate::ui::draw(app, painter, Instant::now(), false);
            let keys: Vec<_> = app
                .hits
                .iter()
                .filter_map(|hit| {
                    if let Action::Keyboard(id) = hit.action {
                        Some(id)
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(
                keys,
                [1, 2, 3, 4, 5, 6, 7, 8, 9, 43, 0, KEY_DONE, KEY_CANCEL]
            );
            assert_eq!(app.focus, Action::Keyboard(1));
            const OK: i32 = 40;
            const RIGHT: i32 = 79;
            const LEFT: i32 = 80;
            const DOWN: i32 = 81;
            for scan in [OK, RIGHT, OK, RIGHT, OK, DOWN, DOWN, DOWN] {
                press(app, painter, scan);
            }
            assert_eq!(app.focus, Action::Keyboard(KEY_DONE));
            press(app, painter, OK);
            assert_eq!(app.note.unwrap().0, "Enter all four digits.");
            press(app, painter, LEFT);
            assert_eq!(app.focus, Action::Keyboard(0));
            press(app, painter, OK);
            press(app, painter, LEFT);
            assert_eq!(app.focus, Action::Keyboard(43));
            press(app, painter, OK);
            assert_eq!(app.keyboard.as_ref().unwrap().text.len(), 3);
            press(app, painter, RIGHT);
            press(app, painter, OK);
            let mask = app.keyboard.as_ref().unwrap().value();
            assert_eq!(mask.chars().count(), 4);
            assert!(!mask.contains(|c: char| c.is_ascii_digit()));
            if let Some(output) = std::env::var_os("UXPHOTOS_TEST_PIN_CAPTURE_DIR") {
                let output = PathBuf::from(output);
                std::fs::create_dir_all(&output).unwrap();
                crate::ui::draw(app, painter, Instant::now(), false);
                painter
                    .screenshot(&output.join(format!("pin-{field:?}.png")))
                    .unwrap();
            }
            press(app, painter, RIGHT);
            assert_eq!(app.focus, Action::Keyboard(KEY_DONE));
            press(app, painter, OK);
        }
        const PHRASE: &str = "yellow river blue station";
        const PIN: &str = "1230";
        let mut app = App::new(settings.clone(), false);
        start(&mut app, &mut painter);
        assert_eq!(app.vault_ui, VaultUi::Available);
        app.act(Action::Configure, &mut painter, Instant::now());
        let url = crate::synology::server(&nas.url).unwrap();
        app.setup.https = false;
        app.setup.host = url.host_str().unwrap().into();
        app.setup.port = url.port().unwrap().to_string();
        app.setup.user = "fixture-user".into();
        app.setup.password = Zeroizing::new("mock-only-pass".into());
        assert!(app.show_http_login_notice());
        crate::ui::draw(&mut app, &mut painter, Instant::now(), false);
        assert!(app.hits.iter().any(|hit| hit.action == Action::Remember));
        app.handle(Event::Click(300, 660), &mut painter, Instant::now());
        assert_eq!(
            app.keyboard.as_ref().map(|kb| kb.field),
            Some(Field::VaultNew)
        );
        enter_pin(&mut app, &mut painter, Field::VaultNew);
        enter_pin(&mut app, &mut painter, Field::VaultConfirm);
        wait(&mut app, &mut painter, |app| {
            app.vault_ui != VaultUi::Working
        });
        assert_eq!(app.vault_ui, VaultUi::Open);
        assert!(app.setup.remember);
        assert_eq!(nas.count(), 0);
        app.act(Action::Login, &mut painter, Instant::now());
        wait(&mut app, &mut painter, |app| !app.setup.busy);
        assert!(app.error.is_none() && app.has_account() && app.protected_login());
        assert_eq!(nas.count(), 1);
        drop(app);

        let mut app = App::with_settings(
            settings.clone(),
            false,
            crate::runtime::load_settings(&settings),
        );
        start(&mut app, &mut painter);
        assert_eq!(app.vault_ui, VaultUi::Locked);
        assert_eq!(app.keyboard.as_ref().unwrap().field, Field::VaultUnlock);
        let before_wrong_pin = std::fs::read(&path).unwrap();
        app.handle(Event::Text("9999".into()), &mut painter, Instant::now());
        click_key(&mut app, &mut painter, KEY_DONE);
        wait(&mut app, &mut painter, |app| {
            app.vault_ui != VaultUi::Working
        });
        assert_eq!(app.vault_ui, VaultUi::Locked);
        assert_eq!(std::fs::read(&path).unwrap(), before_wrong_pin);
        assert_eq!(nas.count(), 1);
        press(&mut app, &mut painter, 40);
        enter_pin(&mut app, &mut painter, Field::VaultUnlock);
        wait(&mut app, &mut painter, |app| {
            app.vault_ui != VaultUi::Working
        });
        assert_eq!(app.vault_ui, VaultUi::Open);
        assert!(app.view == View::Connect && app.can_use_saved_password() && !app.setup.busy);
        assert!(app.setup.password.is_empty());
        assert_eq!(nas.count(), 1, "unlock never sends an HTTP password");
        app.act(Action::Login, &mut painter, Instant::now());
        wait(&mut app, &mut painter, |app| !app.setup.busy);
        assert!(app.error.is_none() && app.has_account() && app.protected_login());
        assert_eq!(nas.count(), 2, "explicit HTTP sign-in uses fresh DSM auth");
        // DSM uses 106 for timeout, and 107/119 for explicitly invalid sessions.
        for (index, dsm_code) in [106, 107, 119].into_iter().enumerate() {
            nas.expire_with(dsm_code);
            let Some(Source::Nas(client)) = app.source.as_deref() else {
                panic!("synthetic NAS session expected");
            };
            assert_eq!(
                client.request(&|| true, |dsm| dsm.health(&|| true)),
                Err(Error::Expired)
            );
            assert_eq!(
                nas.count(),
                index + 2,
                "DSM {dsm_code} must not send the stored HTTP password"
            );
            app.fail(Error::Expired, &mut painter);
            assert!(
                app.view == View::Connect && app.can_use_saved_password(),
                "DSM {dsm_code} must keep the stored password"
            );
            app.act(Action::Login, &mut painter, Instant::now());
            wait(&mut app, &mut painter, |app| !app.setup.busy);
            assert!(app.error.is_none() && app.has_account() && app.protected_login());
            assert_eq!(nas.count(), index + 3);
        }
        drop(app);

        // Model an upgrade from 1.0.28 with an existing saved account and pin.
        std::fs::remove_file(&path).unwrap();
        let legacy = disk::open(path.clone(), PHRASE, true).unwrap();
        legacy
            .store_login(Some(&crate::session::Record::credentials(
                nas.url.clone(),
                "fixture-user".into(),
                "mock-only-pass".into(),
            )))
            .unwrap();
        let pin_endpoint = "https://127.0.0.1:5001";
        let certificate = crate::nas_tls::Certificate {
            fingerprint: [57; 32],
            subject: "synthetic NAS".into(),
            issuer: "synthetic issuer".into(),
            from: "2026".into(),
            until: "2027".into(),
        };
        legacy
            .store_trust(&std::collections::BTreeMap::from([(
                pin_endpoint.into(),
                certificate,
            )]))
            .unwrap();
        let original = std::fs::read(&path).unwrap();
        drop(legacy);

        let mut app = App::with_settings(
            settings.clone(),
            false,
            crate::runtime::load_settings(&settings),
        );
        start(&mut app, &mut painter);
        assert!(app.vault_needs_old_phrase() && app.keyboard.is_none());
        let unlock_migration = |app: &mut App, painter: &mut Painter| {
            press(app, painter, 40);
            assert_eq!(app.keyboard.as_ref().unwrap().field, Field::VaultLegacy);
            app.handle(Event::Text(PHRASE.into()), painter, Instant::now());
            click_key(app, painter, KEY_DONE);
            wait(app, painter, |app| app.vault_ui != VaultUi::Working);
            assert_eq!(app.vault_ui, VaultUi::Converting);
        };
        unlock_migration(&mut app, &mut painter);
        // Back at PIN setup does not touch the previous encrypted vault.
        press(&mut app, &mut painter, 41);
        assert_eq!(app.vault_ui, VaultUi::Locked);
        assert!(app.vault_legacy.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(nas.count(), 5);
        unlock_migration(&mut app, &mut painter);
        enter_pin(&mut app, &mut painter, Field::VaultNew);
        app.handle(Event::Text("0000".into()), &mut painter, Instant::now());
        click_key(&mut app, &mut painter, KEY_DONE);
        assert_eq!(
            app.note.unwrap().0,
            "PINs did not match. Nothing was changed."
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        enter_pin(&mut app, &mut painter, Field::VaultNew);
        enter_pin(&mut app, &mut painter, Field::VaultConfirm);
        wait(&mut app, &mut painter, |app| {
            app.vault_ui != VaultUi::Working
        });
        assert_eq!(app.vault_ui, VaultUi::Open);
        assert!(!app.vault_needs_old_phrase());
        assert_eq!(
            nas.count(),
            5,
            "conversion cannot send a saved HTTP password"
        );
        assert!(app.can_use_saved_password());
        let migrated = disk::open_pin(path.clone(), PIN).unwrap();
        let login = migrated.login().unwrap().unwrap();
        assert_eq!(login.password, "mock-only-pass");
        assert!(login.is_credential_record());
        assert!(login.session.matches(&nas.url, "fixture-user"));
        assert_eq!(
            migrated.trust().unwrap()[pin_endpoint].fingerprint,
            [57; 32]
        );
        assert!(disk::open_legacy(path.clone(), PHRASE).is_err());
        assert_ne!(std::fs::read(&path).unwrap(), original);

        // A PIN unlock is not a DSM OTP. Render the real Connect form before
        // and after the synthetic NAS changes its policy for this account.
        let code_visible = |app: &mut App, painter: &mut Painter| {
            crate::ui::draw(app, painter, Instant::now(), false);
            app.hits
                .iter()
                .any(|hit| hit.action == Action::Field(Field::Code))
        };
        assert!(!code_visible(&mut app, &mut painter));
        nas.reject_login(403);
        app.act(Action::Login, &mut painter, Instant::now());
        wait(&mut app, &mut painter, |app| !app.setup.busy);
        assert_eq!(app.error, Some(Error::Otp));
        assert!(code_visible(&mut app, &mut painter));
        assert!(!app.can_remember_device());
        for code in ["654321", "123456"] {
            app.setup.otp = Zeroizing::new(code.into());
            app.act(Action::Login, &mut painter, Instant::now());
            wait(&mut app, &mut painter, |app| !app.setup.busy);
            assert!(app.setup.otp.is_empty());
            if code == "654321" {
                assert_eq!(app.error, Some(Error::WrongOtp));
                assert!(code_visible(&mut app, &mut painter));
            }
        }
        assert!(app.has_account() && !app.setup.needs_otp);
        app.act(Action::Logout, &mut painter, Instant::now());
        app.act(Action::ConfirmSignOut, &mut painter, Instant::now());
        assert!(!app.has_account() && !app.settings.remember && !app.settings.forget_pending);
        let reopened = disk::open_pin(path.clone(), PIN).unwrap();
        assert!(reopened.login().unwrap().is_none());
        assert!(reopened.trust().unwrap().contains_key(pin_endpoint));
        drop(app);
        std::fs::remove_file(path).unwrap();
        for name in ["settings.json", "settings.previous.json"] {
            let file = root.join(name);
            if file.exists() {
                std::fs::remove_file(file).unwrap();
            }
        }
    }

    #[cfg(feature = "b7-unlock-dev")]
    #[test]
    fn vault_pin_keyboard_masks_and_accepts_only_four_ascii_digits() {
        for field in [
            Field::VaultNew,
            Field::VaultConfirm,
            Field::VaultUnlock,
            Field::VaultLegacy,
        ] {
            let mut keyboard = Keyboard {
                field,
                text: Zeroizing::default(),
                caps: false,
                special: false,
                visible: true,
                before: Action::Vault,
            };
            keyboard.append("a@123９x49");
            let shown = keyboard.value();
            assert!(!shown.contains(|c: char| c.is_alphanumeric()));
            assert_eq!(
                shown.chars().count(),
                if field.is_vault_pin() { 4 } else { 9 }
            );
            if field.is_vault_pin() {
                assert_eq!(keyboard.text.as_str(), "1234");
            }
        }
    }

    #[test]
    fn fullscreen_wheel_preserves_order_filters_and_gallery_anchor() {
        let now = Instant::now();
        let mut app = App::new(PathBuf::from("settings.json"), false);
        assert!(!app.photo_wheel(1, now));
        app.view = View::Library;
        app.shelf = Shelf::new(Collection::Timeline, String::new());
        let mut items = crate::demo::page(
            Space::Personal,
            Collection::Timeline,
            0,
            &AtomicBool::new(false),
        )
        .items;
        items.truncate(8);
        for item in &mut items {
            item.title = "included".into();
            item.kind = Kind::Photo;
        }
        items[2].title = "excluded".into();
        items[3].kind = Kind::Video;
        app.query = "included".into();
        app.shelf.add(Page {
            items,
            next: None,
            total: None,
        });
        app.open_photo(0, false, false, now);
        assert!(app.viewer.as_ref().unwrap().showing_controls(now));
        assert!(app.photo_wheel(-2, now));
        assert_eq!(app.viewer.as_ref().unwrap().index, 4);
        app.viewer.as_mut().unwrap().mode = ViewerMode::Toolbar;
        assert!(app.photo_wheel(1, now));
        assert_eq!(app.viewer.as_ref().unwrap().index, 1);
        app.viewer.as_mut().unwrap().controls = None;
        assert!(app.photo_wheel(3, now));
        assert_eq!(app.viewer.as_ref().unwrap().index, 0);
        assert!(app.viewer_key(Key::Right, now));
        assert_eq!(app.viewer.as_ref().unwrap().index, 1);
        assert!(app.photo_wheel(-32, now));
        assert_eq!(app.viewer.as_ref().unwrap().index, 7);
        assert!(app.viewer_key(Key::Left, now));
        app.close_viewer();
        assert_eq!(app.shelf.focus, 6);
        assert_eq!(app.focus, Action::Card(6));
    }

    #[test]
    fn fullscreen_wheel_replays_multiple_detents_after_the_same_page() {
        let now = Instant::now();
        let mut app = App::new(PathBuf::from("settings.json"), false);
        let mut photos = crate::demo::page(
            Space::Personal,
            Collection::Timeline,
            0,
            &AtomicBool::new(false),
        )
        .items;
        photos.truncate(9);
        for item in &mut photos {
            item.kind = Kind::Photo;
        }
        let tail = photos.split_off(5);
        app.shelf.add(Page {
            items: photos,
            next: Some(5),
            total: Some(9),
        });
        app.shelf.loading = true;
        app.open_photo(4, false, false, now);
        app.photo_wheel(-3, now);
        app.photo_wheel(1, now);
        assert_eq!(app.viewer.as_ref().unwrap().pending_steps, 2);
        assert_eq!(app.viewer.as_ref().unwrap().index, 4);
        app.shelf.add(Page {
            items: tail,
            next: None,
            total: Some(9),
        });
        app.resume_photo_navigation(now);
        assert_eq!(app.viewer.as_ref().unwrap().index, 6);
        app.photo_wheel(3, now);
        assert_eq!(app.viewer.as_ref().unwrap().index, 3);
    }

    #[test]
    fn save_certificate_does_not_offer_local_enrollment_for_a_hostname_or_http() {
        let mut setup = Setup::from_settings(&Settings::default());
        setup.host = "fixture.invalid".into();
        setup.https = true;
        assert!(!setup.can_review_local_certificate());
        setup.host = "192.0.2.1".into();
        assert!(!setup.can_review_local_certificate());
        setup.host = "192.168.11.16".into();
        setup.https = false;
        assert!(!setup.can_review_local_certificate());
    }

    #[test]
    fn login_consent_needs_two_actions_for_the_exact_endpoint_and_account() {
        let mut setup = Setup::from_settings(&Settings {
            remember: true,
            ..Settings::default()
        });
        setup.host = "fixture.invalid".into();
        setup.user = "one".into();
        assert!(!setup.remember && setup.remember_consent.is_none());
        for https in [true, false] {
            setup.https = https;
            setup.user = "one".into();
            setup.port = if https { "7701" } else { "7700" }.into();
            setup.consent_remember();
            assert!(setup.remember_prompt());
            setup.user = "two".into();
            assert!(!setup.remember_prompt());
            setup.consent_remember();
            assert!(!setup.remember);
            setup.consent_remember();
            assert!(setup.remember);
            assert_eq!(setup.remember_consent, setup.consent_scope());
            setup.port = "7800".into();
            assert_ne!(setup.remember_consent, setup.consent_scope());
            if !https {
                assert!(setup.confirm_http);
            }
            setup.reset_identity();
        }
    }

    #[test]
    fn temporary_sign_out_needs_no_delete_but_possible_http_record_does() {
        assert!(!App::requires_login_removal(
            false,
            "https://fixture.invalid/",
            "one"
        ));
        assert!(!App::requires_login_removal(
            false,
            "http://fixture.invalid/",
            "one"
        ));
        assert!(App::requires_login_removal(
            true,
            "http://fixture.invalid/",
            "one"
        ));
        assert!(!App::requires_login_removal(true, "", ""));
    }

    #[cfg(windows)]
    #[test]
    fn disabling_remember_verifies_removal_and_prevents_restart_restore() {
        let dir =
            std::env::temp_dir().join(format!("uxphotos-disable-remember-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let address = "http://fixture.invalid:7700/";
        let mut app = App::with_settings(
            path.clone(),
            false,
            Settings {
                server: address.into(),
                username: "fixture".into(),
                remember: true,
                trust_device: true,
                ..Settings::default()
            },
        );
        let store = app.login_store.as_ref().unwrap();
        let record = serde_json::from_str(r#"{"session":{"address":"http://fixture.invalid:7700/","username":"fixture","sid":"fixture","token":"fixture"},"password":"synthetic"}"#).unwrap();
        store
            .consented_ticket(address, "fixture")
            .unwrap()
            .save(&record)
            .unwrap();
        assert!(app.remembered_setup());
        assert!(!app.show_http_login_notice());
        app.startup_untouched = false;
        assert!(app.show_http_login_notice());
        app.setup.restoring = true;
        assert!(!app.show_http_login_notice());
        app.setup.restoring = false;
        assert!(app.disable_remember());
        assert!(!app.remembered_setup() && !app.saved_login_possible());
        drop(app);
        let settings = crate::runtime::load_settings(&path);
        assert!(!settings.remember && !settings.trust_device);
        assert!(!crate::session::Store::new(&path)
            .unwrap()
            .exists_for(address, "fixture"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn late_login_store_restores_identity_but_never_overrides_safe_start_or_a_draft() {
        let dir = std::env::temp_dir().join(format!("uxphotos-late-auth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let store = crate::session::Store::new(&path).unwrap();
        let row = serde_json::from_str(r#"{"session":{"address":"https://fixture.invalid:7701/","username":"fixture","sid":"fixture","token":"fixture"},"password":""}"#).unwrap();
        store.login_ticket(false).save(&row).unwrap();
        let mut app = App::new(path, false);
        app.login_store = None;
        app.startup(true);
        app.accept_login_store(store.clone());
        assert_eq!(app.settings.username, "fixture");
        assert_eq!(app.setup.host, "fixture.invalid");
        assert!(app.session_recovery && !app.setup.busy);
        assert!(app.setup.password.is_empty() && app.setup.remember_consent.is_none());
        app.setup.user = "edited".into();
        app.startup_untouched = false;
        app.accept_login_store(store.clone());
        assert_eq!(app.setup.user, "edited");
        app.settings.username = "other".into();
        app.settings.remember = false;
        App::recover_login_identity(&mut app.settings, Some(&store));
        assert!(!app.settings.remember);
        assert_eq!(app.settings.username, "other");
        store.forget().unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn failed_sign_out_removal_survives_restart_and_retry_cannot_erase_another_account() {
        let dir =
            std::env::temp_dir().join(format!("uxphotos-forget-pending-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let mut app = App::with_settings(
            path.clone(),
            false,
            Settings {
                server: "https://fixture.invalid:7701/".into(),
                username: "old-account".into(),
                ..Settings::default()
            },
        );
        let store = app.login_store.take().unwrap();
        let new_record = serde_json::from_str(r#"{"session":{"address":"https://fixture.invalid:7701/","username":"new-account","sid":"fixture","token":"fixture"},"password":""}"#).unwrap();
        store.login_ticket(false).save(&new_record).unwrap();

        app.suppress_resume();
        assert!(app.persist_settings());
        app.retry_forget();
        assert!(app.settings.forget_pending);
        assert!(!app.settings.remember);
        drop(app);

        let settings = crate::runtime::load_settings(&path);
        let mut app = App::with_settings(path, false, settings);
        app.startup(false);
        assert_eq!(app.view, View::Welcome);
        assert_eq!(app.focus, Action::RetryForget);
        assert!(app.setup.password.is_empty() && !app.setup.busy);
        app.restore_session();
        assert!(!app.setup.busy);
        app.open_temporary_login();
        assert_eq!(app.view, View::Connect);
        assert!(app.temporary_login());
        assert!(!app.setup.remember && !app.setup.trust_device);
        app.setup.remember = true; // Defense in depth: even stale controls cannot issue a ticket.
        app.setup.remember_consent = app.setup.consent_scope();
        let address = app.setup.address().unwrap();
        assert!(app.login_ticket(&address).is_none());
        assert!(!app.phone_sign_in_available());
        app.settings.server = "https://other.invalid:7701/".into();
        app.settings.username = "temporary-account".into();
        assert!(app.persist_settings());
        let during_temporary = crate::runtime::load_settings(&app.settings_path);
        assert_eq!(during_temporary.server, "https://fixture.invalid:7701/");
        assert_eq!(during_temporary.username, "old-account");
        assert!(during_temporary.forget_pending && !during_temporary.remember);
        app.retry_forget(); // Cannot delete a different login while in the temporary flow.
        assert!(app.settings.forget_pending);
        app.end_temporary_login();
        assert_eq!(app.settings.username, "old-account");
        app.retry_forget();
        assert!(!app.settings.forget_pending);
        assert!(!app.settings.remember);
        assert_eq!(app.focus, Action::Configure);
        assert_eq!(
            store.ticket().load().unwrap().session.username,
            "new-account"
        );

        // A pending intent for the matching identity does remove the row.
        app.settings.username = "new-account".into();
        app.suppress_resume();
        app.retry_forget();
        assert!(!app.settings.forget_pending);
        assert!(!store.exists());
        for name in [
            "settings.json",
            "settings.previous.json",
            "settings.recovery.json",
        ] {
            let result = std::fs::remove_file(dir.join(name));
            assert!(result.is_ok() || result.unwrap_err().kind() == std::io::ErrorKind::NotFound);
        }
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn startup_routes_keep_saved_connection_after_sign_out() {
        let mut settings = Settings::default();
        assert_eq!(
            StartupRoute::for_settings(&settings, true),
            StartupRoute::Welcome
        );
        settings.server = "https://nas.example:5001/".into();
        settings.username = "test".into();
        settings.remember = false;
        assert_eq!(
            StartupRoute::for_settings(&settings, true),
            StartupRoute::Connect
        );
        settings.remember = true;
        assert_eq!(
            StartupRoute::for_settings(&settings, true),
            StartupRoute::Restore
        );
        assert_eq!(
            StartupRoute::for_settings(&settings, false),
            StartupRoute::Connect
        );
        let path = std::env::temp_dir()
            .join(format!("uxphotos-startup-test-{}", std::process::id()))
            .join("settings.json");
        let mut app = App::with_settings(path, false, settings);
        app.startup(true);
        assert_eq!(app.view, View::Connect);
        assert!(!app.session_recovery);
        assert_eq!(app.setup.host, "nas.example");
        assert!(app.setup.password.is_empty());
        app.settings.remember = false;
        app.welcome();
        assert_eq!(app.view, View::Welcome);
        assert!(!app.session_recovery);
        app.startup(false);
        assert_eq!(app.view, View::Connect);
        assert!(!app.setup.busy);
    }

    #[test]
    fn year_labels_stay_still_and_arrow_repeat_stops_on_exit() {
        let mut app = App::new(PathBuf::from("settings.json"), false);
        app.view = View::Library;
        app.shelf = Shelf::new(Collection::Timeline, String::new());
        let years = (2002..=2026).rev().collect::<Vec<_>>();
        app.shelf.year_plan = Some(crate::library_index::Years {
            starts: years
                .iter()
                .copied()
                .enumerate()
                .map(|(i, year)| (year, i * 72))
                .collect(),
            complete: true,
        });
        let now = Instant::now();
        assert_eq!(app.layout_gallery_years(&years, 12), 0);
        app.point_at_year(Some(Action::GalleryYear(2015)), now);
        app.focus(Action::GalleryYear(2015));
        app.repeat_year_arrow(now + Duration::from_secs(2));
        assert_eq!(app.layout_gallery_years(&years, 12), 0);
        app.point_at_year(Some(Action::GalleryYearScroll(1)), now);
        app.repeat_year_arrow(now + Duration::from_millis(299));
        assert_eq!(app.gallery_year_start(years.len()), 0);
        app.repeat_year_arrow(now + Duration::from_millis(300));
        assert_eq!(app.gallery_year_start(years.len()), 1);
        app.repeat_year_arrow(now + Duration::from_millis(480));
        assert_eq!(app.gallery_year_start(years.len()), 2);
        app.point_at_year(None, now + Duration::from_millis(481));
        app.repeat_year_arrow(now + Duration::from_secs(1));
        assert_eq!(app.gallery_year_start(years.len()), 2);
        app.focus(Action::GalleryYear(2013));
        app.directional(0, 1);
        assert_eq!(app.focus, Action::GalleryYear(2012));
        assert_eq!(app.gallery_year_start(years.len()), 3);
    }

    #[test]
    fn preceding_page_preserves_the_visible_and_focused_items() {
        let mut shelf = Shelf::new(Collection::Videos, String::new());
        let items = |start, count| {
            let mut item = crate::demo::page(
                Space::Personal,
                Collection::Timeline,
                0,
                &AtomicBool::new(false),
            )
            .items
            .remove(0);
            (start..start + count)
                .map(|id| {
                    item.id = id as u64;
                    item.clone()
                })
                .collect()
        };
        shelf.offset = 2000;
        shelf.add(Page {
            items: items(2000, MAX_ITEMS - 8),
            next: Some(2000 + MAX_ITEMS - 8),
            total: Some(31_200),
        });
        shelf.top = 2;
        shelf.focus = 5;
        shelf.selected = Action::Card(5);
        assert_eq!(
            shelf.prepend(
                1928,
                Page {
                    items: items(1928, 73),
                    next: Some(2000),
                    total: None
                }
            ),
            72
        );
        assert_eq!(shelf.items[shelf.top].id, 2002);
        assert_eq!(shelf.items[shelf.focus].id, 2005);
        assert_eq!(shelf.selected, Action::Card(77));
        assert_eq!(shelf.items.len(), MAX_ITEMS);
        assert_eq!(shelf.next, Some(1928 + MAX_ITEMS));
        assert_eq!(shelf.total, Some(31_200));
    }

    #[test]
    fn http_acknowledgment_and_pending_certificate_login_are_reset_on_edits() {
        let mut setup = Setup::from_settings(&Settings::default());
        setup.host = "192.168.10.3".into();
        assert!(setup.acknowledge_transport("https://192.168.10.3:7701/"));
        assert!(!setup.acknowledge_transport("http://192.168.10.3:7700/"));
        assert!(setup.acknowledge_transport("http://192.168.10.3:7700/"));
        setup.sign_in_after_trust = true;
        setup.cancel_certificate();
        assert!(!setup.sign_in_after_trust);
        setup.sign_in_after_trust = true;
        setup.certificate_issue = Some(crate::nas_tls::Issue::Untrusted);
        setup.reset_transport();
        assert!(setup.certificate_issue.is_none() && !setup.sign_in_after_trust);
        assert!(setup.acknowledge_transport("https://192.168.10.3:7701/"));
        assert!(!setup.acknowledge_transport("http://192.168.10.3:7700/"));
    }
    #[test]
    fn keyboard_handles_slovenian_and_numeric_fields() {
        let mut input = Keyboard {
            field: Field::Host,
            text: Zeroizing::default(),
            caps: false,
            special: false,
            visible: true,
            before: Action::Back,
        };
        input.append("čšž");
        assert_eq!(*input.text, "čšž");
        let mut port = Keyboard {
            field: Field::Port,
            text: Zeroizing::default(),
            ..input
        };
        port.append("50a012\na");
        assert_eq!(*port.text, "50012");
    }
    #[test]
    fn slideshow_timer_supports_pause() {
        let now = Instant::now();
        let mut timer = Slideshow::new(now, 5, false);
        assert!(!timer.due(now + Duration::from_secs(4)));
        assert!(timer.due(now + Duration::from_secs(5)));
        timer.toggle(now + Duration::from_secs(5));
        assert!(!timer.due(now + Duration::from_secs(20)));
    }

    #[test]
    fn rapid_manual_selection_replaces_the_current_target_and_drops_outgoing_image() {
        let now = Instant::now();
        let mut app = App::new(PathBuf::from("settings.json"), false);
        app.shelf.add(crate::demo::page(
            Space::Personal,
            Collection::Timeline,
            0,
            &AtomicBool::new(false),
        ));
        app.open_photo(3, false, false, now);
        let original = app.shelf.items[3].image.clone().unwrap();
        app.viewer.as_mut().unwrap().current = Some(ImageKey(original, Quality::Preview));
        app.advance(1, now + Duration::from_millis(5));
        app.advance(1, now + Duration::from_millis(10));
        app.advance(-1, now + Duration::from_millis(15));
        let viewer = app.viewer.as_ref().unwrap();
        assert_eq!(viewer.index, 4);
        assert!(viewer.previous.is_none() && viewer.current.is_none());
        assert_eq!(viewer.direction, -1);
        assert!(!viewer.showing_controls(now + Duration::from_secs(4)));
        let (item, wanted) = app.viewer_items().unwrap();
        assert_eq!(wanted[0].0, *item.image.as_ref().unwrap());
    }

    #[test]
    fn visible_toolbar_does_not_capture_photo_arrows_until_explicit_focus() {
        let now = Instant::now();
        let mut app = App::new(PathBuf::from("settings.json"), false);
        app.shelf.add(crate::demo::page(
            Space::Personal,
            Collection::Timeline,
            0,
            &AtomicBool::new(false),
        ));
        app.open_photo(3, false, false, now);
        assert!(app.viewer.as_ref().unwrap().showing_controls(now));
        assert!(app.viewer_key(Key::Right, now));
        assert_eq!(app.viewer.as_ref().unwrap().index, 4);
        assert!(app.viewer_key(Key::Left, now));
        assert_eq!(app.viewer.as_ref().unwrap().index, 3);
        assert!(app.viewer_key(Key::Down, now));
        assert_eq!(app.viewer.as_ref().unwrap().mode, ViewerMode::Toolbar);
        assert!(app.viewer_key(Key::Right, now));
        assert_eq!(app.viewer.as_ref().unwrap().index, 3);
        assert!(app.viewer_key(Key::Up, now));
        assert_eq!(app.viewer.as_ref().unwrap().mode, ViewerMode::Browse);
        assert!(app.viewer_key(Key::Right, now));
        assert_eq!(app.viewer.as_ref().unwrap().index, 4);
    }

    #[test]
    fn sidebar_arrows_visit_both_sharing_pages_between_library_and_presentation() {
        let mut app = App::new(PathBuf::from("settings.json"), false);
        app.source = Some(app.splash.clone());
        app.view = View::Library;
        app.focus(Action::Nav(6));
        for nav in [
            MAP_NAV,
            MEMORIES_NAV,
            SHARED_NAV,
            RECEIVED_NAV,
            8,
            ABOUT_NAV,
        ] {
            app.directional(0, 1);
            assert_eq!(app.focus, Action::Nav(nav));
        }
        app.directional(0, -1);
        app.directional(0, -1);
        assert_eq!(app.focus, Action::Nav(RECEIVED_NAV));
        assert!(app.sidebar.remote);
        app.shelf.add(crate::demo::page(
            Space::Personal,
            Collection::Home,
            0,
            &AtomicBool::new(false),
        ));
        app.select_card(3);
        app.focus(Action::Nav(RECEIVED_NAV));
        let top = app.shelf.top;
        app.directional(1, 0);
        assert_eq!(app.focus, Action::Card(3));
        assert_eq!(app.shelf.top, top);
        assert!(!app.sidebar.remote);
        assert_eq!(nav_name(Language::Sl, RECEIVED_NAV), "Deljeno z menoj");
    }

    #[test]
    fn received_counter_uses_album_total_before_all_pages_are_loaded() {
        let mut app = App::new(PathBuf::from("settings.json"), false);
        let faults = AtomicBool::new(false);
        app.shelf = Shelf::new(Collection::Album(17), String::new());
        app.shelf.total = Some(256);
        let mut page = crate::demo::page(Space::Received, Collection::Album(17), 0, &faults);
        page.total = None;
        app.shelf.add(page);
        assert_eq!(
            app.collection_position(12).format(Language::En),
            "13 of 256"
        );
        assert_eq!(
            app.collection_position(12).format(Language::Sl),
            "13 od 256"
        );
        app.shelf.add(crate::demo::page(
            Space::Received,
            Collection::Album(17),
            72,
            &faults,
        ));
        assert_eq!(
            app.collection_position(72).format(Language::En),
            "73 of 256"
        );
        app.query = app.shelf.items[12].title.clone();
        assert_eq!(app.collection_position(12).total, None);
    }

    #[test]
    fn timeline_rows_keep_month_boundaries_and_incrementally_deduplicate() {
        let mut app = App::new(PathBuf::from("settings.json"), false);
        app.shelf = Shelf::new(Collection::Timeline, String::new());
        let mut page = crate::demo::page(
            Space::Personal,
            Collection::Timeline,
            0,
            &AtomicBool::new(false),
        );
        page.items.truncate(6);
        page.items[0].time = Some(1_708_041_600); // February 2024
        for item in &mut page.items[1..] {
            item.time = Some(1_705_276_800);
        } // January 2024
        page.next = Some(72);
        app.shelf.add(Page {
            items: page.items.clone(),
            next: page.next,
            total: page.total,
        });
        app.shelf.focus = 3;
        app.shelf.add(page);
        assert_eq!(app.shelf.items.len(), 6);
        assert_eq!(app.shelf.focus, 3);
        assert_eq!(app.shelf.next, Some(72));
        assert_eq!(app.timeline_rows(0), vec![vec![0], vec![1, 2, 3, 4, 5]]);
    }

    #[test]
    fn vertical_gallery_moves_past_third_row_and_restores_column_after_partial_month() {
        for density in [4, 5, 6] {
            let mut app = App::new(PathBuf::from("settings.json"), false);
            app.view = View::Library;
            app.settings.columns = density;
            app.shelf = Shelf::new(Collection::Timeline, String::new());
            let template = crate::demo::page(
                Space::Personal,
                Collection::Timeline,
                0,
                &std::sync::atomic::AtomicBool::new(false),
            )
            .items
            .remove(0);
            let make = |index: usize| {
                let mut item = template.clone();
                item.id = index as u64;
                item.time = Some(if index < density * 3 + 2 {
                    1_798_000_000
                } else {
                    1_795_000_000
                });
                item
            };
            app.shelf.add(Page {
                items: (0..density * 4 + 2).map(make).collect(),
                next: Some(80),
                total: None,
            });
            let column = density - 1;
            app.select_card(column);
            for expected in [
                density + column,
                density * 2 + column,
                density * 3 + 1,
                density * 3 + 2 + column,
            ] {
                app.directional(0, 1);
                assert_eq!(app.focus, Action::Card(expected));
            }
            assert_ne!(app.shelf.top, 0);
            let last = app.shelf.focus;
            app.directional(0, 1);
            assert_eq!(app.focus, Action::Card(last));
            assert_eq!(app.shelf.pending_column, Some(column));
            app.shelf.add(Page {
                items: (last + 1..last + 3).map(make).collect(),
                next: None,
                total: None,
            });
            app.move_gallery(last, 0, 1);
            assert_eq!(app.focus, Action::Card(last + 2));
            app.directional(0, -1);
            assert_eq!(app.focus, Action::Card(last));
            app.directional(0, -1);
            assert_eq!(app.focus, Action::Card(density * 3 + 1));
        }
    }

    #[test]
    fn library_window_remains_bounded_across_all_demo_pages() {
        let mut app = App::new(PathBuf::from("settings.json"), false);
        app.shelf = Shelf::new(Collection::Timeline, String::new());
        let faults = AtomicBool::new(false);
        let mut last = 0;
        while let Some(cursor) = app.shelf.next {
            app.shelf.add(crate::demo::page(
                Space::Personal,
                Collection::Timeline,
                cursor,
                &faults,
            ));
            app.shelf.focus = app.shelf.items.len() - 1;
            app.shelf.selected = Action::Card(app.shelf.focus);
            app.prune_shelf();
            last = app.shelf.items[app.shelf.focus].id;
            assert!(app.shelf.items.len() <= MAX_ITEMS);
        }
        assert_eq!(app.shelf.total, Some(12_000));
        assert_eq!(last, 11_999);
        assert_eq!(app.shelf.offset + app.shelf.focus, 11_999);
    }
}
