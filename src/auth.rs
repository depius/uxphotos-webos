use crate::{
    runtime,
    session::{Record, Ticket},
    synology::{Client, Error},
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const COOLDOWN: Duration = Duration::from_secs(20);

pub struct AccountClient {
    server: String,
    user: String,
    ticket: Option<Ticket>,
    state: Mutex<State>,
    closed: AtomicBool,
    pub remember_available: bool,
    pub storage_failed: bool,
}

struct State {
    client: Arc<Client>,
    invalid: bool,
    retry: Option<(Instant, Error)>,
    terminal: Option<Error>,
}

impl AccountClient {
    pub fn may_have_saved_login(&self) -> bool {
        self.ticket.is_some()
    }

    pub fn remember_login(&mut self, ticket: Ticket, password: &str) {
        self.storage_failed = Self::persist(
            &self.state.get_mut().unwrap().client,
            &self.server,
            &self.user,
            &ticket,
            password,
        )
        .is_err();
        self.remember_available = !self.storage_failed;
        self.ticket = Some(ticket);
    }
    pub fn login(
        server: String,
        user: String,
        password: &str,
        otp: &str,
        trust: bool,
        ticket: Option<&Ticket>,
        current: &dyn Fn() -> bool,
    ) -> Result<Self, Error> {
        if !current()
            || ticket
                .is_some_and(|ticket| !ticket.valid() || !ticket.permits_account(&server, &user))
        {
            return Err(Error::Cancelled);
        }
        let registered = ticket
            .filter(|_| trust && otp.is_empty())
            .and_then(|ticket| ticket.load().ok())
            .filter(|record| {
                record.session.matches(&server, &user) && !record.session.device_id.is_empty()
            });
        let device = registered
            .as_ref()
            .map(|record| record.session.device_id.as_str())
            .or_else(|| (trust && !otp.is_empty()).then_some(""));
        let client = Client::login_device(&server, &user, password, otp, device)?;
        if !current() || ticket.is_some_and(|ticket| !ticket.valid()) {
            client.logout();
            return Err(Error::Cancelled);
        }
        Ok(Self::start(server, user, client, None, ""))
    }

    pub fn restore(
        server: String,
        user: String,
        ticket: Ticket,
        trust_device: bool,
        current: &dyn Fn() -> bool,
        otp: &str,
    ) -> Result<Self, Error> {
        if !current() || !ticket.valid() {
            return Err(Error::Cancelled);
        }
        let mut record = ticket.load().map_err(|error| {
            runtime::log(
                "auth",
                &format!("Remembered login unavailable ({:?})", error.kind()),
            );
            Error::SavedLogin(error.into())
        })?;
        if !record.session.matches(&server, &user) {
            return Err(Error::SavedLogin(crate::session::Issue::Invalid));
        }
        if ticket.credentials_only() {
            // A saved password starts a new DSM login. A prior SID, cookie or
            // trusted-device ID is not a substitute for DSM's next OTP check.
            let client = Client::login_device(&server, &user, &record.password, otp, None)
                .inspect_err(|error| {
                    if *error == Error::Credentials {
                        let _ = ticket.forget();
                    }
                })?;
            if !current() || !ticket.valid() {
                client.logout();
                return Err(Error::Cancelled);
            }
            return Ok(Self::active(server, user, client, Some(ticket), false));
        }
        if !trust_device {
            zeroize::Zeroize::zeroize(&mut record.session.device_id);
        }
        runtime::log(
            "auth",
            if record.password.is_empty() {
                "Legacy saved session has no reauthentication credential"
            } else {
                "Protected reauthentication credential available"
            },
        );
        let (client, refreshed) = match Client::resume(record.session.clone(), &server, &user) {
            Ok(client) => (client, false),
            Err(Error::SessionTimeout) if !record.password.is_empty() => (
                Self::reauthenticate(&server, &user, &ticket, &record)?,
                true,
            ),
            Err(Error::Expired) => {
                let _ = ticket.forget();
                return Err(Error::Expired);
            }
            Err(Error::SessionTimeout) => return Err(Error::Expired),
            Err(error) => return Err(error),
        };
        if !current() || !ticket.valid() {
            if refreshed {
                client.logout();
            }
            return Err(Error::Cancelled);
        }
        if refreshed {
            runtime::authentication_renewed();
        }
        Ok(Self::start(
            server,
            user,
            client,
            Some(ticket),
            &record.password,
        ))
    }

    fn start(
        server: String,
        user: String,
        client: Client,
        ticket: Option<Ticket>,
        password: &str,
    ) -> Self {
        let storage_failed = ticket.as_ref().is_some_and(|ticket| {
            Self::persist(&client, &server, &user, ticket, password).is_err()
        });
        Self::active(server, user, client, ticket, storage_failed)
    }

    fn active(
        server: String,
        user: String,
        client: Client,
        ticket: Option<Ticket>,
        storage_failed: bool,
    ) -> Self {
        let remember_available = !storage_failed && ticket.is_some();
        Self {
            server,
            user,
            ticket,
            remember_available,
            storage_failed,
            state: Mutex::new(State {
                client: Arc::new(client),
                invalid: false,
                retry: None,
                terminal: None,
            }),
            closed: AtomicBool::new(false),
        }
    }

    fn persist(
        client: &Client,
        server: &str,
        user: &str,
        ticket: &Ticket,
        password: &str,
    ) -> std::io::Result<()> {
        let session_only = ticket.session_only();
        #[cfg(feature = "b7-unlock-dev")]
        if ticket.credentials_only() {
            return ticket.save(&Record::credentials(
                server.to_owned(),
                user.to_owned(),
                password.to_owned(),
            ));
        }
        let result = ticket.save(&Record {
            session: client.session(server, user),
            password: if session_only {
                String::new()
            } else {
                password.to_owned()
            },
        });
        runtime::log(
            "auth",
            &if let Err(error) = &result {
                format!(
                    "Protected login save or readback failed {}",
                    runtime::error_code(error)
                )
            } else if session_only {
                "Scoped DSM session saved and read back".into()
            } else if password.is_empty() {
                "Migrated existing session without a reauthentication credential".into()
            } else {
                "Protected login and session saved and read back".into()
            },
        );
        result
    }

    fn reauthenticate(
        server: &str,
        user: &str,
        ticket: &Ticket,
        record: &Record,
    ) -> Result<Client, Error> {
        if !ticket.valid() {
            return Err(Error::Cancelled);
        }
        runtime::log("auth", "Automatic DSM reauthentication started");
        let device = &record.session.device_id;
        let result = Client::login_device(
            server,
            user,
            &record.password,
            "",
            (!device.is_empty()).then_some(device.as_str()),
        );
        match &result {
            Ok(_) => runtime::log("auth", "Automatic DSM reauthentication succeeded"),
            Err(error) => {
                runtime::log(
                    "auth",
                    &format!("Automatic DSM reauthentication failed ({error:?})"),
                );
                if error.needs_code() && !ticket.credentials_only() {
                    use zeroize::Zeroize;
                    let mut record = Record {
                        session: record.session.clone(),
                        password: String::new(),
                    };
                    record.session.device_id.zeroize();
                    let _ = ticket.save(&record);
                } else if (*error == Error::Credentials
                    || (!ticket.credentials_only() && error.requires_sign_in()))
                    && !error.needs_code()
                {
                    let _ = ticket.forget();
                }
            }
        }
        if !ticket.valid() {
            if let Ok(client) = result {
                client.logout();
            }
            return Err(Error::Cancelled);
        }
        result
    }

    fn renew(&self, old: &Arc<Client>) -> Result<Arc<Client>, Error> {
        let mut state = self.state.lock().unwrap();
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        if let Some(error) = state.terminal {
            return Err(error);
        }
        if !Arc::ptr_eq(&state.client, old) && !state.invalid {
            return Ok(state.client.clone());
        }
        state.invalid = true;
        if let Some((at, error)) = state.retry {
            if at.elapsed() < COOLDOWN {
                return Err(error);
            }
        }
        let result = (|| {
            let ticket = self.ticket.as_ref().ok_or(Error::Expired)?;
            let record = ticket.load().map_err(|error| {
                runtime::log(
                    "auth",
                    &format!("Remembered login unavailable ({:?})", error.kind()),
                );
                Error::SavedLogin(error.into())
            })?;
            if record.password.is_empty() || !record.session.matches(&self.server, &self.user) {
                return Err(Error::Expired);
            }
            if ticket.credentials_only() && self.server.starts_with("http://") {
                // Expiry must not resend a saved password over cleartext. The
                // user can sign in again explicitly with the existing warning.
                return Err(Error::Expired);
            }
            let mut client = Self::reauthenticate(&self.server, &self.user, ticket, &record)?;
            if self.closed.load(Ordering::Acquire) || !ticket.valid() {
                client.logout();
                return Err(Error::Cancelled);
            }
            client.inherit_albums(old);
            if !ticket.credentials_only() {
                let _ = Self::persist(&client, &self.server, &self.user, ticket, &record.password);
            }
            Ok(Arc::new(client))
        })();
        match result {
            Ok(client) => {
                state.client = client;
                state.invalid = false;
                state.retry = None;
                runtime::authentication_renewed();
                Ok(state.client.clone())
            }
            Err(error) => {
                if error.requires_sign_in() {
                    state.terminal = Some(error);
                } else {
                    state.retry = Some((Instant::now(), error));
                }
                Err(error)
            }
        }
    }

    pub fn request<T>(
        &self,
        current: &dyn Fn() -> bool,
        operation: impl Fn(&Client) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.closed.load(Ordering::Acquire) || !current() {
            return Err(Error::Cancelled);
        }
        let (client, invalid) = {
            let state = self.state.lock().unwrap();
            if let Some(error) = state.terminal {
                return Err(error);
            }
            (state.client.clone(), state.invalid)
        };
        let fresh = if invalid {
            self.renew(&client)?
        } else {
            match operation(&client) {
                Err(Error::SessionTimeout) if current() => self.renew(&client)?,
                Err(Error::Expired) => {
                    let mut state = self.state.lock().unwrap();
                    if Arc::ptr_eq(&state.client, &client) {
                        // An invalid session says nothing about an encrypted
                        // saved password. Only discard reusable session records.
                        if let Some(ticket) = self.ticket.as_ref().filter(|t| !t.credentials_only())
                        {
                            let _ = ticket.forget();
                        }
                        state.terminal = Some(Error::Expired);
                    }
                    return Err(Error::Expired);
                }
                outcome => return outcome,
            }
        };
        if self.closed.load(Ordering::Acquire) || !current() {
            return Err(Error::Cancelled);
        }
        let result = operation(&fresh);
        if matches!(result, Err(Error::Expired | Error::SessionTimeout)) {
            let mut state = self.state.lock().unwrap();
            if Arc::ptr_eq(&state.client, &fresh) {
                state.terminal = Some(Error::Expired);
            }
            runtime::log(
                "auth",
                "Refreshed DSM session rejected. Stopping automatic retries",
            );
        }
        result
    }

    pub fn stop(&self) {
        self.closed.store(true, Ordering::Release);
    }

    pub fn logout(&self) {
        self.stop();
        let client = self.state.lock().unwrap().client.clone();
        client.logout();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::{Collection, ImageKey, Quality, Space};
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
        path::PathBuf,
        sync::{atomic::AtomicUsize, Barrier},
        thread,
    };

    #[derive(Default)]
    struct Scenario {
        logins: AtomicUsize,
        sid: AtomicUsize,
        rejection: AtomicUsize,
        ended: AtomicUsize,
        offline: AtomicBool,
        stop: AtomicBool,
    }

    fn respond(mut stream: TcpStream, state: &Scenario) {
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = BufReader::new(&mut stream);
        let mut first = String::new();
        request.read_line(&mut first).unwrap();
        if first.is_empty() {
            return;
        }
        let mut fields = std::collections::HashMap::new();
        loop {
            let mut header = String::new();
            if request.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                break;
            }
            if let Some((key, val)) = header.split_once(':') {
                fields.insert(key.to_ascii_lowercase(), val.trim().to_owned());
            }
        }
        let len: usize = fields
            .get("content-length")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; len];
        request.read_exact(&mut body).unwrap();
        let body = String::from_utf8(body).unwrap();
        let signed_in = state.sid.load(Ordering::SeqCst);
        let session = format!("id=fixture-{signed_in}");
        let authorized = signed_in != 0 && fields.get("cookie") == Some(&session);
        if state.offline.load(Ordering::SeqCst) {
            stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            return;
        }
        let mut headers = String::new();
        let success = |data| serde_json::json!({"success": true, "data": data});
        let error = |code| serde_json::json!({"success": false, "error": {"code": code}});
        let mut content = "application/json";
        let data = if first.contains("/webapi/query.cgi?") {
            success(serde_json::json!({
                "SYNO.API.Auth":{"path":"auth.cgi","minVersion":2,"maxVersion":7},
                "SYNO.Foto.Browse.Item":{"path":"entry.cgi","minVersion":1,"maxVersion":7},
                "SYNO.Foto.Thumbnail":{"path":"entry.cgi","minVersion":1,"maxVersion":2},
                "SYNO.Foto.Download":{"path":"entry.cgi","minVersion":1,"maxVersion":2}
            }))
        } else if body.contains("method=login") {
            let count = state.logins.fetch_add(1, Ordering::SeqCst) + 1;
            assert!(body.contains("passwd=mock-only-pass"));
            assert!(!body.contains("device_id") && !body.contains("enable_device_token"));
            let rejected = match state.rejection.load(Ordering::SeqCst) {
                403 if body.contains("otp_code=123456") => 0,
                403 if body.contains("otp_code=") => 404,
                code => {
                    assert!(!body.contains("otp_code"));
                    code
                }
            };
            if rejected != 0 {
                error(rejected)
            } else {
                state.sid.store(count, Ordering::SeqCst);
                headers = format!("Set-Cookie: id=fixture-{count}; HttpOnly; Path=/\r\n");
                success(
                    serde_json::json!({"sid":format!("fixture-{count}"),"synotoken":"fixture-check"}),
                )
            }
        } else if !authorized {
            let ended = state.ended.load(Ordering::SeqCst);
            error(if ended == 0 { 106 } else { ended })
        } else if body.contains("method=logout") {
            state.sid.store(0, Ordering::SeqCst);
            success(serde_json::Value::Null)
        } else if body.contains("method=token") {
            success(serde_json::json!({"synotoken":"fixture-check"}))
        } else if first.contains("SYNO.Foto.Thumbnail") || first.contains("SYNO.Foto.Download") {
            content = "image/jpeg";
            serde_json::Value::Null
        } else {
            success(
                serde_json::json!({"list":[{"id":43,"type":"photo","additional":{"thumbnail":{"unit_id":43,"cache_key":"fixture-v"}}}]}),
            )
        };
        let json = data.to_string();
        let binary = if content == "application/json" {
            json.as_bytes()
        } else {
            crate::demo::PHOTOS[0]
        };
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {content}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",binary.len()).unwrap();
        stream.write_all(binary).unwrap();
    }

    pub(crate) struct Fixture {
        state: Arc<Scenario>,
        pub(crate) url: String,
        store: Arc<crate::session::Store>,
        pub(crate) directory: PathBuf,
        server: Option<thread::JoinHandle<()>>,
    }

    impl Fixture {
        pub(crate) fn new() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = listener.local_addr().unwrap();
            let directory = std::env::temp_dir().join(format!(
                "uxphotos-auth-{}-{}",
                std::process::id(),
                address.port()
            ));
            let store = crate::session::Store::new(&directory.join("settings.json")).unwrap();
            let state = Arc::new(Scenario::default());
            let control = state.clone();
            let server = thread::spawn(move || {
                while !control.stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => respond(stream, &control),
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2))
                        }
                        Err(error) => panic!("Fixture accept {error}"),
                    }
                }
            });
            Self {
                state,
                url: format!("http://{address}/"),
                store,
                directory,
                server: Some(server),
            }
        }
        fn login(&self, remember: bool) -> Result<AccountClient, Error> {
            let ticket = remember.then(|| {
                self.store
                    .consented_ticket(&self.url, "fixture-user")
                    .unwrap()
            });
            let mut client = AccountClient::login(
                self.url.clone(),
                "fixture-user".into(),
                "mock-only-pass",
                "",
                false,
                ticket.as_ref(),
                &|| true,
            )?;
            if let Some(ticket) = ticket {
                client.remember_login(ticket, "mock-only-pass");
            }
            Ok(client)
        }
        fn restore(&self) -> Result<AccountClient, Error> {
            AccountClient::restore(
                self.url.clone(),
                "fixture-user".into(),
                self.store.ticket(),
                true,
                &|| true,
                "",
            )
        }
        pub(crate) fn expire(&self) {
            self.state.sid.store(0, Ordering::SeqCst);
        }
        #[cfg(all(feature = "b7-unlock-dev", windows))]
        pub(crate) fn expire_with(&self, code: usize) {
            self.state.ended.store(code, Ordering::SeqCst);
            self.expire();
        }
        pub(crate) fn reject_login(&self, code: usize) {
            self.state.rejection.store(code, Ordering::SeqCst);
        }
        pub(crate) fn count(&self) -> usize {
            self.state.logins.load(Ordering::SeqCst)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.state.stop.store(true, Ordering::Relaxed);
            let _ = self.server.take().unwrap().join();
            let _ = self.store.forget();
            let _ = std::fs::remove_dir(&self.directory);
        }
    }

    #[test]
    fn dsm_policy_controls_password_only_otp_and_invalid_login() {
        let nas = Fixture::new();
        let login = |otp| {
            AccountClient::login(
                nas.url.clone(),
                "fixture-user".into(),
                "mock-only-pass",
                otp,
                true,
                None,
                &|| true,
            )
        };
        login("").unwrap().logout();
        nas.reject_login(400);
        assert_eq!(login("").err(), Some(Error::Credentials));
        nas.reject_login(403);
        assert_eq!(login("").err(), Some(Error::Otp));
        assert_eq!(login("654321").err(), Some(Error::WrongOtp));
        login("123456").unwrap().logout();
        assert_eq!(nas.count(), 5);
        assert!(!nas.store.exists());
    }

    #[test]
    fn resumed_session_never_silently_reauthenticates_after_revocation() {
        for code in [107, 119] {
            let nas = Fixture::new();
            drop(nas.login(true).unwrap());
            assert!(nas.restore().is_ok());
            nas.state.ended.store(code, Ordering::SeqCst);
            nas.expire();
            assert_eq!(nas.restore().err(), Some(Error::Expired));
            assert!(!nas.store.exists());
            assert_eq!(nas.count(), 1);
        }
    }

    #[test]
    fn new_http_consent_is_bound_to_the_exact_endpoint_and_account() {
        let nas = Fixture::new();
        drop(nas.login(true).unwrap());
        assert!(nas.restore().unwrap().may_have_saved_login());
        assert_eq!(nas.count(), 1);
        let mut record = nas.store.ticket().load().unwrap();
        assert!(nas.store.exists_for(&nas.url, "fixture-user"));
        assert!(!nas.store.exists_for(&nas.url, "other-user"));
        let http_scope = nas
            .store
            .consented_ticket(&nas.url, "fixture-user")
            .unwrap();
        let different_scheme = nas.url.replacen("http:", "https:", 1);
        let different_host = nas.url.replacen("127.0.0.1", "localhost", 1);
        let different_port = format!(
            "http://127.0.0.1:{}/",
            if nas.url.ends_with(":1/") { 2 } else { 1 }
        );
        for (endpoint, username) in [
            (different_scheme.as_str(), "fixture-user"),
            (different_host.as_str(), "fixture-user"),
            (different_port.as_str(), "fixture-user"),
            (nas.url.as_str(), "other-user"),
        ] {
            record.session.address = endpoint.to_owned();
            record.session.username = username.to_owned();
            assert!(http_scope.save(&record).is_err());
            assert!(matches!(
                AccountClient::login(
                    endpoint.into(),
                    username.into(),
                    "mock-only-pass",
                    "",
                    false,
                    Some(&http_scope),
                    &|| true
                ),
                Err(Error::Cancelled)
            ));
        }
        let other_scope = nas
            .store
            .consented_ticket(&different_scheme, "fixture-user")
            .unwrap();
        assert_eq!(
            other_scope.load().err().unwrap().kind(),
            std::io::ErrorKind::NotFound
        );
        other_scope.forget().unwrap();
        nas.store
            .forget_for(&different_scheme, "fixture-user")
            .unwrap();
        assert!(nas.store.exists());
        nas.store.forget_for(&nas.url, "fixture-user").unwrap();
        assert!(!nas.store.exists());
        assert!(!nas.store.exists_for(&nas.url, "fixture-user"));
        assert_eq!(nas.count(), 1);
    }

    #[test]
    fn valid_session_reuses_sid_and_expired_offline_session_renews_after_network_returns() {
        let nas = Fixture::new();
        drop(nas.login(true).unwrap());
        assert!(nas.restore().unwrap().remember_available);
        assert_eq!(nas.count(), 1);
        nas.expire();
        nas.state.offline.store(true, Ordering::SeqCst);
        assert!(matches!(nas.restore(), Err(Error::Network)));
        assert_eq!(nas.count(), 1);
        nas.state.offline.store(false, Ordering::SeqCst);
        let restored = nas.restore().unwrap();
        assert_eq!(nas.count(), 2);
        restored
            .request(&|| true, |client| client.health(&|| true))
            .unwrap();
        let persisted = std::fs::read(nas.directory.join("session.dat")).unwrap();
        for secret in ["mock-only-pass", "fixture-2", "fixture-check"] {
            assert!(!persisted
                .windows(secret.len())
                .any(|slice| slice == secret.as_bytes()));
        }
    }

    #[test]
    fn active_gallery_thumbnail_and_original_requests_share_one_reauthentication() {
        let nas = Fixture::new();
        let account = nas.login(true).unwrap();
        let items = account
            .request(&|| true, |client| {
                client.page(Space::Personal, Collection::Timeline, 0, &|| true)
            })
            .unwrap();
        let image = ImageKey(items.items[0].image.clone().unwrap(), Quality::Preview);
        nas.expire();
        let start = Barrier::new(3);
        thread::scope(|workers| {
            workers.spawn(|| {
                start.wait();
                account
                    .request(&|| true, |client| client.health(&|| true))
                    .unwrap();
            });
            workers.spawn(|| {
                start.wait();
                assert_eq!(
                    account
                        .request(&|| true, |client| client.image(&image, &|| true))
                        .unwrap(),
                    crate::demo::PHOTOS[0]
                );
            });
            workers.spawn(|| {
                start.wait();
                assert!(account
                    .request(&|| true, |client| client.original(
                        Space::Personal,
                        43,
                        Some("bytes=0-4"),
                        true,
                        None
                    ))
                    .is_ok());
            });
        });
        assert_eq!(nas.count(), 2);
        assert!(nas.restore().unwrap().remember_available);
        assert_eq!(nas.count(), 2);
    }

    #[test]
    fn session_only_and_revoked_logins_do_not_submit_the_saved_password() {
        let nas = Fixture::new();
        let mut account = nas.login(false).unwrap();
        account.remember_login(nas.store.login_ticket(false), "mock-only-pass");
        assert!(nas.store.ticket().load().unwrap().password.is_empty());
        nas.expire();
        assert_eq!(nas.restore().err(), Some(Error::Expired));
        assert_eq!(nas.count(), 1);

        for code in [107, 119] {
            let account = nas.login(true).unwrap();
            nas.state.ended.store(code, Ordering::SeqCst);
            nas.expire();
            let logins = nas.count();
            assert_eq!(
                account.request(&|| true, |client| client.health(&|| true)),
                Err(Error::Expired)
            );
            assert!(!nas.store.exists());
            assert_eq!(nas.count(), logins);
        }
    }

    #[test]
    fn rejected_password_disabled_account_and_mfa_stop_automatic_retries() {
        for (code, expected) in [
            (400, Error::Credentials),
            (401, Error::AccountDisabled),
            (403, Error::Otp),
        ] {
            let nas = Fixture::new();
            let account = nas.login(true).unwrap();
            nas.expire();
            nas.state.rejection.store(code, Ordering::SeqCst);
            for _ in 0..3 {
                assert_eq!(
                    account.request(&|| true, |client| client.health(&|| true)),
                    Err(expected)
                );
            }
            assert_eq!(
                nas.directory.join("session.dat").exists(),
                expected.needs_code()
            );
            if expected.needs_code() {
                let record = account.ticket.as_ref().unwrap().load().unwrap();
                assert!(record.password.is_empty());
                assert!(record.session.device_id.is_empty());
            }
            assert_eq!(
                nas.restore().err(),
                Some(if expected.needs_code() {
                    Error::Expired
                } else {
                    Error::SavedLogin(crate::session::Issue::Missing)
                })
            );
            assert_eq!(nas.count(), 2);
        }
    }

    #[test]
    fn local_storage_denied_is_not_dsm_expiration() {
        let nas = Fixture::new();
        assert!(crate::runtime::private_directory(&nas.directory));
        std::fs::create_dir(nas.directory.join("session.dat")).unwrap();
        assert_eq!(
            nas.restore().err(),
            Some(Error::SavedLogin(crate::session::Issue::Permission))
        );
        assert_eq!(nas.count(), 0);
        std::fs::remove_dir(nas.directory.join("session.dat")).unwrap();
    }

    #[test]
    fn explicit_sign_out_revokes_the_ticket_and_an_unremembered_login_never_renews() {
        let nas = Fixture::new();
        let account = nas.login(true).unwrap();
        let ticket = account.ticket.clone().unwrap();
        let saved = ticket.load().unwrap();
        nas.store.forget().unwrap();
        assert!(ticket.save(&saved).is_err());
        account.logout();
        assert_eq!(nas.state.sid.load(Ordering::SeqCst), 0);
        assert_eq!(
            account.request(&|| true, |client| client.health(&|| true)),
            Err(Error::Cancelled)
        );
        let account = nas.login(false).unwrap();
        assert!(!account.remember_available);
        nas.expire();
        assert_eq!(
            account.request(&|| true, |client| client.health(&|| true)),
            Err(Error::Expired)
        );
        assert_eq!(nas.count(), 2);
    }
}
