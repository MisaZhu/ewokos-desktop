//! Zero-NSH native Rust runtime foundation for EwokOS and Unkernel (Linux).
//!
//! Pure CLI tools, background services/daemons, and self-drawn GUI applications
//! (`ewok-desk`) all build directly on `ewok-rt` without pulling in NSH,
//! QuickJS, Taffy, or any UI framework.
//!
//! # Entry point macro
//!
//! Use [`entry!`] in your crate so the same Rust source compiles cleanly as:
//! - a standalone native EwokOS ELF (`staticlib` linked with `libs/ewok-rust-abi/rust_main_entry.c`),
//! - a static Unkernel / Linux musl ELF (`staticlib` or `bin`), and
//! - a regular host binary/test on macOS or Linux.
//!
//! ```no_run
//! fn run(args: &[String]) -> i32 {
//!     ewok_rt::log::info(&format!("hello from native rust ({} args)", args.len()));
//!     0
//! }
//!
//! ewok_rt::entry!(run);
//! ```

#![allow(unsafe_code)]

use std::ffi::{CStr, c_char};
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static PROCESS_ARGS: OnceLock<Vec<String>> = OnceLock::new();
static START_TIME: OnceLock<Instant> = OnceLock::new();

/// Captures `(argc, argv)` from the C entry shim (`rust_main_entry.c`).
///
/// Called automatically by [`entry!`]. Safe to call at most once during startup.
///
/// # Safety
/// `argv` must either be null or point to at least `argc` valid NUL-terminated
/// C string pointers when `argc > 0`.
pub unsafe fn init_args_from_raw(argc: i32, argv: *const *const c_char) {
    let _ = START_TIME.get_or_init(Instant::now);
    let mut out = Vec::new();
    if argc > 0 && !argv.is_null() {
        for i in 0..(argc as usize) {
            // SAFETY: caller guarantees `argv` has `argc` readable entries.
            let ptr = unsafe { *argv.add(i) };
            if !ptr.is_null() {
                // SAFETY: caller guarantees each non-null entry is NUL-terminated.
                let s = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
                out.push(s);
            }
        }
    }
    let _ = PROCESS_ARGS.set(out);
}

/// Returns the process command-line arguments.
///
/// Prefers the arguments captured by [`entry!`] from `rust_main_entry.c` (so
/// `args()` works identically on EwokOS where musl's `__libc_start_main` does
/// not run) and falls back to [`std::env::args`] on normal host/Linux runs.
pub fn args() -> &'static [String] {
    PROCESS_ARGS.get_or_init(|| std::env::args().collect())
}

/// Returns the process argument slice excluding `argv[0]` (the program path).
pub fn cli_args() -> &'static [String] {
    let all = args();
    if all.len() > 1 { &all[1..] } else { &[] }
}

/// Monotonic time and sleep helpers.
pub mod time {
    use super::*;

    /// Microseconds elapsed since runtime startup (monotonic).
    pub fn monotonic_us() -> u64 {
        let start = START_TIME.get_or_init(Instant::now);
        start.elapsed().as_micros() as u64
    }

    /// Milliseconds elapsed since runtime startup (monotonic).
    pub fn monotonic_ms() -> u64 {
        monotonic_us() / 1000
    }

    /// Sleeps the current thread for `ms` milliseconds.
    pub fn sleep_ms(ms: u64) {
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }
}

/// Lightweight structured stderr logging (no external logging crate required).
pub mod log {
    use std::io::Write;

    fn emit(level: &str, msg: &str) {
        let mut err = std::io::stderr().lock();
        let _ = writeln!(err, "[{level}] {msg}");
    }

    /// Emits an informational log line.
    pub fn info(msg: &str) {
        emit("INFO", msg);
    }

    /// Emits a warning log line.
    pub fn warn(msg: &str) {
        emit("WARN", msg);
    }

    /// Emits an error log line.
    pub fn error(msg: &str) {
        emit("ERROR", msg);
    }
}

/// EwokOS-safe filesystem helpers.
pub mod fs_util {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    /// Publishes a file using EwokOS's race-free ready-file protocol:
    ///
    /// 1. Creates/truncates `path` with mode `0600` (unreadable by consumers).
    /// 2. Writes all `bytes` and closes the file descriptor.
    /// 3. Flips permissions to `0644` so readers never observe a partial write
    ///    or unlink a `ramfsd` inode while the writer still holds an open fd.
    pub fn write_ready_file(path: impl AsRef<Path>, bytes: &[u8]) -> io::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = fs::create_dir_all(parent);
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let open_file = || {
                fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(path)
            };
            let mut file = match open_file() {
                Ok(f) => f,
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                    // In world-writable directories like `/tmp`, another user
                    // (e.g. `root` vs desktop `sys`) may own an older status
                    // file; unlink and recreate cleanly.
                    let _ = fs::remove_file(path);
                    open_file()?
                }
                Err(err) => return Err(err),
            };
            file.write_all(bytes)?;
            file.flush()?;
            drop(file);
            // Publish as world-readable (`0o644`) once fully flushed.
            // Ignore `EPERM`/`ENOSYS` on virtual filesystems that disallow chmod.
            if let Err(err) = fs::set_permissions(path, fs::Permissions::from_mode(0o644))
                && err.kind() != io::ErrorKind::PermissionDenied
                && err.kind() != io::ErrorKind::Unsupported
            {
                return Err(err);
            }
            Ok(())
        }

        #[cfg(not(unix))]
        {
            let mut file = File::create(path)?;
            file.write_all(bytes)?;
            file.flush()
        }
    }

    /// Reads an entire UTF-8 file, returning `None` if missing or unreadable.
    pub fn read_text(path: impl AsRef<Path>) -> Option<String> {
        fs::read_to_string(path).ok()
    }
}

