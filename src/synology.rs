use crate::model::{Collection, ImageKey, ImageRef, Item, Kind, Quality, Share, SortOrder, Space};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{self, Read};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

const AUTH: &str = "SYNO.API.Auth";
const JSON_CAP: usize = 4 * 1024 * 1024;
const IMAGE_CAP: usize = 24 * 1024 * 1024;
pub const PAGE_SIZE: usize = 72;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Address,
    Network,
    Dns,
    Refused,
    ConnectTimeout,
    HttpProtocol,
    LocalOnly,
    Tls(crate::nas_tls::Issue),
    Invalid,
    Credentials,
    Otp,
    WrongOtp,
    SetupMfa,
    AccountDisabled,
    BlockedIp,
    PasswordChange,
    SessionTimeout,
    Expired,
    SavedLogin(crate::session::Issue),
    Permission,
    Unsupported,
    SortLimit,
    Image,
    MediaPayload,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    VideoBackend,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    VideoInitialization,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    MediaIdUnavailable,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    MediaIdRegistration,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    VideoWindowConfiguration,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    PresentationTimeout,
    VideoTimeout,
    LegacyCodec,
    LegacyLimit,
    LegacyPerformance,
    LegacyResolution,
    LegacyRate,
    LegacyMedia,
    LegacyAudio,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    VideoLoadTimeout,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    VideoFeedTimeout,
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    MediaContainer,
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    MediaFragmented,
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    MediaSampleDescription,
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    NativeVideoCodec,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    VideoUnavailable,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    VideoRecovery,
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    VideoProfile,
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    VideoExit,
    Cancelled,
    Dsm(i64),
}

impl Error {
    pub fn needs_code(self) -> bool {
        matches!(self, Self::Otp | Self::WrongOtp | Self::SetupMfa)
    }

    pub fn requires_sign_in(self) -> bool {
        matches!(
            self,
            Self::Expired
                | Self::SessionTimeout
                | Self::SavedLogin(_)
                | Self::Credentials
                | Self::Otp
                | Self::WrongOtp
                | Self::SetupMfa
                | Self::AccountDisabled
                | Self::BlockedIp
                | Self::PasswordChange
        )
    }
}

#[derive(Clone, Deserialize)]
struct Endpoint {
    path: String,
    #[serde(rename = "minVersion")]
    min: u32,
    #[serde(rename = "maxVersion")]
    max: u32,
}
impl Endpoint {
    fn version(&self, supported: u32) -> Result<u32, Error> {
        let version = self.max.min(supported);
        (version >= self.min && version > 0)
            .then_some(version)
            .ok_or(Error::Unsupported)
    }
}

struct Route {
    base: Url,
    endpoints: HashMap<String, Endpoint>,
}
impl Route {
    fn auth(&self, method: &str) -> Result<(Url, Vec<(String, String)>), Error> {
        let endpoint = self.endpoints.get(AUTH).ok_or(Error::Unsupported)?;
        self.request(AUTH, method, if endpoint.min > 6 { 7 } else { 6 })
    }

    fn request(
        &self,
        api: &str,
        method: &str,
        max: u32,
    ) -> Result<(Url, Vec<(String, String)>), Error> {
        let endpoint = self.endpoints.get(api).ok_or(Error::Unsupported)?;
        let path = &endpoint.path;
        // Discovery is untrusted. Restrict API URLs to CGI files under the selected webapi route.
        if path.is_empty()
            || path.len() > 64
            || !path.ends_with(".cgi")
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-')
        {
            return Err(Error::Invalid);
        }
        Ok((
            self.base.join(path).map_err(|_| Error::Invalid)?,
            vec![
                argument("api", api),
                argument("version", endpoint.version(max)?),
                argument("method", method),
            ],
        ))
    }
}

pub struct Client {
    agent: ureq::Agent,
    media_agent: ureq::Agent,
    dsm: Route,
    photos: Route,
    sid: Zeroizing<String>,
    token: Zeroizing<String>,
    cookie_id: Zeroizing<String>,
    device_id: Zeroizing<String>,
    albums: Arc<Mutex<HashMap<u64, Arc<Share>>>>,
    shared_unavailable: Mutex<Option<Instant>>,
    places: Mutex<PlaceCache>,
}

type PlaceCache = HashMap<Space, (Instant, Arc<Vec<PlaceRecord>>, bool)>;

struct PlaceRecord {
    item: Item,
    country: Option<(u64, String)>,
    region: Option<(u64, String)>,
}

fn place_record(space: Space, raw: &Value) -> Option<PlaceRecord> {
    let item = parse_item(space, Some(Kind::Place), raw)?;
    let country = raw["country_id"]
        .as_u64()
        .zip(limited_text(&raw["country"]))
        .filter(|(_, name)| !name.trim().is_empty());
    let region = limited_text(&raw["first_level"])
        .filter(|name| !name.trim().is_empty())
        .map(|name| {
            let hash = ring::digest::digest(&ring::digest::SHA256, name.as_bytes());
            (
                u64::from_le_bytes(hash.as_ref()[..8].try_into().unwrap()),
                name,
            )
        });
    Some(PlaceRecord {
        item,
        country,
        region,
    })
}

