use crate::{model::Language, synology::Error};
use qrcodegen::{QrCode, QrCodeEcc};
use rustls::{
    pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
    ServerConfig, ServerConnection, StreamOwned,
};
use serde::Deserialize;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const SESSION: Duration = Duration::from_secs(300);
const MAX_BODY: usize = 4096;
const MAX_HEADER: usize = 8192;
const MAX_CONNECTIONS: usize = 64;
const MAX_POSTS: usize = 6;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Configuration {
    host: String,
    bind: Option<Ipv4Addr>,
}

pub struct PhoneLogin {
    pub user: String,
    pub password: Zeroizing<String>,
    pub otp: Zeroizing<String>,
    pub remember: bool,
    pub save_password: bool,
    pub trust_device: bool,
    pub result: mpsc::SyncSender<Result<(), Error>>,
}

pub fn configured(directory: &Path) -> bool {
    !crate::sdl::TV
        && ["pairing.json", "pairing-cert.pem", "pairing-key.pem"]
            .iter()
            .all(|name| directory.join(name).is_file())
}

pub enum Event {
    Phone,
    Login(PhoneLogin),
    Expired,
}

pub struct Session {
    pub manual_url: String,
    pub code: String,
    pub qr: QrCode,
    deadline: Instant,
    active: Arc<AtomicBool>,
    replies: mpsc::Receiver<Event>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Disabled,
    Unavailable(SetupIssue),
    Waiting,
    Phone,
    Connecting,
    Expired,
    Failed(Error),
    Complete,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SetupIssue {
    Missing,
    Configuration,
    Certificate,
    Network,
}

impl Status {
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Disabled => language.say(
                "Trusted local HTTPS is required.",
                "Potreben je zaupanja vreden krajevni HTTPS.",
            ),
            Self::Unavailable(issue) => match issue {
                SetupIssue::Missing => language.say(
                    "Local HTTPS pairing is not configured.",
                    "Krajevno povezovanje prek HTTPS še ni nastavljeno.",
                ),
                SetupIssue::Configuration => language.say(
                    "The TV pairing hostname or configuration is invalid.",
                    "Ime televizorja ali nastavitve za povezovanje niso veljavni.",
                ),
                SetupIssue::Certificate => language.say(
                    "The TV pairing certificate or key is missing or invalid.",
                    "Potrdilo ali ključ za povezovanje manjka ali ni veljaven.",
                ),
                SetupIssue::Network => language.say(
                    "The TV could not open a local pairing connection.",
                    "Televizor ni mogel odpreti krajevne povezave.",
                ),
            },
            Self::Waiting => language.say("Waiting for phone", "Čakanje na telefon"),
            Self::Phone => language.say("Phone connected", "Telefon je povezan"),
            Self::Connecting => {
                language.say("Connecting to Synology…", "Povezovanje s Synologyjem …")
            }
            Self::Expired => language.say(
                "Pairing ended. Generate a new code.",
                "Povezava je končana. Ustvarite novo kodo.",
            ),
            Self::Failed(error) => crate::app::error_text(language, error),
            Self::Complete => language.say("Connected", "Povezano"),
        }
    }

    pub fn diagnostic(self) -> &'static str {
        match self {
            Self::Disabled => "Inactive",
            Self::Unavailable(SetupIssue::Missing) => "Missing local HTTPS pairing configuration",
            Self::Unavailable(SetupIssue::Configuration) => "Invalid pairing configuration",
            Self::Unavailable(SetupIssue::Certificate) => {
                "Missing or invalid local TLS certificate/key"
            }
            Self::Unavailable(SetupIssue::Network) => "Local pairing listener unavailable",
            Self::Waiting => "Waiting",
            Self::Phone => "Phone reached HTTPS page",
            Self::Connecting => "Authenticating",
            Self::Expired => "Ended or expired",
            Self::Failed(_) => "Authentication failed",
            Self::Complete => "Connected successfully",
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid pairing configuration or request",
    )
}

fn read_file(directory: &Path, name: &str, max: u64) -> io::Result<Vec<u8>> {
    let path = directory.join(name);
    let meta = fs::symlink_metadata(&path)?;
    if !meta.is_file() || meta.len() > max {
        return Err(invalid());
    }
    #[cfg(unix)]
    if name.ends_with("key.pem") {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(invalid());
        }
    }
    fs::read(path)
}

