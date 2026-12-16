//! Named LS2 transport and production DB8 slots.
use libc::{c_char, c_int, c_ulong, c_void};
use libloading::Library;
use serde_json::Value;
use std::{
    ffi::{CStr, CString},
    io, ptr,
    sync::{mpsc, Mutex},
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

pub(crate) const DB: &str = "com.palm.db";
const MAX_REPLY: usize = 256 * 1024;
// Retail webOS reports this from the hub name request, before attachment or DB8.
const LS_NAME_IN_USE: c_int = -1028;
mod slots;
pub(crate) use slots::Snapshot;
#[cfg(feature = "media-test")]
pub(crate) use slots::{reference, valid_id};
use slots::{slot_label, Database, Event, Slots};

type Handle = *mut c_void;
type Callback = unsafe extern "C" fn(Handle, Handle, Handle) -> bool;
type Register = unsafe extern "C" fn(*const c_char, *mut Handle, *mut LSError) -> bool;
type RegisterPubPriv = unsafe extern "C" fn(*const c_char, *mut Handle, bool, *mut LSError) -> bool;
type Call = unsafe extern "C" fn(
    Handle,
    *const c_char,
    *const c_char,
    Callback,
    Handle,
    *mut c_ulong,
    *mut LSError,
) -> bool;

#[repr(C)]
struct LSError {
    code: c_int,
    message: *mut c_char,
    file: *const c_char,
    line: c_int,
    function: *const c_char,
    padding: *mut c_void,
    magic: c_ulong,
}

pub(crate) struct Api {
    _luna: Library,
    _glib: Library,
    register: Register,
    register_pub_priv: Option<RegisterPubPriv>,
    unregister: unsafe extern "C" fn(Handle, *mut LSError) -> bool,
    init_error: unsafe extern "C" fn(*mut LSError) -> bool,
    free_error: unsafe extern "C" fn(*mut LSError),
    attach: unsafe extern "C" fn(Handle, Handle, *mut LSError) -> bool,
    call: Call,
    cancel: unsafe extern "C" fn(Handle, c_ulong, *mut LSError) -> bool,
    payload: unsafe extern "C" fn(Handle) -> *const c_char,
    sender: unsafe extern "C" fn(Handle) -> *const c_char,
    hub_error: unsafe extern "C" fn(Handle) -> bool,
    new_context: unsafe extern "C" fn() -> Handle,
    unref_context: unsafe extern "C" fn(Handle),
    new_loop: unsafe extern "C" fn(Handle, c_int) -> Handle,
    unref_loop: unsafe extern "C" fn(Handle),
    iterate: unsafe extern "C" fn(Handle, c_int) -> c_int,
}

impl Api {
    pub(crate) fn load() -> Result<Self, String> {
        unsafe {
            let luna = Library::new("/usr/lib/libluna-service2.so.3")
                .map_err(|error| error.to_string())?;
            let glib = Library::new("/usr/lib/libglib-2.0.so.0")
                .or_else(|_| Library::new("/lib/libglib-2.0.so.0"))
                .map_err(|error| error.to_string())?;
            macro_rules! symbol {
                ($lib:ident, $name:literal) => {
                    *$lib
                        .get($name.as_bytes())
                        .map_err(|error| error.to_string())?
                };
            }
            Ok(Self {
                register: symbol!(luna, "LSRegister"),
                register_pub_priv: luna.get(b"LSRegisterPubPriv").ok().map(|symbol| *symbol),
                unregister: symbol!(luna, "LSUnregister"),
                init_error: symbol!(luna, "LSErrorInit"),
                free_error: symbol!(luna, "LSErrorFree"),
                attach: symbol!(luna, "LSGmainAttach"),
                call: symbol!(luna, "LSCallOneReply"),
                cancel: symbol!(luna, "LSCallCancel"),
                payload: symbol!(luna, "LSMessageGetPayload"),
                sender: symbol!(luna, "LSMessageGetSenderServiceName"),
                hub_error: symbol!(luna, "LSMessageIsHubErrorMessage"),
                new_context: symbol!(glib, "g_main_context_new"),
                unref_context: symbol!(glib, "g_main_context_unref"),
                new_loop: symbol!(glib, "g_main_loop_new"),
                unref_loop: symbol!(glib, "g_main_loop_unref"),
                iterate: symbol!(glib, "g_main_context_iteration"),
                _luna: luna,
                _glib: glib,
            })
        }
    }

    fn checked(
        &self,
        operation: &str,
        call: impl FnOnce(*mut LSError) -> bool,
    ) -> Result<(), String> {
        let mut error: LSError = unsafe { std::mem::zeroed() };
        unsafe { (self.init_error)(&mut error) };
        let ok = call(&mut error);
        let code = error.code;
        unsafe { (self.free_error)(&mut error) };
        ok.then_some(()).ok_or_else(|| {
            if operation == "LSRegister" && code == LS_NAME_IN_USE {
                format!("{operation} failed (LS2 code {code}; service name already registered)")
            } else {
                format!("{operation} failed (LS2 code {code})")
            }
        })
    }
}

pub(crate) struct Bus<'a> {
    api: &'a Api,
    handle: Handle,
    main_loop: Handle,
    context: Handle,
}

