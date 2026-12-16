use std::ffi::{c_char, c_int, c_void};
use std::io::{self, Write};

#[link(name = "dl")]
extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(library: *mut c_void) -> c_int;
}

fn marker(message: &str) -> io::Result<()> {
    let mut stream = io::stdout().lock();
    writeln!(stream, "{message}")?;
    stream.flush()
}

fn main() -> Result<(), &'static str> {
    marker("[PROBE 02] Minimal Rust main entered").map_err(|_| "stderr/stdout unavailable")?;
    let mut allocation = Vec::<u8>::new();
    allocation
        .try_reserve_exact(4096)
        .map_err(|_| "allocation failed")?;
    allocation.extend_from_slice(b"uxphotos");
    let thread = std::thread::Builder::new()
        .name("startup-probe".into())
        .spawn(move || allocation.len())
        .map_err(|_| "thread creation failed")?;
    if thread.join().map_err(|_| "thread failed")? != 8 {
        return Err("unexpected allocation or thread result");
    }
    marker("[PROBE 03] Rust allocation and thread join completed")
        .map_err(|_| "output unavailable")?;
    // libm is a firmware system library independent of EGL, SDL and Starfish.
    unsafe {
        let library = dlopen(c"libm.so.6".as_ptr(), 2);
        if library.is_null() {
            return Err("dlopen libm failed");
        }
        let found = !dlsym(library, c"cos".as_ptr()).is_null();
        let closed = dlclose(library) == 0;
        if !found || !closed {
            return Err("dlsym or dlclose failed");
        }
    }
    marker("[PROBE 04] Dynamic library loaded, resolved and closed")
        .map_err(|_| "output unavailable")
}