/// Helpers for building standalone native Rust services and daemons (zero GUI).
pub mod service {
    use super::*;

    /// Cooperative shutdown flag for long-running background services.
    #[derive(Debug, Default)]
    pub struct StopFlag {
        stopped: AtomicBool,
    }

    impl StopFlag {
        /// Creates a new running flag.
        pub const fn new() -> Self {
            Self {
                stopped: AtomicBool::new(false),
            }
        }

        /// Requests the service loop to stop cleanly.
        pub fn request_stop(&self) {
            self.stopped.store(true, Ordering::SeqCst);
        }

        /// Returns `true` once [`StopFlag::request_stop`] has been called.
        pub fn is_stopped(&self) -> bool {
            self.stopped.load(Ordering::SeqCst)
        }
    }

    /// Writes a PID file using the atomic ready-file protocol.
    pub fn publish_pid(path: impl AsRef<Path>) -> io::Result<u32> {
        let pid = std::process::id();
        let body = format!("{pid}\n");
        fs_util::write_ready_file(path, body.as_bytes())?;
        Ok(pid)
    }

    /// Publishes a JSON status snapshot using the atomic ready-file protocol.
    pub fn publish_status(path: impl AsRef<Path>, json_body: &str) -> io::Result<()> {
        fs_util::write_ready_file(path, json_body.as_bytes())
    }

    /// Runs a periodic tick loop until `on_tick` returns `false`, `stop` is
    /// signaled, or `max_ticks` (when `Some`) is reached.
    pub fn run_loop<F>(interval_ms: u64, max_ticks: Option<u64>, stop: &StopFlag, mut on_tick: F)
    where
        F: FnMut(u64) -> bool,
    {
        let mut tick: u64 = 0;
        while !stop.is_stopped() {
            if let Some(limit) = max_ticks
                && tick >= limit
            {
                break;
            }
            if !on_tick(tick) {
                break;
            }
            tick = tick.saturating_add(1);
            if let Some(limit) = max_ticks
                && tick >= limit
            {
                break;
            }
            if !stop.is_stopped() {
                time::sleep_ms(interval_ms);
            }
        }
    }
}

/// Exports the standard C entry symbol (`ewok_rust_main`) required by
/// `libs/ewok-rust-abi/rust_main_entry.c` for standalone EwokOS & Linux musl
/// `staticlib` builds.
///
/// The target function must have signature `fn(&[String]) -> i32`.
#[macro_export]
macro_rules! entry {
    ($main_fn:path) => {
        /// Native C entry point called by `libs/ewok-rust-abi/rust_main_entry.c`.
        #[unsafe(no_mangle)]
        #[allow(unsafe_code)]
        pub unsafe extern "C" fn ewok_rust_main(
            argc: i32,
            argv: *const *const ::std::ffi::c_char,
        ) -> i32 {
            // SAFETY: guaranteed by `rust_main_entry.c`.
            unsafe {
                $crate::init_args_from_raw(argc, argv);
            }
            let f: fn(&[String]) -> i32 = $main_fn;
            f($crate::args())
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_file_writes_atomically_with_0644_mode() {
        let dir = std::env::temp_dir().join(format!("ewok_rt_test_{}", std::process::id()));
        let path = dir.join("status.json");
        fs_util::write_ready_file(&path, b"{\"ok\":true}\n").expect("write_ready_file");
        assert_eq!(
            fs_util::read_text(&path).as_deref(),
            Some("{\"ok\":true}\n")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o644);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn service_loop_respects_max_ticks_and_stop_flag() {
        let stop = service::StopFlag::new();
        let mut seen = Vec::new();
        service::run_loop(1, Some(3), &stop, |tick| {
            seen.push(tick);
            true
        });
        assert_eq!(seen, vec![0, 1, 2]);

        let mut stopped_early = 0;
        service::run_loop(1, Some(10), &stop, |tick| {
            stopped_early += 1;
            if tick == 1 {
                stop.request_stop();
            }
            true
        });
        assert_eq!(stopped_early, 2);
    }
}