impl<'a> Bus<'a> {
    pub(crate) fn connect(api: &'a Api, name: &str, public: bool) -> Result<Self, String> {
        let name = CString::new(name).unwrap();
        let mut handle = ptr::null_mut();
        if public {
            let register = api
                .register_pub_priv
                .ok_or("LSRegisterPubPriv unavailable")?;
            api.checked("LSRegisterPubPriv", |err| unsafe {
                register(name.as_ptr(), &mut handle, true, err)
            })?;
        } else {
            api.checked("LSRegister", |err| unsafe {
                (api.register)(name.as_ptr(), &mut handle, err)
            })?;
        }
        if handle.is_null() {
            return Err("Missing LS2 handle".into());
        }
        let mut bus = Self {
            api,
            handle,
            main_loop: ptr::null_mut(),
            context: unsafe { (api.new_context)() },
        };
        if bus.context.is_null() {
            return Err("Missing GLib context".into());
        }
        bus.main_loop = unsafe { (api.new_loop)(bus.context, 0) };
        if bus.main_loop.is_null() {
            return Err("Missing GLib loop".into());
        }
        api.checked("LSGmainAttach", |err| unsafe {
            (api.attach)(bus.handle, bus.main_loop, err)
        })?;
        Ok(bus)
    }

    pub(crate) fn call(
        &self,
        service: &str,
        method: &str,
        mut request: Value,
    ) -> Result<Value, String> {
        let uri = CString::new(format!("luna://{service}/{method}")).unwrap();
        let payload = Zeroizing::new(
            CString::new(request.to_string())
                .map_err(|_| "Invalid Luna request")?
                .into_bytes_with_nul(),
        );
        if let Some(value) = request.pointer_mut("/objects/0/value") {
            if let Value::String(mut secret) = std::mem::take(value) {
                secret.zeroize();
            }
        }
        let mut context = Response {
            api: self.api,
            service,
            reply: None,
        };
        let mut token = 0;
        self.api.checked("LSCallOneReply", |err| unsafe {
            (self.api.call)(
                self.handle,
                uri.as_ptr(),
                payload.as_ptr().cast(),
                receive,
                (&mut context as *mut Response<'_>).cast(),
                &mut token,
                err,
            )
        })?;
        let deadline = Instant::now() + Duration::from_secs(8);
        while context.reply.is_none() && Instant::now() < deadline {
            unsafe { (self.api.iterate)(self.context, 0) };
            std::thread::sleep(Duration::from_millis(2));
        }
        if let Some(result) = context.reply {
            return result;
        }
        if let Err(error) = self.api.checked("LSCallCancel", |err| unsafe {
            (self.api.cancel)(self.handle, token, err)
        }) {
            // LS2 may still hold the address of the stack callback context.
            eprintln!("{error}");
            std::process::exit(1);
        }
        Err(format!("{service}/{method} timed out"))
    }

    #[cfg(feature = "media-test")]
    pub(crate) fn db(&self, method: &str, request: Value) -> Result<Value, String> {
        let answer = self.call(DB, method, request)?;
        if answer["returnValue"].as_bool() != Some(true) {
            return Err(format!(
                "DB8 {method} rejected (code {:?})",
                answer["errorCode"].as_i64()
            ));
        }
        Ok(answer)
    }
}

impl Drop for Bus<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.api.checked("LSUnregister", |err| unsafe {
            (self.api.unregister)(self.handle, err)
        }) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        if !self.main_loop.is_null() {
            unsafe { (self.api.unref_loop)(self.main_loop) };
        }
        if !self.context.is_null() {
            unsafe { (self.api.unref_context)(self.context) };
        }
    }
}

