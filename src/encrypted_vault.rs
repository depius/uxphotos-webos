//! User-unlocked encrypted storage. No key material is persisted or sent to DSM.
//! Authenticated ciphertext cannot prevent deletion or rollback across app restarts.
use crate::{nas_tls::Certificate, session::Record};
use ring::{aead, pbkdf2};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use zeroize::Zeroizing;

pub const USE_VAULT_AUTH: bool = crate::sdl::TV || !cfg!(test);

pub const FILE_NAME: &str = "uxphotos-encrypted-vault-v1.dat";
const LEGACY_MAGIC: &[u8] = b"UxPhotos local vault\x00\x01";
const PIN_MAGIC: &[u8] = b"UxPhotos local vault\x00\x02";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const HEADER: usize = LEGACY_MAGIC.len() + SALT_LEN + NONCE_LEN;
const MAX_PLAIN: usize = 64 * 1024;
const MAX_FILE: usize = HEADER + MAX_PLAIN + TAG_LEN;
const ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Mode {
    Passphrase,
    Pin,
}

impl Mode {
    fn magic(self) -> &'static [u8] {
        match self {
            Self::Passphrase => LEGACY_MAGIC,
            Self::Pin => PIN_MAGIC,
        }
    }

    fn from_header(bytes: &[u8]) -> io::Result<Self> {
        [Self::Passphrase, Self::Pin]
            .into_iter()
            .find(|mode| bytes.starts_with(mode.magic()))
            .ok_or_else(invalid)
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Status {
    Absent,
    Locked(Mode),
    Unavailable,
}

pub fn valid_pin(pin: &str) -> bool {
    pin.len() == 4 && pin.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Contents {
    login: Option<Record>,
    trust: BTreeMap<String, Certificate>,
}

pub struct Vault {
    path: PathBuf,
    key: Zeroizing<[u8; 32]>,
    salt: [u8; SALT_LEN],
    mode: Mode,
    #[cfg(test)]
    legacy_writable: bool,
    // Only ciphertext survives individual operations.
    snapshot: Mutex<Vec<u8>>,
}

pub fn location(settings: &Path) -> Option<PathBuf> {
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    if !cfg!(feature = "media-test") && crate::native_db8::installed() {
        let dir = settings.parent()?;
        if crate::storage::is_root(dir) && crate::runtime::tv_persistent_path(dir) {
            return Some(dir.join(FILE_NAME));
        }
    }
    // The feature build on a desktop exercises the same full flow in a
    // simulator state directory. A packaged TV still needs its anchored mount.
    if !crate::sdl::TV {
        let dir = settings.parent()?;
        return crate::runtime::private_directory(dir).then(|| dir.join(FILE_NAME));
    }
    None
}

fn check_path(path: &Path) -> io::Result<&Path> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if path.file_name().and_then(|n| n.to_str()) != Some(FILE_NAME)
        || !crate::runtime::existing_private(dir)
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(all(not(test), target_os = "linux", target_arch = "arm"))]
    if !crate::storage::is_root(dir) || !crate::runtime::tv_persistent_path(dir) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

fn valid_file(m: &fs::Metadata) -> bool {
    if !m.is_file() || m.len() > MAX_FILE as u64 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        // These are ciphertext bytes; confidentiality does not rely on mode bits.
        if m.uid() != unsafe { libc::geteuid() } || m.nlink() != 1 {
            return false;
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}

fn read_cipher(path: &Path) -> io::Result<Vec<u8>> {
    check_path(path)?;
    read_cipher_file(path)
}

// Callers must validate the anchored directory and select the filename.
fn read_cipher_file(path: &Path) -> io::Result<Vec<u8>> {
    if !valid_file(&fs::symlink_metadata(path)?) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = opts.open(path)?;
    let m = file.metadata()?;
    if !valid_file(&m) || m.len() < (HEADER + TAG_LEN) as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::with_capacity(m.len() as usize);
    file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() != m.len() as usize {
        return Err(invalid());
    }
    Mode::from_header(&bytes)?;
    Ok(bytes)
}

pub fn status(path: &Path) -> Status {
    // Only an absent leaf inside the valid selected directory counts as absent.
    if check_path(path).is_err() {
        return Status::Unavailable;
    }
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Status::Absent,
        Ok(_) => read_cipher(path)
            .and_then(|bytes| Mode::from_header(&bytes))
            .map_or(Status::Unavailable, Status::Locked),
        Err(_) => Status::Unavailable,
    }
}

fn derive(passphrase: &str, salt: &[u8; SALT_LEN]) -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0u8; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        ROUNDS,
        salt,
        passphrase.as_bytes(),
        &mut key[..],
    );
    key
}

