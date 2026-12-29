//! Reforge Fast Commands (`rf`).
//!
//! Single lightweight native CLI replacing the slowest stock Windows and PowerShell commands
//! measured in `docs/FOUNDATION.md`.

mod args;
mod bench;
mod fs_ops;
mod sys_ops;

use std::io;
use std::process::ExitCode;

use args::{Command, HELP_TEXT, parse_args};

fn run() -> Result<ExitCode, String> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = parse_args(&raw_args)?;
    let mut stdout = io::stdout().lock();

    match cmd {
        Command::Help => {
            print!("{HELP_TEXT}");
            Ok(ExitCode::SUCCESS)
        }
        Command::Ps {
            filter,
            top,
            sort,
            json,
        } => {
            sys_ops::cmd_ps(filter.as_deref(), top, sort, json, &mut stdout)
                .map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Svc {
            filter,
            state,
            json,
        } => {
            sys_ops::cmd_svc(filter.as_deref(), state, json, &mut stdout)
                .map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Net { json } => {
            sys_ops::cmd_net(json, &mut stdout).map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Ls { path, all, sort } => {
            fs_ops::cmd_ls(&path, all, sort, &mut stdout).map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Cat { files } => {
            fs_ops::cmd_cat(&files, &mut stdout).map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Which { name } => {
            let found = fs_ops::cmd_which(&name, &mut stdout).map_err(|e| e.to_string())?;
            Ok(if found {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        Command::Find {
            pattern,
            path,
            all,
            limit,
        } => {
            fs_ops::cmd_find(&pattern, &path, all, limit, &mut stdout)
                .map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Grep {
            pattern,
            path,
            case_insensitive,
            all,
            limit,
        } => {
            fs_ops::cmd_grep(&pattern, &path, case_insensitive, all, limit, &mut stdout)
                .map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Du { path, top } => {
            fs_ops::cmd_du(&path, top, &mut stdout).map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Kill { target, dry_run } => {
            sys_ops::cmd_kill(&target, dry_run, &mut stdout).map_err(|e| e.to_string())?;
            Ok(ExitCode::SUCCESS)
        }
        Command::SelfTest => {
            drop(stdout);
            bench::run_selftest()?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Bench { scratch_dir } => {
            drop(stdout);
            bench::run_bench(&scratch_dir)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("rf: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_em_dash_in_rf_sources() {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut count = 0usize;
        for entry in std::fs::read_dir(&src_dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                let content = std::fs::read_to_string(&path).expect("read rs file");
                assert!(
                    !content.contains('\u{2014}'),
                    "em-dash found in {}",
                    path.display()
                );
                count += 1;
            }
        }
        assert!(count >= 5, "expected at least 5 source files, got {count}");
    }
}
