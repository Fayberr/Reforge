//! Self-test suite (`rf --selftest`) and head-to-head Windows benchmark (`rf bench <dir>`).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::args::{LsSort, PsSort, SvcStateFilter};
use crate::fs_ops;
use crate::sys_ops;

const BENCH_RUNS: usize = 5;
const CAT_BENCH_BYTES: usize = 10 * 1024 * 1024;

fn make_temp_dir(tag: &str) -> io::Result<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("reforge-rf-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn check(name: &str, f: impl FnOnce() -> Result<String, String>) -> bool {
    let t0 = Instant::now();
    match f() {
        Ok(detail) => {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("  [PASS] {name:<20} ({ms:6.2} ms)  {detail}");
            true
        }
        Err(err) => {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("  [FAIL] {name:<20} ({ms:6.2} ms)  {err}");
            false
        }
    }
}

/// Non-destructive self-test verifying all portable and live read-only Windows commands.
pub fn run_selftest() -> Result<(), String> {
    println!("=== rf --selftest ===");
    let scratch = make_temp_dir("selftest").map_err(|e| format!("temp dir failed: {e}"))?;
    let sub = scratch.join("sub");
    fs::create_dir_all(&sub).map_err(|e| e.to_string())?;
    let file_a = scratch.join("hello.txt");
    let file_b = sub.join("needle_doc.txt");
    let file_bin = sub.join("blob.bin");
    fs::write(&file_a, b"alpha line\nbeta target\n").map_err(|e| e.to_string())?;
    fs::write(&file_b, b"gamma Needle delta\n").map_err(|e| e.to_string())?;
    fs::write(&file_bin, b"\x00\x01Needle\x00\x02").map_err(|e| e.to_string())?;

    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut run = |ok: bool| {
        if ok {
            passed += 1;
        } else {
            failed += 1;
        }
    };

    run(check("ls", || {
        let mut out = Vec::new();
        let count =
            fs_ops::cmd_ls(&scratch, true, LsSort::Name, &mut out).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out);
        if count < 2 || !text.contains("sub/") || !text.contains("hello.txt") {
            return Err(format!("unexpected ls output: {text:?}"));
        }
        Ok(format!("{count} entries"))
    }));

    run(check("cat", || {
        let mut out = Vec::new();
        let bytes =
            fs_ops::cmd_cat(std::slice::from_ref(&file_a), &mut out).map_err(|e| e.to_string())?;
        if bytes != 23 || out != b"alpha line\nbeta target\n" {
            return Err(format!("unexpected cat bytes={bytes}"));
        }
        Ok(format!("{bytes} bytes"))
    }));

    run(check("which", || {
        let target = if cfg!(windows) { "cmd" } else { "sh" };
        let mut out = Vec::new();
        let found = fs_ops::cmd_which(target, &mut out).map_err(|e| e.to_string())?;
        let path = String::from_utf8_lossy(&out).trim().to_string();
        if !found || path.is_empty() {
            return Err(format!("could not resolve '{target}'"));
        }
        Ok(path)
    }));

    run(check("find", || {
        let mut out = Vec::new();
        let count = fs_ops::cmd_find("needle_", &scratch, false, 50, &mut out)
            .map_err(|e| e.to_string())?;
        if count != 1 {
            return Err(format!("expected 1 hit, got {count}"));
        }
        Ok("1 hit".to_string())
    }));

    run(check("grep", || {
        let mut out = Vec::new();
        let count = fs_ops::cmd_grep("needle", &scratch, true, false, 50, &mut out)
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out);
        if count != 1 || !text.contains("gamma Needle delta") {
            return Err(format!(
                "expected 1 text hit (binary skipped), got {count}: {text:?}"
            ));
        }
        Ok("1 hit (binary skipped)".to_string())
    }));

    run(check("du", || {
        let mut out = Vec::new();
        let total = fs_ops::cmd_du(&scratch, 5, &mut out).map_err(|e| e.to_string())?;
        if total < 40 {
            return Err(format!("unexpected total size {total}"));
        }
        Ok(format!("{total} bytes total"))
    }));

    #[cfg(windows)]
    {
        run(check("ps", || {
            let mut out = Vec::new();
            let count = sys_ops::cmd_ps(None, Some(5), PsSort::Mem, false, &mut out)
                .map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&out);
            if count == 0 || !text.contains("PID") {
                return Err("empty ps output".to_string());
            }
            Ok(format!("top {count} shown"))
        }));

        run(check("svc", || {
            let mut out = Vec::new();
            let count = sys_ops::cmd_svc(None, SvcStateFilter::All, false, &mut out)
                .map_err(|e| e.to_string())?;
            if count < 10 {
                return Err(format!("expected >= 10 services, got {count}"));
            }
            Ok(format!("{count} services"))
        }));

        run(check("net", || {
            let mut out = Vec::new();
            let count = sys_ops::cmd_net(false, &mut out).map_err(|e| e.to_string())?;
            if count == 0 {
                return Err("no network adapters returned".to_string());
            }
            Ok(format!("{count} adapters"))
        }));

        run(check("kill --dry-run", || {
            let my_pid = std::process::id().to_string();
            let mut out = Vec::new();
            let count = sys_ops::cmd_kill(&my_pid, true, &mut out).map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&out);
            if count != 1 || !text.contains("[dry-run]") {
                return Err(format!("unexpected kill dry-run output: {text:?}"));
            }
            Ok(format!("matched self PID {my_pid}"))
        }));
    }

    let _ = fs::remove_dir_all(&scratch);
    println!("=== selftest summary: {passed} passed, {failed} failed ===");
    if failed > 0 {
        Err(format!("{failed} selftest check(s) failed"))
    } else {
        Ok(())
    }
}