fn aead_key(key: &[u8; 32]) -> io::Result<aead::LessSafeKey> {
    aead::UnboundKey::new(&aead::CHACHA20_POLY1305, key)
        .map(aead::LessSafeKey::new)
        .map_err(|_| io::ErrorKind::InvalidInput.into())
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

struct Limited<'a>(&'a mut Vec<u8>);
impl Write for Limited<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > MAX_PLAIN.saturating_sub(self.0.len()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn seal(
    mode: Mode,
    key: &[u8; 32],
    salt: &[u8; SALT_LEN],
    value: &Contents,
) -> io::Result<Vec<u8>> {
    let mut nonce = [0; NONCE_LEN];
    getrandom::getrandom(&mut nonce).map_err(|_| io::ErrorKind::Other)?;
    // Reserve once: growing the allocation while it contains secrets could leave
    // unzeroed old allocations behind. The ciphertext cap bounds serialization.
    let mut plain = Zeroizing::new(Vec::with_capacity(MAX_PLAIN + TAG_LEN));
    serde_json::to_writer(Limited(&mut plain), value).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut bytes = Vec::with_capacity(HEADER + plain.len() + TAG_LEN);
    bytes.extend_from_slice(mode.magic());
    bytes.extend_from_slice(salt);
    bytes.extend_from_slice(&nonce);
    aead_key(key)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(&bytes[..]),
            &mut *plain,
        )
        .map_err(|_| invalid())?;
    bytes.extend_from_slice(&plain);
    Ok(bytes)
}

fn reveal(key: &[u8; 32], bytes: &[u8]) -> io::Result<Contents> {
    if bytes.len() < HEADER + TAG_LEN || bytes.len() > MAX_FILE {
        return Err(invalid());
    }
    Mode::from_header(bytes)?;
    let (header, raw) = bytes.split_at(HEADER);
    let nonce = aead::Nonce::try_assume_unique_for_key(&header[HEADER - NONCE_LEN..])
        .map_err(|_| invalid())?;
    let mut plain = Zeroizing::new(raw.to_vec());
    let opened = aead_key(key)?
        .open_in_place(nonce, aead::Aad::from(header), &mut plain)
        .map_err(|_| invalid())?;
    serde_json::from_slice(opened).map_err(|_| invalid())
}

// Serialize compare-and-replace across cooperating B7 processes on the same
// anchored directory. No lock file or key is created.
#[cfg(target_os = "linux")]
fn writer_guard(path: &Path) -> io::Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    let directory = fs::File::open(check_path(path)?)?;
    if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(directory)
}
#[cfg(not(target_os = "linux"))]
fn writer_guard(_path: &Path) -> io::Result<std::sync::MutexGuard<'static, ()>> {
    static WRITER: Mutex<()> = Mutex::new(());
    WRITER.lock().map_err(|_| io::ErrorKind::Other.into())
}

pub fn create_pin(path: PathBuf, pin: &str) -> io::Result<Arc<Vault>> {
    if !valid_pin(pin) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    create_vault(path, Mode::Pin, pin)
}

pub fn open_pin(path: PathBuf, pin: &str) -> io::Result<Arc<Vault>> {
    if !valid_pin(pin) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    open_vault(path, Mode::Pin, pin)
}

pub fn open_legacy(path: PathBuf, phrase: &str) -> io::Result<Arc<Vault>> {
    if phrase.is_empty() || phrase.len() > 255 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    open_vault(path, Mode::Passphrase, phrase)
}

fn create_vault(path: PathBuf, mode: Mode, secret: &str) -> io::Result<Arc<Vault>> {
    check_path(&path)?;
    let (salt, key) = fresh_key(secret)?;
    let fresh = seal(mode, &key, &salt, &Contents::default())?;
    let _guard = writer_guard(&path)?;
    crate::runtime::save_private_new(&path, &fresh)?;
    let stored = read_cipher(&path)?;
    if stored != fresh {
        return Err(invalid());
    }
    reveal(&key, &stored)?;
    Ok(new_vault(path, mode, salt, key, stored))
}

