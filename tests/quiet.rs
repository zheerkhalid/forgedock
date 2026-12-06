//! Quiet installs with a fake installer runner: nothing is installed or run.

use forgedock::catalog::Catalog;
use forgedock::quiet;
use forgedock::selfupdate::SetupRunner;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

struct Fake {
    code: Result<u32, String>,
    log_lines: &'static str,
    ran: Mutex<Vec<(PathBuf, Vec<String>)>>,
}

impl SetupRunner for Fake {
    fn run_and_wait(&self, exe: &Path, args: &[String]) -> Result<u32, String> {
        self.ran
            .lock()
            .unwrap()
            .push((exe.to_path_buf(), args.to_vec()));
        // The setup writes its log where /LOG= says.
        if let Some(log) = args.iter().find_map(|a| a.strip_prefix("/LOG=")) {
            std::fs::write(log, self.log_lines).unwrap();
        }
        self.code.clone()
    }
}

fn fake(code: Result<u32, String>) -> Fake {
    Fake {
        code,
        log_lines: "Log opened.\nCommand line: x\nWindows 11\nUser: me\nDest dir: x\nTasks: startup\nSetup version: Inno Setup 6\n\nInstalling files.\nError: file in use: C:\\x\\SnapForge.exe\nRolling back changes.\nLog closed.\n",
        ran: Mutex::new(Vec::new()),
    }
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("forgedock-quiet-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn install_runs_the_setup_with_tasks_and_succeeds_on_zero() {
    let cat = Catalog::embedded();
    let snap = cat.apps.iter().find(|a| a.id == "snapforge").unwrap();
    let dir = tmp("ok");
    let log = quiet::log_path(&dir, "snapforge", "install");
    let args = quiet::install_args(
        snap.silent.as_ref().unwrap(),
        &snap.install_options,
        &["desktopicon".to_string()],
        &log,
    );
    let f = fake(Ok(0));
    let setup = dir.join("SnapForge-Setup.exe");
    assert_eq!(quiet::run(&f, &setup, &args, &log), Ok(()));
    let (ran, got) = f.ran.lock().unwrap()[0].clone();
    assert_eq!(ran, setup);
    assert!(got.contains(&"/VERYSILENT".to_string()));
    assert!(got.contains(&"/TASKS=desktopicon".to_string()), "{got:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failures_are_explained_with_the_end_of_the_log() {
    let cat = Catalog::embedded();
    let snap = cat.apps.iter().find(|a| a.id == "snapforge").unwrap();
    let dir = tmp("fail");
    let log = quiet::log_path(&dir, "snapforge", "update");
    let args = quiet::update_args(snap.silent.as_ref().unwrap(), &log);
    assert!(
        !args.iter().any(|a| a.starts_with("/TASKS")),
        "updates keep the old tasks"
    );
    for (code, words) in [
        (2, "cancelled"),
        (4, "while installing"),
        (7, "could not continue"),
        (5, "cancelled"),
    ] {
        let err = quiet::run(
            &fake(Ok(code)),
            &dir.join("SnapForge-Setup.exe"),
            &args,
            &log,
        )
        .unwrap_err();
        assert!(err.contains(words), "{code}: {err}");
        assert!(err.contains(&format!("exit code {code}")), "{err}");
        assert!(
            err.contains("Error: file in use"),
            "the log tail is shown: {err}"
        );
        assert!(
            !err.contains("Log opened."),
            "only the end of the log: {err}"
        );
    }
    // Windows refused to start it (for example, permission was declined).
    let err = quiet::run(
        &fake(Err(
            "the setup could not be started (The operation was canceled by the user.)".into(),
        )),
        &dir.join("SnapForge-Setup.exe"),
        &args,
        &log,
    )
    .unwrap_err();
    assert!(err.contains("canceled by the user"));
    let _ = std::fs::remove_dir_all(&dir);
}

fn asset_of(bytes: &[u8], sha: bool) -> forgedock::github::Asset {
    use sha2::{Digest, Sha256};
    forgedock::github::Asset {
        name: "SnapForge-Setup.exe".into(),
        size: bytes.len() as u64,
        url: String::new(),
        sha256: sha.then(|| forgedock::net::hex(&Sha256::digest(bytes))),
    }
}

/// A runner that tries to swap the setup while "running" it.
struct Swapper(Mutex<Vec<bool>>);

impl SetupRunner for Swapper {
    fn run_and_wait(&self, exe: &Path, _args: &[String]) -> Result<u32, String> {
        let swapped = std::fs::write(exe, b"MZ evil").is_ok() || std::fs::remove_file(exe).is_ok();
        self.0.lock().unwrap().push(swapped);
        Ok(0)
    }
}

#[test]
fn the_setup_is_checked_again_and_locked_while_it_runs() {
    let dir = tmp("locked");
    let setup = dir.join("SnapForge-Setup.exe");
    let log = dir.join("x.log");
    std::fs::write(&setup, b"MZ the real setup").unwrap();
    let good = asset_of(b"MZ the real setup", true);
    // Locked while running: nobody can change or delete it meanwhile.
    let s = Swapper(Mutex::new(Vec::new()));
    assert_eq!(quiet::run_verified(&s, &setup, &good, &[], &log), Ok(()));
    assert_eq!(*s.0.lock().unwrap(), vec![false]);
    assert_eq!(std::fs::read(&setup).unwrap(), b"MZ the real setup");
    // Same for a release without a published checksum (size only).
    let s = Swapper(Mutex::new(Vec::new()));
    let unsummed = asset_of(b"MZ the real setup", false);
    assert_eq!(
        quiet::run_verified(&s, &setup, &unsummed, &[], &log),
        Ok(())
    );
    assert_eq!(*s.0.lock().unwrap(), vec![false]);
    // Changed after the download was checked: never run.
    std::fs::write(&setup, b"MZ the evil setup").unwrap();
    let f = fake(Ok(0));
    let err = quiet::run_verified(&f, &setup, &good, &[], &log).unwrap_err();
    assert!(err.contains("changed"), "{err}");
    assert!(f.ran.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The lock still lets Windows start the program and report its exit code
/// (a copy of cmd.exe stands in for a setup; nothing is installed).
#[test]
fn a_locked_program_still_runs_and_its_exit_code_is_read() {
    use forgedock::selfupdate::ShellSetupRunner;
    let base = if Path::new("D:\\").is_dir() {
        PathBuf::from("D:\\ForgeDockTests")
    } else {
        std::env::temp_dir().join("ForgeDockTests")
    };
    let dir = base.join(format!("quiet-run {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let bytes = std::fs::read(Path::new(&windir).join("System32").join("cmd.exe")).unwrap();
    let exe = dir.join("Stand-In-Setup.exe");
    std::fs::write(&exe, &bytes).unwrap();
    let log = dir.join("with space.log");
    let args = vec!["/c".to_string(), "exit 3".to_string()];
    let err = quiet::run_verified(
        &ShellSetupRunner,
        &exe,
        &asset_of(&bytes, true),
        &args,
        &log,
    )
    .unwrap_err();
    assert!(err.contains("exit code 3"), "{err}");
    let ok = vec!["/c".to_string(), "exit 0".to_string()];
    assert_eq!(
        quiet::run_verified(&ShellSetupRunner, &exe, &asset_of(&bytes, true), &ok, &log),
        Ok(())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quiet_uninstall_switches() {
    let log = Path::new("C:\\L\\u.log");
    assert_eq!(
        quiet::uninstall_args(log),
        vec![
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/LOG=C:\\L\\u.log"
        ]
    );
}

#[test]
fn apps_whose_setup_cannot_close_them_are_not_updated_while_open() {
    let cat = Catalog::embedded();
    let get = |id: &str| {
        cat.apps
            .iter()
            .find(|a| a.id == id)
            .unwrap()
            .silent
            .clone()
            .unwrap()
    };
    // KeepForge's AppMutex stops a silent setup; EventForge's setup stops
    // only its background watcher, not an open window.
    assert!(quiet::blocked_while_running(&get("keepforge"), "KeepForge").is_some());
    assert!(quiet::blocked_while_running(&get("eventforge"), "EventForge").is_some());
    assert!(quiet::blocked_while_running(&get("snapforge"), "SnapForge").is_none());
    // CloseApplications=no, but their setups ask a running copy to quit
    // (PrepareToInstall runs "<App>.exe --quit"), so they update while open.
    for (id, name) in [
        ("hourforge", "HourForge"),
        ("displayforge", "DisplayForge"),
        ("macroforge", "MacroForge"),
        ("powerforge", "PowerForge"),
    ] {
        let s = get(id);
        assert!(!s.close_applications && s.quits_app, "{id}");
        assert!(quiet::blocked_while_running(&s, name).is_none(), "{id}");
    }
}

/// Live check with a throwaway Inno setup (two tasks and a subtask, per user,
/// no shortcuts unless asked): `FORGEDOCK_INNO_SETUP=<setup.exe>
/// FORGEDOCK_INNO_DIR=<empty temp folder> cargo test --test quiet -- --ignored`.
/// It installs into the temp folder with the real runner and command line,
/// then removes it with the quiet uninstall switches.
#[test]
#[ignore]
fn live_throwaway_inno_setup() {
    use forgedock::catalog::{InstallOption, Silent};
    use forgedock::selfupdate::ShellSetupRunner;
    let setup = PathBuf::from(std::env::var("FORGEDOCK_INNO_SETUP").expect("setup"));
    let dir = PathBuf::from(std::env::var("FORGEDOCK_INNO_DIR").expect("dir"));
    let app = dir.join("app");
    let opt = |t: &str, d: bool, parent: &str| InstallOption {
        task: t.into(),
        label: t.into(),
        default: d,
        parent: parent.into(),
        ..Default::default()
    };
    let options = vec![
        opt("extras", true, ""),
        opt("extras\\sub", true, "extras"),
        opt("desktopicon", false, ""),
    ];
    let silent = Silent {
        args: "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS"
            .into(),
        privileges: "lowest".into(),
        ..Default::default()
    };
    // The parent on, its subtask off (sent as !extras\\sub), no desktop icon.
    let log = dir.join("install.log");
    let mut args = quiet::install_args(&silent, &options, &["extras".to_string()], &log);
    assert!(
        args.contains(&"/TASKS=extras,!extras\\sub".to_string()),
        "{args:?}"
    );
    args.push(format!("/DIR={}", app.display()));
    quiet::run(&ShellSetupRunner, &setup, &args, &log).expect("install");
    assert!(app.join("readme.txt").is_file());
    assert!(app.join("extras.txt").is_file(), "the ticked task ran");
    assert!(
        !app.join("sub.txt").exists(),
        "the unticked subtask did not"
    );
    // An update without /TASKS keeps the earlier choice.
    let log2 = dir.join("update.log");
    let mut args = quiet::update_args(&silent, &log2);
    args.push(format!("/DIR={}", app.display()));
    quiet::run(&ShellSetupRunner, &setup, &args, &log2).expect("update");
    assert!(app.join("extras.txt").is_file());
    assert!(!app.join("sub.txt").exists(), "previous tasks kept");
    // Quiet uninstall.
    let unins = app.join("unins000.exe");
    let log3 = dir.join("uninstall.log");
    quiet::run(
        &ShellSetupRunner,
        &unins,
        &quiet::uninstall_args(&log3),
        &log3,
    )
    .expect("uninstall");
    // The uninstaller finishes from a temporary copy; give it a moment.
    for _ in 0..40 {
        if !app.join("readme.txt").exists() && !unins.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    assert!(!app.join("readme.txt").exists() && !app.join("extras.txt").exists());
}
