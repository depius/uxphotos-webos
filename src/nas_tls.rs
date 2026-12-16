//! Certificate trust for explicitly configured HTTPS NAS endpoints.
use crate::synology::Error;
use rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        WebPkiServerVerifier,
    },
    pki_types::{pem::PemObject, CertificateDer, ServerName, UnixTime},
    CertificateError, ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, RwLock},
    time::{Duration, Instant},
};
use url::Url;
use x509_parser::{certificate::X509Certificate, extensions::ParsedExtension, prelude::FromDer};

const MAX_FILE: u64 = 32 * 1024;
const MAX_PINS: usize = 16;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering as MemoryOrder};
static PINS: OnceLock<RwLock<Store>> = OnceLock::new();
// Separate from the persisted map, so a later normal save cannot serialize it.
static TEMPORARY_PIN: RwLock<Option<(String, Certificate)>> = RwLock::new(None);
#[cfg(feature = "b7-unlock-dev")]
static ENCRYPTED_LOCKED: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "b7-unlock-dev")]
pub fn require_encrypted() {
    ENCRYPTED_LOCKED.store(true, MemoryOrder::Release);
}

#[cfg(feature = "b7-unlock-dev")]
pub fn is_encrypted_locked() -> bool {
    ENCRYPTED_LOCKED.load(MemoryOrder::Acquire)
}

#[cfg(feature = "b7-unlock-dev")]
pub fn can_create_encrypted() -> bool {
    !is_encrypted_locked()
        && PINS.get().is_some_and(|current| {
            let store = current.read().unwrap();
            matches!(store.storage, Storage::Session)
                && store
                    .values
                    .read()
                    .unwrap()
                    .as_ref()
                    .is_ok_and(BTreeMap::is_empty)
        })
}

#[cfg(feature = "b7-unlock-dev")]
pub(crate) fn validate_pin_map(values: &BTreeMap<String, Certificate>) -> io::Result<()> {
    Store::validate_pins(values)
}

#[cfg(feature = "b7-unlock-dev")]
pub fn activate_encrypted(vault: Arc<crate::encrypted_vault::Vault>) -> io::Result<()> {
    // Unlock the HTTPS verifier before allowing any remembered login to run.
    let values = vault.trust()?;
    validate_pin_map(&values)?;
    let mut store = PINS.get().ok_or(io::ErrorKind::NotFound)?.write().unwrap();
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    if matches!(store.storage, Storage::Db8(_)) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    // Never promote earlier session-only trust to durable trust.
    clear_temporary();
    *store = Store {
        storage: Storage::Encrypted(vault),
        cold: AtomicU8::new(0),
        read_only_session: Default::default(),
        values: RwLock::new(Ok(values)),
    };
    Ok(())
}

#[cfg(feature = "b7-unlock-dev")]
pub fn finish_encrypted_unlock() {
    // The controller calls this only after preferences and the typed login
    // store are ready. A worker alone cannot activate NAS requests.
    if PINS
        .get()
        .is_some_and(|pins| matches!(pins.read().unwrap().storage, Storage::Encrypted(_)))
    {
        ENCRYPTED_LOCKED.store(false, MemoryOrder::Release);
    }
}

const COLD: u8 = 1;
const REVIEWING: u8 = 2;
// One retry on the next HTTPS request. A newly ready login backend can arm one more.
static REOPEN_ARMED: AtomicBool = AtomicBool::new(true);

pub fn warm_trust() {
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    {
        #[cfg(feature = "b7-unlock-dev")]
        if is_encrypted_locked() {
            return;
        }
        if let Some(pins) = PINS.get() {
            reopen_cold(pins, &REOPEN_ARMED, Store::db8);
        }
    }
}

pub fn login_backend_ready() {
    REOPEN_ARMED.store(true, MemoryOrder::Release);
}

pub fn cancel_review() {
    if let Some(pins) = PINS.get() {
        let _ = pins.read().unwrap().cold.compare_exchange(
            REVIEWING,
            COLD,
            MemoryOrder::AcqRel,
            MemoryOrder::Acquire,
        );
    }
}

#[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
fn reopen_cold(pins: &RwLock<Store>, armed: &AtomicBool, reopen: impl FnOnce() -> Store) {
    if pins.read().unwrap().cold.load(MemoryOrder::Acquire) != COLD
        || !armed.swap(false, MemoryOrder::AcqRel)
    {
        return;
    }
    // DB8 I/O runs on the connection worker, without blocking rendering or enrollment.
    let next = reopen();
    let mut current = pins.write().unwrap();
    if current.cold.load(MemoryOrder::Acquire) == COLD
        && next.cold.load(MemoryOrder::Acquire) != COLD
    {
        *current = next;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Certificate {
    pub fingerprint: [u8; 32],
    pub subject: String,
    pub issuer: String,
    pub from: String,
    pub until: String,
}

impl Certificate {
    pub fn lines(&self) -> [String; 2] {
        [0, 16].map(|start| {
            self.fingerprint[start..start + 16]
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join(":")
        })
    }
}

struct Store {
    storage: Storage,
    cold: AtomicU8,
    read_only_session: std::sync::atomic::AtomicBool,
    values: RwLock<io::Result<BTreeMap<String, Certificate>>>,
}

enum Storage {
    Session,
    File(PathBuf),
    #[cfg(feature = "b7-unlock-dev")]
    Encrypted(Arc<crate::encrypted_vault::Vault>),
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    Db8(Mutex<Option<u64>>),
}

fn backend_unavailable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotConnected
            | io::ErrorKind::TimedOut
            | io::ErrorKind::WouldBlock
            | io::ErrorKind::PermissionDenied
    )
}

fn fresh_pin_absence(
    key: &str,
    fresh: io::Result<BTreeMap<String, Certificate>>,
    backend_was_unavailable: bool,
) -> io::Result<()> {
    match fresh {
        Ok(pins) if !pins.contains_key(key) => Ok(()),
        Ok(_) => Err(io::ErrorKind::Interrupted.into()),
        // Only a genuinely unavailable startup backend permits an independently
        // reviewed in-memory pin without a positive durable absence check.
        // Never reinterpret invalid data, a readback conflict, or a store that
        // was previously readable as proof that no durable pin exists.
        Err(error) if backend_was_unavailable && backend_unavailable(&error) => Ok(()),
        Err(error) => Err(error),
    }
}

impl Store {
    fn session() -> Self {
        Self {
            storage: Storage::Session,
            cold: AtomicU8::new(0),
            read_only_session: Default::default(),
            values: RwLock::new(Ok(BTreeMap::new())),
        }
    }

    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    fn cold_session() -> Self {
        let store = Self::session();
        store.cold.store(COLD, MemoryOrder::Release);
        store
    }

