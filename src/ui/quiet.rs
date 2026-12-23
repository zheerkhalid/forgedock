//! Quiet installs, updates and removals in the window: the install options
//! panel, running the setup without windows, and reporting the result.

use super::app::{App, AppState, InstallDialog, InstallPlan, Msg};
use super::theme::{pal_ctx, semibold, Icon};
use super::widgets;
use crate::actions;
use crate::installed;
use crate::queue::{Op, Scope};
use crate::quiet;
use crate::selfupdate::ShellSetupRunner;
use eframe::egui::{self, vec2, Align, Layout, RichText};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::batch::wait_registry;

impl App {
    fn logs_dir(&self) -> PathBuf {
        self.dirs.installers().join("logs")
    }

    // ----------------------------------------------------------------------------------
    // Install panel
    // ----------------------------------------------------------------------------------

    pub(super) fn open_install_dialog(&mut self, id: &str) {
        let Some(app) = self.find_app(id) else { return };
        if self.queued(Scope::Forge, id) {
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
                let plan = InstallPlan {
                    quiet: dlg.quiet && can_quiet,
                    tasks: dlg.selected.clone(),
                };
                self.enqueue_with(
                    ctx,
                    Scope::Forge,
                    &[dlg.id.clone()],
                    Op::Install,
                    Some(plan),
                );
            }
            Some(false) => {}
            None => self.install_dialog = Some(dlg),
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
            .filter(|a| self.forge_pick(&a.id) == Some(Op::Update))
            .map(|a| a.id.clone())
            .collect();
        // Each version once: one that failed (the app was open, say) waits
        // for the user or the next start instead of failing at every check.
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| {
                let version = self.releases.get(id).map(|r| r.version());
                self.auto_tried
                    .insert((id.clone(), version.unwrap_or_default()))
            })
            .collect();
        // One at a time, through the queue.
        self.enqueue(ctx, Scope::Forge, &ids, Op::Update);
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

    /// Runs a checked installer after the user said yes, and waits for it: no
    /// other setup starts meanwhile. False when it cannot start now.
    pub(super) fn c_run_installer(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        path: &Path,
        sha256: Option<&str>,
        quick: bool,
    ) -> bool {
        let Some(e) = self.c_entry(id) else {
            return true;
        };
        if self.refuse_while_self_updating() || self.refuse_while_queue() {
            return false;
        }
        if !self.c_installing.is_empty() || !self.uninstalling.is_empty() {
            self.toast(
                "Another installer or uninstaller is still running. Run this one when it has \
                 finished.",
                true,
            );
            return false;
        }
        let launch = match crate::community::installer_launch(&e, path, quick) {
            Ok(l) => l,
            Err(err) => {
                self.toast(err, true);
                return true;
            }
        };
        let msi = launch.file.to_ascii_lowercase().ends_with("msiexec.exe");
        self.c_installing.insert(e.id.clone());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let (path, sha256) = (path.to_path_buf(), sha256.map(str::to_string));
        let (id, name, signer) = (e.id.clone(), e.name.clone(), e.signer.clone());
        std::thread::spawn(move || {
            let run = || {
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                // What was checked is what runs: nobody can change the file now.
                let _lock = crate::selfupdate::lock_checked(&path, size, sha256.as_deref())?;
                crate::signature::judge(&crate::signature::check(&path), &signer)?;
                let code =
                    crate::selfupdate::run_and_wait_raw(Path::new(&launch.file), &launch.params)?;
                if quick || msi {
                    quiet::other_installer_ok(code, msi)
                } else if code == 0 {
                    Ok(())
                } else {
                    Err(format!(
                        "the setup ended with code {code} (it may have been cancelled)"
                    ))
                }
            };
            let result = run();
            let _ = std::fs::remove_file(&path);
            let _ = tx.send(Msg::CInstalled(id, result, quick));
            ctx.request_repaint();
        });
        self.toast(
            if quick {
                format!("Installing {name} quietly…")
            } else {
                format!("The {name} installer is opening. Finish the steps there.")
            },
            false,
        );
        true
    }

    pub(super) fn c_install_done(&mut self, id: &str, result: Result<(), String>, quick: bool) {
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
            // Its own window has told the user why.
            Err(e) if !quick => self.toast(format!("{name}: {e}"), true),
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