fn median_ms(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn create_cat_fixture(scratch_dir: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(scratch_dir)?;
    let path = scratch_dir.join("cat-10mb.txt");
    let line = b"0123456789abcdef reforge fast native cat benchmark line payload\n";
    let mut f = io::BufWriter::with_capacity(256 * 1024, File::create(&path)?);
    let mut written = 0usize;
    while written < CAT_BENCH_BYTES {
        let take = (CAT_BENCH_BYTES - written).min(line.len());
        f.write_all(&line[..take])?;
        written += take;
    }
    f.flush()?;
    Ok(path)
}

fn bench_in_process(name: &str, mut f: impl FnMut() -> io::Result<()>) -> Result<f64, String> {
    // 1 warmup run for warm cache.
    f().map_err(|e| format!("{name} warmup failed: {e}"))?;
    let mut samples = Vec::with_capacity(BENCH_RUNS);
    for run in 0..BENCH_RUNS {
        let t0 = Instant::now();
        f().map_err(|e| format!("{name} run {run} failed: {e}"))?;
        samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(median_ms(&mut samples))
}

fn bench_command(name: &str, prog: &str, args: &[&str]) -> Result<f64, String> {
    let run_once = || -> io::Result<f64> {
        let t0 = Instant::now();
        let status = Command::new(prog)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if !status.success() {
            return Err(io::Error::other(format!(
                "{name} exited with status {status}"
            )));
        }
        Ok(ms)
    };

    // 1 warmup run for warm cache.
    let _ = run_once().map_err(|e| format!("{name} warmup failed: {e}"))?;
    let mut samples = Vec::with_capacity(BENCH_RUNS);
    for _ in 0..BENCH_RUNS {
        samples.push(run_once().map_err(|e| format!("{name} failed: {e}"))?);
    }
    Ok(median_ms(&mut samples))
}

/// Head-to-head benchmark comparing `rf` (in-process engine and full spawn) against stock
/// Windows / PowerShell commands (median of 5 warm runs, stdout redirected to null).
pub fn run_bench(scratch_dir: &Path) -> Result<(), String> {
    let self_exe = std::env::current_exe()
        .map_err(|e| format!("current_exe failed: {e}"))?
        .to_string_lossy()
        .into_owned();
    let cat_file = create_cat_fixture(scratch_dir)
        .map_err(|e| format!("create cat benchmark file failed: {e}"))?;
    let cat_file_str = cat_file.to_string_lossy().into_owned();

    let system32 = Path::new(r"C:\Windows\System32");
    let ps_ls = format!("Get-ChildItem '{}'", system32.display());
    let ps_cat = format!("Get-Content '{cat_file_str}'");

    println!("=== rf bench (n={BENCH_RUNS}, warm cache, stdout->null) ===");
    println!("self_exe: {self_exe}");
    println!("cat_file: {cat_file_str} ({CAT_BENCH_BYTES} bytes)");
    println!();

    struct Row {
        label: &'static str,
        rf_engine_ms: f64,
        rf_proc_ms: f64,
        stock_label: &'static str,
        stock_ms: f64,
    }

    let mut rows = Vec::new();

    // 1. ps vs tasklist.exe
    let rf_eng = bench_in_process("engine ps", || {
        let mut sink = io::sink();
        sys_ops::cmd_ps(None, None, PsSort::Mem, false, &mut sink).map(|_| ())
    })?;
    let rf_proc = bench_command("rf ps", &self_exe, &["ps"])?;
    let stock = bench_command("tasklist.exe", "tasklist.exe", &[])?;
    rows.push(Row {
        label: "ps",
        rf_engine_ms: rf_eng,
        rf_proc_ms: rf_proc,
        stock_label: "tasklist.exe",
        stock_ms: stock,
    });

    // 2. svc vs powershell Get-Service
    let rf_eng = bench_in_process("engine svc", || {
        let mut sink = io::sink();
        sys_ops::cmd_svc(None, SvcStateFilter::All, false, &mut sink).map(|_| ())
    })?;
    let rf_proc = bench_command("rf svc", &self_exe, &["svc"])?;
    let stock = bench_command(
        "ps Get-Service",
        "powershell",
        &["-NoProfile", "-Command", "Get-Service"],
    )?;
    rows.push(Row {
        label: "svc",
        rf_engine_ms: rf_eng,
        rf_proc_ms: rf_proc,
        stock_label: "powershell Get-Service",
        stock_ms: stock,
    });

    // 3. net vs powershell Get-NetAdapter
    let rf_eng = bench_in_process("engine net", || {
        let mut sink = io::sink();
        sys_ops::cmd_net(false, &mut sink).map(|_| ())
    })?;
    let rf_proc = bench_command("rf net", &self_exe, &["net"])?;
    let stock = bench_command(
        "ps Get-NetAdapter",
        "powershell",
        &["-NoProfile", "-Command", "Get-NetAdapter"],
    )?;
    rows.push(Row {
        label: "net",
        rf_engine_ms: rf_eng,
        rf_proc_ms: rf_proc,
        stock_label: "powershell Get-NetAdapter",
        stock_ms: stock,
    });

    // 4. ls C:\Windows\System32 vs powershell Get-ChildItem C:\Windows\System32
    let rf_eng = bench_in_process("engine ls", || {
        let mut sink = io::sink();
        fs_ops::cmd_ls(system32, false, LsSort::Name, &mut sink).map(|_| ())
    })?;
    let rf_proc = bench_command("rf ls", &self_exe, &["ls", r"C:\Windows\System32"])?;
    let stock = bench_command(
        "ps Get-ChildItem",
        "powershell",
        &["-NoProfile", "-Command", &ps_ls],
    )?;
    rows.push(Row {
        label: "ls System32",
        rf_engine_ms: rf_eng,
        rf_proc_ms: rf_proc,
        stock_label: "powershell Get-ChildItem",
        stock_ms: stock,
    });

    // 5. cat 10MB vs powershell Get-Content 10MB
    let rf_eng = bench_in_process("engine cat", || {
        let mut sink = io::sink();
        fs_ops::cmd_cat(std::slice::from_ref(&cat_file), &mut sink).map(|_| ())
    })?;
    let rf_proc = bench_command("rf cat", &self_exe, &["cat", &cat_file_str])?;
    let stock = bench_command(
        "ps Get-Content 10MB",
        "powershell",
        &["-NoProfile", "-Command", &ps_cat],
    )?;
    rows.push(Row {
        label: "cat 10MB",
        rf_engine_ms: rf_eng,
        rf_proc_ms: rf_proc,
        stock_label: "powershell Get-Content",
        stock_ms: stock,
    });

    // 6. which cmd vs where.exe cmd
    let rf_eng = bench_in_process("engine which", || {
        let mut sink = io::sink();
        fs_ops::cmd_which("cmd", &mut sink).map(|_| ())
    })?;
    let rf_proc = bench_command("rf which", &self_exe, &["which", "cmd"])?;
    let stock = bench_command("where.exe cmd", "where.exe", &["cmd"])?;
    rows.push(Row {
        label: "which cmd",
        rf_engine_ms: rf_eng,
        rf_proc_ms: rf_proc,
        stock_label: "where.exe cmd",
        stock_ms: stock,
    });

    println!(
        "| {:<12} | {:>12} | {:>12} | {:<25} | {:>10} | {:>10} |",
        "Command", "rf engine ms", "rf proc ms", "Stock command", "Stock ms", "Speedup"
    );
    println!(
        "| {:-<12} | {:-<12} | {:-<12} | {:-<25} | {:-<10} | {:-<10} |",
        "", "", "", "", "", ""
    );
    for r in &rows {
        let speedup = r.stock_ms / r.rf_proc_ms.max(0.01);
        println!(
            "| {:<12} | {:>12.2} | {:>12.2} | {:<25} | {:>10.2} | {:>9.1}x |",
            r.label, r.rf_engine_ms, r.rf_proc_ms, r.stock_label, r.stock_ms, speedup
        );
    }

    let _ = fs::remove_file(&cat_file);
    Ok(())
}
