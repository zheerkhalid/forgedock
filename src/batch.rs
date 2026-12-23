//! What one item of the install queue does: download, check and install a
//! Forge app with its setup's default options, or another free app with its
//! publisher's documented quiet switch (or its normal setup window when
//! there is none). The queue (`queue.rs`) runs these one at a time.

use crate::actions;
use crate::catalog::App as CatApp;
use crate::community::{self, Entry, FileInfo};
use crate::github::Asset;
use crate::installed::{self, RegEntry};
use crate::net;
use crate::queue::{Op, Reporter, Runner, Stage};
use crate::quiet;
use crate::selfupdate::{self, ShellSetupRunner};
use crate::signature;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// A Forge app: its release file and how its setup runs.
#[derive(Clone, Debug)]
pub struct ForgeJob {
    pub app: CatApp,
    pub asset: Asset,
    pub repo: String,
    /// Quiet with the catalogue's switches; otherwise the setup's own window.
    pub quiet: bool,
    /// The options picked for a quiet install; `None`: the setup's defaults.
    pub tasks: Option<Vec<String>>,
    /// The version being installed, to confirm it in the registry after.
    pub want: Option<String>,
    /// The installed program, for an update of an app that is open.
    pub exe: Option<PathBuf>,
}

/// Another free app: the file to fetch and how to run it.
#[derive(Clone, Debug)]
pub struct OtherJob {
    pub entry: Entry,
    pub file: FileInfo,
    pub version: String,
    /// A portable ZIP, unpacked to ForgeDock's apps folder.
    pub portable: bool,
    /// The publisher's documented quiet switches are used.
    pub quick: bool,
}

#[derive(Clone, Debug)]
pub enum Payload {
    Forge(Box<ForgeJob>),
    Other(Box<OtherJob>),
    /// Demo mode: pretends, with this size, and fails with the reason if any.
    Demo {
        size: u64,
        fail: Option<String>,
    },
}

