//! System inspection and process control commands: `ps`, `svc`, `net`, `kill`.
//!
//! Reuses `reforge-procs` (`NtQuerySystemInformation`, `EnumServicesStatusExW`,
//! `TerminateProcess`) and `reforge-win::quick_settings::query_network` (IP Helper).

#[cfg(any(windows, test))]
use std::cmp::Ordering;
#[cfg(any(windows, test))]
use std::io::BufWriter;
use std::io::{self, Write};

#[cfg(any(windows, test))]
use reforge_procs::{Process, ServiceEntry, ServiceStatus};

use crate::args::{PsSort, SvcStateFilter};

/// Escape a string for safe JSON output without external serde dependency.
#[cfg(any(windows, test))]
pub fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// Filter and sort a slice of processes according to `filter` and `sort`.
#[cfg(any(windows, test))]
pub fn filter_and_sort_processes(
    mut procs: Vec<Process>,
    filter: Option<&str>,
    sort: PsSort,
    top: Option<usize>,
) -> Vec<Process> {
    if let Some(f) = filter.map(str::trim).filter(|s| !s.is_empty()) {
        let f_lower = f.to_ascii_lowercase();
        let pid_query = f.parse::<u32>().ok();
        procs.retain(|p| {
            p.name.to_ascii_lowercase().contains(&f_lower)
                || pid_query.is_some_and(|pid| p.pid == pid)
        });
    }

    procs.sort_by(|a, b| match sort {
        PsSort::Mem => b
            .working_set_private
            .cmp(&a.working_set_private)
            .then_with(|| a.pid.cmp(&b.pid)),
        PsSort::Cpu => b
            .cpu_ticks
            .cmp(&a.cpu_ticks)
            .then_with(|| a.pid.cmp(&b.pid)),
        PsSort::Pid => a.pid.cmp(&b.pid),
        PsSort::Name => cmp_ci(&a.name, &b.name).then_with(|| a.pid.cmp(&b.pid)),
    });

    if let Some(n) = top {
        procs.truncate(n);
    }
    procs
}

/// Filter services by optional substring and running/stopped state.
#[cfg(any(windows, test))]
pub fn filter_services(
    mut svcs: Vec<ServiceEntry>,
    filter: Option<&str>,
    state: SvcStateFilter,
) -> Vec<ServiceEntry> {
    match state {
        SvcStateFilter::All => {}
        SvcStateFilter::Running => svcs.retain(|s| s.status == ServiceStatus::Running),
        SvcStateFilter::Stopped => svcs.retain(|s| s.status == ServiceStatus::Stopped),
    }
    if let Some(f) = filter.map(str::trim).filter(|s| !s.is_empty()) {
        let f_lower = f.to_ascii_lowercase();
        svcs.retain(|s| {
            s.name.to_ascii_lowercase().contains(&f_lower)
                || s.description.to_ascii_lowercase().contains(&f_lower)
                || s.group.to_ascii_lowercase().contains(&f_lower)
        });
    }
    svcs
}

