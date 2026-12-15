#![forbid(unsafe_code)]
//! SigmaOS-boot-performance-analyzer CLI — systemd-analyze frontend.
//!
//!   bpa blame              Per-unit boot times (slowest first)
//!   bpa summary            Firmware/kernel/userspace breakdown
//!   bpa critical-chain     Boot critical path
//!   bpa plot FILE          Generate SVG plot (delegates)
//!   bpa analyze            Summary + top-10 blame
//!
//! Env: SIGMAOS_SYSTEMD_ANALYZE.

use std::process::ExitCode;

use boot_performance_analyzer::systemd_analyze as sa;

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-boot-performance-analyzer: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: sigmaos-boot-performance-analyzer <command>\n\
         \n\
         commands:\n\
         \x20 blame\n\
         \x20 summary\n\
         \x20 critical-chain\n\
         \x20 plot FILE\n\
         \x20 analyze";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn fmt_dur(d: std::time::Duration) -> String {
    let ms = d.as_millis();
    if ms >= 1000 {
        format!("{:.3}s", ms as f64 / 1000.0)
    } else {
        format!("{ms}ms")
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        help();
    }
    match args[0].as_str() {
        "blame" => match sa::blame() {
            Ok(entries) => {
                for e in entries {
                    println!("{}\t{}", fmt_dur(e.duration), e.unit);
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "summary" => match sa::summary() {
            Ok(s) => {
                println!("total: {}", fmt_dur(s.total));
                if let Some(d) = s.firmware {
                    println!("firmware:  {}", fmt_dur(d));
                }
                if let Some(d) = s.loader {
                    println!("loader:    {}", fmt_dur(d));
                }
                if let Some(d) = s.kernel {
                    println!("kernel:    {}", fmt_dur(d));
                }
                if let Some(d) = s.initrd {
                    println!("initrd:    {}", fmt_dur(d));
                }
                if let Some(d) = s.userspace {
                    println!("userspace: {}", fmt_dur(d));
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "critical-chain" => match sa::critical_chain() {
            Ok(chain) => {
                for e in chain {
                    let at = e.active_at.map(fmt_dur).unwrap_or_else(|| "-".into());
                    let took = e.took.map(fmt_dur).unwrap_or_else(|| "-".into());
                    println!("{}\t@{}\t+{}", e.unit, at, took);
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "plot" => {
            let Some(file) = args.get(1) else { usage() };
            let st = std::process::Command::new(
                std::env::var("SIGMAOS_SYSTEMD_ANALYZE")
                    .unwrap_or_else(|_| "systemd-analyze".into()),
            )
            .args(["plot", file])
            .status();
            match st {
                Ok(s) if s.success() => ExitCode::SUCCESS,
                Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
                Err(e) => fail(format_args!("cannot run systemd-analyze: {e}")),
            }
        }
        "analyze" => {
            if !sa::available() {
                return fail("systemd-analyze not found");
            }
            match sa::summary() {
                Ok(s) => println!("total boot: {}", fmt_dur(s.total)),
                Err(e) => return fail(e),
            }
            match sa::blame() {
                Ok(entries) => {
                    println!("\nslowest units:");
                    for e in entries.iter().take(10) {
                        println!("  {} {}", fmt_dur(e.duration), e.unit);
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        _ => usage(),
    }
}
