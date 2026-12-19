//! Installing, updating and removing the Forge apps without setup windows.
//!
//! Every Forge app ships an Inno Setup installer. ForgeDock runs it with the
//! switches in the catalogue (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART
//! /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS`) and:
//!
//! - on a first install, `/TASKS=` with exactly the options the user ticked
//!   (Inno's `/TASKS` replaces the setup's defaults; a subtask the user did
//!   not want under a parent they did want is also listed as
//!   `!parent\child`, so it stays off whatever the setup's flags say);
//! - on an update, no `/TASKS` at all, so the setup keeps the choices made at
//!   the first install (`UsePreviousTasks`, on by default in Inno);
//! - always `/LOG=<file>`, whose last lines are shown when the setup fails.
//!
//! It then waits for the setup's exit code and reads the uninstall entry
//! again to confirm the result.

use crate::catalog::{InstallOption, Silent};
use std::path::{Path, PathBuf};

/// The only switches a catalogue may ask for.
const ALLOWED: [&str; 7] = [
    "/VERYSILENT",
    "/SILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/CLOSEAPPLICATIONS",
    "/RESTARTAPPLICATIONS",
    "/NOCANCEL",
];

/// Switches for the Inno uninstaller without windows.
pub const UNINSTALL_ARGS: [&str; 3] = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];

/// True when every switch is one ForgeDock knows. A catalogue cannot slip
/// `/DIR=` or anything else into a setup's command line.
pub fn switches_ok(args: &str) -> bool {
    args.split_whitespace()
        .all(|a| ALLOWED.iter().any(|k| k.eq_ignore_ascii_case(a)))
}

/// The tasks the setup ticks by default (a subtask only with its parent).
pub fn default_tasks(options: &[InstallOption]) -> Vec<String> {
    let on: Vec<&str> = options
        .iter()
        .filter(|o| o.default)
        .map(|o| o.task.as_str())
        .collect();
    options
        .iter()
        .filter(|o| o.default && (o.parent.is_empty() || on.contains(&o.parent.as_str())))
        .map(|o| o.task.clone())
        .collect()
}

/// `/TASKS=` for exactly the ticked options. Unknown names are ignored, a
/// subtask counts only with its parent, and an unticked subtask of a ticked
/// parent is listed with `!`.
pub fn tasks_arg(options: &[InstallOption], selected: &[String]) -> String {
    let picked = |t: &str| selected.iter().any(|s| s.eq_ignore_ascii_case(t));
    let chosen = |o: &InstallOption| picked(&o.task) && (o.parent.is_empty() || picked(&o.parent));
    let mut parts = Vec::new();
    for o in options {
        if chosen(o) {
            parts.push(o.task.clone());
        } else if !o.parent.is_empty() && picked(&o.parent) {
            parts.push(format!("!{}", o.task));
        }
    }
    format!("/TASKS={}", parts.join(","))
}

fn base_args(silent: &Silent) -> Vec<String> {
    silent
        .args
        .split_whitespace()
        .filter(|a| ALLOWED.iter().any(|k| k.eq_ignore_ascii_case(a)))
        .map(str::to_string)
        .collect()
}

/// The command line of a quiet first install.
pub fn install_args(
    silent: &Silent,
    options: &[InstallOption],
    selected: &[String],
    log: &Path,
) -> Vec<String> {
    let mut args = base_args(silent);
    args.push(tasks_arg(options, selected));
    args.push(format!("/LOG={}", log.display()));
    args
}

/// The command line of a quiet update: no `/TASKS`, so the previous choices
/// stay.
pub fn update_args(silent: &Silent, log: &Path) -> Vec<String> {
    let mut args = base_args(silent);
    args.push(format!("/LOG={}", log.display()));
    args
}

pub fn uninstall_args(log: &Path) -> Vec<String> {
    let mut args: Vec<String> = UNINSTALL_ARGS.iter().map(|s| s.to_string()).collect();
    args.push(format!("/LOG={}", log.display()));
    args
}

/// Inno Setup's exit codes in plain words.
pub fn setup_exit_message(code: u32) -> String {
    match code {
        0 => "finished".into(),
        1 => "the setup could not start".into(),
        2 => "the setup was cancelled before it began (is the app still open?)".into(),
        3 => "the setup failed while preparing".into(),
        4 => "the setup failed while installing".into(),
        5 => "the setup was cancelled while installing".into(),
        6 => "the setup was stopped".into(),
        7 => "the setup could not continue (files in use, or a requirement not met)".into(),
        8 => "the setup needs Windows to restart first".into(),
        other => format!("the setup ended with code {other}"),
    }
}

