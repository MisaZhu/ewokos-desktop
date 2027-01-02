//! Zero-NSH native Rust background service & CLI demo (`appType: "rust"`).
//!
//! Demonstrates:
//! - command-line argument handling via `ewok_rt::args()`,
//! - atomic ready-file status publishing (`/tmp/rust-service-demo.json`),
//! - single-shot CLI mode (`--once`) and periodic heartbeat daemon mode (`--ticks N`).

use ewok_rt::service::{StopFlag, publish_pid, publish_status, run_loop};
use ewok_rt::{log, time};

/// Main service routine shared between native `staticlib` (`ewok_rust_main`)
/// and standard host `bin` (`main`).
pub fn run(args: &[String]) -> i32 {
    let mut status_path = "/tmp/rust-service-demo.json".to_string();
    let mut pid_path: Option<String> = None;
    let mut interval_ms: u64 = 1000;
    let mut max_ticks: Option<u64> = Some(1);

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--daemon" => {
                max_ticks = None;
            }
            "--once" => {
                max_ticks = Some(1);
            }
            "--ticks" if i + 1 < args.len() => {
                i += 1;
                if let Ok(n) = args[i].parse::<u64>() {
                    max_ticks = Some(n);
                }
            }
            "--interval-ms" if i + 1 < args.len() => {
                i += 1;
                if let Ok(ms) = args[i].parse::<u64>() {
                    interval_ms = ms.max(10);
                }
            }
            "--status" if i + 1 < args.len() => {
                i += 1;
                status_path = args[i].clone();
            }
            "--pid" if i + 1 < args.len() => {
                i += 1;
                pid_path = Some(args[i].clone());
            }
            "--help" | "-h" => {
                println!(
                    "rust-service-demo (native Rust, zero NSH)\n\
                     Usage: rust-service-demo [--once | --daemon | --ticks N] \
                     [--interval-ms MS] [--status PATH] [--pid PATH]"
                );
                return 0;
            }
            _ => {}
        }
        i += 1;
    }

    if let Some(ref p) = pid_path
        && let Err(e) = publish_pid(p)
    {
        log::error(&format!("failed to write pid file {p}: {e}"));
        return 1;
    }

    let pid = std::process::id();
    let stop = StopFlag::new();
    let mut failed = false;

    run_loop(interval_ms, max_ticks, &stop, |tick| {
        let uptime_ms = time::monotonic_ms();
        let json = format!(
            "{{\"appType\":\"rust\",\"service\":\"rust-service-demo\",\"pid\":{pid},\"tick\":{tick},\"uptimeMs\":{uptime_ms}}}\n"
        );
        if let Err(e) = publish_status(&status_path, &json) {
            log::error(&format!("publish_status failed ({status_path}): {e}"));
            failed = true;
            return false;
        }
        log::info(&format!(
            "rust-service-demo tick={tick} uptime_ms={uptime_ms} -> {status_path}"
        ));
        true
    });

    if failed { 1 } else { 0 }
}

ewok_rt::entry!(run);
