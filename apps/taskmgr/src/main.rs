#![cfg_attr(all(windows, feature = "gui"), windows_subsystem = "windows")]
//! Reforge Task Manager.
//!
//! Supported flags on Windows:
//! - `--bench`: benchmarks `NtQuerySystemInformation` vs ToolHelp process enumeration.
//! - `--selftest`: runs the hidden-desktop verification suite.
//! - `--render <out.png> [--tab processes|details|performance|apphistory|startup|users|services]`: renders one frame to PNG.
//! - `--send <payload>`: forwards a single-instance payload to a running window.
//! - `--settings <path>`: overrides the `taskmgr.json` settings path.

use std::process::ExitCode;

#[cfg(windows)]
mod classic;
#[cfg(windows)]
mod sys_ext;
#[cfg(windows)]
mod window;

#[allow(dead_code)]
mod icons;
#[allow(dead_code)]
mod state;
#[allow(dead_code)]
mod theme;

#[cfg(windows)]
fn bench() -> Result<(), String> {
    use std::time::{Duration, Instant};

    let mut buffer = Vec::new();
    let first = reforge_procs::snapshot(&mut buffer).map_err(|e| e.to_string())?;
    println!(
        "processes: {}  threads: {}  handles: {}",
        first.processes.len(),
        first
            .processes
            .iter()
            .map(|p| p.threads as u64)
            .sum::<u64>(),
        first
            .processes
            .iter()
            .map(|p| p.handles as u64)
            .sum::<u64>()
    );
    println!(
        "sum of working sets: {} bytes, sum of private bytes: {} bytes",
        first.processes.iter().map(|p| p.working_set).sum::<u64>(),
        first.processes.iter().map(|p| p.private_bytes).sum::<u64>()
    );

    let stats = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        (
            v[v.len() / 2],
            v[(v.len() as f64 * 0.95) as usize],
            v[v.len() - 1],
        )
    };
    let runs = 300;
    let mut nt = Vec::new();
    for _ in 0..runs {
        let t = Instant::now();
        let s = reforge_procs::snapshot(&mut buffer).map_err(|e| e.to_string())?;
        std::hint::black_box(&s);
        nt.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let mut th = Vec::new();
    for _ in 0..runs {
        let t = Instant::now();
        let n = reforge_procs::snapshot_toolhelp().map_err(|e| e.to_string())?;
        std::hint::black_box(n);
        th.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (a, b, c) = stats(nt);
    println!(
        "single call reader  (NtQuerySystemInformation), {runs} runs: median {a:.3} ms, p95 {b:.3} ms, max {c:.3} ms"
    );
    let (a, b, c) = stats(th);
    println!(
        "ToolHelp snapshot (names and parent only),       {runs} runs: median {a:.3} ms, p95 {b:.3} ms, max {c:.3} ms"
    );

    // One second apart: busiest processes by CPU.
    let s1 = reforge_procs::snapshot(&mut buffer).map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_secs(1));
    let s2 = reforge_procs::snapshot(&mut buffer).map_err(|e| e.to_string())?;
    let cpu = reforge_procs::cpu_percent(&s1, &s2);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
    let mut top: Vec<_> = s2
        .processes
        .iter()
        .filter_map(|p| cpu.get(&p.pid).map(|c| (p, *c)))
        .collect();
    top.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    println!("busiest over 1 s ({cores} logical cores, percent of the whole machine):");
    for (p, c) in top.iter().take(6) {
        println!(
            "  {:6} {:28} {:5.1} %  working set {:8.1} MB",
            p.pid,
            p.name,
            c / cores,
            p.working_set as f64 / 1048576.0
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|a| a == "--bench") {
            return match bench() {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::from(1)
                }
            };
        }
        return match window::run(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::from(1)
            }
        };
    }

    #[cfg(not(windows))]
    {
        eprintln!(
            "{}: interactive UI runs on Windows only",
            reforge_core::Component::TaskManager
        );
        ExitCode::from(2)
    }
}