#[cfg(any(windows, test))]
fn cmp_ci(a: &str, b: &str) -> Ordering {
    let mut ai = a.bytes().map(|c| c.to_ascii_lowercase());
    let mut bi = b.bytes().map(|c| c.to_ascii_lowercase());
    loop {
        match (ai.next(), bi.next()) {
            (Some(x), Some(y)) => match x.cmp(&y) {
                Ordering::Equal => continue,
                ord => return ord,
            },
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

/// Short ASCII status word for `rf svc` output.
#[cfg(any(windows, test))]
pub fn service_state_word(status: ServiceStatus) -> &'static str {
    match status {
        ServiceStatus::Running => "Running",
        ServiceStatus::Stopped => "Stopped",
        ServiceStatus::StartPending => "StartPending",
        ServiceStatus::StopPending => "StopPending",
        ServiceStatus::Paused => "Paused",
        ServiceStatus::Other => "Other",
    }
}

/// Format processes as a table or JSON array.
#[cfg(any(windows, test))]
pub fn write_processes(procs: &[Process], json: bool, out: &mut impl Write) -> io::Result<()> {
    let mut w = BufWriter::with_capacity(64 * 1024, out);
    if json {
        writeln!(w, "[")?;
        for (i, p) in procs.iter().enumerate() {
            let mem_mb = p.working_set_private as f64 / (1024.0 * 1024.0);
            let comma = if i + 1 < procs.len() { "," } else { "" };
            writeln!(
                w,
                "  {{\"pid\":{},\"mem_mb\":{:.1},\"threads\":{},\"cpu_ms\":{},\"name\":\"{}\"}}{comma}",
                p.pid,
                mem_mb,
                p.threads,
                p.cpu_ticks / 10_000,
                json_escape(&p.name),
            )?;
        }
        writeln!(w, "]")?;
    } else {
        writeln!(w, "{:>7}  {:>9}  {:>7}  NAME", "PID", "MEM (MB)", "THREADS")?;
        for p in procs {
            let mem_mb = p.working_set_private as f64 / (1024.0 * 1024.0);
            writeln!(
                w,
                "{:>7}  {:>9.1}  {:>7}  {}",
                p.pid, mem_mb, p.threads, p.name
            )?;
        }
    }
    w.flush()
}

/// Format services as a table or JSON array.
#[cfg(any(windows, test))]
pub fn write_services(svcs: &[ServiceEntry], json: bool, out: &mut impl Write) -> io::Result<()> {
    let mut w = BufWriter::with_capacity(64 * 1024, out);
    if json {
        writeln!(w, "[")?;
        for (i, s) in svcs.iter().enumerate() {
            let pid_str = s.pid.map_or_else(|| "null".to_string(), |p| p.to_string());
            let comma = if i + 1 < svcs.len() { "," } else { "" };
            writeln!(
                w,
                "  {{\"state\":\"{}\",\"pid\":{pid_str},\"name\":\"{}\",\"display_name\":\"{}\",\"group\":\"{}\"}}{comma}",
                service_state_word(s.status),
                json_escape(&s.name),
                json_escape(&s.description),
                json_escape(&s.group),
            )?;
        }
        writeln!(w, "]")?;
    } else {
        writeln!(
            w,
            "{:<12}  {:>7}  {:<28}  {:<24}  GROUP",
            "STATE", "PID", "NAME", "DISPLAY NAME"
        )?;
        for s in svcs {
            let pid_str = s.pid.map_or_else(|| "-".to_string(), |p| p.to_string());
            writeln!(
                w,
                "{:<12}  {:>7}  {:<28}  {:<24}  {}",
                service_state_word(s.status),
                pid_str,
                s.name,
                s.description,
                s.group
            )?;
        }
    }
    w.flush()
}

/// Match processes by numeric PID or case-insensitive name (with or without `.exe`).
#[cfg(any(windows, test))]
pub fn match_kill_targets(procs: &[Process], target: &str) -> Vec<Process> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(pid) = trimmed.parse::<u32>() {
        return procs.iter().filter(|p| p.pid == pid).cloned().collect();
    }
    let lower = trimmed.to_ascii_lowercase();
    let with_exe = if lower.ends_with(".exe") {
        lower.clone()
    } else {
        format!("{lower}.exe")
    };
    procs
        .iter()
        .filter(|p| {
            let n = p.name.to_ascii_lowercase();
            n == lower || n == with_exe
        })
        .cloned()
        .collect()
}

#[cfg(windows)]
pub fn cmd_ps(
    filter: Option<&str>,
    top: Option<usize>,
    sort: PsSort,
    json: bool,
    out: &mut impl Write,
) -> io::Result<usize> {
    let mut buf = Vec::new();
    let snap = reforge_procs::snapshot(&mut buf)?;
    let rows = filter_and_sort_processes(snap.processes, filter, sort, top);
    write_processes(&rows, json, out)?;
    Ok(rows.len())
}

#[cfg(not(windows))]
pub fn cmd_ps(
    _filter: Option<&str>,
    _top: Option<usize>,
    _sort: PsSort,
    _json: bool,
    _out: &mut impl Write,
) -> io::Result<usize> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "rf ps is only supported on Windows",
    ))
}

