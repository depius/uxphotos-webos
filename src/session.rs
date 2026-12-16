use crate::{runtime, synology::Session};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use zeroize::{Zeroize, Zeroizing};

const LIMIT: u64 = 16 * 1024;
const HEADER: &[u8] = b"UXPHOTOS-LOGIN-2\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Issue {
    Missing,
    Permission,
    Decryption,
    Invalid,
    Unavailable,
}

impl From<io::Error> for Issue {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::Missing,
            io::ErrorKind::PermissionDenied => Self::Permission,
            io::ErrorKind::InvalidData => Self::Decryption,
            io::ErrorKind::InvalidInput | io::ErrorKind::Other => Self::Invalid,
            _ => Self::Unavailable,
        }
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
pub struct Record {
    pub session: Session,
    pub password: String,
}

#[cfg(feature = "b7-unlock-dev")]
impl Record {
    pub fn credentials(address: String, username: String, password: String) -> Self {
        Self {
            session: Session::credential_identity(address, username),
            password,
        }
    }

    pub fn is_credential_record(&self) -> bool {
        canonical_endpoint(&self.session.address)
            && !self.session.username.trim().is_empty()
            && !self.password.is_empty()
            && !self.session.has_session_material()
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

pub struct Store {
    backend: Backend,
    verified_identity: Mutex<Option<(String, String)>>,
    generation: Mutex<u64>,
}

enum Backend {
    File(PathBuf),
    #[cfg(feature = "b7-unlock-dev")]
    Encrypted(Arc<crate::encrypted_vault::Vault>),
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    Db8(Mutex<(Option<u64>, bool)>),
}

#[derive(Clone)]
pub struct Ticket {
    store: Arc<Store>,
    generation: u64,
    save_password: bool,
    scope: TicketScope,
}

#[derive(Clone)]
enum TicketScope {
    Legacy,
    Resume,
    Consented { address: String, username: String },
}

fn canonical_endpoint(address: &str) -> bool {
    crate::synology::server(address).is_ok_and(|url| url.as_str() == address)
}

impl Store {
    #[cfg(feature = "b7-unlock-dev")]
    pub fn encrypted(vault: Arc<crate::encrypted_vault::Vault>) -> io::Result<Arc<Self>> {
        let record = vault.login()?;
        if record.as_ref().is_some_and(|r| !r.is_credential_record()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let identity = record.as_ref().map(Self::identity);
        Ok(Arc::new(Self {
            verified_identity: Mutex::new(identity),
            backend: Backend::Encrypted(vault),
            generation: Mutex::new(0),
        }))
    }

    pub fn new(settings: &Path) -> Option<Arc<Self>> {
        #[cfg(feature = "b7-unlock-dev")]
        if crate::nas_tls::is_encrypted_locked() {
            return None;
        }
        if crate::sdl::TV {
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            if crate::native_db8::installed() {
                match crate::native_db8::read("login") {
                    Ok(record) => {
                        let identity = record
                            .value
                            .as_deref()
                            .and_then(|value| decode_db8_record(value).ok())
                            .map(|record| Self::identity(&record));
                        return Some(Arc::new(Self {
                            verified_identity: Mutex::new(identity),
                            backend: Backend::Db8(Mutex::new((
                                record.revision,
                                record.value.is_some(),
                            ))),
                            generation: Mutex::new(0),
                        }));
                    }
                    Err(error) => runtime::log(
                        "auth",
                        &format!("Protected DB8 unavailable {}", runtime::error_code(&error)),
                    ),
                }
            }
            return None;
        }
        Some(Self::at(settings.parent()?.join("session.dat")))
    }

    fn at(path: PathBuf) -> Arc<Self> {
        let identity = path
            .is_file()
            .then(|| {
                load_record(&path)
                    .ok()
                    .map(|record| Self::identity(&record))
            })
            .flatten();
        Arc::new(Self {
            verified_identity: Mutex::new(identity),
            backend: Backend::File(path),
            generation: Mutex::new(0),
        })
    }

    pub fn ticket(self: &Arc<Self>) -> Ticket {
        self.issue_ticket(true, TicketScope::Resume)
    }

    pub fn login_ticket(self: &Arc<Self>, save_password: bool) -> Ticket {
        self.issue_ticket(save_password, TicketScope::Legacy)
    }

    /// Issue only after the user explicitly accepts the current endpoint/account
    /// disclosure. Switching protocol, address, port or account requires a new
    /// ticket; prior session-only consent is not interchangeable with this.
    pub fn consented_ticket(self: &Arc<Self>, address: &str, username: &str) -> Option<Ticket> {
        if !canonical_endpoint(address) || username.is_empty() {
            return None;
        }
        Some(self.issue_ticket(
            true,
            TicketScope::Consented {
                address: address.to_owned(),
                username: username.to_owned(),
            },
        ))
    }

    fn issue_ticket(self: &Arc<Self>, save_password: bool, scope: TicketScope) -> Ticket {
        let mut generation = self.generation.lock().unwrap();
        *generation += 1;
        Ticket {
            store: self.clone(),
            generation: *generation,
            save_password,
            scope,
        }
    }

    fn identity(record: &Record) -> (String, String) {
        (
            record.session.address.clone(),
            record.session.username.clone(),
        )
    }

    /// The last verified record identity. False is not proof of absence after an
    /// unsuccessful durable write: it may have committed before readback failed.
    pub fn exists_for(&self, address: &str, username: &str) -> bool {
        self.verified_identity.lock().unwrap().as_ref().is_some_and(
            |(saved_address, saved_user)| saved_address == address && saved_user == username,
        )
    }

    pub fn exists(&self) -> bool {
        match &self.backend {
            Backend::File(path) => fs::symlink_metadata(path).is_ok_and(|info| info.is_file()),
            #[cfg(feature = "b7-unlock-dev")]
            Backend::Encrypted(_) => self.verified_identity.lock().unwrap().is_some(),
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            Backend::Db8(snapshot) => snapshot.lock().unwrap().1,
        }
    }

    #[cfg(any(
        test,
        all(feature = "engineering", target_os = "linux", target_arch = "arm")
    ))]
    pub fn forget(&self) -> io::Result<()> {
        let mut generation = self.generation.lock().unwrap();
        *generation += 1;
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        if let Backend::Db8(state) = &self.backend {
            // A put can commit even when its readback fails. Explicitly forget
            // the durable slot, never the cached existence/revision. Ticket
            // cleanup, in contrast, must not delete a newer login generation.
            crate::native_db8::forget_login()?;
            *state.lock().unwrap() = (None, false);
            *self.verified_identity.lock().unwrap() = None;
            return Ok(());
        }
        self.backend.clear()?;
        *self.verified_identity.lock().unwrap() = None;
        Ok(())
    }