    fn open(path: PathBuf) -> Self {
        let values = (|| {
            let info = match fs::symlink_metadata(&path) {
                Ok(info) => info,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
                Err(error) => return Err(error),
            };
            if !info.is_file()
                || info.len() > MAX_FILE
                || !path.parent().is_some_and(crate::runtime::existing_private)
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if info.permissions().mode() & 0o077 != 0 {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
            }
            let mut bytes = Vec::new();
            fs::File::open(&path)?
                .take(MAX_FILE + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_FILE {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Self::decode(&bytes)
        })();
        Self {
            storage: Storage::File(path),
            cold: AtomicU8::new(0),
            read_only_session: Default::default(),
            values: RwLock::new(values),
        }
    }

    fn decode(bytes: &[u8]) -> io::Result<BTreeMap<String, Certificate>> {
        let values: BTreeMap<String, Certificate> =
            serde_json::from_slice(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
        Self::validate_pins(&values)?;
        Ok(values)
    }

    fn validate_pins(values: &BTreeMap<String, Certificate>) -> io::Result<()> {
        if values.len() > MAX_PINS
            || values
                .keys()
                .any(|key| eligible_origin(key).as_deref() != Some(key))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn db8() -> Self {
        let (revision, values) = match crate::native_db8::read("trust") {
            Ok(snapshot) => (
                snapshot.revision,
                snapshot.value.map_or_else(
                    || Ok(BTreeMap::new()),
                    |bytes| Self::decode(bytes.as_bytes()),
                ),
            ),
            Err(error) if backend_unavailable(&error) => {
                crate::runtime::log(
                    "tls",
                    &format!("Using session-only certificate trust ({})", error.kind()),
                );
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotConnected
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                ) {
                    return Self::cold_session();
                }
                return Self::session();
            }
            Err(error) => (None, Err(error)),
        };
        Self {
            storage: Storage::Db8(Mutex::new(revision)),
            cold: AtomicU8::new(0),
            read_only_session: Default::default(),
            values: RwLock::new(values),
        }
    }

    fn check_temporary(&self, key: &str) -> io::Result<()> {
        if self.get(key).map_err(io::Error::other)?.is_some() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        match &self.storage {
            #[cfg(feature = "b7-unlock-dev")]
            Storage::Encrypted(vault) => fresh_pin_absence(key, vault.trust(), false),
            Storage::File(path) => fresh_pin_absence(
                key,
                Self::open(path.clone()).values.into_inner().unwrap(),
                false,
            ),
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            Storage::Db8(_) => Self::check_db8_temporary(key, false),
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            Storage::Session if crate::native_db8::installed() => {
                Self::check_db8_temporary(key, true)
            }
            Storage::Session => Ok(()),
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    fn check_db8_temporary(key: &str, backend_was_unavailable: bool) -> io::Result<()> {
        let response = crate::native_db8::read("trust").and_then(|snapshot| {
            snapshot.value.map_or_else(
                || Ok(BTreeMap::new()),
                |bytes| Self::decode(bytes.as_bytes()),
            )
        });
        fresh_pin_absence(key, response, backend_was_unavailable)
    }

    fn session_only(&self) -> bool {
        matches!(self.storage, Storage::Session)
            || self
                .read_only_session
                .load(std::sync::atomic::Ordering::Acquire)
    }

    // A write error alone is ambiguous: DB8 might already have committed.
    #[cfg(any(test, all(target_os = "linux", target_arch = "arm")))]
    fn offer_session_after_refusal(
        &self,
        first_pin: bool,
        error: &io::Error,
        still_empty: impl FnOnce() -> bool,
    ) {
        if first_pin && error.kind() == io::ErrorKind::PermissionDenied && still_empty() {
            self.read_only_session
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }

    fn expected(&self, key: &str) -> Result<Option<[u8; 32]>, Issue> {
        let expected = self.get(key)?.map(|pin| pin.fingerprint);
        if expected.is_none() && self.session_only() {
            // An inaccessible persisted pin must never be superseded by ordinary CA validation.
            return Err(Issue::ReviewRequired);
        }
        Ok(expected)
    }

    fn get(&self, key: &str) -> Result<Option<Certificate>, Issue> {
        self.values
            .read()
            .unwrap()
            .as_ref()
            .map(|entries| entries.get(key).cloned())
            .map_err(|error| {
                if error.kind() == io::ErrorKind::InvalidData {
                    Issue::Invalid
                } else {
                    Issue::TrustStore
                }
            })
    }

    fn replace(&mut self, key: String, certificate: Option<Certificate>) -> io::Result<()> {
        let mut current = self.values.write().unwrap();
        let mut updated = current
            .as_ref()
            .map_err(|error| io::Error::new(error.kind(), "Cannot read NAS certificate trust"))?
            .clone();
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        let enrolling = certificate.is_some();
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        let first_pin = updated.is_empty() && enrolling;
        if let Some(value) = certificate {
            updated.insert(key, value);
        } else {
            updated.remove(&key);
        }
        if updated.len() > MAX_PINS {
            return Err(io::ErrorKind::StorageFull.into());
        }
        match &self.storage {
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            Storage::Db8(_) if self.session_only() => {
                // The user may have left the second confirmation open for a while.
                // Never overlay a record made by another process while they checked.
                if enrolling {
                    let snapshot = crate::native_db8::read("trust")?;
                    if snapshot.revision.is_some() || snapshot.value.is_some() {
                        return Err(io::ErrorKind::Interrupted.into());
                    }
                }
            }
            #[cfg(test)]
            Storage::File(_) if self.session_only() => {}
            Storage::Session => {}
            #[cfg(feature = "b7-unlock-dev")]
            Storage::Encrypted(vault) => vault.store_trust(&updated)?,
            Storage::File(path) => crate::runtime::save_private(
                path,
                &serde_json::to_vec(&updated).map_err(io::Error::other)?,
            )?,
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            Storage::Db8(revision) => {
                let mut generation = revision.lock().unwrap();
                let bytes = (!updated.is_empty())
                    .then(|| serde_json::to_string(&updated))
                    .transpose()
                    .map_err(io::Error::other)?;
                match crate::native_db8::replace("trust", *generation, bytes.as_deref()) {
                    Ok(next) => *generation = next,
                    Err(error) => {
                        self.offer_session_after_refusal(
                            first_pin && generation.is_none(),
                            &error,
                            || {
                                crate::native_db8::read("trust")
                                    .is_ok_and(|s| s.revision.is_none() && s.value.is_none())
                            },
                        );
                        // Never accept a pin on failed persistent confirmation.
                        return Err(error);
                    }
                }
            }
        }
        *current = Ok(updated);
        // Never migrate or reinterpret a user-confirmed session-only pin.
        self.cold.store(0, MemoryOrder::Release);
        Ok(())
    }
}

#[cfg(feature = "b7-unlock-dev")]
pub(crate) fn init_encrypted(settings: &Path) {
    if crate::runtime::encrypted_root_required()
        || crate::encrypted_vault::location(settings).is_some_and(|path| {
            crate::encrypted_vault::status(&path) != crate::encrypted_vault::Status::Absent
        })
    {
        require_encrypted();
    }
    let _ = PINS.set(RwLock::new(Store::session()));
}

#[cfg(feature = "b7-unlock-dev")]
pub fn cancel_encrypted_creation() -> bool {
    let Some(store) = PINS.get() else {
        return false;
    };
    let store = store.read().unwrap();
    if !matches!(store.storage, Storage::Session) {
        return false;
    }
    ENCRYPTED_LOCKED.store(false, MemoryOrder::Release);
    true
}

pub fn init(settings: &Path) {
    #[cfg(feature = "b7-unlock-dev")]
    if crate::encrypted_vault::USE_VAULT_AUTH {
        init_encrypted(settings);
        return;
    }
    if crate::sdl::TV {
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        if crate::native_db8::installed() {
            let _ = PINS.set(RwLock::new(Store::cold_session()));
            return;
        }
        let _ = PINS.set(RwLock::new(Store::session()));
    } else if let Some(directory) = settings.parent() {
        let _ = PINS.set(RwLock::new(Store::open(directory.join("nas-trust.json"))));
    }
}

fn eligible(address: &str) -> Option<Url> {
    crate::network::direct_lan(address).filter(|url| url.scheme() == "https")
}

fn eligible_origin(address: &str) -> Option<String> {
    eligible(&format!("{}/", address.trim_end_matches('/')))
        .map(|url| url.origin().ascii_serialization())
}

pub fn saved(address: &str) -> Option<Certificate> {
    PINS.get()?
        .read()
        .unwrap()
        .get(&eligible_origin(address)?)
        .ok()
        .flatten()
}

pub fn session_only(address: &str) -> bool {
    eligible(address).is_some() && PINS.get().is_some_and(|s| s.read().unwrap().session_only())
}

pub fn can_enroll(address: &str) -> bool {
    eligible(address).is_some_and(|url| crate::network::nas_allowed(url.as_str()))
}

pub fn clear_temporary() {
    *TEMPORARY_PIN.write().unwrap() = None;
}

pub fn save_temporary(address: &str, certificate: Certificate) -> io::Result<()> {
    #[cfg(feature = "b7-unlock-dev")]
    if is_encrypted_locked() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let key = eligible_origin(address).ok_or(io::ErrorKind::InvalidInput)?;
    let store = PINS.get().ok_or(io::ErrorKind::NotFound)?.read().unwrap();
    // The fingerprint review can remain open while the durable pin changes.
    // Cached absence does not authorize temporarily overriding a durable pin.
    store.check_temporary(&key)?;
    *TEMPORARY_PIN.write().unwrap() = Some((key, certificate));
    Ok(())
}

pub fn save(address: &str, value: Option<Certificate>) -> io::Result<()> {
    #[cfg(feature = "b7-unlock-dev")]
    if is_encrypted_locked() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let key = eligible_origin(address).ok_or(io::ErrorKind::InvalidInput)?;
    let enroll = value.is_some();
    let result = {
        // Serialize the change and clearing its in-memory predecessor against
        // new handshakes; forgetting durable trust must not revive an old pin.
        let mut store = PINS.get().ok_or(io::ErrorKind::NotFound)?.write().unwrap();
        let result = store.replace(key.clone(), value);
        if result.is_ok() {
            let mut temporary = TEMPORARY_PIN.write().unwrap();
            if temporary.as_ref().is_some_and(|(origin, _)| origin == &key) {
                *temporary = None;
            }
        }
        result
    };
    crate::runtime::log(
        "tls",
        &format!(
            "Local certificate {} outcome={:?}",
            if enroll { "enrollment" } else { "removal" },
            result.as_ref().err().map(io::Error::kind)
        ),
    );
    result
}

#[test]
fn temporary_trust_distinguishes_unavailable_startup_from_ambiguous_pin() {
    let key = "https://127.0.0.1:7701";
    for kind in [io::ErrorKind::InvalidData, io::ErrorKind::Interrupted] {
        assert_eq!(
            fresh_pin_absence(key, Err(kind.into()), true)
                .unwrap_err()
                .kind(),
            kind
        );
    }
    let kind = io::ErrorKind::PermissionDenied;
    assert!(fresh_pin_absence(key, Err(kind.into()), true).is_ok());
    assert_eq!(
        fresh_pin_absence(key, Err(kind.into()), false)
            .unwrap_err()
            .kind(),
        kind
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    Untrusted,
    Name,
    NoIpSan,
    Expired,
    NotYetValid,
    Changed,
    ReviewRequired,
    TrustStore,
    Invalid,
    Der,
    Signature,
    NoCertificate,
    Version,
    Handshake,
}

impl Issue {
    pub fn can_start_review(self) -> bool {
        self.can_review() && self != Self::Changed
    }

    pub fn can_review(self) -> bool {
        matches!(
            self,
            Self::Changed | Self::Name | Self::NoIpSan | Self::ReviewRequired | Self::Untrusted
        )
    }
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NAS TLS {self:?}")
    }
}
impl std::error::Error for Issue {}

impl From<Issue> for TlsError {
    fn from(issue: Issue) -> Self {
        Self::Other(rustls::OtherError(Arc::new(issue)))
    }
}

fn classify_tls(error: &TlsError) -> Issue {
    use CertificateError::*;
    match error {
        TlsError::Other(value) => value
            .0
            .downcast_ref::<Issue>()
            .copied()
            .unwrap_or(Issue::Handshake),
        TlsError::InvalidCertificate(UnknownIssuer) => Issue::Untrusted,
        TlsError::InvalidCertificate(NotValidForName | NotValidForNameContext { .. }) => {
            Issue::Name
        }
        TlsError::InvalidCertificate(Expired | ExpiredContext { .. }) => Issue::Expired,
        TlsError::InvalidCertificate(NotValidYet | NotValidYetContext { .. }) => Issue::NotYetValid,
        TlsError::InvalidCertificate(BadEncoding) => Issue::Der,
        TlsError::InvalidCertificate(
            BadSignature
            | UnsupportedSignatureAlgorithmContext { .. }
            | UnsupportedSignatureAlgorithmForPublicKeyContext { .. },
        ) => Issue::Signature,
        TlsError::InvalidCertificate(_) => Issue::Invalid,
        TlsError::NoCertificatesPresented => Issue::NoCertificate,
        TlsError::PeerIncompatible(
            rustls::PeerIncompatible::Tls12NotOffered
            | rustls::PeerIncompatible::ServerTlsVersionIsDisabledByOurConfig
            | rustls::PeerIncompatible::ServerDoesNotSupportTls12Or13,
        )
        | TlsError::AlertReceived(rustls::AlertDescription::ProtocolVersion) => Issue::Version,
        _ => Issue::Handshake,
    }
}

pub fn transport_error(mut error: &(dyn std::error::Error + 'static)) -> Error {
    for _ in 0..12 {
        if let Some(tls) = error.downcast_ref::<TlsError>() {
            return Error::Tls(classify_tls(tls));
        }
        if let Some(io) = error.downcast_ref::<io::Error>() {
            match io.kind() {
                io::ErrorKind::ConnectionRefused => return Error::Refused,
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
                    return Error::ConnectTimeout
                }
                _ => {}
            }
            if let Some(inner) = io.get_ref() {
                error = inner;
                continue;
            }
        }
        let Some(next) = error.source() else {
            break;
        };
        error = next;
    }
    Error::Network
}

fn inspect(
    der: &CertificateDer<'_>,
    issuers: &[CertificateDer<'_>],
    now: UnixTime,
    diagnostic: bool,
) -> Result<Certificate, Issue> {
    if der.len() > 32 * 1024 {
        return Err(Issue::Der);
    }
    let (tail, cert) = X509Certificate::from_der(der).map_err(|_| Issue::Der)?;
    if !tail.is_empty() || cert.extensions_map().is_err() {
        return Err(Issue::Der);
    }
    if diagnostic {
        crate::runtime::log("tls", &format!(
            "Leaf DER parsed, subject present={}, intermediates={}, certificate signature OID={}",
            cert.subject().iter().next().is_some(), issuers.len(), cert.signature_algorithm.algorithm));
    }
    let valid = cert.validity();
    let seconds = i64::try_from(now.as_secs()).map_err(|_| Issue::Invalid)?;
    if seconds < valid.not_before.timestamp() {
        return Err(Issue::NotYetValid);
    }
    if seconds > valid.not_after.timestamp() {
        return Err(Issue::Expired);
    }
    if cert.signature_algorithm != cert.tbs_certificate.signature
        || cert.signature_value.data.is_empty()
        || cert.signature_value.unused_bits != 0
    {
        return Err(Issue::Der);
    }
    match cert.signature_algorithm.algorithm.to_id_string().as_str() {
        "1.2.840.113549.1.1.11"
        | "1.2.840.113549.1.1.12"
        | "1.2.840.113549.1.1.13"
        | "1.2.840.113549.1.1.10"
        | "1.2.840.10045.4.3.2"
        | "1.2.840.10045.4.3.3"
        | "1.2.840.10045.4.3.4"
        | "1.3.101.112" => {}
        _ => return Err(Issue::Signature),
    }
    if cert.extensions().iter().any(|e| {
        e.critical
            && matches!(
                e.parsed_extension(),
                ParsedExtension::UnsupportedExtension { .. }
                    | ParsedExtension::ParseError { .. }
                    | ParsedExtension::Unparsed
            )
    }) || cert
        .key_usage()
        .map_err(|_| Issue::Invalid)?
        .is_some_and(|ku| !ku.value.digital_signature())
        || cert
            .extended_key_usage()
            .map_err(|_| Issue::Invalid)?
            .is_some_and(|eku| !eku.value.server_auth && !eku.value.any)
    {
        return Err(Issue::Invalid);
    }
    if cert.issuer() == cert.subject() {
        cert.verify_signature(None).map_err(|_| Issue::Signature)?;
    } else {
        let mut issuer_present = false;
        let signed = issuers.iter().any(|der| {
            X509Certificate::from_der(der).is_ok_and(|(tail, issuer)| {
                if !tail.is_empty() || issuer.subject() != cert.issuer() {
                    return false;
                }
                issuer_present = true;
                cert.verify_signature(Some(issuer.public_key())).is_ok()
            })
        });
        if issuer_present && !signed {
            return Err(Issue::Signature);
        }
        // An explicitly verified leaf is the trust anchor when its issuer was omitted.
        // The TLS handshake still proves possession of the leaf's private key.
        if diagnostic && !issuer_present {
            crate::runtime::log(
                "tls",
                "Issuer omitted by NAS; independent leaf fingerprint required",
            );
        }
    }
    let display = |s: String| {
        s.chars()
            .filter(|ch| {
                !ch.is_control() && !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            .take(112)
            .collect()
    };
    Ok(Certificate {
        fingerprint: ring::digest::digest(&ring::digest::SHA256, der)
            .as_ref()
            .try_into()
            .unwrap(),
        subject: display(cert.subject().to_string()),
        issuer: display(cert.issuer().to_string()),
        from: valid.not_before.to_string(),
        until: valid.not_after.to_string(),
    })
}

#[derive(Debug)]
struct Verifier {
    standard: Arc<WebPkiServerVerifier>,
    origin: Option<String>,
    expected: Option<[u8; 32]>,
    capture: Option<Arc<Mutex<Option<Certificate>>>>,
    reported_pin: std::sync::atomic::AtomicBool,
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        if let Some(result) = &self.capture {
            crate::runtime::log("tls", "Certificate received during inspection handshake");
            *result.lock().unwrap() = Some(inspect(end, chain, now, true)?);
            return Ok(ServerCertVerified::assertion());
        }
        if let (Some(key), Some(store)) = (&self.origin, PINS.get()) {
            let current = effective_expected(&store.read().unwrap(), key)?;
            if current != self.expected {
                crate::runtime::log(
                    "tls",
                    "Saved trust changed since the HTTPS client was created",
                );
                return Err(Issue::Changed.into());
            }
            if let Some(pin) = self.expected {
                if ring::digest::digest(&ring::digest::SHA256, end).as_ref() != pin {
                    crate::runtime::log(
                        "tls",
                        "HTTPS leaf fingerprint does not match enrolled certificate",
                    );
                    return Err(Issue::Changed.into());
                }
                let first = !self
                    .reported_pin
                    .swap(true, std::sync::atomic::Ordering::Relaxed);
                inspect(end, chain, now, first)?;
                if first {
                    crate::runtime::log(
                        "tls",
                        "HTTPS leaf fingerprint matched and leaf validity checks passed",
                    );
                }
                return Ok(ServerCertVerified::assertion());
            }
        }
        let result = self
            .standard
            .verify_server_cert(end, chain, name, ocsp, now);
        if matches!(name, ServerName::IpAddress(_))
            && result
                .as_ref()
                .is_err_and(|e| classify_tls(e) == Issue::Name)
            && X509Certificate::from_der(end).is_ok_and(|(_, cert)| {
                cert.subject_alternative_name().is_ok_and(|names| {
                    !names.is_some_and(|names| {
                        names.value.general_names.iter().any(|name| {
                            matches!(name, x509_parser::extensions::GeneralName::IPAddress(_))
                        })
                    })
                })
            })
        {
            return Err(Issue::NoIpSan.into());
        }
        result
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.standard
            .verify_tls12_signature(message, cert, signature)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.standard
            .verify_tls13_signature(message, cert, signature)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.standard.supported_verify_schemes()
    }
}

fn effective_expected(store: &Store, key: &str) -> Result<Option<[u8; 32]>, Issue> {
    let temporary = TEMPORARY_PIN
        .read()
        .unwrap()
        .as_ref()
        .filter(|(saved_key, _)| saved_key == key)
        .map(|(_, cert)| cert.fingerprint);
    match store.expected(key) {
        Ok(existing) => Ok(existing.or(temporary)),
        Err(Issue::ReviewRequired) if temporary.is_some() => Ok(temporary),
        Err(issue) => Err(issue),
    }
}

fn configuration(
    origin: Option<String>,
    capture: Option<Arc<Mutex<Option<Certificate>>>>,
) -> Result<ClientConfig, Error> {
    let expected = match (origin.as_deref(), PINS.get()) {
        (Some(key), Some(store)) => {
            effective_expected(&store.read().unwrap(), key).map_err(Error::Tls)?
        }
        _ => None,
    };
    let mut roots =
        rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(file) = crate::runtime::ca_file() {
        match fs::symlink_metadata(file) {
            Ok(meta) if meta.is_file() && meta.len() <= 128 * 1024 => {
                let pem = fs::read(file).map_err(|_| Error::Tls(Issue::TrustStore))?;
                let mut count = 0;
                for certificate in CertificateDer::pem_slice_iter(&pem) {
                    roots
                        .add(certificate.map_err(|_| Error::Tls(Issue::TrustStore))?)
                        .map_err(|_| Error::Tls(Issue::TrustStore))?;
                    count += 1;
                }
                if count == 0 {
                    return Err(Error::Tls(Issue::TrustStore));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(Error::Tls(Issue::TrustStore)),
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let standard = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .map_err(|_| Error::Tls(Issue::TrustStore))?;
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| Error::Tls(Issue::Version))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Verifier {
            standard,
            origin,
            expected,
            capture,
            reported_pin: Default::default(),
        }))
        .with_no_client_auth();
    config.resumption = rustls::client::Resumption::disabled();
    Ok(config)
}

pub fn for_endpoint(endpoint: &Url) -> Result<(Arc<ClientConfig>, bool), Error> {
    #[cfg(feature = "b7-unlock-dev")]
    if is_encrypted_locked() {
        return Err(Error::Tls(Issue::TrustStore));
    }
    let origin = eligible(endpoint.as_str()).map(|url| url.origin().ascii_serialization());
    let local = origin.is_some();
    if local {
        warm_trust();
    }
    configuration(origin, None).map(|config| (Arc::new(config), local))
}

struct ProbeSocket(TcpStream, Instant);
impl ProbeSocket {
    fn left(&self) -> io::Result<Duration> {
        self.1
            .checked_duration_since(Instant::now())
            .filter(|time| !time.is_zero())
            .ok_or(io::ErrorKind::TimedOut.into())
    }
}
impl Read for ProbeSocket {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.0.set_read_timeout(Some(self.left()?))?;
        self.0.read(data)
    }
}
impl Write for ProbeSocket {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.set_write_timeout(Some(self.left()?))?;
        self.0.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

pub fn probe(address: &str) -> Result<Certificate, Error> {
    let url = eligible(address)
        .filter(|url| crate::network::nas_allowed(url.as_str()))
        .ok_or(Error::LocalOnly)?;
    let ip: std::net::IpAddr = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.into(),
        Some(url::Host::Ipv6(ip)) => ip.into(),
        _ => return Err(Error::Address),
    };
    let port = url.port_or_known_default().ok_or(Error::Address)?;
    warm_trust();
    crate::runtime::log("tls", "Certificate inspection started");
    let cert = Arc::new(Mutex::new(None));
    let config = Arc::new(configuration(None, Some(cert.clone()))?);
    let mut tls = rustls::ClientConnection::new(config, ServerName::IpAddress(ip.into()))
        .map_err(|err| Error::Tls(classify_tls(&err)))?;
    let end = Instant::now() + Duration::from_secs(8);
    let tcp = TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(4))
        .map_err(|err| transport_error(&err))?;
    crate::runtime::log(
        "tls",
        "Inspection TCP connection established; beginning TLS handshake",
    );
    let mut stream = ProbeSocket(tcp, end);
    while tls.is_handshaking() {
        tls.complete_io(&mut stream)
            .map_err(|err| match transport_error(&err) {
                Error::Network => Error::Tls(Issue::Handshake),
                classified => classified,
            })?;
    }
    let result = cert
        .lock()
        .unwrap()
        .take()
        .ok_or(Error::Tls(Issue::NoCertificate));
    if result.is_ok() {
        if let Some(pins) = PINS.get() {
            let _ = pins.read().unwrap().cold.compare_exchange(
                COLD,
                REVIEWING,
                MemoryOrder::AcqRel,
                MemoryOrder::Acquire,
            );
        }
    }
    crate::runtime::log(
        "tls",
        "Certificate inspection completed without HTTP; validity and handshake signature verified, SHA-256 fingerprint calculated",
    );
    result
}

#[cfg(any(
    test,
    all(feature = "engineering", target_os = "linux", target_arch = "arm")
))]
pub(crate) mod tests {
    use super::*;
    use crate::synology::Client;
    use rustls::{pki_types::PrivateKeyDer, ServerConfig, ServerConnection, StreamOwned};
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    #[test]
    #[ignore = "requires an explicitly supplied local NAS and sends no application data"]
    fn reviews_configured_local_nas_without_http() {
        let endpoint = std::env::var("UXPHOTOS_TEST_NAS").expect("local HTTPS endpoint");
        let result = probe(&endpoint);
        assert!(
            result
                .as_ref()
                .is_ok_and(|cert| cert.lines().iter().all(|line| line.len() == 47)),
            "credential-free review outcome: {:?}",
            result.err()
        );
    }

    fn fixture(cert: &[u8], key: &[u8]) -> Arc<ServerConfig> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        Arc::new(
            ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    CertificateDer::pem_slice_iter(cert)
                        .collect::<Result<_, _>>()
                        .unwrap(),
                    PrivateKeyDer::from_pem_slice(key).unwrap(),
                )
                .unwrap(),
        )
    }

    struct Server {
        port: u16,
        config: Arc<RwLock<Arc<ServerConfig>>>,
        requests: Arc<AtomicUsize>,
        logins: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
        worker: Option<std::thread::JoinHandle<()>>,
    }

    impl Server {
        #[cfg(test)]
        fn new(config: Arc<ServerConfig>) -> Self {
            Self::bound(TcpListener::bind("127.0.0.1:0").unwrap(), config)
        }
        fn bound(listener: TcpListener, config: Arc<ServerConfig>) -> Self {
            listener.set_nonblocking(true).unwrap();
            let port = listener.local_addr().unwrap().port();
            let config = Arc::new(RwLock::new(config));
            let requests = Arc::new(AtomicUsize::new(0));
            let logins = Arc::new(AtomicUsize::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let (tls, count, passwords, stop_worker) = (
                config.clone(),
                requests.clone(),
                logins.clone(),
                stop.clone(),
            );
            let worker = std::thread::spawn(move || {
                while !stop_worker.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((socket, _)) => {
                            socket.set_nonblocking(false).unwrap();
                            socket
                                .set_read_timeout(Some(Duration::from_secs(2)))
                                .unwrap();
                            socket
                                .set_write_timeout(Some(Duration::from_secs(2)))
                                .unwrap();
                            let connection =
                                ServerConnection::new(tls.read().unwrap().clone()).unwrap();
                            let _ =
                                respond(StreamOwned::new(connection, socket), &count, &passwords);
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2))
                        }
                        Err(error) => panic!("test accept {error}"),
                    }
                }
            });
            Self {
                port,
                config,
                requests,
                logins,
                stop,
                worker: Some(worker),
            }
        }
        fn url(&self, host: &str) -> String {
            format!("https://{host}:{}/", self.port)
        }
    }

    fn private_rsa() -> Arc<ServerConfig> {
        fixture(
            include_bytes!("../assets/test/nas-private-leaf.pem"),
            include_bytes!("../assets/test/nas-private-leaf-key.pem"),
        )
    }

    #[cfg(all(feature = "engineering", target_os = "linux", target_arch = "arm"))]
    pub fn arm_fixture() -> Result<(), String> {
        let listener = TcpListener::bind("10.77.0.1:0").map_err(|err| err.to_string())?;
        let server = Server::bound(listener, private_rsa());
        let address = server.url("10.77.0.1");
        assert!(session_only(&address));
        assert_eq!(
            Client::test(&address),
            Err(Error::Tls(Issue::ReviewRequired))
        );
        let status = std::process::Command::new("/app/uxphotos.bin")
            .args([
                "--inspect-nas-certificate",
                &address,
                "--state-dir",
                "/tmp/nas-inspection",
            ])
            .status()
            .map_err(|err| err.to_string())?;
        assert!(status.success());
        assert_eq!(server.requests.load(Ordering::Relaxed), 0);
        let certificate = probe(&address).map_err(|err| format!("{err:?}"))?;
        save(&address, Some(certificate)).map_err(|err| err.to_string())?;
        assert_eq!(Client::test(&address), Ok(()));
        assert!(server.requests.load(Ordering::Relaxed) > 0);
        assert_eq!(server.logins.load(Ordering::Relaxed), 0);
        let replacement = fixture(
            include_bytes!("../assets/test/nas-pin-two-cert.pem"),
            include_bytes!("../assets/test/nas-pin-two-key.pem"),
        );
        *server.config.write().unwrap() = replacement;
        assert_eq!(Client::test(&address), Err(Error::Tls(Issue::Changed)));
        println!("Private RSA leaf-only inspection passed through the production ARM executable");
        Ok(())
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let result = self.worker.take().unwrap().join();
            if !std::thread::panicking() {
                result.unwrap();
            }
        }
    }

    fn respond(
        stream: StreamOwned<ServerConnection, TcpStream>,
        count: &AtomicUsize,
        passwords: &AtomicUsize,
    ) -> io::Result<()> {
        let mut reader = BufReader::new(stream);
        let mut first = String::new();
        if reader.read_line(&mut first)? == 0 {
            return Ok(());
        }
        let mut length = 0;
        let mut cookie = false;
        let mut range = false;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            if line == "\r\n" {
                break;
            }
            let lower = line.to_ascii_lowercase();
            if let Some(size) = lower.strip_prefix("content-length:") {
                length = size.trim().parse::<usize>().unwrap();
            }
            cookie |= lower.contains("cookie: id=fixture-sid");
            range |= lower.starts_with("range: bytes=0-3");
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let body = String::from_utf8(body).unwrap();
        count.fetch_add(1, Ordering::Relaxed);
        let stream = reader.get_mut();
        if first.contains("method=download") {
            assert!(cookie && range);
            stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Length: 4\r\nContent-Range: bytes 0-3/8\r\nConnection: close\r\n\r\ntest")?;
        } else {
            let reply = if first.contains("query.cgi") {
                r#"{"success":true,"data":{"SYNO.API.Auth":{"path":"auth.cgi","minVersion":1,"maxVersion":7},"SYNO.Foto.Browse.Item":{"path":"entry.cgi","minVersion":1,"maxVersion":7},"SYNO.Foto.Download":{"path":"entry.cgi","minVersion":1,"maxVersion":2}}}"#
            } else if body.contains("method=login") {
                assert!(body.contains("passwd=fixture-password"));
                if cfg!(feature = "b7-unlock-dev") {
                    assert!(!body.contains("device_id") && !body.contains("enable_device_token"));
                }
                passwords.fetch_add(1, Ordering::Relaxed);
                let plain = body.contains("account=plain&");
                if plain {
                    assert!(!body.contains("otp_code"));
                }
                let trusted = body.contains("device_id=fixture-device");
                if plain || trusted {
                    r#"{"success":true,"data":{"sid":"fixture-sid","synotoken":"fixture-token"}}"#
                } else if !body.contains("otp_code") {
                    r#"{"success":false,"error":{"code":403}}"#
                } else if !body.contains("otp_code=123456") {
                    r#"{"success":false,"error":{"code":404}}"#
                } else {
                    r#"{"success":true,"data":{"sid":"fixture-sid","synotoken":"fixture-token","did":"fixture-device"}}"#
                }
            } else {
                assert!(cookie);
                r#"{"success":true,"data":{"synotoken":"fixture-token","list":[]}}"#
            };
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len())?;
        }
        stream.flush()
    }

    #[cfg(feature = "b7-unlock-dev")]
    #[test]
    fn encrypted_vault_is_required_before_synology_resume() {
        use crate::{auth::AccountClient, encrypted_vault as disk, session};
        const CHILD: &str = "UXPHOTOS_TEST_ENCRYPTED_NAS_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "nas_tls::tests::encrypted_vault_is_required_before_synology_resume",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                child.status.success(),
                "{}",
                String::from_utf8_lossy(&child.stderr)
            );
            return;
        }
        let nas = Server::new(private_rsa());
        let address = nas.url("127.0.0.1");
        let root = std::env::temp_dir().join(format!(
            "uxphotos-vault-integration-{}-{}",
            std::process::id(),
            nas.port,
        ));
        assert!(crate::runtime::private_directory(&root));
        let settings = root.join("settings.json");
        init(&settings);
        let path = root.join(disk::FILE_NAME);
        let certificate = probe(&address).unwrap();
        assert_eq!(nas.requests.load(Ordering::Relaxed), 0);
        let phrase = "fixture station oak meteor";
        let open = |p, create| disk::open(path.clone(), p, create);
        let no_network = || {
            let before = nas.requests.load(Ordering::Relaxed);
            assert!(Client::test(&address).is_err());
            assert!(probe(&address).is_err());
            assert!(save(&address, Some(certificate.clone())).is_err());
            assert!(save_temporary(&address, certificate.clone()).is_err());
            assert_eq!(nas.requests.load(Ordering::Relaxed), before);
        };
        require_encrypted();
        assert!(session::Store::new(&settings).is_none());
        no_network();

        let vault = open(phrase, true).unwrap();
        let store = session::Store::encrypted(vault.clone()).unwrap();
        activate_encrypted(vault).unwrap();
        no_network();
        finish_encrypted_unlock();
        save(&address, Some(certificate.clone())).unwrap();
        let user = "fixture";
        let password = "fixture-password";
        let mut account = AccountClient::login(
            address.clone(),
            user.into(),
            password,
            "123456",
            true,
            None,
            &|| true,
        )
        .unwrap();
        account.remember_login(store.consented_ticket(&address, user).unwrap(), password);
        assert!(account.remember_available && !account.storage_failed);
        assert_eq!(nas.logins.load(Ordering::Relaxed), 1);
        drop(account);
        drop(store);

        let stored = fs::read(&path).unwrap();
        require_encrypted();
        assert!(open("incorrect phrase for fixture", false).is_err());
        assert_eq!(fs::read(&path).unwrap(), stored);
        no_network();
        let mut damaged = stored.clone();
        *damaged.last_mut().unwrap() ^= 1;
        crate::runtime::save_private(&path, &damaged).unwrap();
        assert!(open(phrase, false).is_err());
        no_network();
        crate::runtime::save_private(&path, &stored).unwrap();

        let vault = open(phrase, false).unwrap();
        let store = session::Store::encrypted(vault.clone()).unwrap();
        assert!(store.exists_for(&address, user));
        assert!(!store.exists_for(&address, "other-account"));
        activate_encrypted(vault.clone()).unwrap();
        finish_encrypted_unlock();
        assert_eq!(
            saved(&address).unwrap().fingerprint,
            certificate.fingerprint
        );
        let reauthenticate = |otp| {
            AccountClient::restore(
                address.clone(),
                user.into(),
                store.ticket(),
                true,
                &|| true,
                otp,
            )
        };
        assert!(matches!(reauthenticate(""), Err(Error::Otp)));
        assert!(matches!(reauthenticate("654321"), Err(Error::WrongOtp)));
        let account = reauthenticate("123456").unwrap();
        assert!(account.remember_available);
        assert_eq!(
            nas.logins.load(Ordering::Relaxed),
            4,
            "each attempt used fresh DSM auth"
        );
        // The first timeout starts one fresh DSM login; it cannot replay a
        // previously valid code. Further requests stop at the same challenge.
        for _ in 0..2 {
            assert_eq!(
                account.request(&|| true, |_| Err::<(), _>(Error::SessionTimeout)),
                Err(Error::Otp)
            );
        }
        assert_eq!(nas.logins.load(Ordering::Relaxed), 5);
        assert!(vault.login().unwrap().unwrap().is_credential_record());
        *nas.config.write().unwrap() = fixture(
            include_bytes!("../assets/test/nas-pin-two-cert.pem"),
            include_bytes!("../assets/test/nas-pin-two-key.pem"),
        );
        let before = nas.requests.load(Ordering::Relaxed);
        assert_eq!(Client::test(&address), Err(Error::Tls(Issue::Changed)));
        assert!(matches!(
            reauthenticate("123456"),
            Err(Error::Tls(Issue::Changed))
        ));
        assert_eq!(nas.requests.load(Ordering::Relaxed), before);

        store.forget_for(&address, user).unwrap();
        assert!(vault.login().unwrap().is_none());

        // With the original certificate and a password-only account, timeout
        // must transparently reauthenticate and retry the operation just once.
        *nas.config.write().unwrap() = private_rsa();
        let mut plain = AccountClient::login(
            address.clone(),
            "plain".into(),
            password,
            "",
            false,
            None,
            &|| true,
        )
        .unwrap();
        plain.remember_login(store.consented_ticket(&address, "plain").unwrap(), password);
        let attempts = AtomicUsize::new(0);
        let before = nas.logins.load(Ordering::Relaxed);
        plain
            .request(&|| true, |client| {
                if attempts.fetch_add(1, Ordering::Relaxed) == 0 {
                    Err(Error::SessionTimeout)
                } else {
                    client.health(&|| true)
                }
            })
            .unwrap();
        assert_eq!(attempts.load(Ordering::Relaxed), 2);
        assert_eq!(nas.logins.load(Ordering::Relaxed), before + 1);
        assert!(vault.login().unwrap().unwrap().is_credential_record());
        store.forget_for(&address, "plain").unwrap();
        save(&address, None).unwrap();
        assert!(open(phrase, false).unwrap().trust().unwrap().is_empty());
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn local_tls_requires_a_verified_endpoint_before_credentials_and_range_requests() {
        use crate::model::Space;
        const CHILD: &str = "UXPHOTOS_TEST_PIN_CHILD";
        let Ok(mode) = std::env::var(CHILD) else {
            for mode in ["persistent", "session", "denied-first-write"] {
                let result = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "nas_tls::tests::local_tls_requires_a_verified_endpoint_before_credentials_and_range_requests"])
                    .env(CHILD, mode).output().unwrap();
                assert!(
                    result.status.success(),
                    "{mode}\n{}\n{}",
                    String::from_utf8_lossy(&result.stdout),
                    String::from_utf8_lossy(&result.stderr)
                );
            }
            return;
        };
        let initially_session = mode == "session";
        let session_only = mode != "persistent";
        let unverified = if initially_session {
            Issue::ReviewRequired
        } else {
            Issue::Untrusted
        };
        if initially_session {
            assert!(PINS.set(RwLock::new(Store::session())).is_ok());
        }
        let pem = include_bytes!("../assets/test/nas-private-leaf.pem");
        let first = private_rsa();
        let second = fixture(
            include_bytes!("../assets/test/nas-pin-two-cert.pem"),
            include_bytes!("../assets/test/nas-pin-two-key.pem"),
        );
        let nas = Server::new(first.clone());
        let other_port = Server::new(first);
        let root = std::env::temp_dir().join(format!(
            "uxphotos-pin-test-{}-{}",
            std::process::id(),
            nas.port
        ));
        assert!(crate::runtime::private_directory(&root));
        crate::runtime::save_private(
            &root.join("nas-ca.pem"),
            include_bytes!("../assets/test/pairing-ca.pem"),
        )
        .unwrap();
        let test_hook = std::panic::take_hook();
        crate::runtime::init(root.join("app.log"), &root.join("settings.json"));
        std::panic::set_hook(test_hook);
        let address = nas.url("127.0.0.1");
        let login =
            || Client::login_device(&address, "fixture", "fixture-password", "123456", Some(""));
        assert_eq!(Client::test(&address), Err(Error::Tls(unverified)));
        assert!(unverified.can_start_review());
        for blocked in [
            Issue::Changed,
            Issue::Expired,
            Issue::NotYetValid,
            Issue::Invalid,
            Issue::TrustStore,
        ] {
            assert!(!blocked.can_start_review());
        }
        assert!(matches!(login(), Err(Error::Tls(issue)) if issue == unverified));
        assert_eq!(nas.requests.load(Ordering::Relaxed), 0);
        let certificate = probe(&address).unwrap();
        assert!(certificate.subject.contains("synology"));
        assert_eq!(nas.requests.load(Ordering::Relaxed), 0);
        let der = CertificateDer::from_pem_slice(pem).unwrap();
        let issuer = CertificateDer::from_pem_slice(include_bytes!(
            "../assets/test/nas-private-test-ca.pem"
        ))
        .unwrap();
        assert!(inspect(&der, std::slice::from_ref(&issuer), UnixTime::now(), false).is_ok());
        let mut tampered = der.to_vec();
        *tampered.last_mut().unwrap() ^= 1;
        assert_eq!(
            inspect(
                &CertificateDer::from(tampered),
                &[issuer],
                UnixTime::now(),
                false
            )
            .err(),
            Some(Issue::Signature)
        );
        let time = UnixTime::since_unix_epoch(Duration::from_secs(4_000_000_000));
        assert!(matches!(
            inspect(&der, &[], time, false),
            Err(Issue::Expired)
        ));
        assert!(matches!(
            inspect(
                &CertificateDer::from(&b"bad DER"[..]),
                &[],
                UnixTime::now(),
                false
            ),
            Err(Issue::Der)
        ));
        if mode == "denied-first-write" {
            let store = PINS.get().unwrap().read().unwrap();
            let denied = io::Error::from(io::ErrorKind::PermissionDenied);
            // The DB8 caller supplies a fresh absence check, not its cached snapshot.
            store.offer_session_after_refusal(false, &denied, || panic!("existing pins"));
            store.offer_session_after_refusal(true, &io::ErrorKind::Interrupted.into(), || {
                panic!("revision conflict")
            });
            store.offer_session_after_refusal(true, &io::ErrorKind::InvalidData.into(), || {
                panic!("invalid readback")
            });
            store.offer_session_after_refusal(true, &denied, || false);
            assert!(!store.session_only());
            store.offer_session_after_refusal(true, &denied, || true);
            assert!(store.session_only());
            assert!(saved(&address).is_none());
            assert!(matches!(login(), Err(Error::Tls(Issue::ReviewRequired))));
            assert_eq!(nas.requests.load(Ordering::Relaxed), 0);
        }
        let unverified = if session_only {
            Issue::ReviewRequired
        } else {
            unverified
        };
        // Use a second fixture endpoint so ordinary request/auth counts are unchanged.
        let temporary_nas = Server::new(private_rsa());
        let temporary_address = temporary_nas.url("127.0.0.1");
        let temporary_certificate = probe(&temporary_address).unwrap();
        if !initially_session {
            let mut other_writer = Store::open(root.join("nas-trust.json"));
            let temporary_key = eligible_origin(&temporary_address).unwrap();
            let mut concurrent = temporary_certificate.clone();
            concurrent.fingerprint[0] ^= 1;
            other_writer
                .replace(temporary_key.clone(), Some(concurrent))
                .unwrap();
            assert_eq!(
                save_temporary(&temporary_address, temporary_certificate.clone())
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::Interrupted,
                "a pin written after review began must not be overlaid"
            );
            other_writer.replace(temporary_key, None).unwrap();
        }
        save_temporary(&temporary_address, temporary_certificate.clone()).unwrap();
        assert!(saved(&temporary_address).is_none());
        assert_eq!(Client::test(&temporary_address), Ok(()));
        // The vault build must not send a device identifier, even if supplied
        // by a legacy caller. The legacy HTTPS path can still use a valid ID.
        let trusted = Client::login_device(
            &temporary_address,
            "fixture",
            "fixture-password",
            "",
            Some("fixture-device"),
        );
        if cfg!(feature = "b7-unlock-dev") {
            assert!(matches!(trusted, Err(Error::Otp)));
        } else {
            assert_eq!(
                trusted
                    .unwrap()
                    .session(&temporary_address, "fixture")
                    .device_id,
                "fixture-device"
            );
        }
        // A successful save/remove for another origin does not clear this pin.
        save(&address, Some(certificate.clone())).unwrap();
        save(&address, None).unwrap();
        assert_eq!(Client::test(&temporary_address), Ok(()));
        // Promoting a temporary pin and later removing it must not resurrect it.
        save(&temporary_address, Some(temporary_certificate.clone())).unwrap();
        save(&temporary_address, None).unwrap();
        assert_eq!(
            Client::test(&temporary_address),
            Err(Error::Tls(unverified))
        );
        save_temporary(&temporary_address, temporary_certificate.clone()).unwrap();
        let mut different = temporary_certificate.clone();
        different.fingerprint[0] ^= 1;
        save(&temporary_address, Some(different)).unwrap();
        assert!(save_temporary(&temporary_address, temporary_certificate).is_err());
        assert_eq!(
            Client::test(&temporary_address),
            Err(Error::Tls(Issue::Changed))
        );
        save(&temporary_address, None).unwrap();
        assert_eq!(
            Client::test(&temporary_address),
            Err(Error::Tls(unverified))
        );

        let mut wrong = certificate.clone();
        wrong.fingerprint[0] ^= 1;
        save(&address, Some(wrong)).unwrap();
        assert!(matches!(login(), Err(Error::Tls(Issue::Changed))));
        assert_eq!(nas.requests.load(Ordering::Relaxed), 0);
        save(&address, Some(certificate.clone())).unwrap();
        let reopened = Store::open(root.join("nas-trust.json"));
        let key = eligible_origin(&address).unwrap();
        let persisted = reopened.get(&key).unwrap().map(|pin| pin.fingerprint);
        assert_eq!(
            persisted,
            (!session_only).then_some(certificate.fingerprint)
        );
        if session_only {
            assert_eq!(Store::session().expected(&key), Err(Issue::ReviewRequired));
        }
        assert_eq!(
            Client::test(&other_port.url("127.0.0.1")),
            Err(Error::Tls(unverified))
        );
        let client = login().unwrap();
        let response = client
            .original(Space::Personal, 7, Some("bytes=0-3"), true, None)
            .unwrap();
        let mut media = Vec::new();
        response.into_reader().read_to_end(&mut media).unwrap();
        assert_eq!(media, b"test");
        let saved_session = client.session(&address, "fixture");
        assert_eq!(
            saved_session.device_id.is_empty(),
            cfg!(feature = "b7-unlock-dev")
        );
        assert!(Client::resume(saved_session.clone(), &address, "fixture").is_ok());
        assert_eq!(nas.logins.load(Ordering::Relaxed), 1);
        let count = nas.requests.load(Ordering::Relaxed);
        *nas.config.write().unwrap() = second;
        assert!(matches!(
            Client::resume(saved_session.clone(), &address, "fixture"),
            Err(Error::Tls(Issue::Changed))
        ));
        assert!(matches!(
            client.original(Space::Personal, 7, None, true, None),
            Err(Error::Tls(Issue::Changed))
        ));
        assert_eq!(nas.requests.load(Ordering::Relaxed), count);
        let ecc = probe(&address).unwrap();
        assert_ne!(ecc.fingerprint, certificate.fingerprint);
        assert_eq!(nas.requests.load(Ordering::Relaxed), count);
        save(&address, None).unwrap();
        assert!(saved(&address).is_none());
        assert!(matches!(login(), Err(Error::Tls(issue)) if issue == unverified));
        if session_only {
            assert!(matches!(
                Client::resume(saved_session.clone(), &address, "fixture"),
                Err(Error::Tls(Issue::ReviewRequired))
            ));
            assert_eq!(nas.requests.load(Ordering::Relaxed), count);
        }
        let private_ca = Server::new(fixture(
            include_bytes!("../assets/test/pairing-fixture-cert.pem"),
            include_bytes!("../assets/test/pairing-fixture-key.pem"),
        ));
        assert_eq!(Client::test(&private_ca.url("localhost")), Ok(()));
        assert_eq!(
            Client::test(&private_ca.url("127.0.0.1")),
            Err(Error::Tls(if session_only {
                Issue::ReviewRequired
            } else {
                Issue::NoIpSan
            }))
        );
        if mode == "persistent" {
            // The boot read failed locally, but a durable pin survived from the last run.
            let key = eligible_origin(&address).unwrap();
            let pins = PINS.get().unwrap();
            let durable_path = root.join("nas-trust.json");
            Store::open(durable_path.clone())
                .replace(key, Some(certificate))
                .unwrap();
            let cold_store = Store::cold_session;
            *pins.write().unwrap() = cold_store();
            let armed = AtomicBool::new(true);
            reopen_cold(pins, &armed, cold_store);
            reopen_cold(pins, &armed, || {
                panic!("repeated TLS calls must not poll DB8")
            });
            let before = nas.requests.load(Ordering::Relaxed);
            assert!(matches!(
                Client::resume(saved_session.clone(), &address, "fixture"),
                Err(Error::Tls(Issue::ReviewRequired))
            ));
            probe(&address).unwrap(); // Do not change the mode shown on an open review.
            armed.store(true, MemoryOrder::Release);
            reopen_cold(pins, &armed, || panic!("review is active"));
            cancel_review();
            reopen_cold(pins, &armed, || Store::open(durable_path.clone()));
            assert!(matches!(
                Client::resume(saved_session.clone(), &address, "fixture"),
                Err(Error::Tls(Issue::Changed))
            ));
            assert_eq!(nas.requests.load(Ordering::Relaxed), before);
            *nas.config.write().unwrap() = private_rsa();
            assert!(Client::resume(saved_session, &address, "fixture").is_ok());

            // Explicit session approval must win, even if a DB8 worker returns late.
            *pins.write().unwrap() = cold_store();
            armed.store(true, MemoryOrder::Release);
            reopen_cold(pins, &armed, || {
                let checked = probe(&address).unwrap();
                save(&address, Some(checked)).unwrap();
                Store::open(durable_path)
            });
            assert!(super::session_only(&address));
        }
        fs::remove_dir_all(root).unwrap();
    }
}