impl Session {
    pub fn preview() -> Self {
        let (_, replies) = mpsc::sync_channel(1);
        let manual_url = "https://uxphotos-tv.example:49152/".to_owned();
        let qr = QrCode::encode_text(
            &format!("{manual_url}p/00000000000000000000000000000000"),
            QrCodeEcc::Medium,
        )
        .expect("fixed pairing preview fits QR");
        Self {
            manual_url,
            code: "UXP-248".into(),
            qr,
            deadline: Instant::now() + SESSION,
            active: Arc::new(AtomicBool::new(false)),
            replies,
        }
    }

    pub fn start(
        directory: &Path,
        language: Language,
        can_remember: bool,
    ) -> Result<Self, SetupIssue> {
        let config_bytes = read_file(directory, "pairing.json", 2048).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                SetupIssue::Missing
            } else {
                SetupIssue::Configuration
            }
        })?;
        let config: Configuration =
            serde_json::from_slice(&config_bytes).map_err(|_| SetupIssue::Configuration)?;
        let ident = url::Url::parse(&format!("https://{}/", config.host))
            .map_err(|_| SetupIssue::Configuration)?;
        if ident.host_str().is_none()
            || ident.path() != "/"
            || config.host.len() > 120
            || config
                .host
                .contains(|ch: char| !ch.is_ascii_alphanumeric() && !".-".contains(ch))
        {
            return Err(SetupIssue::Configuration);
        }
        let bind = config
            .bind
            .or_else(default_interface)
            .filter(|ip| private_interface(*ip))
            .ok_or(SetupIssue::Network)?;
        let certificates =
            read_file(directory, "pairing-cert.pem", 32768).map_err(|_| SetupIssue::Certificate)?;
        let key = Zeroizing::new(
            read_file(directory, "pairing-key.pem", 16384).map_err(|_| SetupIssue::Certificate)?,
        );
        let certificates: Vec<_> = CertificateDer::pem_slice_iter(&certificates)
            .collect::<Result<_, _>>()
            .map_err(|_| SetupIssue::Certificate)?;
        let key = PrivateKeyDer::from_pem_slice(&key).map_err(|_| SetupIssue::Certificate)?;
        let tls =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| SetupIssue::Certificate)?
                .with_no_client_auth()
                .with_single_cert(certificates, key)
                .map_err(|_| SetupIssue::Certificate)?;
        let listener =
            TcpListener::bind(SocketAddrV4::new(bind, 0)).map_err(|_| SetupIssue::Network)?;
        Self::listen(
            listener,
            Arc::new(tls),
            ident.host_str().ok_or(SetupIssue::Configuration)?,
            (language, can_remember),
        )
        .map_err(|_| SetupIssue::Network)
    }

    fn listen(
        listener: TcpListener,
        tls: Arc<ServerConfig>,
        host: &str,
        form_ui: (Language, bool),
    ) -> io::Result<Self> {
        let authority = format!("{host}:{}", listener.local_addr()?.port());
        let secrets = Secrets::new()?;
        let site = format!("https://{authority}");
        let url = format!("{site}/p/{}", *secrets.token);
        let qr = QrCode::encode_text(&url, QrCodeEcc::Medium).map_err(|_| invalid())?;
        let code = (*secrets.code).clone();
        let manual_url = format!("{site}/");
        let active = Arc::new(AtomicBool::new(true));
        let worker = active.clone();
        let (send, replies) = mpsc::sync_channel(4);
        listener.set_nonblocking(true)?;
        let deadline = Instant::now() + SESSION;
        std::thread::Builder::new()
            .name("uxphotos-phone".into())
            .spawn(move || {
                serve(listener, tls, authority, secrets, form_ui, worker, send);
            })?;
        crate::runtime::log("pairing", "Temporary TLS listener started");
        Ok(Self {
            manual_url,
            code,
            qr,
            deadline,
            active,
            replies,
        })
    }

    pub fn event(&self) -> Option<Event> {
        self.replies.try_recv().ok()
    }

    pub fn seconds_remaining(&self, now: Instant) -> u64 {
        self.deadline
            .saturating_duration_since(now)
            .as_millis()
            .div_ceil(1000) as u64
    }
}