/// Reads the uninstall entries until `done` says yes, for up to `limit`.
pub fn wait_registry(limit: Duration, done: impl Fn(&[RegEntry]) -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done(&installed::scan()) {
            return true;
        }
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The real work, in ForgeDock's own folders.
pub struct Worker {
    /// Downloaded installers (`...\ForgeDock\downloads`).
    pub installers: PathBuf,
    /// Setup logs.
    pub logs: PathBuf,
    /// Portable copies of the other free apps.
    pub apps_root: PathBuf,
}

impl Runner<Payload> for Worker {
    fn run(
        &self,
        item: &Payload,
        op: Op,
        progress: &AtomicU64,
        stop: &AtomicBool,
        report: &Reporter<'_, Payload>,
    ) -> Result<String, String> {
        match item {
            Payload::Forge(job) => self.forge(job, op, progress, stop, report),
            Payload::Other(job) => self.other(job, progress, stop, report),
            Payload::Demo { size, fail } => demo(*size, fail.as_deref(), progress, stop, report),
        }
    }
}

impl Worker {
    fn forge(
        &self,
        job: &ForgeJob,
        op: Op,
        progress: &AtomicU64,
        stop: &AtomicBool,
        report: &Reporter<'_, Payload>,
    ) -> Result<String, String> {
        let app = &job.app;
        if job.asset.sha256.is_none() {
            return Err(format!(
                "GitHub did not publish a SHA-256 checksum for {}, so ForgeDock will not run it",
                job.asset.name
            ));
        }
        report.total(job.asset.size);
        let _ = std::fs::create_dir_all(&self.installers);
        // Size and SHA-256 are checked as part of the download.
        let setup =
            actions::download_asset(&job.asset, &job.repo, &self.installers, progress, stop)?;
        report.stage(Stage::Verifying);
        let _ = std::fs::create_dir_all(&self.logs);
        let what = if op == Op::Update {
            "update"
        } else {
            "install"
        };
        let log = quiet::log_path(&self.logs, &app.id, what);
        let args = match (&app.silent, job.quiet, op) {
            (Some(silent), true, Op::Install) => {
                let tasks = job
                    .tasks
                    .clone()
                    .unwrap_or_else(|| quiet::default_tasks(&app.install_options));
                quiet::install_args(silent, &app.install_options, &tasks, &log)
            }
            (Some(silent), true, Op::Update) => quiet::update_args(silent, &log),
            _ => Vec::new(),
        };
        let was_running = job
            .exe
            .as_ref()
            .is_some_and(|e| !quiet::running_from(e).is_empty());
        if was_running && op == Op::Update && job.quiet {
            if let Some(why) = app
                .silent
                .as_ref()
                .and_then(|s| quiet::blocked_while_running(s, &app.name))
            {
                let _ = std::fs::remove_file(&setup);
                return Err(why);
            }
        }
        if stop.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&setup);
            return Err("cancelled".into());
        }
        report.stage(Stage::Installing);
        // Checked again under a lock that lasts until the setup has ended.
        let result = quiet::run_verified(&ShellSetupRunner, &setup, &job.asset, &args, &log);
        let _ = std::fs::remove_file(&setup);
        result?;
        let detect = app.detect.clone();
        let want = job.want.clone();
        let mut version = String::new();
        let ok = wait_registry(Duration::from_secs(20), |entries| {
            match installed::find(entries, &detect) {
                Some(found) => match &want {
                    Some(w) => !crate::version::is_newer(w, &found.version),
                    None => true,
                },
                None => false,
            }
        });
        if !ok {
            return Err(format!(
                "the setup finished, but {} does not show up with the new version",
                app.name
            ));
        }
        if let Some(found) = installed::find(&installed::scan(), &detect) {
            version = found.version;
        }
        if was_running && op == Op::Update {
            if let Some(exe) = &job.exe {
                if quiet::running_from(exe).is_empty() {
                    let _ = actions::run(&actions::Launch {
                        file: exe.display().to_string(),
                        params: String::new(),
                    });
                }
            }
        }
        let _ = std::fs::remove_file(&log);
        Ok(if version.is_empty() {
            "done".into()
        } else {
            format!("version {version}")
        })
    }

    fn other(
        &self,
        job: &OtherJob,
        progress: &AtomicU64,
        stop: &AtomicBool,
        report: &Reporter<'_, Payload>,
    ) -> Result<String, String> {
        let e = &job.entry;
        report.total(job.file.size.unwrap_or(0));
        let dir = self.installers.join("other");
        let _ = std::fs::create_dir_all(&dir);
        // Size and the publisher's SHA-256 are checked as part of the download.
        let path = community::download(&net::WinHttp, e, &job.file, &dir, progress, stop)?;
        report.stage(Stage::Verifying);
        if job.portable {
            let exe = community::extract_portable(&path, &self.apps_root, e, &job.version);
            let _ = std::fs::remove_file(&path);
            let exe = exe?;
            if let Some(lnk) = community::shortcut_path(e) {
                let _ = community::create_shortcut(&lnk, &exe, &e.name);
            }
            return Ok(format!("portable copy, version {}", job.version));
        }
        let sig = signature::check(&path);
        if let Err(why) = signature::judge(&sig, &e.signer) {
            let _ = std::fs::remove_file(&path);
            return Err(why);
        }
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let launch = match community::installer_launch(e, &path, job.quick) {
            Ok(l) => l,
            Err(err) => {
                let _ = std::fs::remove_file(&path);
                return Err(err);
            }
        };
        if stop.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&path);
            return Err("cancelled".into());
        }
        report.stage(Stage::Installing);
        let result = {
            // What was checked is what runs: nobody can change the file now.
            let _lock = selfupdate::lock_checked(&path, size, job.file.sha256.as_deref())?;
            let msi = launch.file.to_ascii_lowercase().ends_with("msiexec.exe");
            selfupdate::run_and_wait_raw(Path::new(&launch.file), &launch.params).and_then(|code| {
                if job.quick || msi {
                    quiet::other_installer_ok(code, msi)
                } else if code == 0 {
                    Ok(())
                } else {
                    Err(format!(
                        "the setup ended with code {code} (it may have been cancelled)"
                    ))
                }
            })
        };
        let _ = std::fs::remove_file(&path);
        result?;
        let detect = e.detect.clone();
        let want = job.version.clone();
        let shown = wait_registry(Duration::from_secs(30), |entries| {
            community::find(entries, &detect)
                .is_some_and(|f| !crate::version::is_newer(&want, &f.version))
        });
        Ok(if shown {
            format!("version {}", job.version)
        } else {
            "the installer finished; it may take a moment to show up".into()
        })
    }
}

/// Demo mode: a pretend download and install, so the queue can be seen.
fn demo(
    size: u64,
    fail: Option<&str>,
    progress: &AtomicU64,
    stop: &AtomicBool,
    report: &Reporter<'_, Payload>,
) -> Result<String, String> {
    report.total(size);
    for step in 1..=20u64 {
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        std::thread::sleep(Duration::from_millis(90));
        progress.store(size * step / 20, Ordering::Relaxed);
    }
    report.stage(Stage::Verifying);
    std::thread::sleep(Duration::from_millis(400));
    if let Some(why) = fail {
        return Err(why.to_string());
    }
    report.stage(Stage::Installing);
    std::thread::sleep(Duration::from_millis(900));
    Ok("demo: nothing was installed".into())
}