#[cfg(windows)]
pub fn cmd_svc(
    filter: Option<&str>,
    state: SvcStateFilter,
    json: bool,
    out: &mut impl Write,
) -> io::Result<usize> {
    let svcs = reforge_procs::list_services()?;
    let rows = filter_services(svcs, filter, state);
    write_services(&rows, json, out)?;
    Ok(rows.len())
}

#[cfg(not(windows))]
pub fn cmd_svc(
    _filter: Option<&str>,
    _state: SvcStateFilter,
    _json: bool,
    _out: &mut impl Write,
) -> io::Result<usize> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "rf svc is only supported on Windows",
    ))
}

#[cfg(windows)]
pub fn cmd_net(json: bool, out: &mut impl Write) -> io::Result<usize> {
    let snap = reforge_win::quick_settings::query_network();
    let mut w = BufWriter::new(out);
    if json {
        writeln!(w, "[")?;
        for (i, a) in snap.adapters.iter().enumerate() {
            let status = if a.connected { "Up" } else { "Down" };
            let comma = if i + 1 < snap.adapters.len() { "," } else { "" };
            writeln!(
                w,
                "  {{\"name\":\"{}\",\"status\":\"{status}\",\"speed_mbps\":{},\"ipv4\":\"{}\",\"description\":\"{}\"}}{comma}",
                json_escape(&a.name),
                a.link_mbps,
                json_escape(&a.ipv4),
                json_escape(&a.description),
            )?;
        }
        writeln!(w, "]")?;
    } else {
        writeln!(
            w,
            "{:<18}  {:<6}  {:>11}  {:<15}  DESCRIPTION",
            "NAME", "STATUS", "SPEED", "IPV4"
        )?;
        for a in &snap.adapters {
            let status = if a.connected { "Up" } else { "Down" };
            let speed = if a.link_mbps >= 1_000 {
                format!("{:.1} Gbps", a.link_mbps as f64 / 1_000.0)
            } else if a.link_mbps > 0 {
                format!("{} Mbps", a.link_mbps)
            } else {
                "-".to_string()
            };
            let ip = if a.ipv4.is_empty() { "-" } else { &a.ipv4 };
            writeln!(
                w,
                "{:<18}  {:<6}  {:>11}  {:<15}  {}",
                a.name, status, speed, ip, a.description
            )?;
        }
    }
    w.flush()?;
    Ok(snap.adapters.len())
}

#[cfg(not(windows))]
pub fn cmd_net(_json: bool, _out: &mut impl Write) -> io::Result<usize> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "rf net is only supported on Windows",
    ))
}

#[cfg(windows)]
pub fn cmd_kill(target: &str, dry_run: bool, out: &mut impl Write) -> io::Result<usize> {
    let mut buf = Vec::new();
    let snap = reforge_procs::snapshot(&mut buf)?;
    let matches = match_kill_targets(&snap.processes, target);
    if matches.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no process matching '{target}'"),
        ));
    }

    let self_pid = std::process::id();
    let mut w = BufWriter::new(out);
    let mut count = 0usize;
    for p in matches {
        if dry_run {
            writeln!(w, "[dry-run] would kill PID {} ({})", p.pid, p.name)?;
            count += 1;
            continue;
        }
        if p.pid == 0 || p.pid == 4 || p.pid == self_pid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("refusing to terminate protected PID {} ({})", p.pid, p.name),
            ));
        }
        reforge_procs::terminate_process(p.pid)?;
        writeln!(w, "killed PID {} ({})", p.pid, p.name)?;
        count += 1;
    }
    w.flush()?;
    Ok(count)
}