fn private_interface(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

fn default_interface() -> Option<Ipv4Addr> {
    let route = UdpSocket::bind("0.0.0.0:0").ok()?;
    // UDP connect selects the host's route without transmitting a datagram.
    route.connect("192.0.2.1:9").ok()?;
    match route.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        _ => None,
    }
}

struct Secrets {
    token: Zeroizing<String>,
    code: Zeroizing<String>,
}

impl Secrets {
    fn new() -> io::Result<Self> {
        let mut bytes = Zeroizing::new([0u8; 20]);
        getrandom::getrandom(&mut *bytes)
            .map_err(|_| io::Error::other("Secure randomness unavailable"))?;
        let token = Zeroizing::new(bytes[..16].iter().map(|n| format!("{n:02x}")).collect());
        let chars = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        let entropy = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let mut code = Zeroizing::new(String::with_capacity(8));
        for i in 0..6 {
            code.push(chars[((entropy >> (5 * i)) & 31) as usize] as char);
        }
        code.insert(3, '-');
        Ok(Self { token, code })
    }
    fn matches_code(&self, value: &str) -> bool {
        constant_equal(
            self.code.as_bytes(),
            value.trim().to_ascii_uppercase().as_bytes(),
        )
    }
}

fn constant_equal(expected: &[u8], actual: &[u8]) -> bool {
    expected.len() == actual.len()
        && expected
            .iter()
            .zip(actual)
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

struct TimedSocket {
    socket: TcpStream,
    deadline: Instant,
}
impl TimedSocket {
    fn time_left(&self) -> io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| io::ErrorKind::TimedOut.into())
    }
}
impl Read for TimedSocket {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.time_left()?))?;
        self.socket.read(data)
    }
}
impl Write for TimedSocket {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.time_left()?))?;
        self.socket.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

struct Request {
    path: String,
    post: bool,
    body: Zeroizing<Vec<u8>>,
}

fn request(stream: &mut impl Read, authority: &str) -> io::Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut header = Vec::new();
    loop {
        let size = reader
            .by_ref()
            .take((MAX_HEADER - header.len()) as u64)
            .read_until(b'\n', &mut header)?;
        if size == 0 || header.len() >= MAX_HEADER {
            return Err(invalid());
        }
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let text = std::str::from_utf8(&header).map_err(|_| invalid())?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next().ok_or_else(invalid)?.split(' ');
    let post = match first.next() {
        Some("POST") => true,
        Some("GET") => false,
        _ => return Err(invalid()),
    };
    let path = first
        .next()
        .filter(|path| path.starts_with('/') && path.len() <= 100)
        .ok_or_else(invalid)?;
    if first.next() != Some("HTTP/1.1") || first.next().is_some() {
        return Err(invalid());
    }
    let mut host = None;
    let mut origin = None;
    let mut length = None;
    let mut content = None;
    for (name, value) in lines.filter_map(|line| line.split_once(':')) {
        let value = value.trim();
        let duplicate = match name.to_ascii_lowercase().as_str() {
            "host" => host.replace(value).is_some(),
            "origin" => origin.replace(value).is_some(),
            "content-length" => length
                .replace(value.parse::<usize>().map_err(|_| invalid())?)
                .is_some(),
            "content-type" => content.replace(value).is_some(),
            "transfer-encoding" | "expect" => true,
            _ => false,
        };
        if duplicate {
            return Err(invalid());
        }
    }
    if host != Some(authority) {
        return Err(invalid());
    }
    let size = length.unwrap_or(0);
    if size > MAX_BODY
        || !post && size != 0
        || post
            && (origin != Some(format!("https://{authority}").as_str())
                || content != Some("application/x-www-form-urlencoded")
                || size == 0)
    {
        return Err(invalid());
    }
    let mut body = Zeroizing::new(vec![0; size]);
    reader.read_exact(&mut body)?;
    Ok(Request {
        path: path.into(),
        post,
        body,
    })
}