fn place_page(
    records: &[PlaceRecord],
    collection: Collection,
    offset: usize,
    complete: bool,
) -> Page {
    use std::collections::BTreeMap;
    let mut groups = BTreeMap::<u64, (Item, usize, &Item)>::new();
    let mut items = Vec::new();
    for row in records {
        let country = row.country.as_ref();
        let region = row.region.as_ref();
        let group = match collection {
            Collection::Places => country.map(|group| (group, Kind::PlaceCountry)),
            Collection::PlaceCountry(id) if country.is_some_and(|group| group.0 == id) => {
                region.map(|group| (group, Kind::PlaceRegion))
            }
            Collection::PlaceRegion(id, area)
                if country.is_some_and(|group| group.0 == id)
                    && region.is_some_and(|group| group.0 == area) =>
            {
                None
            }
            _ => continue,
        };
        if let Some(((id, title), kind)) = group {
            let (cover, rows, _) = groups.entry(*id).or_insert_with(|| {
                let mut cover = row.item.clone();
                cover.id = *id;
                cover.title.clone_from(title);
                cover.kind = kind;
                cover.count = Some(0);
                (cover, 0, &row.item)
            });
            *rows += 1;
            cover.count = cover
                .count
                .zip(row.item.count)
                .map(|(a, b)| a.saturating_add(b));
            if cover.image.is_none() {
                cover.image.clone_from(&row.item.image);
            }
            if !complete {
                cover.count = None;
            }
        } else {
            items.push(row.item.clone());
        }
    }
    for (item, rows, first) in groups.into_values() {
        items.push(if item.kind == Kind::PlaceRegion && rows == 1 {
            first.clone()
        } else {
            item
        });
    }
    items.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id)));
    let total = items.len();
    Page {
        items: items.into_iter().skip(offset).take(PAGE_SIZE).collect(),
        next: (offset.saturating_add(PAGE_SIZE) < total).then_some(offset + PAGE_SIZE),
        total: Some(total),
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Session {
    pub(crate) address: String,
    pub(crate) username: String,
    sid: String,
    token: String,
    #[serde(default)]
    cookie_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device_id: String,
}

impl Session {
    #[cfg(feature = "b7-unlock-dev")]
    pub fn credential_identity(address: String, username: String) -> Self {
        Self {
            address,
            username,
            sid: String::new(),
            token: String::new(),
            cookie_id: String::new(),
            device_id: String::new(),
        }
    }

    #[cfg(feature = "b7-unlock-dev")]
    pub fn has_session_material(&self) -> bool {
        !self.sid.is_empty()
            || !self.token.is_empty()
            || !self.cookie_id.is_empty()
            || !self.device_id.is_empty()
    }

    pub fn matches(&self, address: &str, username: &str) -> bool {
        self.address == address && self.username == username
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.sid.zeroize();
        self.token.zeroize();
        self.cookie_id.zeroize();
        self.device_id.zeroize();
    }
}

pub fn server(input: &str) -> Result<Url, Error> {
    let input = input.trim();
    let url = if input.contains("://") {
        Url::parse(input)
    } else {
        Url::parse(&format!("https://{input}"))
    }
    .map_err(|_| Error::Address)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.path().ends_with('/')
        || url.port() == Some(0)
    {
        return Err(Error::Address);
    }
    Ok(url)
}

fn argument(key: &str, value: impl ToString) -> (String, String) {
    (key.to_owned(), value.to_string())
}

fn dsm_error(code: i64, auth: bool) -> Error {
    match (code, auth) {
        (400, true) => Error::Credentials,
        (401, true) => Error::AccountDisabled,
        (402, true) => Error::Permission,
        (403, true) => Error::Otp,
        (404, true) => Error::WrongOtp,
        (406, true) => Error::SetupMfa,
        (407, true) => Error::BlockedIp,
        (408..=410, true) => Error::PasswordChange,
        (106, false) => Error::SessionTimeout,
        (107 | 119, false) => Error::Expired,
        (105 | 160 | 602, false) => Error::Permission,
        (801 | 803, false) => Error::Dsm(code),
        (102..=104, _) => Error::Unsupported,
        _ => Error::Dsm(code),
    }
}

fn response(result: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response, Error> {
    match result {
        Ok(r) if (200..300).contains(&r.status()) => Ok(r),
        Ok(_) => Err(Error::Network),
        Err(ureq::Error::Status(401, _)) => Err(Error::Expired),
        Err(ureq::Error::Status(403, _)) => Err(Error::Permission),
        Err(ureq::Error::Status(404, _)) => Err(Error::Unsupported),
        Err(ureq::Error::Transport(error)) => Err(match error.kind() {
            ureq::ErrorKind::Dns => Error::Dns,
            ureq::ErrorKind::BadStatus | ureq::ErrorKind::BadHeader => Error::HttpProtocol,
            _ => crate::nas_tls::transport_error(&error),
        }),
        Err(_) => Err(Error::Network),
    }
}

fn read_bounded(
    response: ureq::Response,
    cap: usize,
    current: &dyn Fn() -> bool,
) -> Result<Vec<u8>, Error> {
    let len = response
        .header("Content-Length")
        .and_then(|n| n.parse::<usize>().ok());
    if len.is_some_and(|n| n > cap) {
        return Err(Error::Invalid);
    }
    let mut body = Vec::with_capacity(len.unwrap_or(16 * 1024).min(cap));
    let mut reader = response.into_reader();
    let mut chunk = [0; 16 * 1024];
    loop {
        if !current() {
            return Err(Error::Cancelled);
        }
        let count = reader.read(&mut chunk).map_err(|_| Error::Network)?;
        if count == 0 {
            return Ok(body);
        }
        if body.len() + count > cap {
            return Err(Error::Invalid);
        }
        body.extend_from_slice(&chunk[..count]);
    }
}

fn envelope(bytes: &[u8], auth: bool) -> Result<Value, Error> {
    envelope_for(bytes, auth, "Unspecified DSM request")
}

fn envelope_for(bytes: &[u8], auth: bool, label: &str) -> Result<Value, Error> {
    let mut value: Value = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
    match value["success"].as_bool() {
        Some(true) => Ok(value["data"].take()),
        Some(false) => {
            let code = value["error"]["code"].as_i64().unwrap_or(-1);
            crate::runtime::api_failure(format!("{label} · DSM {code}"));
            crate::runtime::log(
                "api",
                &format!("{label} response=success:false,error.code:number DSM error code {code}"),
            );
            Err(dsm_error(code, auth))
        }
        None => Err(Error::Invalid),
    }
}

fn discover(agent: &ureq::Agent, base: Url, query: &str) -> Result<Route, Error> {
    let url = base.join("query.cgi").map_err(|_| Error::Address)?;
    let req = agent
        .get(url.as_str())
        .query("api", "SYNO.API.Info")
        .query("version", "1")
        .query("method", "query")
        .query("query", query);
    let data = envelope(&read_bounded(call(req)?, JSON_CAP, &|| true)?, false)?;
    let endpoints = serde_json::from_value(data).map_err(|_| Error::Invalid)?;
    Ok(Route { base, endpoints })
}

fn agent(total_timeout: bool, endpoint: &Url) -> Result<ureq::Agent, Error> {
    // Direct connection: do not inherit an operating system or environment HTTP proxy.
    let mut builder = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(8))
        .timeout_write(Duration::from_secs(8))
        .max_idle_connections_per_host(4)
        .user_agent(concat!("UxPhotos/", env!("CARGO_PKG_VERSION")));
    if total_timeout {
        builder = builder.timeout(Duration::from_secs(15));
    }
    if endpoint.scheme() == "https" {
        let (tls, local) = crate::nas_tls::for_endpoint(endpoint)?;
        builder = builder.tls_config(tls);
        if local {
            // Revalidate the LAN certificate on each new request after a trust change.
            builder = builder.max_idle_connections(0);
        }
    }
    Ok(builder.build())
}

fn call(req: ureq::Request) -> Result<ureq::Response, Error> {
    if !crate::network::nas_allowed(req.url()) {
        return Err(Error::LocalOnly);
    }
    response(req.call())
}

fn send_form(req: ureq::Request, params: &[(String, String)]) -> Result<ureq::Response, Error> {
    if !crate::network::nas_allowed(req.url()) {
        return Err(Error::LocalOnly);
    }
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in params {
        serializer.append_pair(key, value);
    }
    let data = Zeroizing::new(serializer.finish());
    let started = Instant::now();
    let result = req
        .set("Content-Type", "application/x-www-form-urlencoded")
        .send_string(&data);
    if params.len() >= 3 {
        let status = match &result {
            Ok(r) => Some(r.status()),
            Err(ureq::Error::Status(status, _)) => Some(*status),
            _ => None,
        };
        let fields = params
            .iter()
            .skip(3)
            .map(|(key, _)| match key.as_str() {
                "offset" | "limit" | "album_id" | "folder_id" | "id" => format!("{key}:number"),
                "additional" => "additional:array".into(),
                _ => format!("{key}:string"),
            })
            .collect::<Vec<_>>()
            .join(",");
        crate::runtime::log(
            "http",
            &format!(
                "POST {} v{} {} status={status:?} elapsed_ms={} fields=[{fields}]",
                params[0].1,
                params[1].1,
                params[2].1,
                started.elapsed().as_millis()
            ),
        );
    }
    response(result)
}

const PHOTO_APIS: &[&str] = &[
    "Browse.Item",
    "Browse.Album",
    "Browse.Person",
    "Browse.Folder",
    "Browse.Timeline",
    "Browse.RecentlyAdded",
    "Favorite",
    "Thumbnail",
    "Download",
    "Streaming",
    "Sharing.Misc",
    "Sharing.Passphrase",
];

fn routes(agent: &ureq::Agent, root: &Url) -> Result<(Route, Route), Error> {
    let query = [Space::Personal, Space::Shared]
        .into_iter()
        .flat_map(|space| {
            PHOTO_APIS
                .iter()
                .map(move |name| format!("{}.{name}", space.prefix()))
        })
        .collect::<Vec<_>>()
        .join(",");
    let dsm = discover(
        agent,
        root.join("webapi/").map_err(|_| Error::Address)?,
        &format!("{AUTH},SYNO.Core.Sharing.Login,{query}"),
    )?;
    dsm.auth("login")?;
    let alternatives = || {
        discover(
            agent,
            root.join("photo/webapi/").map_err(|_| Error::Address)?,
            &query,
        )
    };
    let photos = if dsm
        .endpoints
        .keys()
        .any(|name| name.ends_with(".Browse.Item"))
    {
        Route {
            base: dsm.base.clone(),
            endpoints: dsm.endpoints.clone(),
        }
    } else {
        alternatives()?
    };
    if ![Space::Personal, Space::Shared].into_iter().any(|s| {
        photos
            .endpoints
            .contains_key(&format!("{}.Browse.Item", s.prefix()))
    }) {
        return Err(Error::Unsupported);
    }
    for (route, name) in [
        (&photos, "SYNO.Foto.Sharing.Misc"),
        (&photos, "SYNO.Foto.Sharing.Passphrase"),
        (&photos, "SYNO.FotoTeam.Browse.Item"),
        (&photos, "SYNO.FotoTeam.Browse.Folder"),
        (&photos, "SYNO.FotoTeam.Browse.Album"),
        (&dsm, "SYNO.Core.Sharing.Login"),
    ] {
        if let Some(endpoint) = route.endpoints.get(name) {
            crate::runtime::log(
                "sharing",
                &format!(
                    "Discovered {name} versions {}–{}",
                    endpoint.min, endpoint.max
                ),
            );
        } else {
            crate::runtime::log("sharing", &format!("{name} unavailable in discovery"));
        }
    }
    Ok((dsm, photos))
}

impl Client {
    pub fn inherit_albums(&mut self, previous: &Self) {
        self.albums = previous.albums.clone();
    }
    pub fn test(address: &str) -> Result<(), Error> {
        let started = Instant::now();
        let endpoint = server(address)?;
        let result = agent(true, &endpoint)
            .and_then(|agent| routes(&agent, &endpoint))
            .map(|_| ());
        crate::runtime::log(
            "connection",
            &format!(
                "DSM discovery took {} ms outcome={:?}",
                started.elapsed().as_millis(),
                result.as_ref().err()
            ),
        );
        result
    }

    #[cfg(test)]
    pub fn login(address: &str, username: &str, password: &str, otp: &str) -> Result<Self, Error> {
        Self::login_device(address, username, password, otp, None)
    }

    // Some("") requests registration after OTP. A nonempty ID requests DSM's
    // existing device authorization. The user may always be challenged again.
    pub fn login_device(
        address: &str,
        username: &str,
        password: &str,
        otp: &str,
        device: Option<&str>,
    ) -> Result<Self, Error> {
        crate::runtime::log("auth", "Beginning DSM login");
        let endpoint = server(address)?;
        let media_agent = agent(false, &endpoint)?;
        let agent = agent(true, &endpoint)?;
        let (dsm, photos) = routes(&agent, &endpoint)?;
        let (url, mut params) = dsm.auth("login")?;
        params.extend([
            argument("account", username),
            argument("session", "webui"),
            argument("format", "cookie"),
            argument("enable_syno_token", "yes"),
        ]);
        let start = params.len();
        params.push(argument("passwd", password));
        if !otp.is_empty() {
            params.push(argument("otp_code", otp));
        }
        let device = device.filter(|id| {
            !cfg!(feature = "b7-unlock-dev")
                && endpoint.scheme() == "https"
                && params[1].1.parse::<u32>().is_ok_and(|version| version >= 6)
                && if id.is_empty() {
                    !otp.is_empty()
                } else {
                    valid_header_secret(id)
                }
        });
        if let Some(id) = device {
            params.push(argument("device_name", "UxPhotos TV"));
            if id.is_empty() {
                params.push(argument("enable_device_token", "yes"));
            } else {
                params.push(argument("device_id", id));
            }
        }
        let label = format!("{AUTH} v{} login", params[1].1);
        let result = send_form(agent.post(url.as_str()), &params);
        for (_, value) in &mut params[start..] {
            zeroize::Zeroize::zeroize(value);
        }
        let response = result?;
        let cookie_id = cookie_value(&response, "id=");
        let body = Zeroizing::new(read_bounded(response, JSON_CAP, &|| true)?);
        let data = envelope_for(&body, true, &label)?;
        let sid = data["sid"]
            .as_str()
            .filter(|s| valid_header_secret(s))
            .or_else(|| cookie_id.as_deref().map(String::as_str))
            .ok_or(Error::Invalid)?
            .to_owned();
        let token = data["synotoken"].as_str().unwrap_or("");
        if !token.is_empty() && !valid_header_secret(token) {
            return Err(Error::Invalid);
        }
        let cookie_id = cookie_id.unwrap_or_else(|| Zeroizing::new(sid.clone()));
        let registered = device
            .and_then(|id| {
                data["did"]
                    .as_str()
                    .filter(|value| valid_header_secret(value))
                    .or_else(|| (!id.is_empty()).then_some(id))
            })
            .unwrap_or("");
        crate::runtime::log(
            "auth",
            match (device, registered.is_empty()) {
                (None, _) => "DSM device authorization not requested",
                (Some(""), true) => "DSM did not return a usable trusted-device identifier",
                (Some(""), false) => "DSM issued a trusted-device identifier",
                (Some(_), _) => "DSM login succeeded after sending the saved device identifier",
            },
        );
        Ok(Self {
            agent,
            media_agent,
            dsm,
            photos,
            sid: Zeroizing::new(sid),
            token: Zeroizing::new(token.to_owned()),
            cookie_id,
            device_id: Zeroizing::new(registered.to_owned()),
            albums: Arc::default(),
            places: Mutex::default(),
            shared_unavailable: Mutex::default(),
        })
    }

    pub fn session(&self, address: &str, username: &str) -> Session {
        Session {
            address: address.to_owned(),
            username: username.to_owned(),
            sid: self.sid.to_string(),
            token: self.token.to_string(),
            cookie_id: self.cookie_id.to_string(),
            device_id: self.device_id.to_string(),
        }
    }

    pub fn resume(saved: Session, address: &str, username: &str) -> Result<Self, Error> {
        if saved.address != address
            || saved.username != username
            || !valid_header_secret(&saved.sid)
            || (!saved.token.is_empty() && !valid_header_secret(&saved.token))
            || (!saved.cookie_id.is_empty() && !valid_header_secret(&saved.cookie_id))
        {
            return Err(Error::Expired);
        }
        let endpoint = server(address)?;
        let media_agent = agent(false, &endpoint)?;
        let agent = agent(true, &endpoint)?;
        let (dsm, photos) = routes(&agent, &endpoint)?;
        let mut client = Self {
            agent,
            media_agent,
            dsm,
            photos,
            sid: Zeroizing::new(saved.sid.clone()),
            token: Zeroizing::new(saved.token.clone()),
            cookie_id: Zeroizing::new(if saved.cookie_id.is_empty() {
                saved.sid.clone()
            } else {
                saved.cookie_id.clone()
            }),
            device_id: Zeroizing::new(saved.device_id.clone()),
            albums: Arc::default(),
            places: Mutex::default(),
            shared_unavailable: Mutex::default(),
        };
        // DSM token refresh uses the existing session. It cannot renew a revoked SID.
        if let Ok((url, mut args)) = client.dsm.auth("token") {
            args.push(argument("_sid", &*client.sid));
            let cookie = Zeroizing::new(format!("id={}", *client.cookie_id));
            let result = send_form(
                client.agent.post(url.as_str()).set("Cookie", &cookie),
                &args,
            );
            args.last_mut().unwrap().1.zeroize();
            let label = format!("{AUTH} v{} token", args[1].1);
            let outcome = result
                .and_then(|r| read_bounded(r, JSON_CAP, &|| true))
                .and_then(|bytes| envelope_for(&Zeroizing::new(bytes), false, &label));
            crate::runtime::log(
                "auth",
                &format!(
                    "Saved session validation token outcome={:?}",
                    outcome.as_ref().err()
                ),
            );
            match outcome {
                Ok(data) => {
                    if let Some(token) = data["synotoken"]
                        .as_str()
                        .filter(|s| valid_header_secret(s))
                    {
                        client.token = Zeroizing::new(token.to_owned());
                    }
                }
                Err(error @ (Error::Expired | Error::SessionTimeout)) => return Err(error),
                Err(_) => {} // A protected Photos read is still required before restoring Home.
            }
        }
        Ok(client)
    }

    fn req(&self, url: &Url, post: bool) -> ureq::Request {
        let req = if post {
            self.agent.post(url.as_str())
        } else {
            self.agent.get(url.as_str())
        };
        self.auth_headers(req)
    }

    fn auth_headers(&self, req: ureq::Request) -> ureq::Request {
        let cookie = Zeroizing::new(format!("id={}", *self.cookie_id));
        let req = req.set("Cookie", &cookie);
        if self.token.is_empty() {
            req
        } else {
            req.set("X-SYNO-TOKEN", &self.token)
        }
    }

    pub fn logout(&self) {
        if let Ok((url, mut args)) = self.dsm.auth("logout") {
            args.push(argument("session", "webui"));
            args.push(argument("_sid", &*self.sid));
            let result = send_form(self.req(&url, true), &args)
                .and_then(|response| read_bounded(response, JSON_CAP, &|| true))
                .and_then(|body| envelope_for(&body, false, "SYNO.API.Auth logout"));
            zeroize::Zeroize::zeroize(&mut args.last_mut().unwrap().1);
            crate::runtime::log("session", &format!("DSM logout outcome={:?}", result.err()));
        }
    }

    pub fn health(&self, current: &dyn Fn() -> bool) -> Result<(), Error> {
        self.json(
            Space::Personal,
            "Browse.Item",
            "list",
            vec![argument("limit", 1), argument("offset", 0)],
            current,
        )
        .map(|_| ())
    }

    fn json(
        &self,
        space: Space,
        resource: &str,
        method: &str,
        args: Vec<(String, String)>,
        current: &dyn Fn() -> bool,
    ) -> Result<Value, Error> {
        let api = format!("{}.{resource}", space.prefix());
        let (url, query) = self.photos.request(
            &api,
            method,
            if matches!(resource, "Sharing.Misc" | "Browse.Concept") {
                2
            } else {
                1
            },
        )?;
        self.call_json(self.req(&url, true), &api, space, query, args, current)
    }

    fn call_json(
        &self,
        req: ureq::Request,
        api: &str,
        space: Space,
        mut query: Vec<(String, String)>,
        args: Vec<(String, String)>,
        current: &dyn Fn() -> bool,
    ) -> Result<Value, Error> {
        let started = Instant::now();
        let label = format!("{api} v{} {} scope={space:?}", query[1].1, query[2].1);
        query.extend(args);
        query.push(argument("_sid", &*self.sid));
        let result = send_form(req, &query);
        for (key, value) in &mut query {
            if matches!(key.as_str(), "_sid" | "passphrase") {
                value.zeroize();
            }
        }
        let result = result.and_then(|response| {
            let status = response.status();
            let bytes = read_bounded(response, JSON_CAP, current)?;
            crate::runtime::log(
                "http",
                &format!(
                    "{label} status={status} bytes={} elapsed_ms={}",
                    bytes.len(),
                    started.elapsed().as_millis()
                ),
            );
            envelope_for(&bytes, false, &label)
        });
        crate::runtime::log(
            "api",
            &format!("{label} outcome={:?}", result.as_ref().err()),
        );
        result
    }

    fn album_items(
        &self,
        space: Space,
        args: Vec<(String, String)>,
        current: &dyn Fn() -> bool,
    ) -> Result<Value, Error> {
        let api = format!("{}.Browse.Item", space.prefix());
        let (url, query) = self.photos.request(&api, "list", 2)?;
        let version = query[1].1.clone();
        match self.call_json(
            self.req(&url, true),
            &api,
            space,
            query,
            args.clone(),
            current,
        ) {
            Err(Error::Dsm(103)) if version == "2" && current() => {
                self.json(space, "Browse.Item", "list", args, current)
            }
            result => result,
        }
    }

    pub fn page(
        &self,
        space: Space,
        list: Collection,
        offset: usize,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        self.page_ordered(space, list, offset, list.default_sort(), current)
    }

    pub fn clear_scope_failure(&self) {
        *self.shared_unavailable.lock().unwrap() = None;
    }

    pub fn page_ordered(
        &self,
        space: Space,
        list: Collection,
        offset: usize,
        sort: SortOrder,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        if space == Space::Received {
            return self.received(list, offset, sort, false, current);
        }
        if space == Space::Shared
            && self
                .shared_unavailable
                .lock()
                .unwrap()
                .is_some_and(|at| at.elapsed() < Duration::from_secs(60))
        {
            return Err(Error::Dsm(801));
        }
        let result = self.library_page(space, list, offset, sort, false, current);
        if space == Space::Shared && matches!(result, Err(Error::Dsm(801))) {
            *self.shared_unavailable.lock().unwrap() = Some(Instant::now());
        }
        result
    }

    fn library_page(
        &self,
        space: Space,
        list: Collection,
        offset: usize,
        sort: SortOrder,
        discovery: bool,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        if matches!(
            list,
            Collection::Places | Collection::PlaceCountry(_) | Collection::PlaceRegion(_, _)
        ) {
            return self.browse_places(space, list, offset, current);
        }
        let mut args = vec![argument("offset", offset), argument("limit", PAGE_SIZE)];
        let (resource, kind) = match list {
            Collection::Albums => ("Browse.Album", Some(Kind::Album)),
            Collection::People => ("Browse.Person", Some(Kind::Person)),
            Collection::Subjects => ("Browse.Concept", Some(Kind::Subject)),
            Collection::Folders(parent) => {
                if let Some(id) = parent {
                    args.push(argument("id", id));
                } else if space == Space::Personal {
                    args.push(argument("id", 0));
                }
                ("Browse.Folder", Some(Kind::Folder))
            }
            Collection::Favorites => ("Browse.Item", None),
            Collection::Home if space == Space::Personal => ("Browse.RecentlyAdded", None),
            _ => ("Browse.Item", None),
        };
        if matches!(list, Collection::People | Collection::Subjects) {
            args.push(argument("additional", r#"["thumbnail"]"#));
        }
        if list == Collection::Subjects {
            args.push(argument("show_hidden", false));
        }
        if kind.is_none() {
            args.extend([
                argument(
                    "additional",
                    if discovery {
                        r#"["thumbnail","resolution","gps","address","geocoding_id"]"#
                    } else {
                        r#"["thumbnail","resolution","video_meta","exif","gps","address","geocoding_id"]"#
                    },
                ),
                argument("sort_by", "takentime"),
                argument("sort_direction", sort.direction()),
            ]);
        }
        match list {
            Collection::Album(id) => args.push(argument("album_id", id)),
            Collection::Person(id) => args.push(argument("person_id", id)),
            Collection::Subject(id) => args.push(argument("concept_id", id)),
            Collection::Place(id) => args.push(argument("geocoding_id", id)),
            Collection::FolderItems(id) => args.push(argument("folder_id", id)),
            Collection::Videos => args.push(argument("type", "video")),
            _ => {}
        }
        let fetch = |mut args: Vec<(String, String)>| {
            if list == Collection::Favorites {
                let api = format!("{}.Browse.Item", space.prefix());
                let (url, query) = self.photos.request(&api, "list", 7)?;
                if query[1].1 != "7" {
                    return Err(Error::Unsupported);
                }
                args.push(argument("favorite_only", "true"));
                self.call_json(self.req(&url, true), &api, space, query, args, current)
            } else if matches!(list, Collection::Album(_)) {
                self.album_items(space, args, current)
            } else if matches!(list, Collection::Subject(_) | Collection::Place(_)) {
                let api = format!("{}.Browse.Item", space.prefix());
                let version = if matches!(list, Collection::Place(_)) {
                    2
                } else {
                    7
                };
                let (url, query) = self.photos.request(&api, "list", version)?;
                if query[1].1 != version.to_string() {
                    return Err(Error::Unsupported);
                }
                self.call_json(self.req(&url, true), &api, space, query, args, current)
            } else if list == Collection::Subjects {
                let api = format!("{}.Browse.Concept", space.prefix());
                let (url, query) = self.photos.request(&api, "list", 2)?;
                if query[1].1 != "2" {
                    return Err(Error::Unsupported);
                }
                self.call_json(self.req(&url, true), &api, space, query, args, current)
            } else if list == Collection::Folders(None) && space == Space::Shared {
                self.json(space, resource, "list_parents", args, current)
            } else if list == Collection::Home && space == Space::Personal {
                match self.json(space, resource, "list", args.clone(), current) {
                    Err(Error::Unsupported) => {
                        self.json(space, "Browse.Item", "list", args, current)
                    }
                    result => result,
                }
            } else {
                self.json(space, resource, "list", args, current)
            }
        };
        let result = match fetch(args.clone()) {
            Err(Error::Dsm(101 | 103 | 104 | 105 | 120))
                if kind.is_none() && !discovery && current() =>
            {
                if let Some((_, value)) = args.iter_mut().find(|(key, _)| key == "additional") {
                    *value = r#"["thumbnail","resolution","video_meta","exif"]"#.into();
                }
                fetch(args)
            }
            result => result,
        }?;
        let mut page = parse_page(space, kind, &result, offset)?;
        if matches!(
            list,
            Collection::Subjects | Collection::Subject(_) | Collection::Place(_)
        ) {
            crate::runtime::log(
                "collections",
                &format!(
                    "scope={space:?} resource={resource} rows={} reported_count={} more={}",
                    page.items.len(),
                    page.total.is_some(),
                    page.next.is_some()
                ),
            );
        }
        if let Collection::Folders(Some(id)) = list {
            if offset == 0 {
                page.items.insert(
                    0,
                    Item {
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
                    },
                );
            }
        }
        Ok(page)
    }

    fn browse_places(
        &self,
        space: Space,
        list: Collection,
        offset: usize,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        const MAX_PLACES: usize = PAGE_SIZE * 40;
        let cached = self
            .places
            .lock()
            .map_err(|_| Error::Invalid)?
            .get(&space)
            .filter(|(at, _, _)| {
                offset != 0
                    || !matches!(list, Collection::Places)
                    || at.elapsed() < Duration::from_secs(60)
            })
            .map(|(_, rows, complete)| (rows.clone(), *complete));
        let (rows, complete) = if let Some(cached) = cached {
            cached
        } else {
            let mut rows = Vec::new();
            let mut cursor = 0;
            let complete = loop {
                if !current() {
                    return Err(Error::Cancelled);
                }
                let value = self.json(
                    space,
                    "Browse.Geocoding",
                    "list",
                    vec![
                        argument("offset", cursor),
                        argument("limit", PAGE_SIZE),
                        argument("additional", r#"["thumbnail"]"#),
                    ],
                    current,
                )?;
                let page = parse_page(space, Some(Kind::Place), &value, cursor)?;
                crate::runtime::log(
                    "collections",
                    &format!(
                    "scope={space:?} resource=Browse.Geocoding rows={} reported_count={} more={}",
                    page.items.len(), page.total.is_some(), page.next.is_some()
                ),
                );
                rows.extend(
                    value["list"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|raw| place_record(space, raw)),
                );
                let Some(next) = page.next else {
                    break true;
                };
                if next >= MAX_PLACES {
                    break false;
                }
                cursor = next;
            };
            let rows = Arc::new(rows);
            self.places
                .lock()
                .map_err(|_| Error::Invalid)?
                .insert(space, (Instant::now(), rows.clone(), complete));
            (rows, complete)
        };
        Ok(place_page(&rows, list, offset, complete))
    }

    pub fn has_space(&self, space: Space) -> bool {
        if space == Space::Received {
            return self
                .photos
                .endpoints
                .get("SYNO.Foto.Sharing.Misc")
                .is_some_and(|e| e.version(2) == Ok(2));
        }
        self.photos
            .endpoints
            .contains_key(&format!("{}.Browse.Item", space.prefix()))
    }

    pub fn indexed_share(&self, album: u64) -> Option<Arc<Share>> {
        self.albums.lock().ok()?.get(&album).cloned()
    }

    pub fn discovery_page(
        &self,
        space: Space,
        list: Collection,
        offset: usize,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        let result = if space == Space::Received {
            self.received(list, offset, SortOrder::Newest, true, current)
        } else {
            self.library_page(space, list, offset, SortOrder::Newest, true, current)
        };
        match result {
            Err(Error::Dsm(101 | 103 | 104 | 105 | 120) | Error::Unsupported) if current() => {
                self.page_ordered(space, list, offset, SortOrder::Newest, current)
            }
            result => result,
        }
    }

    fn received(
        &self,
        list: Collection,
        offset: usize,
        sort: SortOrder,
        discovery: bool,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        let args = vec![argument("offset", offset), argument("limit", PAGE_SIZE)];
        if let Collection::Album(id) = list {
            let share = self
                .albums
                .lock()
                .map_err(|_| Error::Invalid)?
                .get(&id)
                .cloned()
                .ok_or(Error::Permission)?;
            return self.shared_items(&share, offset, PAGE_SIZE, sort, discovery, current);
        }
        if !matches!(list, Collection::Home | Collection::Albums) {
            return Err(Error::Unsupported);
        }
        let mut args = args;
        args.extend([
            argument("sort_by", r#""share_modify_time""#),
            argument("sort_direction", r#""desc""#),
            argument("additional", r#"["sharing_info"]"#),
        ]);
        let result = self.json(
            Space::Received,
            "Sharing.Misc",
            "list_shared_with_me_album",
            args,
            current,
        )?;
        let mut page = parse_page(Space::Received, Some(Kind::Album), &result, offset)?;
        let mut albums = self.albums.lock().map_err(|_| Error::Invalid)?;
        for (entry, item) in result["list"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry["id"].as_u64().map(|id| (entry, id)))
        {
            let info = &entry["additional"]["sharing_info"];
            let code = entry["passphrase"]
                .as_str()
                .or_else(|| entry["sharing_info"]["passphrase"].as_str())
                .or_else(|| info["passphrase"].as_str())
                .or_else(|| {
                    info["sharing_link"]
                        .as_str()
                        .and_then(|link| link.split_once("/sharing/").map(|(_, tail)| tail))
                })
                .filter(|code| {
                    code.len() <= 128
                        && !code.is_empty()
                        && code
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                });
            albums.insert(
                item,
                Arc::new(Share {
                    album: item,
                    code: code.map(str::to_owned),
                }),
            );
        }
        for item in &mut page.items {
            if let Some(image) = &mut item.image {
                image.share = albums.get(&item.id).cloned();
                if image.cache_key.is_empty() || image.id == item.id {
                    image.cover = Some(Collection::Album(item.id));
                }
            }
        }
        crate::runtime::log(
            "sharing",
            &format!(
                "Received albums page with {} results and {} without a sharing code",
                page.items.len(),
                page.items
                    .iter()
                    .filter(|item| item.image.as_ref().is_none_or(|image| image
                        .share
                        .as_ref()
                        .is_none_or(|share| share.code.is_none())))
                    .count()
            ),
        );
        Ok(page)
    }

    fn shared_items(
        &self,
        share: &Arc<Share>,
        offset: usize,
        limit: usize,
        sort: SortOrder,
        discovery: bool,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        let api = "SYNO.Foto.Browse.Item";
        let (url, query) = self.photos.request(api, "list", 7)?;
        let list = |code: Option<&String>| {
            let selector = code.map_or_else(
                || argument("album_id", share.album),
                |code| argument("passphrase", serde_json::Value::String(code.clone())),
            );
            let args = vec![
                argument("offset", offset),
                argument("limit", limit),
                selector,
                argument("sort_by", "takentime"),
                argument("sort_direction", sort.direction()),
                argument(
                    "additional",
                    if discovery {
                        r#"["thumbnail","resolution","video_meta","gps","address","geocoding_id"]"#
                    } else {
                        r#"["thumbnail","resolution","orientation","video_convert","video_meta","provider_user_id"]"#
                    },
                ),
            ];
            self.call_json(
                self.req(&url, true),
                api,
                Space::Received,
                query.clone(),
                args,
                current,
            )
        };
        let mut context = share.clone();
        let data = match list(share.code.as_ref()) {
            Err(Error::Dsm(101 | 120) | Error::Unsupported)
                if share.code.is_some() && current() =>
            {
                crate::runtime::log(
                    "sharing",
                    "Passphrase request rejected. Trying account album context",
                );
                context = Arc::new(Share {
                    album: share.album,
                    code: None,
                });
                let data = list(None)?;
                self.albums
                    .lock()
                    .map_err(|_| Error::Invalid)?
                    .insert(share.album, context.clone());
                data
            }
            result => result?,
        };
        let mut page = parse_page(Space::Received, None, &data, offset)?;
        for item in &mut page.items {
            if let Some(image) = &mut item.image {
                image.share = Some(context.clone());
            }
        }
        crate::runtime::log(
            "sharing",
            &format!(
                "Authorized received album page offset={offset} items={}",
                page.items.len()
            ),
        );
        Ok(page)
    }

    fn with_album(req: ureq::Request, share: &Share) -> ureq::Request {
        if let Some(code) = &share.code {
            req.query("passphrase", &Value::String(code.clone()).to_string())
        } else {
            req.query("album_id", &share.album.to_string())
        }
    }

    pub fn image(&self, key: &ImageKey, current: &dyn Fn() -> bool) -> Result<Vec<u8>, Error> {
        let ImageKey(reference, quality) = key;
        if reference.face && reference.id != 0 && !reference.cache_key.is_empty() {
            match self.thumbnail(reference, Quality::Medium, current) {
                Ok(bytes) if portrait_rendition(&bytes) => {
                    crate::runtime::log("portrait", "source=server_face");
                    return Ok(bytes);
                }
                Ok(_)
                | Err(Error::Image | Error::Unsupported | Error::Dsm(102 | 103 | 104 | 117)) => (),
                Err(error) => return Err(error),
            }
        }
        if reference.space != Space::Received
            && matches!(reference.cover, Some(Collection::Album(_)))
            && !reference.cache_key.is_empty()
        {
            match self.thumbnail(reference, *quality, current) {
                Ok(bytes) => return Ok(bytes),
                Err(Error::Image | Error::Unsupported | Error::Dsm(102 | 103 | 104 | 117)) => (),
                Err(error) => return Err(error),
            }
        }
        let cover;
        let reference = if reference.space == Space::Received && reference.cover.is_some() {
            let share = reference.share.as_ref().ok_or(Error::Image)?;
            cover = self
                .shared_items(share, 0, 1, SortOrder::Newest, false, current)?
                .items
                .into_iter()
                .find_map(|item| item.image)
                .ok_or(Error::Image)?;
            &cover
        } else if let Some(collection) = reference.cover {
            let selector = match collection {
                Collection::Album(id) => {
                    let result = self.album_items(
                        reference.space,
                        vec![
                            argument("album_id", id),
                            argument("offset", 0),
                            argument("limit", 6),
                            argument("sort_by", "takentime"),
                            argument("sort_direction", "desc"),
                            argument("additional", r#"["thumbnail"]"#),
                        ],
                        current,
                    )?;
                    cover = result["list"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|row| parse_item(reference.space, None, row))
                        .find_map(|item| item.image.filter(|image| !image.cache_key.is_empty()))
                        .ok_or(Error::Image)?;
                    return self.thumbnail(&cover, *quality, current);
                }
                Collection::Person(id) => argument("person_id", id),
                Collection::Subject(id) => {
                    cover = self
                        .library_page(
                            reference.space,
                            Collection::Subject(id),
                            0,
                            SortOrder::Newest,
                            false,
                            current,
                        )?
                        .items
                        .into_iter()
                        .find_map(|item| item.image)
                        .ok_or(Error::Image)?;
                    return self.thumbnail(&cover, *quality, current);
                }
                Collection::FolderItems(id) => argument("folder_id", id),
                _ => return Err(Error::Image),
            };
            let result = self.json(
                reference.space,
                "Browse.Item",
                "list",
                vec![
                    argument("offset", 0),
                    argument("limit", 1),
                    argument("additional", r#"["thumbnail"]"#),
                    selector,
                ],
                current,
            )?;
            cover = result["list"]
                .get(0)
                .and_then(|item| parse_item(reference.space, None, item))
                .and_then(|item| item.image)
                .ok_or(Error::Image)?;
            if let Collection::Person(person) = collection {
                let faces = self.json(
                    reference.space,
                    "Browse.Person",
                    "list_face",
                    vec![
                        argument("person_id", person),
                        argument("item_id", format!("[{}]", cover.original_id)),
                    ],
                    current,
                );
                match faces {
                    Ok(faces) => {
                        if let Some(face) = matched_face(reference, &faces["list"]) {
                            match self.thumbnail(&face, Quality::Medium, current) {
                                Ok(bytes) if portrait_rendition(&bytes) => {
                                    crate::runtime::log(
                                        "portrait",
                                        "source=server_person_item_face",
                                    );
                                    return Ok(bytes);
                                }
                                Ok(_)
                                | Err(
                                    Error::Image
                                    | Error::Unsupported
                                    | Error::Dsm(102 | 103 | 104 | 117),
                                ) => (),
                                Err(error) => return Err(error),
                            }
                        }
                    }
                    Err(Error::Unsupported | Error::Dsm(102 | 103 | 104 | 117)) => (),
                    Err(error) => return Err(error),
                }
                crate::runtime::log("portrait", "source=representative_photo");
            }
            &cover
        } else {
            reference
        };
        self.thumbnail(reference, *quality, current)
    }

    fn thumbnail(
        &self,
        reference: &ImageRef,
        quality: Quality,
        current: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, Error> {
        if !current() {
            return Err(Error::Cancelled);
        }
        let size = match quality {
            Quality::Card => "sm",
            Quality::Medium => "m",
            Quality::Preview | Quality::Full => "xl",
        };
        let api = format!("{}.Thumbnail", reference.space.prefix());
        let (url, args) =
            self.photos
                .request(&api, "get", if reference.share.is_some() { 2 } else { 1 })?;
        let mut req = self.req(&url, false);
        if let Some(share) = &reference.share {
            req = Self::with_album(req, share);
        }
        for (key, value) in &args {
            req = req.query(key, value);
        }
        req = req
            .query("id", &reference.id.to_string())
            .query("size", size)
            .query("type", if reference.face { "face" } else { "unit" })
            .query("mode", "download");
        if !reference.cache_key.is_empty() {
            req = req.query("cache_key", &reference.cache_key);
        }
        if !self.token.is_empty() {
            req = req.query("SynoToken", &self.token);
        }
        let started = Instant::now();
        let res = call(req)?;
        let headers_at = Instant::now();
        let status = res.status();
        let is_json = res
            .header("Content-Type")
            .is_some_and(|s| s.contains("json"));
        let body = read_bounded(res, IMAGE_CAP, current)?;
        crate::runtime::log(
            "thumbnail",
            &format!(
                "{api} scope={:?} size={size} status={status} headers_ms={} body_ms={} bytes={}",
                reference.space,
                headers_at.duration_since(started).as_millis(),
                headers_at.elapsed().as_millis(),
                body.len()
            ),
        );
        if is_json || body.first() == Some(&b'{') {
            envelope_for(
                &body,
                false,
                &format!("{api} v{} get scope={:?}", args[1].1, reference.space),
            )?;
            return Err(Error::Image);
        }
        Ok(body)
    }

    pub fn original(
        &self,
        space: Space,
        id: u64,
        range: Option<&str>,
        stream: bool,
        share: Option<&Arc<Share>>,
    ) -> Result<ureq::Response, Error> {
        self.download(
            space,
            id,
            range,
            stream,
            share,
            if share.is_some() { 2 } else { 1 },
        )
    }

    pub fn received_video_unit(
        &self,
        id: u64,
        range: Option<&str>,
        share: &Arc<Share>,
    ) -> Result<ureq::Response, Error> {
        self.download(Space::Received, id, range, true, Some(share), 1)
    }

    fn download(
        &self,
        space: Space,
        id: u64,
        range: Option<&str>,
        stream: bool,
        share: Option<&Arc<Share>>,
        version: u32,
    ) -> Result<ureq::Response, Error> {
        let api = format!("{}.Download", space.prefix());
        let (url, args) = self.photos.request(&api, "download", version)?;
        let agent = if stream {
            &self.media_agent
        } else {
            &self.agent
        };
        let mut req = self.auth_headers(agent.get(url.as_str()));
        if let Some(share) = share {
            req = Self::with_album(req, share);
        }
        for (key, value) in &args {
            req = req.query(key, value);
        }
        req = if args[1].1 == "2" {
            req.query("item_id", &format!("[{id}]"))
                .query("download_type", r#""source""#)
                .query("force_download", "true")
        } else {
            req.query("unit_id", &format!("[{id}]"))
        };
        if !self.token.is_empty() {
            req = req.query("SynoToken", &self.token);
        }
        if let Some(range) = range {
            req = req.set("Range", range).set("Accept-Encoding", "identity");
        }
        let result = call(req)?;
        if result
            .header("Content-Type")
            .is_some_and(|mime| mime.contains("json"))
        {
            let body = read_bounded(result, JSON_CAP, &|| true)?;
            envelope_for(
                &body,
                false,
                &format!("{api} v{} download scope={space:?}", args[1].1),
            )?;
            return Err(Error::Invalid);
        }
        Ok(result)
    }

    pub fn full_image(&self, key: &ImageKey, current: &dyn Fn() -> bool) -> Result<Vec<u8>, Error> {
        let response = self.original(
            key.0.space,
            key.0.original_id,
            None,
            false,
            key.0.share.as_ref(),
        )?;
        let body = read_bounded(response, IMAGE_CAP, current)?;
        if body.first() == Some(&b'{') {
            envelope(&body, false)?;
            return Err(Error::Image);
        }
        Ok(body)
    }
}

fn valid_header_secret(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 1024
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.=+/".contains(&b))
}

fn cookie_value(response: &ureq::Response, prefix: &str) -> Option<Zeroizing<String>> {
    response
        .all("Set-Cookie")
        .into_iter()
        .filter_map(|header| header.split(';').next()?.trim().strip_prefix(prefix))
        .find(|value| valid_header_secret(value))
        .map(|value| Zeroizing::new(value.to_owned()))
}

#[derive(Debug)]
pub struct Page {
    pub items: Vec<Item>,
    pub next: Option<usize>,
    pub total: Option<usize>,
}

fn parse_page(
    space: Space,
    kind: Option<Kind>,
    result: &Value,
    offset: usize,
) -> Result<Page, Error> {
    let list = result["list"].as_array().ok_or(Error::Invalid)?;
    if list.len() > PAGE_SIZE {
        return Err(Error::Invalid);
    }
    let items: Vec<_> = list
        .iter()
        .filter_map(|value| parse_item(space, kind, value))
        .collect();
    if items.len() != list.len() {
        crate::runtime::log(
            "api",
            &format!(
                "Scope {space:?} rows missing valid item identifiers: {}",
                list.len() - items.len()
            ),
        );
        if items.is_empty() {
            return Err(Error::Invalid);
        }
    }
    let cursor = offset.checked_add(list.len()).ok_or(Error::Invalid)?;
    let total = result["total"]
        .as_u64()
        .or_else(|| result["total_count"].as_u64())
        .and_then(|total| usize::try_from(total).ok());
    let more = total.map_or(list.len() == PAGE_SIZE, |total| cursor < total);
    Ok(Page {
        items,
        next: (more && !list.is_empty()).then_some(cursor),
        total,
    })
}

fn valid_timestamp(value: &Value) -> Option<i64> {
    let raw = value.as_i64()?;
    let seconds = if raw.unsigned_abs() >= 100_000_000_000 {
        raw / 1000
    } else {
        raw
    };
    (seconds != 0 && (-2_208_988_800..=4_102_444_800).contains(&seconds)).then_some(seconds)
}

fn portrait_rendition(bytes: &[u8]) -> bool {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|image| image.into_dimensions().ok())
        .is_some_and(|(w, h)| {
            let (short, long) = (w.min(h), w.max(h));
            short >= 32 && long <= 1024 && long <= short * 4 / 3
        })
}

fn matched_face(reference: &ImageRef, list: &Value) -> Option<ImageRef> {
    let rows = list.as_array()?;
    let row = if reference.id == 0 {
        // The NAS scoped this request to both the person and the representative item.
        // Multiple matches are ambiguous when the People record has no cover ID.
        (rows.len() == 1).then(|| &rows[0])?
    } else {
        rows.iter()
            .find(|row| row["id"].as_u64() == Some(reference.id))?
    };
    let id = row["id"].as_u64().filter(|id| *id != 0)?;
    let cache_key = row["additional"]["thumbnail"]["cache_key"].as_str()?;
    if cache_key.is_empty()
        || cache_key.len() > 160
        || (id == reference.id && cache_key == reference.cache_key)
    {
        return None;
    }
    Some(ImageRef {
        id,
        cache_key: cache_key.to_owned(),
        ..reference.clone()
    })
}

fn parse_item(space: Space, kind: Option<Kind>, value: &Value) -> Option<Item> {
    let id = value["id"].as_u64()?;
    let kind = kind.unwrap_or(match value["type"].as_str() {
        Some("video") => Kind::Video,
        Some("live") => Kind::Live,
        _ => Kind::Photo,
    });
    let title = ["filename", "name", "display_name"]
        .into_iter()
        .find_map(|field| value[field].as_str());
    let title = title
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(255)
        .collect::<String>();
    let title = if kind == Kind::Place {
        limited_text(&value["country"])
            .filter(|country| !country.is_empty() && *country != title)
            .map_or(title.clone(), |country| format!("{title} · {country}"))
    } else {
        title
    };
    let extra = &value["additional"];
    let thumb = extra.get("thumbnail").or_else(|| value.get("thumbnail"));
    let face_id = value["cover"].as_u64().unwrap_or(0);
    let direct = thumb
        .filter(|t| {
            t.is_object()
                && (kind != Kind::Album
                    || t["unit_id"].as_u64().is_some_and(|id| id > 0)
                        && t["cache_key"].as_str().is_some_and(|key| !key.is_empty()))
        })
        .map(|t| ImageRef {
            id: if kind == Kind::Person {
                face_id
            } else {
                t["unit_id"].as_u64().unwrap_or(id)
            },
            space,
            cache_key: t["cache_key"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(160)
                .collect(),
            face: kind == Kind::Person,
            demo: None,
            cover: match kind {
                Kind::Album => Some(Collection::Album(id)),
                Kind::Person => Some(Collection::Person(id)),
                _ => None,
            },
            original_id: id,
            share: None,
        });
    let cover = match kind {
        Kind::Album => Some(Collection::Album(id)),
        Kind::Person => Some(Collection::Person(id)),
        Kind::Subject => Some(Collection::Subject(id)),
        Kind::Folder => Some(Collection::FolderItems(id)),
        _ => None,
    };
    let reference = direct.or_else(|| {
        (cover.is_some() || kind.media()).then_some(ImageRef {
            id: if kind == Kind::Person { face_id } else { id },
            space,
            cache_key: String::new(),
            face: kind == Kind::Person,
            demo: None,
            cover,
            original_id: id,
            share: None,
        })
    });
    let resolution = &extra["resolution"];
    let video_meta = &extra["video_meta"];
    let dimensions = resolution["width"]
        .as_u64()
        .zip(resolution["height"].as_u64())
        .or_else(|| {
            video_meta["resolution_x"]
                .as_u64()
                .zip(video_meta["resolution_y"].as_u64())
        })
        .and_then(|(w, h)| Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?)));
    let duration_ms = video_meta["duration"].as_u64();
    let video_codec = video_meta["video_codec"]
        .as_str()
        .filter(|codec| {
            !codec.is_empty()
                && codec.len() <= 24
                && codec
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-.".contains(&byte))
        })
        .map(str::to_ascii_uppercase);
    let captured = valid_timestamp(&value["time"]);
    Some(Item {
        id,
        space,
        title,
        kind,
        time: captured
            .or_else(|| valid_timestamp(&value["create_time"]))
            .or_else(|| valid_timestamp(&value["indexed_time"])),
        captured,
        geo: extra["gps"]["latitude"]
            .as_f64()
            .zip(extra["gps"]["longitude"].as_f64())
            .and_then(|(lat, lon)| {
                let address = &extra["address"];
                let part = |keys: &[&str]| {
                    keys.iter().find_map(|key| {
                        limited_text(&address[*key]).filter(|name| !name.trim().is_empty())
                    })
                };
                let city = part(&["city", "town", "municipality", "village"]);
                let region = part(&["state", "region"]);
                let district = part(&["district", "suburb", "neighbourhood", "neighborhood"]);
                let country = part(&["country"]);
                let mut places = Vec::new();
                for name in [&city, &district, &region, &country].into_iter().flatten() {
                    if !places.contains(name) {
                        places.push(name.clone());
                    }
                }
                let mut location =
                    crate::explore::Location::new(lat, lon, places.first().cloned())?;
                location.description = (!places.is_empty()).then(|| places.join(", "));
                location.city = city;
                location.country = country;
                location.region = region;
                location.geocoding_id = extra["geocoding_id"]["geocoding_id"].as_u64();
                Some(location)
            }),
        size: value["filesize"].as_u64(),
        dimensions,
        duration_ms,
        video_codec,
        count: ["item_count", "itemCount", "count"]
            .into_iter()
            .find_map(|k| {
                value[k]
                    .as_u64()
                    .or_else(|| extra["sharing_info"][k].as_u64())
            }),
        owner: limited_text(&extra["sharing_info"]["owner"]["name"]),
        image: reference,
        camera: limited_text(&extra["exif"]["camera"]),
        exposure: limited_text(&extra["exif"]["exposure_time"]),
    })
}

fn limited_text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(|text| text.chars().filter(|c| !c.is_control()).take(90).collect())
}

pub fn pipe(
    mut input: impl Read,
    output: &mut impl io::Write,
    active: &dyn Fn() -> bool,
) -> io::Result<()> {
    let mut buf = [0; 32 * 1024];
    while active() {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_places_group_verified_labels_and_keep_leaf_identity() {
        let mk = |id, place, first, country_id, country, count| {
            serde_json::json!({"id":id,"name":place,
            "first_level":first, "country_id":country_id, "country":country, "item_count":count,
            "additional":{"thumbnail":{"unit_id":id+100,"cache_key":"fixture"}}})
        };
        let rows: Vec<_> = [
            mk(11, "Bled", "Gorenjska", 3, "Slovenija", 4),
            mk(12, "Bohinj", "Gorenjska", 3, "Slovenija", 6),
            mk(91, "Verona", "Verona", 9, "Italija", 1),
        ]
        .iter()
        .filter_map(|row| place_record(Space::Personal, row))
        .collect();
        let root = place_page(&rows, Collection::Places, 0, true);
        assert_eq!(root.items.len(), 2);
        let si = root.items.iter().find(|row| row.id == 3).unwrap();
        assert_eq!(si.count, Some(10));
        assert_eq!(si.image.as_ref().unwrap().id, 111);
        let country = place_page(&rows, Collection::PlaceCountry(3), 0, true);
        let region = &country.items[0];
        assert_eq!(region.kind, Kind::PlaceRegion);
        let region = place_page(&rows, Collection::PlaceRegion(3, region.id), 0, true);
        assert_eq!(
            region.items.iter().map(|row| row.id).collect::<Vec<_>>(),
            [11, 12]
        );
        assert!(place_page(&rows, Collection::Places, 0, false)
            .items
            .iter()
            .all(|row| row.count.is_none()));
    }
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn people_portraits_keep_person_cover_and_photo_ids_distinct() {
        let row = serde_json::json!({"id":12,"cover":3,"name":"Fixture",
            "additional":{"thumbnail":{"cache_key":"26_old"}}});
        let item = parse_item(Space::Personal, Some(Kind::Person), &row).unwrap();
        let reference = item.image.unwrap();
        assert_eq!((item.id, reference.id, reference.original_id), (12, 3, 12));
        assert_eq!(reference.cover, Some(Collection::Person(12)));
        let results = serde_json::json!([
            {"id":2,"additional":{"thumbnail":{"cache_key":"26_new"}}},
            {"id":3,"additional":{"thumbnail":{"cache_key":"26_new"}}}
        ]);
        let matched = matched_face(&reference, &results).unwrap();
        assert_eq!(matched.id, 3);
        assert_ne!(matched, reference);
        assert!(matched_face(&reference, &serde_json::json!([results[0]])).is_none());
        assert!(!portrait_rendition(crate::demo::PHOTOS[4]));
        assert!(!portrait_rendition(b"<html>not an image</html>"));
    }

    #[test]
    fn version_and_endpoint_validation() {
        let mut route = Route {
            base: server("nas:5001/").unwrap().join("webapi/").unwrap(),
            endpoints: HashMap::new(),
        };
        route.endpoints.insert(
            AUTH.into(),
            Endpoint {
                path: "auth.cgi".into(),
                min: 3,
                max: 7,
            },
        );
        assert_eq!(route.request(AUTH, "login", 6).unwrap().1[1].1, "6");
        assert_eq!(
            route.request(AUTH, "login", 2).unwrap_err(),
            Error::Unsupported
        );
        route.endpoints.get_mut(AUTH).unwrap().path = "//example.test/auth.cgi".into();
        assert_eq!(route.request(AUTH, "login", 6).unwrap_err(), Error::Invalid);
    }

    #[test]
    fn parses_media_and_partial_page() {
        let data = serde_json::json!({"total":5, "list":[{"id":9, "filename":"a\n.jpg",
            "type":"live", "additional":{"resolution":{"width":4,"height":6},
            "thumbnail":{"cache_key":"9_key","unit_id":900}}}, {"filename":"no ID"}]});
        let page = parse_page(Space::Shared, None, &data, 0).unwrap();
        assert_eq!(page.next, Some(2));
        assert_eq!(page.items[0].title, "a.jpg");
        assert_eq!(page.items[0].image.as_ref().unwrap().id, 900);
        assert_eq!(page.items[0].image.as_ref().unwrap().original_id, 9);
        assert_eq!(page.items[0].dimensions, Some((4, 6)));
        assert_eq!(page.items[0].kind, Kind::Live);
    }

    #[test]
    fn only_dsm_auth_challenges_request_a_verification_code() {
        for code in [
            105, 106, 107, 119, 400, 401, 402, 403, 404, 406, 407, 408, 409, 410,
        ] {
            assert_eq!(
                dsm_error(code, true).needs_code(),
                matches!(code, 403 | 404 | 406)
            );
            assert!(!dsm_error(code, false).needs_code());
        }
        // A proxy error with the same numeric status is not a DSM challenge.
        for status in [403, 404, 406] {
            let http = ureq::Response::new(status, "status", "").unwrap();
            let error = response(Err(ureq::Error::Status(status, http))).unwrap_err();
            assert!(!error.needs_code());
        }
    }

    #[test]
    fn maps_expiration_mfa_and_bad_response() {
        assert_eq!(
            envelope(br#"{"success":false,"error":{"code":106}}"#, false),
            Err(Error::SessionTimeout)
        );
        assert_eq!(
            envelope(br#"{"success":false,"error":{"code":403}}"#, true),
            Err(Error::Otp)
        );
        assert_eq!(envelope(b"<html>", false), Err(Error::Invalid));
        for (code, expected) in [
            (400, Error::Credentials),
            (401, Error::AccountDisabled),
            (402, Error::Permission),
            (404, Error::WrongOtp),
            (406, Error::SetupMfa),
            (407, Error::BlockedIp),
            (410, Error::PasswordChange),
        ] {
            assert_eq!(dsm_error(code, true), expected);
        }
        assert_eq!(dsm_error(105, false), Error::Permission);
        assert_eq!(
            format!(
                "{:?}",
                Share {
                    album: 11,
                    code: Some("fixture-secret".into())
                }
            ),
            "[share authorization]"
        );
    }

    #[test]
    fn received_album_paginates_all_259_items() {
        let mut offset = 0;
        for expected in [72, 144, 216, 259] {
            let list = (offset..expected)
                .map(|id| serde_json::json!({"id": id, "type": "photo"}))
                .collect::<Vec<_>>();
            let data = serde_json::json!({"total": 259, "list": list});
            let page = parse_page(Space::Received, None, &data, offset).unwrap();
            assert_eq!(page.items.len(), expected - offset);
            assert_eq!(page.next, (expected != 259).then_some(expected));
            offset = expected;
        }
    }

    #[test]
    fn chronological_order_distinguishes_capture_from_indexing_and_handles_missing_dates() {
        let samples = [
            serde_json::json!({"id":4,"filename":"IMG_10.jpg","time":0,"indexed_time":1_700_000_001_000i64}),
            serde_json::json!({"id":3,"filename":"img_2.jpg","time":1_700_000_001}),
            serde_json::json!({"id":2,"filename":"IMG_1.jpg","time":1_600_000_000,"create_time":1_710_000_000}),
            serde_json::json!({"id":1,"filename":"IMG_0.jpg","time":999_999_999_999_999i64}),
        ];
        let items: Vec<_> = samples
            .iter()
            .map(|item| parse_item(Space::Received, None, item).unwrap())
            .collect();
        assert_eq!(items[0].captured, None);
        assert_eq!(items[0].time, Some(1_700_000_001));
        assert_eq!(items[2].captured, Some(1_600_000_000));
        assert_eq!(items[3].time, None);
        let ids = |sort: SortOrder| {
            sort.arrange(items.clone())
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(SortOrder::Oldest), [2, 3, 4, 1]);
        assert_eq!(ids(SortOrder::Newest), [3, 4, 2, 1]);
    }

    #[test]
    fn dsm_round_trip_discovery_auth_gallery_thumbnail_expiry_logout() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let keep_running = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let active = keep_running.clone();
        let mock = std::thread::spawn(move || {
            use std::sync::atomic::Ordering::Relaxed;
            let deadline = std::time::Instant::now() + Duration::from_secs(12);
            let mut count = 0;
            while active.load(Relaxed) && std::time::Instant::now() < deadline {
                let (mut stream, _) = match listener.accept() {
                    Ok(s) => s,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("mock listener: {e}"),
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut incoming = BufReader::new(&mut stream);
                let mut first = String::new();
                incoming.read_line(&mut first).unwrap();
                let mut headers = String::new();
                loop {
                    let mut header = String::new();
                    if incoming.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                        break;
                    }
                    headers.push_str(&header.to_ascii_lowercase());
                }
                let len = headers
                    .lines()
                    .find_map(|h| h.strip_prefix("content-length:"))
                    .and_then(|n| n.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                let mut body = vec![0; len];
                incoming.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                let mut extra = "";
                let mut status = "200 OK";
                let (mime, reply): (&str, &[u8]) = match count {
                    0 | 1 | 5 => {
                        assert!(first.starts_with("GET /webapi/query.cgi?"));
                        ("application/json", br#"{"success":true,"data":{
                          "SYNO.API.Auth":{"path":"auth.cgi","minVersion":2,"maxVersion":7},
                          "SYNO.Core.Sharing.Login":{"path":"entry.cgi","minVersion":1,"maxVersion":1},
                          "SYNO.Foto.Browse.Item":{"path":"entry.cgi","minVersion":1,"maxVersion":7},
                          "SYNO.Foto.Browse.Album":{"path":"entry.cgi","minVersion":1,"maxVersion":1},
                          "SYNO.Foto.Browse.Concept":{"path":"entry.cgi","minVersion":1,"maxVersion":2},
                          "SYNO.Foto.Browse.Geocoding":{"path":"entry.cgi","minVersion":1,"maxVersion":1},
                          "SYNO.Foto.Thumbnail":{"path":"entry.cgi","minVersion":1,"maxVersion":1},
                          "SYNO.Foto.Download":{"path":"entry.cgi","minVersion":1,"maxVersion":2},
                          "SYNO.FotoTeam.Browse.Item":{"path":"entry.cgi","minVersion":1,"maxVersion":7},
                          "SYNO.FotoTeam.Browse.Folder":{"path":"entry.cgi","minVersion":1,"maxVersion":2},
                          "SYNO.Foto.Sharing.Misc":{"path":"entry.cgi","minVersion":1,"maxVersion":2}}}"#)
                    }
                    2 => {
                        assert!(first.starts_with("POST /webapi/auth.cgi "));
                        assert!(
                            body.contains("passwd=%C5%BE%26%2B%23")
                                && body.contains("account=ma%C4%8Dek")
                                && body.contains("otp_code=123456")
                        );
                        extra = "Set-Cookie: id=fixture-cookie; HttpOnly; Path=/\r\n";
                        ("application/json", br#"{"success":true,"data":{"sid":"fake-sid","synotoken":"test-csrf"}}"#)
                    }
                    3 => {
                        assert!(first.starts_with("POST /webapi/entry.cgi "));
                        assert!(
                            body.contains("method=list")
                                && body.contains("&album_id=17")
                                && body.contains("version=2")
                                && body.contains("sort_direction=asc")
                        );
                        assert!(
                            headers.contains("cookie: id=fixture-cookie")
                                && headers.contains("x-syno-token: test-csrf")
                        );
                        ("application/json", br#"{"success":true,"data":{"total":79,"list":[{"id":42,"filename":"Alpine.jpg",
                            "time":1631387203,"type":"photo","additional":{"thumbnail":{"unit_id":42,"cache_key":"42_v"}}}]}}"#)
                    }
                    4 => {
                        assert!(first.starts_with("GET /webapi/entry.cgi?"));
                        assert!(first.contains("size=xl") && first.contains("cache_key=42_v"));
                        ("image/jpeg", crate::demo::PHOTOS[0])
                    }
                    6 => {
                        assert!(body.contains("method=token") && body.contains("_sid=fake-sid"));
                        assert!(headers.contains("cookie: id=fixture-cookie"));
                        (
                            "application/json",
                            br#"{"success":true,"data":{"synotoken":"updated-csrf"}}"#,
                        )
                    }
                    7 => {
                        assert!(body.contains("api=SYNO.Foto.Browse.Item"));
                        assert!(headers.contains("x-syno-token: updated-csrf"));
                        (
                            "application/json",
                            br#"{"success":true,"data":{"total":0,"list":[]}}"#,
                        )
                    }
                    8 => {
                        assert!(body.contains("api=SYNO.FotoTeam.Browse.Item"));
                        (
                            "application/json",
                            br#"{"success":true,"data":{"list":[{"id":41,"type":"photo"}]}}"#,
                        )
                    }
                    9 => {
                        assert!(body.contains("api=SYNO.Foto.Sharing.Misc&version=2"));
                        assert!(body.contains("method=list_shared_with_me_album"));
                        ("application/json", br#"{"success":true,"data":{"list":[{"id":18,"name":"Received album","item_count":2,"additional":{"sharing_info":{"owner":{"name":"Fixture owner"},"sharing_link":"http://example.test/photo/mo/sharing/testShared"}}},{"id":19,"name":"Private received album"}]}}"#)
                    }
                    10 | 12 => {
                        assert!(first.starts_with("POST /webapi/entry.cgi "));
                        assert!(
                            body.contains("api=SYNO.Foto.Browse.Item&version=7")
                                && body.contains("passphrase=%22testShared%22")
                        );
                        assert!(!body.contains("album_id") && !body.contains("&id=18"));
                        assert!(body.contains(if count == 10 {
                            "&limit=1&"
                        } else {
                            "&limit=72&"
                        }));
                        assert!(body.contains(if count == 10 {
                            "sort_direction=desc"
                        } else {
                            "sort_direction=asc"
                        }));
                        assert!(headers.contains("cookie: id=fixture-cookie"));
                        (
                            "application/json",
                            if count == 10 {
                                br#"{"success":true,"data":{"list":[{"id":9,"type":"photo","additional":{"thumbnail":{"cache_key":"shared_ref"}}}]}}"#
                            } else {
                                br#"{"success":true,"data":{"list":[{"id":9,"type":"photo","additional":{"thumbnail":{"cache_key":"shared_ref"}}},{"id":10,"type":"video","filename":"movie.mp4"}]}}"#
                            },
                        )
                    }
                    11 | 13 => {
                        assert!(
                            first.contains("SYNO.Foto.Thumbnail")
                                && first.contains("cache_key=shared_ref")
                        );
                        assert!(first.contains("passphrase=%22testShared%22"));
                        assert!(!headers.contains("sharing_sid"));
                        ("image/jpeg", crate::demo::PHOTOS[0])
                    }
                    14 => {
                        assert!(
                            first.contains("SYNO.Foto.Download")
                                && first.contains("item_id=%5B9%5D")
                                && first.contains("download_type=%22source%22")
                        );
                        assert!(first.contains("passphrase=%22testShared%22"));
                        ("image/jpeg", crate::demo::PHOTOS[0])
                    }
                    15 => {
                        assert!(
                            first.contains("SYNO.Foto.Download")
                                && first.contains("item_id=%5B10%5D")
                        );
                        assert!(headers.contains("range: bytes=1-4"));
                        status = "206 Partial Content";
                        extra = "Content-Range: bytes 1-4/10\r\n";
                        ("video/mp4", b"ideo")
                    }
                    16 => {
                        assert!(
                            body.contains("api=SYNO.Foto.Browse.Item")
                                && body.contains("&album_id=19")
                        );
                        assert!(
                            !body.contains("passphrase") && !headers.contains("x-syno-sharing")
                        );
                        assert!(headers.contains("cookie: id=fixture-cookie"));
                        ("application/json", br#"{"success":true,"data":{"total":80,"list":[{"id":44,"type":"photo"}]}}"#)
                    }
                    17 => {
                        assert!(
                            body.contains("api=SYNO.FotoTeam.Browse.Folder")
                                && body.contains("method=list_parents")
                        );
                        (
                            "application/json",
                            br#"{"success":true,"data":{"list":[{"id":1,"name":"Shared root"}]}}"#,
                        )
                    }
                    18 => (
                        "application/json",
                        br#"{"success":false,"error":{"code":801}}"#,
                    ),
                    19 => (
                        "application/json",
                        br#"{"success":false,"error":{"code":119}}"#,
                    ),
                    20 => {
                        assert!(body.contains("api=SYNO.Foto.Browse.Item&version=7&method=list"));
                        assert!(body.contains("&favorite_only=true"));
                        assert!(headers.contains("cookie: id=fixture-cookie"));
                        ("application/json", br#"{"success":true,"data":{"list":[{"id":91,"type":"photo","filename":"favorite.jpg"}]}}"#)
                    }
                    21 => {
                        assert!(first.contains("api=SYNO.Foto.Download&version=1&method=download"));
                        assert!(first.contains("unit_id=%5B105%5D"));
                        assert!(first.contains("passphrase=%22testShared%22"));
                        assert!(headers.contains("range: bytes=0-7"));
                        assert!(headers.contains("cookie: id=fixture-cookie"));
                        status = "206 Partial Content";
                        extra = "Content-Range: bytes 0-7/28\r\n";
                        ("application/force-download", b"\0\0\0\x1cftyp")
                    }
                    22 => {
                        assert!(
                            body.contains("api=SYNO.Foto.Browse.Concept")
                                && body.contains("method=list")
                                && body.contains("version=2")
                                && body.contains("show_hidden=false")
                        );
                        ("application/json", br#"{"success":true,"data":{"list":[{"id":11,"name":"Coast","item_count":1,"additional":{"thumbnail":{"unit_id":71,"cache_key":"test"}}}]}}"#)
                    }
                    23 => {
                        assert!(
                            body.contains("api=SYNO.Foto.Browse.Item")
                                && body.contains("version=7")
                                && body.contains("concept_id=11")
                        );
                        ("application/json", br#"{"success":true,"data":{"list":[{"id":71,"filename":"coast.jpg","type":"photo"}]}}"#)
                    }
                    24 => {
                        assert!(
                            body.contains("api=SYNO.Foto.Browse.Geocoding")
                                && body.contains("method=list")
                                && body.contains("version=1")
                        );
                        ("application/json", br#"{"success":true,"data":{"list":[{"id":13,"name":"Koper","country_id":3,"country":"Slovenia","first_level":"Koper","item_count":1,"additional":{"thumbnail":{"unit_id":71,"cache_key":"test"}}}]}}"#)
                    }
                    25 => {
                        assert!(
                            body.contains("method=list")
                                && body.contains("version=2")
                                && body.contains("geocoding_id=13")
                        );
                        ("application/json", br#"{"success":true,"data":{"list":[{"id":71,"filename":"coast.jpg","type":"photo","additional":{"gps":{"latitude":45.54,"longitude":13.73},"geocoding_id":{"geocoding_id":13}}}]}}"#)
                    }
                    _ => {
                        assert!(body.contains("method=logout"));
                        ("application/json", br#"{"success":true}"#)
                    }
                };
                if mime == "application/json" {
                    write!(stream, "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: {mime}\r\n{extra}Transfer-Encoding: chunked\r\n\r\n").unwrap();
                    for chunk in reply.chunks(13) {
                        write!(stream, "{:X}\r\n", chunk.len()).unwrap();
                        stream.write_all(chunk).unwrap();
                        stream.write_all(b"\r\n").unwrap();
                    }
                    stream.write_all(b"0\r\n\r\n").unwrap();
                } else {
                    write!(stream, "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: {mime}\r\n{extra}Content-Length: {}\r\n\r\n", reply.len()).unwrap();
                    stream.write_all(reply).unwrap();
                }
                count += 1;
                if count == 27 {
                    break;
                }
            }
            count
        });
        Client::test(&url).unwrap();
        let client = Client::login(&url, "maček", "ž&+#", "123456").unwrap();
        let p = client
            .page(Space::Personal, Collection::Album(17), 72, &|| true)
            .unwrap();
        assert_eq!(p.next, Some(73));
        let key = ImageKey(p.items[0].image.clone().unwrap(), Quality::Preview);
        assert_eq!(
            client.image(&key, &|| true).unwrap(),
            crate::demo::PHOTOS[0]
        );
        let temp = std::env::temp_dir().join(format!(
            "uxphotos-session-{}",
            server(&url).unwrap().port().unwrap()
        ));
        let path = temp.join("session.dat");
        let store = crate::session::Store::new(&temp.join("settings.json")).unwrap();
        let ticket = store.ticket();
        ticket
            .save(&crate::session::Record {
                session: client.session(&url, "maček"),
                password: String::new(),
            })
            .unwrap();
        #[cfg(windows)]
        assert!(!std::fs::read(&path)
            .unwrap()
            .windows(8)
            .any(|bytes| bytes == b"fake-sid"));
        let client = Client::resume(ticket.load().unwrap().session.clone(), &url, "maček").unwrap();
        assert!(client
            .page(Space::Personal, Collection::Timeline, 0, &|| true)
            .unwrap()
            .items
            .is_empty());
        assert_eq!(
            client
                .page(Space::Shared, Collection::Timeline, 0, &|| true)
                .unwrap()
                .items[0]
                .id,
            41
        );
        let received = client
            .page(Space::Received, Collection::Albums, 0, &|| true)
            .unwrap();
        assert_eq!(received.items[0].id, 18);
        assert_eq!(received.items[0].owner.as_deref(), Some("Fixture owner"));
        assert_eq!(received.items[0].count, Some(2));
        let cover = ImageKey(received.items[0].image.clone().unwrap(), Quality::Card);
        assert_eq!(
            client.image(&cover, &|| true).unwrap(),
            crate::demo::PHOTOS[0]
        );
        let items = client
            .page(Space::Received, Collection::Album(18), 0, &|| true)
            .unwrap()
            .items;
        let image = ImageKey(items[0].image.clone().unwrap(), Quality::Preview);
        assert_eq!(
            client.image(&image, &|| true).unwrap(),
            crate::demo::PHOTOS[0]
        );
        assert_eq!(
            client.full_image(&image, &|| true).unwrap(),
            crate::demo::PHOTOS[0]
        );
        let video = &items[1];
        assert_eq!(video.kind, Kind::Video);
        let ranged = client
            .original(
                video.space,
                video.id,
                Some("bytes=1-4"),
                true,
                video.image.as_ref().unwrap().share.as_ref(),
            )
            .unwrap();
        assert_eq!(ranged.status(), 206);
        assert_eq!(read_bounded(ranged, 16, &|| true).unwrap(), b"ideo");
        let private = client
            .page(Space::Received, Collection::Album(19), 72, &|| true)
            .unwrap();
        assert_eq!(private.items[0].id, 44);
        assert!(private.items[0]
            .image
            .as_ref()
            .unwrap()
            .share
            .as_ref()
            .unwrap()
            .code
            .is_none());
        assert_eq!(private.next, Some(73));
        assert_eq!(
            client
                .page(Space::Received, Collection::Album(888), 0, &|| true)
                .unwrap_err(),
            Error::Permission
        );
        let root = client
            .page(Space::Shared, Collection::Folders(None), 0, &|| true)
            .unwrap();
        assert_eq!((root.items[0].kind, root.items[0].id), (Kind::Folder, 1));
        for _ in 0..2 {
            assert_eq!(
                client
                    .page(Space::Shared, Collection::Timeline, 0, &|| true)
                    .unwrap_err(),
                Error::Dsm(801)
            );
        }
        assert_eq!(
            client
                .page(Space::Personal, Collection::Timeline, 0, &|| true)
                .unwrap_err(),
            Error::Expired
        );
        let favorites = client
            .page(Space::Personal, Collection::Favorites, 0, &|| true)
            .unwrap();
        assert_eq!(favorites.items[0].id, 91);
        let share = video.image.as_ref().unwrap().share.as_ref().unwrap();
        let legacy = client
            .received_video_unit(105, Some("bytes=0-7"), share)
            .unwrap();
        assert_eq!(
            legacy.header("Content-Type"),
            Some("application/force-download")
        );
        let subjects = client
            .page(Space::Personal, Collection::Subjects, 0, &|| true)
            .unwrap();
        assert_eq!(subjects.items[0].kind, Kind::Subject);
        assert_eq!(subjects.items[0].image.as_ref().unwrap().id, 71);
        assert_eq!(
            client
                .page(Space::Personal, Collection::Subject(11), 0, &|| true)
                .unwrap()
                .items[0]
                .id,
            71
        );
        assert_eq!(
            client
                .page(Space::Personal, Collection::Places, 0, &|| true)
                .unwrap()
                .items[0]
                .kind,
            Kind::PlaceCountry
        );
        assert_eq!(
            client
                .page(Space::Personal, Collection::PlaceCountry(3), 0, &|| true)
                .unwrap()
                .items[0]
                .id,
            13
        );
        let place = client
            .page(Space::Personal, Collection::Place(13), 0, &|| true)
            .unwrap();
        assert_eq!(place.items[0].geo.as_ref().unwrap().geocoding_id, Some(13));
        client.logout();
        store.forget().unwrap();
        assert!(!path.exists());
        assert!(ticket.load().is_err());
        std::fs::remove_dir(temp).unwrap();
        keep_running.store(false, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(mock.join().unwrap(), 27);
    }
}