/// The last `n` non-empty lines of a log file.
pub fn log_tail(path: &Path, n: usize) -> String {
    let Ok(bytes) = std::fs::read(path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Runs a setup or uninstaller and waits. `Ok(())` for exit code 0;
/// otherwise the reason, with the end of the log when there is one.
pub fn run(
    runner: &dyn crate::selfupdate::SetupRunner,
    exe: &Path,
    args: &[String],
    log: &Path,
) -> Result<(), String> {
    match runner.run_and_wait(exe, args) {
        Ok(0) => Ok(()),
        Ok(code) => {
            let tail = log_tail(log, 8);
            Err(if tail.is_empty() {
                format!("{} (exit code {code}).", setup_exit_message(code))
            } else {
                format!(
                    "{} (exit code {code}). The end of the log:\n{tail}",
                    setup_exit_message(code)
                )
            })
        }
        Err(e) => Err(e),
    }
}

/// [`run`] for a downloaded setup: it is opened so that nothing can change
/// it, its size and SHA-256 are checked again through that handle, and it
/// stays locked until the setup has ended. What was checked is what runs.
pub fn run_verified(
    runner: &dyn crate::selfupdate::SetupRunner,
    exe: &Path,
    asset: &crate::github::Asset,
    args: &[String],
    log: &Path,
) -> Result<(), String> {
    let _lock = crate::selfupdate::lock_checked(exe, asset.size, asset.sha256.as_deref())?;
    run(runner, exe, args, log)
}

/// A log file for one run.
pub fn log_path(dir: &Path, id: &str, what: &str) -> PathBuf {
    dir.join(format!("{id}-{what}-{}.log", crate::now_epoch()))
}

/// Why a quiet update cannot go ahead while the app is open, if so.
pub fn blocked_while_running(silent: &Silent, name: &str) -> Option<String> {
    let closes = silent.close_applications || silent.quits_app;
    (!closes || silent.app_mutex).then(|| {
        format!(
            "{name} is open and its setup cannot close it. Close {name}, then press Update again."
        )
    })
}

/// Exit codes of the other publishers' documented quiet installers that mean
/// success: 0, and 3010 for an MSI or a Windows Installer bundle (PowerToys)
/// that wants a restart later.
pub fn other_installer_ok(code: u32, msi: bool) -> Result<(), String> {
    match (code, msi) {
        (0, _) => Ok(()),
        (3010, _) => Ok(()),
        (1602, true) => Err("the installation was cancelled (exit code 1602)".into()),
        (1603, true) => Err("the installation failed (exit code 1603)".into()),
        (1618, true) => Err("another installation is in progress (exit code 1618)".into()),
        (1, false) => Err("the installer was cancelled (exit code 1)".into()),
        (2, false) => Err("the installer was stopped (exit code 2)".into()),
        (c, _) => Err(format!("the installer ended with code {c}")),
    }
}

/// Processes whose program is `exe` (to close-and-reopen an app around its
/// update).
pub fn running_from(exe: &Path) -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let want_name = exe
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if want_name.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    // SAFETY: the snapshot and process handles are closed below; buffers
    // outlive the calls that fill them.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut entry).is_ok();
        while more {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
            if name == want_name {
                if let Ok(h) = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                ) {
                    let mut buf = [0u16; 1024];
                    let mut size = buf.len() as u32;
                    if QueryFullProcessImageNameW(
                        h,
                        PROCESS_NAME_WIN32,
                        windows::core::PWSTR(buf.as_mut_ptr()),
                        &mut size,
                    )
                    .is_ok()
                    {
                        let path = PathBuf::from(String::from_utf16_lossy(&buf[..size as usize]));
                        if crate::selfupdate::same_dir(&path, exe) {
                            out.push(entry.th32ProcessID);
                        }
                    }
                    let _ = CloseHandle(h);
                }
            }
            more = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    fn opt(task: &str, default: bool, parent: &str) -> InstallOption {
        InstallOption {
            task: task.into(),
            label: task.into(),
            default,
            parent: parent.into(),
            ..Default::default()
        }
    }

    #[test]
    fn switches_are_checked() {
        assert!(switches_ok(
            "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS"
        ));
        assert!(switches_ok(""));
        assert!(!switches_ok("/VERYSILENT /DIR=C:\\evil"));
        assert!(!switches_ok("/VERYSILENT /TASKS=x"));
    }

    #[test]
    fn tasks_with_subtasks() {
        let opts = vec![
            opt("contextmenu", false, ""),
            opt("contextmenu\\email", false, "contextmenu"),
            opt("openwith", false, ""),
            opt("desktopicon", false, ""),
        ];
        assert_eq!(tasks_arg(&opts, &[]), "/TASKS=");
        assert_eq!(
            tasks_arg(&opts, &["contextmenu".into()]),
            "/TASKS=contextmenu,!contextmenu\\email"
        );
        assert_eq!(
            tasks_arg(&opts, &["contextmenu".into(), "contextmenu\\email".into()]),
            "/TASKS=contextmenu,contextmenu\\email"
        );
        // A subtask without its parent is dropped; unknown names too.
        assert_eq!(
            tasks_arg(
                &opts,
                &[
                    "contextmenu\\email".into(),
                    "evil".into(),
                    "desktopicon".into()
                ]
            ),
            "/TASKS=desktopicon"
        );
        let defaults = vec![
            opt("a", true, ""),
            opt("a\\b", true, "a"),
            opt("c", false, ""),
        ];
        assert_eq!(default_tasks(&defaults), vec!["a", "a\\b"]);
    }

    /// Golden command lines from the real catalogue (generated from the
    /// apps' .iss files).
    #[test]
    fn command_lines_for_the_real_apps() {
        let cat = Catalog::embedded();
        let app = |id: &str| cat.apps.iter().find(|a| a.id == id).unwrap().clone();
        let log = Path::new("C:\\L\\x.log");
        let line = |id: &str, ticked: Option<Vec<String>>| {
            let a = app(id);
            let silent = a.silent.clone().expect("silent info");
            let args = match ticked {
                Some(t) => install_args(&silent, &a.install_options, &t, log),
                None => update_args(&silent, log),
            };
            crate::selfupdate::join_args(&args)
        };
        let base =
            "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS";
        // SnapForge: start with Windows on, desktop icon off by default.
        let snap = app("snapforge");
        assert_eq!(default_tasks(&snap.install_options), vec!["startup"]);
        assert_eq!(
            line("snapforge", Some(default_tasks(&snap.install_options))),
            format!("{base} /TASKS=startup /LOG=C:\\L\\x.log")
        );
        assert_eq!(
            line("snapforge", Some(vec!["desktopicon".into()])),
            format!("{base} /TASKS=desktopicon /LOG=C:\\L\\x.log")
        );
        // ArchiveForge: everything off by default, a subtask under the menu.
        let arch = app("archiveforge");
        assert!(default_tasks(&arch.install_options).is_empty());
        assert_eq!(
            line("archiveforge", Some(vec![])),
            format!("{base} /TASKS= /LOG=C:\\L\\x.log")
        );
        assert_eq!(
            line(
                "archiveforge",
                Some(vec!["contextmenu".into(), "openwith".into()])
            ),
            format!("{base} /TASKS=contextmenu,!contextmenu\\email,openwith /LOG=C:\\L\\x.log")
        );
        // KeepForge: file association on, desktop icon off.
        assert_eq!(
            default_tasks(&app("keepforge").install_options),
            vec!["associate"]
        );
        // Updates never name tasks, so the first install's choices stay.
        for a in cat.apps.iter().filter(|a| a.available()) {
            let l = line(&a.id, None);
            assert_eq!(l, format!("{base} /LOG=C:\\L\\x.log"), "{}", a.id);
            assert!(a.silent.as_ref().unwrap().use_previous_tasks, "{}", a.id);
            assert!(!a.install_options.is_empty(), "{}", a.id);
        }
        // A log path with spaces is quoted as one argument.
        let spaced = update_args(&snap.silent.unwrap(), Path::new("C:\\My Logs\\s.log"));
        assert!(crate::selfupdate::join_args(&spaced).ends_with("\"/LOG=C:\\My Logs\\s.log\""));
        // Admin apps are known as such (Windows will ask for permission).
        assert_eq!(app("unforge").silent.unwrap().privileges, "admin");
        assert!(app("keepforge").silent.unwrap().app_mutex);
        assert!(!app("hourforge").silent.unwrap().close_applications);
    }

    #[test]
    fn exit_codes() {
        assert_eq!(setup_exit_message(0), "finished");
        assert!(setup_exit_message(2).contains("cancelled"));
        assert!(setup_exit_message(99).contains("99"));
        assert!(other_installer_ok(3010, true).is_ok());
        assert!(other_installer_ok(3010, false).is_ok());
        assert!(other_installer_ok(1, false).is_err());
        assert!(other_installer_ok(1603, true).is_err());
    }

    #[test]
    fn running_check_finds_this_test() {
        let me = std::env::current_exe().unwrap();
        assert!(running_from(&me).contains(&std::process::id()));
        assert!(running_from(Path::new("C:\\nowhere\\nothing-here.exe")).is_empty());
    }
}