fn form(
    raw: &[u8],
    secrets: &Secrets,
    result: mpsc::SyncSender<Result<(), Error>>,
) -> io::Result<PhoneLogin> {
    let (mut code, mut user, mut password, mut otp, mut remember) = (None, None, None, None, None);
    let (mut save_password, mut trust_device) = (None, None);
    for (key, value) in url::form_urlencoded::parse(raw) {
        let value = Zeroizing::new(value.into_owned());
        let slot = match key.as_ref() {
            "code" => &mut code,
            "user" => &mut user,
            "password" => &mut password,
            "otp" => &mut otp,
            "remember" => &mut remember,
            "save_password" => &mut save_password,
            "trust_device" => &mut trust_device,
            _ => return Err(invalid()),
        };
        if slot.replace(value).is_some() {
            return Err(invalid());
        }
    }
    let code = code
        .filter(|code| secrets.matches_code(code))
        .ok_or_else(invalid)?;
    drop(code);
    let user = user
        .filter(|s| !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
        .ok_or_else(invalid)?;
    let password = password
        .filter(|s| !s.is_empty() && s.len() <= 512)
        .ok_or_else(invalid)?;
    let otp = otp.unwrap_or_default();
    if !otp.is_empty() && (otp.len() != 6 || !otp.bytes().all(|b| b.is_ascii_digit())) {
        return Err(invalid());
    }
    let remember = remember.is_some_and(|s| s.as_str() == "yes");
    Ok(PhoneLogin {
        user: user.trim().to_owned(),
        password,
        otp,
        remember,
        save_password: remember && save_password.is_some_and(|s| s.as_str() == "yes"),
        trust_device: remember && trust_device.is_some_and(|s| s.as_str() == "yes"),
        result,
    })
}

fn html(language: Language, content: &str) -> String {
    let lang = language.code();
    let title = language.say("Connect to UxPhotos", "Poveži se z UxPhotos");
    format!("<!doctype html><html lang=\"{lang}\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{title}</title><style>{}</style><main><p class=\"brand\">UxPhotos</p><h1>{title}</h1>{content}</main></html>", include_str!("phone.css"))
}

pub fn phone_form(language: Language, can_remember: bool) -> String {
    let t = |a, b| language.say(a, b);
    let remember = if can_remember {
        format!(
            r#"<label class="check"><input type="checkbox" name="remember" value="yes">{}</label>"#,
            t("Remember Me", "Zapomni si me")
        )
    } else {
        String::new()
    };
    let options = if cfg!(feature = "b7-unlock-dev") {
        if can_remember {
            format!(
                "<p>{}</p>",
                t(
                    "Save your DSM password. Unlock each time you open UxPhotos.",
                    "Shranite geslo DSM. Odklenite shrambo ob vsakem zagonu UxPhotos."
                )
            )
        } else {
            String::new()
        }
    } else if crate::sdl::TV {
        format!("<label class=\"check\"><input type=\"checkbox\" name=\"save_password\" value=\"yes\">{}</label><label class=\"check\"><input type=\"checkbox\" name=\"trust_device\" value=\"yes\">{}</label><p>{} {} {} {}</p>",
            t("Save password", "Shrani geslo"),
            t("Remember this device", "Zapomni si to napravo"),
            t("For trusted TVs and apps only.", "Samo za zaupanja vredne TV-je in aplikacije."),
            t("TV sign-in has no app-level storage encryption.", "TV prijava nima šifriranja na ravni aplikacije."),
            t("Save password allows sign-in after a timeout.", "Shranjeno geslo omogoča prijavo po poteku seje."),
            t("Use a restricted DSM account.", "Uporabite omejen račun DSM."),)
    } else {
        String::new()
    };
    html(language,&format!(
        "<p>{}</p><form method=\"post\" autocomplete=\"off\"><label>{}<input name=\"user\" autocomplete=\"username\" required maxlength=\"128\"></label><label>{}<input name=\"password\" type=\"password\" autocomplete=\"current-password\" required maxlength=\"512\"></label><label>{}<input name=\"otp\" maxlength=\"6\" inputmode=\"numeric\" autocomplete=\"one-time-code\"></label><label>{}<input name=\"code\" required maxlength=\"7\" autocapitalize=\"characters\" autocomplete=\"off\"></label>{remember}{options}<button>{}</button></form>",
        t("Enter your Synology information and the pairing code shown on the TV.","Vnesite podatke Synology in kodo na televizorju."),
        t("Username","Uporabniško ime"),
        t("Password","Geslo"),t("Verification code, if required","Potrditvena koda, če je potrebna"),
        t("TV pairing code","Koda za povezavo s TV"),t("Connect","Poveži se")))
}

fn message(language: Language, text: &'static str) -> String {
    html(language, &format!("<p>{text}</p>"))
}

fn respond(stream: &mut impl Write, status: &str, body: &str) -> io::Result<()> {
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'\r\n\r\n{body}",body.len())?;
    stream.flush()
}

fn serve(
    listener: TcpListener,
    tls: Arc<ServerConfig>,
    authority: String,
    secrets: Secrets,
    form_ui: (Language, bool),
    active: Arc<AtomicBool>,
    send: mpsc::SyncSender<Event>,
) {
    let (language, can_remember) = form_ui;
    let expires = Instant::now() + SESSION;
    let mut announced = false;
    let mut posts = 0;
    let mut attempts = 0;
    let mut started = None;
    while active.load(Ordering::Acquire)
        && Instant::now() < expires
        && posts < MAX_POSTS
        && attempts < MAX_CONNECTIONS
    {
        let Ok((socket, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        attempts += 1;
        if socket.set_nonblocking(false).is_err() {
            continue;
        }
        let Ok(connection) = ServerConnection::new(tls.clone()) else {
            break;
        };
        let socket = TimedSocket {
            socket,
            deadline: expires.min(Instant::now() + Duration::from_secs(4)),
        };
        let mut stream = StreamOwned::new(connection, socket);
        let Ok(req) = request(&mut stream, &authority) else {
            continue;
        };
        let allowed = req.path == "/"
            || req
                .path
                .strip_prefix("/p/")
                .is_some_and(|token| constant_equal(secrets.token.as_bytes(), token.as_bytes()));
        if !allowed {
            let _ = respond(&mut stream, "404 Not Found", "");
            continue;
        }
        if !announced {
            announced = true;
            let _ = send.try_send(Event::Phone);
        }
        if !req.post {
            let _ = respond(&mut stream, "200 OK", &phone_form(language, can_remember));
            continue;
        }
        posts += 1;
        if started.is_some_and(|last: Instant| last.elapsed() < Duration::from_secs(1)) {
            let _ = respond(&mut stream, "429 Too Many Requests", "");
            continue;
        }
        started = Some(Instant::now());
        let (result, callback) = mpsc::sync_channel(1);
        let Ok(login) = form(&req.body, &secrets, result) else {
            let _ = respond(
                &mut stream,
                "400 Bad Request",
                &message(
                    language,
                    language.say(
                        "Check the pairing code and go back to retry.",
                        "Preverite kodo in se vrnite za ponovni poskus.",
                    ),
                ),
            );
            continue;
        };
        if send.try_send(Event::Login(login)).is_err() {
            break;
        }
        // A valid code consumes the session, even on a DSM error.
        drop(listener);
        let stop = expires.min(Instant::now() + Duration::from_secs(35));
        let outcome = loop {
            match callback.recv_timeout(Duration::from_millis(75)) {
                Ok(result) => break Some(result),
                Err(mpsc::RecvTimeoutError::Disconnected) => break None,
                Err(mpsc::RecvTimeoutError::Timeout)
                    if Instant::now() >= stop || !active.load(Ordering::Acquire) =>
                {
                    break None
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
            }
        };
        stream.sock.deadline = Instant::now() + Duration::from_secs(2);
        let content = match outcome {
            Some(Ok(())) => language.say("Connected. You can close this page.","Povezava je vzpostavljena. Zaprite to stran."),
            Some(Err(error)) if error.needs_code() => language.say("Synology requires a valid verification code. Generate a new TV code or sign in manually.","Synology zahteva veljavno potrditveno kodo. Ustvarite novo TV kodo ali se prijavite ročno."),
            Some(Err(error)) => crate::app::error_text(language,error),
            None => language.say("Pairing was cancelled or timed out.","Povezava je preklicana ali je potekla."),
        };
        let _ = respond(&mut stream, "200 OK", &message(language, content));
        crate::runtime::log(
            "pairing",
            if matches!(outcome, Some(Ok(()))) {
                "Pairing completed"
            } else {
                "Pairing ended after authentication request"
            },
        );
        return;
    }
    let _ = send.try_send(Event::Expired);
    crate::runtime::log("pairing", "Pairing listener stopped");
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, RootCertStore};

    fn fixture() -> (Session, Arc<ClientConfig>) {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let certificates = CertificateDer::pem_slice_iter(include_bytes!(
            "../assets/test/pairing-fixture-cert.pem"
        ))
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
        let key =
            PrivateKeyDer::from_pem_slice(include_bytes!("../assets/test/pairing-fixture-key.pem"))
                .unwrap();
        let tls = ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certificates, key)
            .unwrap();
        let mut roots = RootCertStore::empty();
        roots
            .add(
                CertificateDer::from_pem_slice(include_bytes!("../assets/test/pairing-ca.pem"))
                    .unwrap(),
            )
            .unwrap();
        let client = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        (
            Session::listen(socket, Arc::new(tls), "localhost", (Language::En, true)).unwrap(),
            Arc::new(client),
        )
    }

    fn exchange(port: u16, client: Arc<ClientConfig>, request: String) -> io::Result<String> {
        let conn =
            ClientConnection::new(client, ServerName::try_from("localhost").unwrap()).unwrap();
        let socket =
            TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2))?;
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut stream = StreamOwned::new(conn, socket);
        stream.write_all(request.as_bytes())?;
        stream.flush()?;
        let mut data = String::new();
        match stream.read_to_string(&mut data) {
            Ok(_) => Ok(data),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof && !data.is_empty() => {
                Ok(data)
            }
            Err(error) => Err(error),
        }
    }

    #[test]
    fn tls_listener_consumes_the_code_and_rejects_replay_after_authenticated_handoff() {
        let (session, client) = fixture();
        let port = url::Url::parse(&session.manual_url)
            .unwrap()
            .port()
            .unwrap();
        let authority = format!("localhost:{port}");
        let get = format!("GET / HTTP/1.1\r\nHost: {authority}\r\n\r\n");
        let phone = exchange(port, client.clone(), get.clone()).unwrap();
        assert!(phone.contains("200 OK") && !phone.contains("name=\"server\""));
        assert!(!phone.contains(&session.code));
        assert!(matches!(
            session
                .replies
                .recv_timeout(Duration::from_secs(1))
                .unwrap(),
            Event::Phone
        ));
        let body = format!(
            "user=owner&password=fixture&remember=yes&code={}",
            session.code
        );
        let request = format!("POST / HTTP/1.1\r\nHost: {authority}\r\nOrigin: https://{authority}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",body.len());
        let mobile = std::thread::spawn({
            let client = client.clone();
            move || exchange(port, client, request).unwrap()
        });
        let Event::Login(login) = session
            .replies
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
        else {
            panic!("no verified form");
        };
        assert_eq!(&*login.password, "fixture");
        assert!(login.remember);
        login.result.send(Ok(())).unwrap();
        assert!(mobile.join().unwrap().contains("You can close this page."));
        assert!(exchange(port, client, get).is_err());
    }

    #[test]
    fn enforces_same_origin_and_input_limits() {
        let origin = "tv.example:49152";
        let make = |host, from, size| {
            format!("POST / HTTP/1.1\r\nHost: {host}\r\nOrigin: {from}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {size}\r\n\r\na=b")
        };
        assert!(request(
            &mut make(origin, "https://tv.example:49152", 3).as_bytes(),
            origin
        )
        .is_ok());
        assert!(request(
            &mut make(origin, "https://other.invalid", 3).as_bytes(),
            origin
        )
        .is_err());
        assert!(request(
            &mut make("other.invalid", "https://tv.example:49152", 3).as_bytes(),
            origin
        )
        .is_err());
        assert!(request(
            &mut make(origin, "https://tv.example:49152", 4097).as_bytes(),
            origin
        )
        .is_err());
    }

    #[test]
    fn code_is_independent_and_the_browser_cannot_override_the_nas() {
        let secrets = Secrets::new().unwrap();
        let other = Secrets::new().unwrap();
        assert_ne!(*secrets.token, *other.token);
        let code = &*secrets.code;
        let submit = |extra: &str, given: &str| {
            let body =
                format!("user=user&password=test&otp=123456&remember=yes&code={given}{extra}");
            form(body.as_bytes(), &secrets, mpsc::sync_channel(1).0)
        };
        assert!(submit("&server=https%3A%2F%2Fother.invalid", code).is_err());
        assert!(submit("", "invalid").is_err());
        assert!(submit("", code).unwrap().remember);
    }
}