    pub fn forget_for(&self, address: &str, username: &str) -> io::Result<()> {
        let mut generation = self.generation.lock().unwrap();
        *generation += 1;
        #[cfg(all(target_os = "linux", target_arch = "arm"))]
        if let Backend::Db8(state) = &self.backend {
            if crate::native_db8::forget_login_for(address.to_owned(), username.to_owned())? {
                *state.lock().unwrap() = (None, false);
                *self.verified_identity.lock().unwrap() = None;
            }
            return Ok(());
        }
        match self.backend.load() {
            Ok(record) if record.session.matches(address, username) => self.backend.clear()?,
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        *self.verified_identity.lock().unwrap() = None;
        Ok(())
    }
}

impl Ticket {
    pub fn permits_account(&self, address: &str, username: &str) -> bool {
        match &self.scope {
            TicketScope::Consented {
                address: expected_address,
                username: expected_username,
            } => address == expected_address && username == expected_username,
            TicketScope::Legacy | TicketScope::Resume => true,
        }
    }

    fn with_backend<T>(&self, operation: impl FnOnce(&Backend) -> io::Result<T>) -> io::Result<T> {
        let generation = self.store.generation.lock().unwrap();
        if *generation != self.generation {
            return Err(io::ErrorKind::Interrupted.into());
        }
        operation(&self.store.backend)
    }