struct Response<'a> {
    api: &'a Api,
    service: &'a str,
    reply: Option<Result<Value, String>>,
}

unsafe extern "C" fn receive(_: Handle, message: Handle, context: Handle) -> bool {
    let response = unsafe { &mut *context.cast::<Response<'_>>() };
    response.reply = Some((|| {
        if message.is_null() {
            return Err("Missing Luna message".into());
        }
        if unsafe { (response.api.hub_error)(message) } {
            return Err("Luna hub rejected the route".into());
        }
        let sender = unsafe { (response.api.sender)(message) };
        if sender.is_null()
            || unsafe { CStr::from_ptr(sender).to_bytes() } != response.service.as_bytes()
        {
            return Err("Reply lacked the expected hub sender service name".into());
        }
        let raw = unsafe { (response.api.payload)(message) };
        if raw.is_null() {
            return Err("Missing Luna reply payload".into());
        }
        let length = unsafe { libc::strnlen(raw, MAX_REPLY + 1) };
        if length > MAX_REPLY {
            return Err("Oversized Luna reply".into());
        }
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(raw.cast(), length) })
            .map_err(|_| "Malformed Luna JSON reply".into())
    })());
    true
}

pub fn installed() -> bool {
    if cfg!(feature = "media-test") {
        return false;
    }
    let uid = unsafe { libc::geteuid() };
    let reason = if uid == 0 || uid != unsafe { libc::getuid() } {
        Some("Ineligible production process: UID")
    } else {
        match std::env::current_exe() {
            Err(_) => Some("Ineligible production process: executable unavailable"),
            Ok(path) if path.file_name().and_then(|name| name.to_str()) != Some("uxphotos.bin") => {
                Some("Ineligible production process: executable name")
            }
            Ok(path)
                if path.parent().and_then(std::path::Path::file_name)
                    != Some(crate::runtime::APP_ID.as_ref()) =>
            {
                Some("Ineligible production process: install directory identity")
            }
            Ok(_) => None,
        }
    };
    if let Some(reason) = reason {
        // Report the gate, never the executable path, UID, account or payload.
        // Do not cache a transient failure to resolve the executable.
        static REPORTED: std::sync::Once = std::sync::Once::new();
        REPORTED.call_once(|| crate::runtime::log("db8", reason));
        return false;
    }
    true
}

impl Database for Bus<'_> {
    fn request(&self, method: &'static str, payload: Value) -> io::Result<Value> {
        let reply = self.call(DB, method, payload).map_err(|err| {
            // call() errors contain only transport stages/codes, never request or response data.
            crate::runtime::log("db8", &format!("{method}: {err}"));
            io::ErrorKind::NotConnected
        })?;
        match reply["returnValue"].as_bool() {
            Some(true) => Ok(reply),
            Some(false) => {
                let code = reply["errorCode"].as_i64();
                crate::runtime::log("db8", &format!("{method}: rejected code={code:?}"));
                Err(slots::rejection(code).into())
            }
            None => {
                crate::runtime::log("db8", &format!("{method}: missing boolean returnValue"));
                Err(io::ErrorKind::InvalidData.into())
            }
        }
    }

    fn event(&self, kind: &str, event: Event) {
        crate::runtime::log(
            "db8",
            &format!("slot={} event={}", slot_label(kind), event.label()),
        );
    }
}