fn open_vault(path: PathBuf, mode: Mode, secret: &str) -> io::Result<Arc<Vault>> {
    let stored = read_cipher(&path)?;
    if Mode::from_header(&stored)? != mode {
        return Err(invalid());
    }
    let mut salt = [0; SALT_LEN];
    let start = mode.magic().len();
    salt.copy_from_slice(&stored[start..start + SALT_LEN]);
    let key = derive(secret, &salt);
    let value = reveal(&key, &stored)?;
    if mode == Mode::Pin {
        validate_contents(&value)?;
    }
    if read_cipher(&path)? != stored {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(new_vault(path, mode, salt, key, stored))
}

fn new_vault(
    path: PathBuf,
    mode: Mode,
    salt: [u8; SALT_LEN],
    key: Zeroizing<[u8; 32]>,
    snapshot: Vec<u8>,
) -> Arc<Vault> {
    Arc::new(Vault {
        path,
        mode,
        salt,
        key,
        #[cfg(test)]
        legacy_writable: false,
        snapshot: Mutex::new(snapshot),
    })
}

fn fresh_key(secret: &str) -> io::Result<([u8; SALT_LEN], Zeroizing<[u8; 32]>)> {
    let mut salt = [0; SALT_LEN];
    getrandom::getrandom(&mut salt).map_err(|_| io::ErrorKind::Other)?;
    // The expensive KDF does not hold the writer guard.
    let key = derive(secret, &salt);
    Ok((salt, key))
}

fn validate_contents(value: &Contents) -> io::Result<()> {
    if value
        .login
        .as_ref()
        .is_some_and(|record| !record.is_credential_record())
    {
        return Err(invalid());
    }
    crate::nas_tls::validate_pin_map(&value.trust)
}

fn sanitize_legacy(value: &mut Contents) {
    value.login = value.login.take().and_then(|mut old| {
        if old.password.is_empty() {
            return None;
        }
        let password = std::mem::take(&mut old.password);
        Some(Record::credentials(
            old.session.address.clone(),
            old.session.username.clone(),
            password,
        ))
    });
}

// Never clean an existing name after create_new reports a collision. If
// linking succeeded but directory sync failed, exact bytes identify our stage.
fn write_stage(path: &Path, ciphertext: &[u8]) -> io::Result<()> {
    let result = crate::runtime::save_private_new(path, ciphertext);
    if let Err(error) = &result {
        if error.kind() != io::ErrorKind::AlreadyExists
            && read_cipher_file(path).is_ok_and(|bytes| bytes == ciphertext)
        {
            let _ = fs::remove_file(path);
        }
    }
    result
}

struct Stage {
    path: PathBuf,
    committed: bool,
}

impl Stage {
    fn commit(mut self, destination: &Path) -> io::Result<()> {
        fs::rename(&self.path, destination)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
pub fn open(path: PathBuf, phrase: &str, create: bool) -> io::Result<Arc<Vault>> {
    let mut vault = if create {
        if phrase.len() > 255
            || phrase.chars().count() < 16
            || !phrase
                .chars()
                .any(|c| !c.is_numeric() && !c.is_whitespace())
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        create_vault(path, Mode::Passphrase, phrase)?
    } else {
        open_legacy(path, phrase)?
    };
    Arc::get_mut(&mut vault).unwrap().legacy_writable = true;
    Ok(vault)
}

impl Vault {
    /// Convert using a same-directory, fully verified stage. Errors are
    /// preparation/commit failures; a successful rename is never rolled back.
    pub fn rekey_pin(&self, pin: &str) -> io::Result<(Arc<Vault>, bool)> {
        self.rekey_pin_before_commit(pin, || Ok(()))
    }

    fn rekey_pin_before_commit(
        &self,
        pin: &str,
        before_commit: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<(Arc<Vault>, bool)> {
        if !valid_pin(pin) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (salt, key) = fresh_key(pin)?;
        let current = self.snapshot.lock().map_err(|_| io::ErrorKind::Other)?;
        let _guard = writer_guard(&self.path)?;
        let mut value = self.current(&current)?;
        if self.mode == Mode::Passphrase {
            sanitize_legacy(&mut value);
        }
        validate_contents(&value)?;
        let next = seal(Mode::Pin, &key, &salt, &value)?;
        drop(value);

        let dir = check_path(&self.path)?;
        let mut random = [0u8; 16];
        getrandom::getrandom(&mut random).map_err(|_| io::ErrorKind::Other)?;
        let stage = dir.join(format!(
            ".uxphotos-vault-rekey-{:032x}",
            u128::from_ne_bytes(random)
        ));
        write_stage(&stage, &next)?;
        let stage = Stage {
            path: stage,
            committed: false,
        };
        let staged = read_cipher_file(&stage.path)?;
        if staged != next {
            return Err(invalid());
        }
        validate_contents(&reveal(&key, &staged)?)?;
        before_commit()?;
        // Never replace a file changed since the old key was verified.
        if read_cipher(&self.path)? != *current {
            return Err(io::ErrorKind::Interrupted.into());
        }
        stage.commit(&self.path)?;
        // The authoritative filename now contains the new format. Never report
        // the old format as preserved if readback or a directory flush fails.
        let readback = read_cipher(&self.path).is_ok_and(|stored| stored == staged);
        #[cfg(target_os = "linux")]
        let directory_synced = _guard.sync_all().is_ok();
        #[cfg(all(unix, not(target_os = "linux")))]
        let directory_synced = fs::File::open(dir).and_then(|dir| dir.sync_all()).is_ok();
        #[cfg(not(unix))]
        let directory_synced = false;
        Ok((
            new_vault(self.path.clone(), Mode::Pin, salt, key, staged),
            readback && directory_synced,
        ))
    }

    fn current(&self, expected: &[u8]) -> io::Result<Contents> {
        let stored = read_cipher(&self.path)?;
        if stored != expected {
            return Err(io::ErrorKind::Interrupted.into());
        }
        reveal(&self.key, &stored)
    }

    fn read(&self) -> io::Result<Contents> {
        let current = self.snapshot.lock().map_err(|_| io::ErrorKind::Other)?;
        self.current(&current)
    }

    fn change(&self, update: impl FnOnce(&mut Contents)) -> io::Result<()> {
        if self.mode == Mode::Passphrase {
            #[cfg(test)]
            let can_write = self.legacy_writable;
            #[cfg(not(test))]
            let can_write = false;
            if !can_write {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        let mut current = self.snapshot.lock().map_err(|_| io::ErrorKind::Other)?;
        let _guard = writer_guard(&self.path)?;
        let mut value = self.current(&current)?;
        update(&mut value);
        if self.mode == Mode::Pin {
            validate_contents(&value)?;
        }
        let next = seal(self.mode, &self.key, &self.salt, &value)?;
        drop(value);
        crate::runtime::save_private(&self.path, &next)?;
        let stored = read_cipher(&self.path)?;
        if stored != next {
            return Err(invalid());
        }
        reveal(&self.key, &stored)?;
        *current = stored;
        Ok(())
    }

    pub fn login(&self) -> io::Result<Option<Record>> {
        Ok(self.read()?.login)
    }

    pub fn store_login(&self, record: Option<&Record>) -> io::Result<()> {
        if record.is_some_and(|r| !r.is_credential_record()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.change(|v| {
            v.login = record.map(|r| Record {
                session: r.session.clone(),
                password: r.password.clone(),
            })
        })
    }

    pub fn trust(&self) -> io::Result<BTreeMap<String, Certificate>> {
        Ok(self.read()?.trust)
    }

    pub fn store_trust(&self, pins: &BTreeMap<String, Certificate>) -> io::Result<()> {
        self.change(|v| v.trust = pins.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PHRASE: &str = "synthetic-only local test phrase";
    fn scratch() -> PathBuf {
        let mut r = [0u8; 8];
        getrandom::getrandom(&mut r).unwrap();
        let dir =
            std::env::temp_dir().join(format!("uxphotos-enc-test-{:016x}", u64::from_ne_bytes(r)));
        assert!(crate::runtime::private_directory(&dir));
        dir.join(FILE_NAME)
    }
    fn clean(p: &Path) {
        fs::remove_file(p).unwrap();
        fs::remove_dir(p.parent().unwrap()).unwrap();
    }
    fn record() -> Record {
        Record::credentials(
            "https://127.0.0.1:5001/".into(),
            "fixture-user".into(),
            "fixture-password".into(),
        )
    }
    fn pins() -> BTreeMap<String, Certificate> {
        BTreeMap::from([(
            "https://127.0.0.1:5001".into(),
            Certificate {
                fingerprint: [53; 32],
                subject: "fixture subject".into(),
                issuer: "fixture issuer".into(),
                from: "2026".into(),
                until: "2027".into(),
            },
        )])
    }
    #[test]
    fn encrypted_relaunch_and_forget_keep_slots_separate() {
        let path = scratch();
        assert_eq!(status(&path), Status::Absent);
        let v = create_pin(path.clone(), "0274").unwrap();
        v.store_login(Some(&record())).unwrap();
        v.store_trust(&pins()).unwrap();
        assert_eq!(status(&path), Status::Locked(Mode::Pin));
        let data = fs::read(&path).unwrap();
        for secret in [
            PHRASE,
            "fixture-user",
            "fixture-password",
            "fixture-session-id",
            "fixture-api-token",
            "fixture-device-id",
            "127.0.0.1",
            "fixture issuer",
        ] {
            assert!(!data.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
        drop(v);
        let v = open_pin(path.clone(), "0274").unwrap();
        assert_eq!(
            serde_json::to_vec(&v.login().unwrap().unwrap()).unwrap(),
            serde_json::to_vec(&record()).unwrap()
        );
        assert_eq!(
            serde_json::to_vec(&v.trust().unwrap()).unwrap(),
            serde_json::to_vec(&pins()).unwrap()
        );
        v.store_login(None).unwrap();
        drop(v);
        let v = open_pin(path.clone(), "0274").unwrap();
        assert!(v.login().unwrap().is_none());
        assert!(v.trust().unwrap().contains_key("https://127.0.0.1:5001"));
        v.store_trust(&BTreeMap::new()).unwrap();
        drop(v);
        assert!(open_pin(path.clone(), "0274")
            .unwrap()
            .trust()
            .unwrap()
            .is_empty());
        clean(&path);
    }

    #[test]
    fn bad_key_conflict_and_modified_ciphertext_cannot_reset() {
        let path = scratch();
        assert!(create_pin(path.clone(), "1234567890123456").is_err());
        assert!(create_pin(path.clone(), "   ").is_err());
        let v = create_pin(path.clone(), "0274").unwrap();
        let saved = fs::read(&path).unwrap();
        assert!(open_pin(path.clone(), "1234").is_err());
        assert!(create_pin(path.clone(), "1234").is_err());
        assert_eq!(fs::read(&path).unwrap(), saved);
        let stale = open_pin(path.clone(), "0274").unwrap();
        v.store_login(Some(&record())).unwrap();
        assert_eq!(
            stale.store_trust(&pins()).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        let mut tampered = fs::read(&path).unwrap();
        *tampered.last_mut().unwrap() ^= 1;
        fs::write(&path, &tampered).unwrap();
        assert!(open_pin(path.clone(), "0274").is_err());
        assert!(v.store_login(None).is_err());
        assert_eq!(fs::read(&path).unwrap(), tampered);
        fs::write(&path, b"wrong format").unwrap();
        assert_eq!(status(&path), Status::Unavailable);
        assert!(create_pin(path.clone(), "0274").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"wrong format");
        clean(&path);
    }

    #[test]
    fn legacy_unlock_is_read_only_until_verified_conversion_replaces_the_file() {
        let path = scratch();
        let v = open(path.clone(), PHRASE, true).unwrap();
        let legacy: Record = serde_json::from_str(r#"{"session":{"address":"https://127.0.0.1:5001/","username":"fixture-user","sid":"fixture-session-id","token":"fixture-api-token","cookie_id":"fixture-cookie","device_id":"fixture-device-id"},"password":"fixture-password"}"#).unwrap();
        assert!(v.store_login(Some(&legacy)).is_err());
        v.store_trust(&pins()).unwrap();
        v.change(|state| state.login = Some(legacy)).unwrap();
        let before = fs::read(&path).unwrap();
        drop(v);
        let v = open_legacy(path.clone(), PHRASE).unwrap();
        assert_eq!(status(&path), Status::Locked(Mode::Passphrase));
        let writable_stale = open(path.clone(), PHRASE, false).unwrap();
        assert!(v.login().unwrap().unwrap().session.has_session_material());
        assert!(v.store_login(None).is_err());
        assert!(v.store_trust(&BTreeMap::new()).is_err());
        assert!(open_pin(path.clone(), "0123").is_err());
        assert_eq!(before, fs::read(&path).unwrap());

        let failed = v.rekey_pin_before_commit("0123", || Err(io::ErrorKind::Interrupted.into()));
        assert!(matches!(failed, Err(error) if error.kind() == io::ErrorKind::Interrupted));
        assert_eq!(before, fs::read(&path).unwrap());
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);

        let (new, _confirmed) = v.rekey_pin("0123").unwrap();
        let latest = fs::read(&path).unwrap();
        assert_eq!(status(&path), Status::Locked(Mode::Pin));
        assert_ne!(before, latest);
        assert_ne!(
            &before[LEGACY_MAGIC.len()..LEGACY_MAGIC.len() + SALT_LEN],
            &latest[PIN_MAGIC.len()..PIN_MAGIC.len() + SALT_LEN]
        );
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        assert!(open_legacy(path.clone(), PHRASE).is_err());
        assert!(open_pin(path.clone(), "9999").is_err());
        let reopened = open_pin(path.clone(), "0123").unwrap();
        assert!(new.login().unwrap().unwrap().is_credential_record());
        assert_eq!(
            reopened.login().unwrap().unwrap().password,
            "fixture-password"
        );
        assert_eq!(
            serde_json::to_value(reopened.trust().unwrap()).unwrap(),
            serde_json::to_value(pins()).unwrap()
        );
        assert!(matches!(writable_stale.store_login(None), Err(error)
            if error.kind() == io::ErrorKind::Interrupted));
        assert_eq!(latest, fs::read(&path).unwrap());
        clean(&path);
    }

    #[test]
    fn legacy_conversion_rejects_an_invalid_pin_map_without_mutating_the_old_vault() {
        let path = scratch();
        let writer = open(path.clone(), PHRASE, true).unwrap();
        let pin = pins().into_values().next().unwrap();
        writer
            .store_trust(&BTreeMap::from([("https://example.invalid".into(), pin)]))
            .unwrap();
        let before = fs::read(&path).unwrap();
        let legacy = open_legacy(path.clone(), PHRASE).unwrap();
        assert!(legacy.rekey_pin("0123").is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        clean(&path);
    }

    #[test]
    fn pin_accepts_only_four_ascii_digits_and_authenticates_the_mode_header() {
        for pin in [
            "",
            "8",
            "123",
            "12345",
            " 123",
            "123 ",
            "12a4",
            "12é",
            "１２３４",
            "١٢٣٤",
        ] {
            assert!(!valid_pin(pin), "{pin:?}");
        }
        assert!(valid_pin("0123") && valid_pin("9999"));
        let path = scratch();
        let v = create_pin(path.clone(), "7352").unwrap();
        let mut bytes = fs::read(&path).unwrap();
        bytes[..PIN_MAGIC.len()].copy_from_slice(LEGACY_MAGIC);
        fs::write(&path, &bytes).unwrap();
        assert_eq!(status(&path), Status::Locked(Mode::Passphrase));
        // Even when the numeric input and salt are identical, the selected header
        // is authenticated and cannot be changed to reinterpret a PIN as a phrase.
        assert!(open_legacy(path.clone(), "7352").is_err());
        assert!(v.login().is_err());
        clean(&path);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn refuses_linked_or_unexpected_leaf() {
        let path = scratch();
        let other = path.with_file_name("unrelated-fixture");
        fs::write(&other, b"preserve synthetic unrelated data").unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert_eq!(status(&path), Status::Unavailable);
        assert!(open(path.clone(), PHRASE, false).is_err());
        assert!(open(path.clone(), PHRASE, true).is_err());
        fs::remove_file(&path).unwrap();
        fs::hard_link(&other, &path).unwrap();
        assert_eq!(status(&path), Status::Unavailable);
        assert!(open(path.clone(), PHRASE, true).is_err());
        assert_eq!(
            fs::read(&other).unwrap(),
            b"preserve synthetic unrelated data"
        );
        fs::remove_file(&other).unwrap();
        clean(&path);
    }
}