    pub fn load(&self) -> io::Result<Record> {
        self.with_backend(|backend| {
            let record = backend.load()?;
            if !self.permits_account(&record.session.address, &record.session.username) {
                return Err(io::ErrorKind::NotFound.into());
            }
            Ok(record)
        })
    }

    pub fn save(&self, record: &Record) -> io::Result<()> {
        let address = &record.session.address;
        let username = &record.session.username;
        if !self.permits_account(address, username)
            || (!self.save_password && !record.password.is_empty())
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.with_backend(|backend| {
            let protected_http = crate::sdl::TV && address.starts_with("http://");
            match &self.scope {
                TicketScope::Legacy if protected_http => {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                TicketScope::Resume if protected_http || !record.password.is_empty() => {
                    // Restoring an existing login is not consent to add or change a
                    // reusable password, even if a future caller supplies one.
                    let saved = backend.load()?;
                    if !saved.session.matches(address, username)
                        || (!record.password.is_empty() && saved.password != record.password)
                    {
                        return Err(io::ErrorKind::InvalidInput.into());
                    }
                }
                _ => {}
            }
            backend.save(record)?;
            *self.store.verified_identity.lock().unwrap() = Some(Store::identity(record));
            Ok(())
        })
    }

    pub fn credentials_only(&self) -> bool {
        #[cfg(feature = "b7-unlock-dev")]
        if matches!(self.store.backend, Backend::Encrypted(_)) {
            return true;
        }
        false
    }

    pub fn session_only(&self) -> bool {
        !self.save_password
    }

    pub fn forget(&self) -> io::Result<()> {
        self.with_backend(|backend| {
            if matches!(&self.scope, TicketScope::Consented { .. }) {
                match backend.load() {
                    Ok(record)
                        if !self
                            .permits_account(&record.session.address, &record.session.username) =>
                    {
                        return Ok(());
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                    Err(error) => return Err(error),
                    Ok(_) => {}
                }
            }
            backend.clear()?;
            *self.store.verified_identity.lock().unwrap() = None;
            Ok(())
        })
    }

    pub fn valid(&self) -> bool {
        *self.store.generation.lock().unwrap() == self.generation
    }
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
fn decode_db8_record(value: &str) -> io::Result<Record> {
    let record: Record = serde_json::from_str(value).map_err(|_| io::ErrorKind::InvalidData)?;
    if !canonical_endpoint(&record.session.address) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(record)
}

impl Backend {
    fn load(&self) -> io::Result<Record> {
        match self {
            Self::File(path) => load_record(path),
            #[cfg(feature = "b7-unlock-dev")]
            Self::Encrypted(vault) => vault.login()?.ok_or(io::ErrorKind::NotFound.into()),
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            Self::Db8(state) => {
                let revision = state.lock().unwrap().0;
                let saved = crate::native_db8::read("login")?;
                if saved.revision != revision {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let bytes = saved.value.ok_or(io::ErrorKind::NotFound)?;
                decode_db8_record(&bytes)
            }
        }
    }

    fn save(&self, record: &Record) -> io::Result<()> {
        match self {
            #[cfg(feature = "b7-unlock-dev")]
            Self::Encrypted(vault) => vault.store_login(Some(record)),
            Self::File(path) => {
                save_record(path, record)?;
                let saved = load_record(path)?;
                let expected =
                    Zeroizing::new(serde_json::to_vec(record).map_err(io::Error::other)?);
                let actual = Zeroizing::new(serde_json::to_vec(&saved).map_err(io::Error::other)?);
                if *expected == *actual {
                    Ok(())
                } else {
                    Err(io::ErrorKind::InvalidData.into())
                }
            }
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            Self::Db8(state) => {
                if !canonical_endpoint(&record.session.address) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                let bytes =
                    Zeroizing::new(serde_json::to_string(record).map_err(io::Error::other)?);
                let mut current = state.lock().unwrap();
                let rev = crate::native_db8::replace("login", current.0, Some(&bytes))?;
                *current = (rev, true);
                Ok(())
            }
        }
    }

    fn clear(&self) -> io::Result<()> {
        match self {
            Self::File(path) => clear(path),
            #[cfg(feature = "b7-unlock-dev")]
            Self::Encrypted(vault) => vault.store_login(None),
            #[cfg(all(target_os = "linux", target_arch = "arm"))]
            Self::Db8(state) => {
                let mut current = state.lock().unwrap();
                if !current.1 {
                    return Ok(());
                }
                let rev = crate::native_db8::replace("login", current.0, None)?;
                *current = (rev, false);
                Ok(())
            }
        }
    }
}

#[cfg(unix)]
fn private(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    metadata.uid() == unsafe { geteuid() } && metadata.mode() & 0o077 == 0
}

fn directory(path: &Path) -> bool {
    path.parent()
        .filter(|dir| runtime::private_directory(dir))
        .and_then(|dir| fs::symlink_metadata(dir).ok())
        .is_some_and(|meta| {
            #[cfg(unix)]
            return meta.is_dir() && private(&meta);
            #[cfg(not(unix))]
            return meta.is_dir();
        })
}

fn read_private(path: &Path, limit: u64) -> io::Result<Zeroizing<Vec<u8>>> {
    if !directory(path) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x20000); // O_NOFOLLOW
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    if !private(&file.metadata()?) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut data = Zeroizing::new(Vec::new());
    file.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(data)
}

fn load_record(path: &Path) -> io::Result<Record> {
    let data = read_private(path, LIMIT)?;
    #[cfg(windows)]
    let data =
        Zeroizing::new(windows::protect(&data, false).map_err(|_| io::ErrorKind::InvalidData)?);
    if let Some(payload) = data.strip_prefix(HEADER) {
        #[cfg(not(windows))]
        let decrypted = open_record(path, payload)?;
        #[cfg(not(windows))]
        let plaintext = &decrypted[..];
        #[cfg(windows)]
        let plaintext = payload;
        return serde_json::from_slice(plaintext).map_err(io::Error::other);
    }
    let session = serde_json::from_slice(&data).map_err(io::Error::other)?;
    Ok(Record {
        session,
        password: String::new(),
    })
}

fn save_record(path: &Path, record: &Record) -> io::Result<()> {
    if !directory(path) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let payload = Zeroizing::new(serde_json::to_vec(record).map_err(io::Error::other)?);
    let mut bytes = Zeroizing::new(Vec::from(HEADER));
    #[cfg(not(windows))]
    bytes.extend_from_slice(&seal_record(path, payload)?);
    #[cfg(windows)]
    bytes.extend_from_slice(&payload);
    #[cfg(windows)]
    let bytes = Zeroizing::new(windows::protect(&bytes, true)?);
    runtime::save_private(path, &bytes)
}

#[cfg(not(windows))]
fn key_path(path: &Path) -> PathBuf {
    path.with_file_name("login.key")
}

#[cfg(not(windows))]
fn key(path: &Path, create: bool) -> io::Result<ring::aead::LessSafeKey> {
    use ring::aead::{LessSafeKey, UnboundKey, AES_256_GCM};
    let path = key_path(path);
    let bytes = match read_private(&path, 32) {
        Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
            let mut generated = Zeroizing::new(vec![0u8; 32]);
            getrandom::getrandom(&mut generated).map_err(|_| io::ErrorKind::Other)?;
            runtime::save_private(&path, &generated)?;
            generated
        }
        outcome => outcome?,
    };
    UnboundKey::new(&AES_256_GCM, &bytes)
        .map(LessSafeKey::new)
        .map_err(|_| io::ErrorKind::InvalidData.into())
}

#[cfg(not(windows))]
fn seal_record(path: &Path, mut bytes: Zeroizing<Vec<u8>>) -> io::Result<Vec<u8>> {
    use ring::aead::{Aad, Nonce};
    let mut nonce = [0u8; 12];
    getrandom::getrandom(&mut nonce).map_err(|_| io::ErrorKind::Other)?;
    key(path, true)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(HEADER),
            &mut *bytes,
        )
        .map_err(|_| io::ErrorKind::InvalidData)?;
    let mut result = nonce.to_vec();
    result.extend_from_slice(&bytes);
    Ok(result)
}

#[cfg(not(windows))]
fn open_record(path: &Path, bytes: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    use ring::aead::{Aad, Nonce};
    let (nonce, body) = bytes
        .split_at_checked(12)
        .ok_or(io::ErrorKind::InvalidData)?;
    let mut body = Zeroizing::new(body.to_vec());
    let len = key(path, false)?
        .open_in_place(
            Nonce::try_assume_unique_for_key(nonce).map_err(|_| io::ErrorKind::InvalidData)?,
            Aad::from(HEADER),
            &mut body,
        )
        .map_err(|_| io::ErrorKind::InvalidData)?
        .len();
    body.truncate(len);
    Ok(body)
}

fn clear(path: &Path) -> io::Result<()> {
    if !directory(path) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let remove = |p: &Path| match fs::remove_file(p) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        outcome => outcome,
    };
    let result = remove(path);
    #[cfg(not(windows))]
    {
        let key = remove(&key_path(path));
        result.and(key)
    }
    #[cfg(windows)]
    result
}

#[cfg(any(
    test,
    all(feature = "engineering", target_os = "linux", target_arch = "arm")
))]
pub fn storage_probe(settings: &Path) -> io::Result<()> {
    let path = settings.with_file_name("session.dat");
    let store = Store::at(path.clone());
    if path.exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let ticket = store.ticket();
    let session: Session = serde_json::from_str(r#"{"address":"https://fixture.test/","username":"fixture","sid":"test-probe-sid","token":"test-probe-token"}"#).map_err(io::Error::other)?;
    let legacy = Zeroizing::new(serde_json::to_vec(&session).map_err(io::Error::other)?);
    #[cfg(windows)]
    let legacy = Zeroizing::new(windows::protect(&legacy, true)?);
    runtime::save_private(&path, &legacy)?;
    if !ticket.load()?.password.is_empty() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let record = Record {
        session,
        password: "probe-only-password".into(),
    };
    // Old session-only preference does not authorize upgrading its durable record.
    if ticket.save(&record).is_ok() || !ticket.load()?.password.is_empty() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let ticket = store
        .consented_ticket(&record.session.address, &record.session.username)
        .ok_or(io::ErrorKind::InvalidInput)?;
    ticket.save(&record)?;
    let mut encrypted = fs::read(&path)?;
    if encrypted
        .windows(record.password.len())
        .any(|bytes| bytes == record.password.as_bytes())
        || Store::at(path.clone())
            .ticket()
            .load()
            .ok()
            .is_none_or(|saved| saved.password != record.password)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let last = encrypted.last_mut().ok_or(io::ErrorKind::InvalidData)?;
    *last ^= 0x80;
    runtime::save_private(&path, &encrypted)?;
    if ticket.load().is_ok() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    store.forget()?;
    if path.exists() || ticket.save(&record).is_ok() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn legacy_migration_authenticated_encryption_and_removal() {
    let mut random = [0u8; 8];
    getrandom::getrandom(&mut random).unwrap();
    let folder = std::env::temp_dir().join(format!(
        "uxphotos-store-{:016x}",
        u64::from_ne_bytes(random)
    ));
    let result = storage_probe(&folder.join("settings.json"));
    let _ = fs::remove_dir(&folder);
    result.unwrap();
}

#[cfg(windows)]
mod windows {
    use std::{ffi::c_void, io, ptr};

    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            input: *const Blob,
            description: *const u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            input: *const Blob,
            description: *mut *mut u16,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    pub fn protect(bytes: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
        use zeroize::Zeroize;
        let input = Blob {
            len: bytes.len() as u32,
            data: bytes.as_ptr().cast_mut(),
        };
        let mut output = Blob {
            len: 0,
            data: ptr::null_mut(),
        };
        unsafe {
            let result = if encrypt {
                CryptProtectData(
                    &input,
                    ptr::null(),
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    1,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    1,
                    &mut output,
                )
            };
            if result == 0 || output.data.is_null() {
                return Err(io::Error::last_os_error());
            }
            let out = std::slice::from_raw_parts_mut(output.data, output.len as usize);
            let result = out.to_vec();
            out.zeroize();
            LocalFree(output.data.cast());
            Ok(result)
        }
    }
}