#[cfg(not(windows))]
pub fn cmd_kill(_target: &str, _dry_run: bool, _out: &mut impl Write) -> io::Result<usize> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "rf kill is only supported on Windows",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, name: &str, mem_mb: u64, cpu_ticks: u64) -> Process {
        Process {
            pid,
            parent_pid: 0,
            name: name.to_string(),
            threads: 4,
            handles: 20,
            session: 1,
            cpu_ticks,
            working_set: mem_mb * 1024 * 1024,
            working_set_private: mem_mb * 1024 * 1024,
            private_bytes: mem_mb * 1024 * 1024,
            created: 1,
            io_read_bytes: 0,
            io_write_bytes: 0,
            suspended: false,
        }
    }

    #[test]
    fn process_filter_sort_and_format() {
        let list = vec![
            proc(10, "beta.exe", 50, 300),
            proc(2, "Alpha.exe", 200, 100),
            proc(30, "alpha_helper.exe", 100, 500),
        ];
        let by_mem = filter_and_sort_processes(list.clone(), None, PsSort::Mem, Some(2));
        assert_eq!(by_mem.len(), 2);
        assert_eq!(by_mem[0].pid, 2);
        assert_eq!(by_mem[1].pid, 30);

        let by_filter = filter_and_sort_processes(list.clone(), Some("alpha"), PsSort::Name, None);
        assert_eq!(by_filter.len(), 2);
        assert_eq!(by_filter[0].name, "Alpha.exe");

        let by_cpu = filter_and_sort_processes(list, None, PsSort::Cpu, None);
        assert_eq!(by_cpu[0].pid, 30);

        let mut table = Vec::new();
        write_processes(&by_mem, false, &mut table).unwrap();
        let text = String::from_utf8(table).unwrap();
        assert!(text.contains("PID"));
        assert!(text.contains("Alpha.exe"));

        let mut js = Vec::new();
        write_processes(&by_mem, true, &mut js).unwrap();
        let jtext = String::from_utf8(js).unwrap();
        assert!(jtext.contains("\"name\":\"Alpha.exe\""));
    }

    #[test]
    fn service_filter_and_format() {
        let svcs = vec![
            ServiceEntry {
                name: "Dhcp".into(),
                pid: Some(1234),
                description: "DHCP Client".into(),
                status: ServiceStatus::Running,
                group: "LocalServiceNetworkRestricted".into(),
            },
            ServiceEntry {
                name: "Spooler".into(),
                pid: None,
                description: "Print Spooler".into(),
                status: ServiceStatus::Stopped,
                group: String::new(),
            },
        ];

        let running = filter_services(svcs.clone(), None, SvcStateFilter::Running);
        assert_eq!(running.len(), 1);
        assert_eq!(running[0].name, "Dhcp");

        let stopped = filter_services(svcs, Some("print"), SvcStateFilter::Stopped);
        assert_eq!(stopped.len(), 1);
        assert_eq!(stopped[0].name, "Spooler");

        let mut js = Vec::new();
        write_services(&running, true, &mut js).unwrap();
        let jtext = String::from_utf8(js).unwrap();
        assert!(jtext.contains("\"state\":\"Running\""));
        assert!(jtext.contains("\"pid\":1234"));
    }

    #[test]
    fn kill_target_matching_and_json_escape() {
        let list = vec![proc(100, "notepad.exe", 10, 0), proc(200, "cmd.exe", 5, 0)];
        assert_eq!(match_kill_targets(&list, "100").len(), 1);
        assert_eq!(match_kill_targets(&list, "NOTEPAD").len(), 1);
        assert_eq!(match_kill_targets(&list, "notepad.exe").len(), 1);
        assert!(match_kill_targets(&list, "missing").is_empty());
        assert_eq!(json_escape("a\"b\\c\n"), "a\\\"b\\\\c\\n");
    }
}
