//! Quiet installs, updates and removals in the window: the install options
//! panel, running the setup without windows, and reporting the result.

use super::app::{App, AppState, InstallDialog, InstallPlan, Job, JobKind, Msg};
use super::theme::{pal_ctx, semibold, Icon};
use super::widgets;
use crate::actions::{self, Launch};
use crate::installed;
use crate::quiet;
use crate::selfupdate::ShellSetupRunner;
use eframe::egui::{self, vec2, Align, Layout, RichText};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Reads the uninstall entries until `done` says yes, for up to `limit`.
fn wait_registry(limit: Duration, done: impl Fn(&[installed::RegEntry]) -> bool) -> bool {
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

impl App {
    fn logs_dir(&self) -> PathBuf {
        self.dirs.installers().join("logs")
    }

    // ----------------------------------------------------------------------------------
    // Install panel
    // ----------------------------------------------------------------------------------

    pub(super) fn open_install_dialog(&mut self, id: &str) {
        let Some(app) = self.find_app(id) else { return };
        if self.jobs.contains_key(id) {
            return;
        }
        let quiet = app.silent.is_some();
        self.install_dialog = Some(InstallDialog {
            id: id.to_string(),
            quiet,
            selected: quiet::default_tasks(&app.install_options),
        });
    }

    pub(super) fn install_dialog_ui(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.install_dialog.take() else {
            return;
        };
        let Some(app) = self.find_app(&dlg.id) else {
            return;
        };
        let p = pal_ctx(ctx);
        let can_quiet = app.silent.is_some();
        let admin = app.silent.as_ref().is_some_and(|s| s.privileges == "admin");
        let mut decision: Option<bool> = None;
        let modal = egui::Modal::new(egui::Id::new("install-options"))
            .frame(Self::modal_frame(ctx, 22))
            .show(ctx, |ui| {
                ui.set_width(500.0);
                ui.label(RichText::new(format!("Install {}", app.name)).font(semibold(19.0)));
                ui.add_space(4.0);
                let mut last_group = String::new();
                for o in &app.install_options {
                    if !o.group.is_empty() && o.group != last_group {
                        ui.add_space(4.0);
                        ui.label(RichText::new(&o.group).color(p.muted).size(12.5));
                        last_group = o.group.clone();
                    }
                    let parent_on =
                        o.parent.is_empty() || dlg.selected.iter().any(|s| s == &o.parent);
                    let mut on = dlg.selected.iter().any(|s| s == &o.task);
                    let enabled = dlg.quiet && parent_on;
                    ui.horizontal(|ui| {
                        if !o.parent.is_empty() {
                            ui.add_space(22.0);
                        }
                        let r = ui.add_enabled(
                            enabled,
                            egui::Checkbox::new(&mut on, RichText::new(&o.label)),
                        );
                        if r.changed() {
                            dlg.selected.retain(|s| s != &o.task);
                            if on {
                                dlg.selected.push(o.task.clone());
                            } else {
                                // Unticking a parent unticks its subtasks.
                                let prefix = format!("{}\\", o.task);
                                dlg.selected.retain(|s| !s.starts_with(&prefix));
                            }
                        }
                    });
                }
                ui.add_space(8.0);
                ui.add_enabled(
                    can_quiet,
                    egui::Checkbox::new(&mut dlg.quiet, "Install quietly (no setup windows)"),
                );
                let note = if !dlg.quiet {
                    "The setup opens and you choose these options in it.".to_string()
                } else if admin {
                    format!("{} installs for all users: Windows will ask for permission.", app.name)
                } else {
                    "ForgeDock downloads the setup, checks it, installs with these options and tells you when it is done.".to_string()
                };
                ui.add(egui::Label::new(RichText::new(note).color(p.muted)).wrap());
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 36.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if widgets::primary_button(ui, &Icon::DOWNLOAD.with("Install"), true)
                            .clicked()
                        {
                            decision = Some(true);
                        }
                        if widgets::ghost_button(ui, "Cancel").clicked() {
                            decision = Some(false);
                        }
                    },
                );
            });
        if modal.should_close() && decision.is_none() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                let id = dlg.id.clone();
                self.install_plans.insert(
                    id.clone(),
                    InstallPlan {
                        quiet: dlg.quiet && can_quiet,
                        tasks: dlg.selected.clone(),
                    },
                );
                self.start_job(ctx, &id, JobKind::Install);
                if !self.jobs.contains_key(&id) {
                    self.install_plans.remove(&id);
                }
            }
            Some(false) => {}
            None => self.install_dialog = Some(dlg),
        }
    }

    // ----------------------------------------------------------------------------------
    // Running the setup
    // ----------------------------------------------------------------------------------

    /// Whether the downloaded setup of `id` runs without windows.
    pub(super) fn quiet_wanted(&self, id: &str, kind: JobKind) -> bool {
        let known = self.find_app(id).is_some_and(|a| a.silent.is_some());
        known
            && match kind {
                JobKind::Install => self.install_plans.get(id).is_some_and(|p| p.quiet),
                JobKind::Update => self.settings.quiet_updates,
                JobKind::Portable => false,
            }
    }

    pub(super) fn run_quiet(
        &mut self,
        id: &str,
        kind: JobKind,
        setup: PathBuf,
        asset: crate::github::Asset,
    ) {
        let Some(app) = self.find_app(id) else { return };
        let Some(silent) = app.silent.clone() else {
            return;
        };
        if let Err(e) = actions::installer_launch(&setup) {
            self.toast(e, true);
            return;
        }
        let logs = self.logs_dir();
        let _ = std::fs::create_dir_all(&logs);
        let plan = self.install_plans.remove(id);
        let (args, log) = match kind {
            JobKind::Install => {
                let log = quiet::log_path(&logs, id, "install");
                let tasks = plan.map(|p| p.tasks).unwrap_or_default();
                (
                    quiet::install_args(&silent, &app.install_options, &tasks, &log),
                    log,
                )
            }
            _ => {
                let log = quiet::log_path(&logs, id, "update");
                (quiet::update_args(&silent, &log), log)
            }
        };
        // An app that is open is closed by its setup and opened again after.
        let exe = self
            .installed
            .get(id)
            .and_then(|inst| installed::open_launch(inst, &app.assets.exe).ok())
            .map(|l| PathBuf::from(l.file));
        let was_running = exe
            .as_ref()
            .is_some_and(|e| !quiet::running_from(e).is_empty());
        if was_running && kind == JobKind::Update {
            if let Some(why) = quiet::blocked_while_running(&silent, &app.name) {
                self.toast(why, true);
                return;
            }
        }
        self.jobs.insert(
            id.to_string(),
            Job {
                kind,
                progress: Arc::new(AtomicU64::new(0)),
                total: 0,
                cancel: Arc::new(AtomicBool::new(false)),
                installing: true,
                asset: None,
            },
        );
        let tx = self.tx.clone();
        let id = id.to_string();
        let detect = app.detect.clone();
        let want = self.releases.get(&id).map(|r| r.version());
        let before = self.installed.get(&id).map(|i| i.version.clone());
        let name = app.name.clone();
        std::thread::spawn(move || {
            let mut result = quiet::run_verified(&ShellSetupRunner, &setup, &asset, &args, &log);
            if result.is_ok() {
                // The setup has ended; its uninstall entry tells what is there now.
                let ok = wait_registry(Duration::from_secs(20), |entries| {
                    match installed::find(entries, &detect) {
                        Some(found) => match (&want, &before) {
                            (Some(w), _) => !crate::version::is_newer(w, &found.version),
                            (None, Some(b)) => found.version != *b,
                            (None, None) => true,
                        },
                        None => false,
                    }
                });
                if !ok {
                    result = Err(format!(
                        "the setup finished, but {name} does not show up with the new version"
                    ));
                }
            }
            let relaunch = (result.is_ok() && was_running).then_some(exe).flatten();
            let _ = tx.send(Msg::Installed {
                id,
                kind,
                result,
                relaunch,
                log,
            });
        });
    }

    pub(super) fn quiet_done(
        &mut self,
        id: &str,
        kind: JobKind,
        result: Result<(), String>,
        relaunch: Option<PathBuf>,
        log: PathBuf,
    ) {
        self.jobs.remove(id);
        self.registry = installed::scan();
        self.recompute_installed();
        let name = self
            .find_app(id)
            .map(|a| a.name)
            .unwrap_or_else(|| id.to_string());
        match result {
            Ok(()) => {
                let version = self
                    .installed
                    .get(id)
                    .map(|i| i.version.clone())
                    .unwrap_or_default();
                let what = if kind == JobKind::Update {
                    "updated to"
                } else {
                    "installed,"
                };
                self.toast(format!("{name} {what} version {version}."), false);
                if let Some(exe) = relaunch {
                    // The setup may have opened it again already.
                    if quiet::running_from(&exe).is_empty() {
                        let launch = Launch {
                            file: exe.display().to_string(),
                            params: String::new(),
                        };
                        if let Err(e) = actions::run(&launch) {
                            self.toast(e, true);
                        }
                    }
                }
                let _ = std::fs::remove_file(&log);
            }
            Err(e) => {
                let title = if kind == JobKind::Update {
                    format!("{name} was not updated")
                } else {
                    format!("{name} was not installed")
                };
                self.failure = Some((title, e, Some(log)));
            }
        }
    }

    /// "Update all" by itself after a check, when the user asked for that.
    pub(super) fn auto_update_apps(&mut self, ctx: &egui::Context) {
        if self.demo
            || self.shot.is_some()
            || !self.settings.auto_update_apps
            || !self.settings.quiet_updates
        {
            return;
        }
        let ids: Vec<String> = self
            .catalog
            .apps
            .iter()
            .filter(|a| self.state(a) == AppState::Update && a.silent.is_some())
            .filter(|a| a.needs_forgedock(crate::VERSION).is_none())
            .map(|a| a.id.clone())
            .collect();
        for id in ids {
            if !self.jobs.contains_key(&id) {
                self.start_job(ctx, &id, JobKind::Update);
            }
        }
    }

    // ----------------------------------------------------------------------------------
    // Uninstall
    // ----------------------------------------------------------------------------------

    pub(super) fn uninstall_quietly(&mut self, ctx: &egui::Context, id: &str) {
        let Some(app) = self.find_app(id) else { return };
        let launch = match self
            .installed
            .get(id)
            .ok_or_else(|| "This app is not installed.".to_string())
            .and_then(installed::uninstall_launch)
        {
            Ok(l) => l,
            Err(e) => return self.toast(e, true),
        };
        self.uninstalling.insert(id.to_string());
        let logs = self.logs_dir();
        let _ = std::fs::create_dir_all(&logs);
        let log = quiet::log_path(&logs, id, "uninstall");
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let id = id.to_string();
        let detect = app.detect.clone();
        std::thread::spawn(move || {
            let mut result = quiet::run(
                &ShellSetupRunner,
                Path::new(&launch.file),
                &quiet::uninstall_args(&log),
                &log,
            );
            // The uninstaller finishes from a copy of itself; wait for the entry to go.
            if result.is_ok()
                && !wait_registry(Duration::from_secs(60), |e| {
                    installed::find(e, &detect).is_none()
                })
            {
                result = Err("the uninstaller finished, but the app is still listed".into());
            }
            if result.is_ok() {
                let _ = std::fs::remove_file(&log);
            }
            let _ = tx.send(Msg::Uninstalled(id, result));
            ctx.request_repaint();
        });
    }

    pub(super) fn uninstall_done(&mut self, id: &str, result: Result<(), String>) {
        self.uninstalling.remove(id);
        self.registry = installed::scan();
        self.recompute_installed();
        let name = self
            .find_app(id)
            .map(|a| a.name)
            .unwrap_or_else(|| id.to_string());
        match result {
            Ok(()) => self.toast(format!("{name} was removed."), false),
            Err(e) => self.failure = Some((format!("{name} was not removed"), e, None)),
        }
    }

    // ----------------------------------------------------------------------------------
    // Other free apps: the publishers' documented quiet switches
    // ----------------------------------------------------------------------------------

    pub(super) fn c_install_quietly(&mut self, e: &crate::community::Entry, path: &Path) {
        if self.refuse_while_self_updating() {
            return;
        }
        let launch = match crate::community::installer_launch(e, path, true) {
            Ok(l) => l,
            Err(err) => return self.toast(err, true),
        };
        let msi = launch.file.to_ascii_lowercase().ends_with("msiexec.exe");
        self.c_installing.insert(e.id.clone());
        let tx = self.tx.clone();
        let id = e.id.clone();
        std::thread::spawn(move || {
            let result =
                crate::selfupdate::run_and_wait_raw(Path::new(&launch.file), &launch.params)
                    .and_then(|code| quiet::other_installer_ok(code, msi));
            let _ = tx.send(Msg::CInstalled(id, result));
        });
        self.toast(format!("Installing {} quietly…", e.name), false);
    }

    pub(super) fn c_install_done(&mut self, id: &str, result: Result<(), String>) {
        self.c_installing.remove(id);
        self.registry = installed::scan();
        self.recompute_installed();
        let name = self
            .c_entry(id)
            .map(|e| e.name)
            .unwrap_or_else(|| id.to_string());
        match result {
            Ok(()) if self.c_found.contains_key(id) => {
                self.toast(format!("{name} is installed."), false)
            }
            Ok(()) => self.toast(
                format!("The {name} installer finished; it may take a moment to show up."),
                false,
            ),
            Err(e) => self.failure = Some((format!("{name} was not installed"), e, None)),
        }
    }

    // ----------------------------------------------------------------------------------
    // Failure details
    // ----------------------------------------------------------------------------------

    pub(super) fn failure_dialog(&mut self, ctx: &egui::Context) {
        let Some((title, text, log)) = self.failure.clone() else {
            return;
        };
        let p = pal_ctx(ctx);
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("install-failure"))
            .frame(Self::modal_frame(ctx, 22))
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(Icon::ERROR.glyph()).color(p.danger));
                    ui.label(RichText::new(&title).font(semibold(18.0)));
                });
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&text).monospace().size(12.5)).wrap(),
                        );
                    });
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 36.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if widgets::primary_button(ui, "Close", true).clicked() {
                            close = true;
                        }
                        if let Some(log) = &log {
                            if log.is_file()
                                && widgets::ghost_button(ui, &Icon::FOLDER.with("Open log folder"))
                                    .clicked()
                            {
                                if let Some(dir) = log.parent() {
                                    let _ = actions::open_folder(dir);
                                }
                            }
                        }
                    },
                );
            });
        if close || modal.should_close() {
            self.failure = None;
        }
    }
}