// LS2 callbacks, GLib context, and library handles stay on the same thread.
// Keep the registered production identity for both trust and login operations.
type Job = Box<dyn FnOnce(io::Result<&mut Slots<Bus<'_>>>) -> bool + Send>;
static WORKER: Mutex<Option<mpsc::SyncSender<Job>>> = Mutex::new(None);

fn serve(jobs: mpsc::Receiver<Job>) {
    while let Ok(first) = jobs.recv() {
        let Ok(api) = Api::load() else {
            crate::runtime::log("db8", "Native LS2/GLib library unavailable");
            first(Err(io::ErrorKind::Unsupported.into()));
            continue;
        };
        let bus = match Bus::connect(&api, crate::runtime::APP_ID, false) {
            Ok(bus) => bus,
            Err(error) => {
                crate::runtime::log("db8", &format!("Native registration/attach: {error}"));
                first(Err(io::ErrorKind::NotConnected.into()));
                continue;
            }
        };
        crate::runtime::log("db8", "Named production client attached");
        let mut slots = Slots::new(bus);
        let mut job = first;
        while job(Ok(&mut slots)) {
            loop {
                match jobs.recv_timeout(Duration::from_millis(250)) {
                    Ok(next) => {
                        job = next;
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        // Keep the named LS2 client responsive while the gallery is idle.
                        unsafe { (slots.db.api.iterate)(slots.db.context, 0) };
                    }
                }
            }
        }
        // Reconnect only on the next request. Never replay a possibly committed write.
    }
}

fn transaction<T: Send + 'static>(
    operation: impl FnOnce(&mut Slots<Bus<'_>>) -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    if !installed() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let sender = {
        let mut worker = WORKER.lock().map_err(|_| io::ErrorKind::Other)?;
        if let Some(sender) = &*worker {
            sender.clone()
        } else {
            let (sender, jobs) = mpsc::sync_channel(4);
            std::thread::Builder::new()
                .name("uxphotos-db8".into())
                .spawn(move || serve(jobs))?;
            *worker = Some(sender.clone());
            sender
        }
    };
    let (done, result) = mpsc::sync_channel(1);
    sender
        .send(Box::new(move |slots| {
            let result = slots.and_then(operation);
            let connected =
                !matches!(&result, Err(error) if error.kind() == io::ErrorKind::NotConnected);
            let _ = done.send(result);
            connected
        }))
        .map_err(|_| io::ErrorKind::NotConnected)?;
    result.recv().map_err(|_| io::ErrorKind::NotConnected)?
}

pub fn read(slot: &str) -> io::Result<Snapshot> {
    let kind = slots::kind(slot)?;
    transaction(move |slots| slots.read(kind))
}

#[cfg(any(test, feature = "engineering"))]
pub fn forget_login() -> io::Result<()> {
    transaction(|slots| slots.forget_login())
}

pub fn forget_login_for(address: String, username: String) -> io::Result<bool> {
    transaction(move |slots| {
        slots.forget_login_if(|value| {
            let saved: crate::session::Record =
                serde_json::from_str(value).map_err(io::Error::other)?;
            Ok(saved.session.matches(&address, &username))
        })
    })
}

pub fn replace(slot: &str, expected: Option<u64>, value: Option<&str>) -> io::Result<Option<u64>> {
    let kind = slots::kind(slot)?;
    if value.is_some_and(|v| v.len() > slots::MAX_VALUE) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let value = value.map(|s| Zeroizing::new(s.to_owned()));
    transaction(move |slots| slots.replace(kind, expected, value.as_ref().map(|v| v.as_str())))
}
