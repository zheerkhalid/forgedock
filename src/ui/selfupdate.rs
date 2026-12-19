//! ForgeDock's own updates in the window: the scheduled check, the banner,
//! "What's new", the Updates-page entry, the settings and the update itself.

use super::app::{Action, App, Msg, Options, SelfJob, SelfStage};
use super::theme::{pal, pal_ctx, semibold, Icon};
use super::widgets;
use crate::actions::human_size;
use crate::github::{note_lines, ApiError};
use crate::selfupdate::{self, Layout, Outcome};
use crate::{net, signature, version, VERSION};
use eframe::egui::{
    self, vec2, Align, CornerRadius, Frame, Layout as ELayout, Margin, RichText, Stroke, Ui,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn exe_path() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

/// "just now", "12 min ago", "3 h ago".
fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    if s < 60 {
        "just now".into()
    } else if s < 3600 {
        format!("{} min ago", s / 60)
    } else if s < 86_400 {
        format!("{} h ago", s / 3600)
    } else {
        format!("{} days ago", s / 86_400)
    }
}

/// Release notes as headings, bullets and paragraphs.
pub(super) fn notes(ui: &mut Ui, text: &str) {
    let p = pal(ui);
    let lines = note_lines(text);
    if lines.is_empty() {
        ui.label(RichText::new("No release notes.").color(p.muted));
    }
    for (heading, bullet, line) in lines {
        if heading {
            ui.add_space(2.0);
            ui.label(RichText::new(line).font(semibold(14.5)));
        } else if bullet {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").color(p.accent));
                ui.add(egui::Label::new(line).wrap());
            });
        } else {
            ui.add(egui::Label::new(line).wrap());
        }
    }
}

impl App {
    // ----------------------------------------------------------------------------------
    // Start, schedule, check
    // ----------------------------------------------------------------------------------

    /// At start: how this copy is installed, leftovers of an earlier update,
    /// and what to tell the user about one that just happened.
    pub(super) fn self_startup(&mut self, options: &Options) {
        let Some(exe) = exe_path() else { return };
        self.self_layout = Some(selfupdate::detect_layout(&exe, &self.registry));
        if let Some(dir) = exe.parent() {
            if let selfupdate::Startup::NewVersion { from } = selfupdate::housekeeping(dir, VERSION)
            {
                self.self_mark = Some(VERSION.to_string());
                if options.updated_from.is_none() {
                    self.self_updated = Some(from);
                }
            }
        }
        if let Some(from) = &options.updated_from {
            if version::is_newer_semver(VERSION, from) {
                self.self_updated = Some(from.clone());
            } else {
                self.self_failed = Some(format!(
                    "The update did not complete; this is still ForgeDock {VERSION}."
                ));
            }
        }
        if let Some(why) = &options.update_failed {
            let why: String = why.chars().take(200).collect();
            self.self_failed = Some(format!(
                "ForgeDock could not be updated ({why}). This is still ForgeDock {VERSION}."
            ));
        }
        // After an update through the setup, remove the helper and the setup
        // once the helper has exited.
        if options.updated_from.is_some() || options.update_failed.is_some() {
            let work = self.dirs.self_update();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                for _ in 0..40 {
                    if selfupdate::clean_work_dir(&work) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1500));
                }
            });
        }
    }

    /// Called every frame: report a swapped-in start once, and check when due.
    pub(super) fn self_tick(&mut self, ctx: &egui::Context) {
        if let Some(v) = self.self_mark.take() {
            let skip =
                cfg!(debug_assertions) && std::env::var_os("FORGEDOCK_TEST_NO_READY").is_some();
            if let (false, Some(dir)) = (
                skip,
                exe_path().and_then(|e| e.parent().map(|d| d.to_path_buf())),
            ) {
                selfupdate::mark_started(&dir, &v);
                std::thread::spawn(move || {
                    selfupdate::finish_when_ready(&dir, Duration::from_secs(180));
                });
            }
        }
        let due = self.settings.self_check
            && !self.self_checking
            && self.self_job.is_none()
            && Instant::now() >= self.self_next_check
            && crate::now_epoch() >= self.self_blocked_until;
        if due {
            self.self_check(ctx, false);
        }
    }

    pub(super) fn self_check(&mut self, ctx: &egui::Context, manual: bool) {
        if self.demo {
            self.toast("Demo mode: ForgeDock does not look for updates.", false);
            return;
        }
        if self.self_checking {
            return;
        }
        let now = crate::now_epoch();
        if manual && now < self.self_blocked_until {
            let wait = (self.self_blocked_until - now).div_ceil(60);
            self.toast(
                format!(
                    "GitHub's hourly request limit was reached. Try again in about {wait} min."
                ),
                true,
            );
            return;
        }
        self.self_checking = true;
        self.self_next_check = Instant::now() + selfupdate::CHECK_EVERY;
        if manual {
            self.self_later = false;
        }
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let file = selfupdate::etag_file(&self.dirs);
        let beta = self.settings.self_beta;
        std::thread::spawn(move || {
            let r = selfupdate::check(&net::WinHttp, &file, VERSION, beta, now);
            let _ = tx.send(Msg::SelfChecked(r, manual));
            ctx.request_repaint();
        });
    }

    pub(super) fn self_checked(
        &mut self,
        ctx: &egui::Context,
        result: Result<Outcome, ApiError>,
        manual: bool,
    ) {
        self.self_checking = false;
        let now = crate::now_epoch();
        match result {
            Ok(Outcome::Available(offer)) => {
                self.self_checked_at = Some(now);
                self.self_error = None;
                let v = offer.version();
                self.self_latest = Some(v.clone());
                self.self_offer = Some(offer);
                if manual {
                    self.toast(format!("ForgeDock {v} is available."), false);
                }
                let skipped = self.settings.self_skip.as_deref() == Some(v.as_str());
                if self.settings.self_install
                    && !skipped
                    && self.self_job.is_none()
                    && self.self_layout.is_some()
                {
                    self.self_update(ctx);
                }
            }
            Ok(Outcome::UpToDate { latest }) => {
                self.self_checked_at = Some(now);
                self.self_error = None;
                self.self_offer = None;
                self.self_latest = latest;
                if manual {
                    self.toast(format!("ForgeDock {VERSION} is up to date."), false);
                }
            }
            Err(ApiError::NoRelease) => {
                self.self_checked_at = Some(now);
                self.self_offer = None;
            }
            Err(e) => {
                if let ApiError::RateLimited { reset } = &e {
                    self.self_blocked_until = reset.unwrap_or(now + 3600).max(now + 60);
                }
                let msg = e.message(now);
                if manual {
                    self.toast(format!("Could not check for a new ForgeDock. {msg}"), true);
                }
                self.self_error = Some(msg);
                // Try again sooner than the usual interval.
                self.self_next_check = Instant::now() + Duration::from_secs(30 * 60);
            }
        }
    }

    // ----------------------------------------------------------------------------------
    // Update
    // ----------------------------------------------------------------------------------

    pub(super) fn self_update(&mut self, ctx: &egui::Context) {
        if self.demo {
            self.toast("Demo mode: nothing is downloaded or installed.", false);
            return;
        }
        if self.self_job.is_some() {
            return;
        }
        let Some(offer) = self.self_offer.clone() else {
            self.toast("No newer ForgeDock is known. Press Check now.", false);
            return;
        };
        let (Some(layout), Some(exe)) = (self.self_layout.clone(), exe_path()) else {
            self.toast("ForgeDock could not tell where it is installed.", true);
            return;
        };
        if self.queue_busy() {
            // Never in the middle of the install queue: after it.
            self.self_after_queue = true;
            self.toast(
                "ForgeDock will update itself when the apps in the queue have been installed.",
                false,
            );
            return;
        }
        if !self.jobs.is_empty()
            || !self.c_jobs.is_empty()
            || !self.uninstalling.is_empty()
            || !self.c_installing.is_empty()
        {
            self.toast(
                "ForgeDock restarts to update itself. Wait for the running downloads, installs and \
                 removals to finish first.",
                true,
            );
            return;
        }
        let asset = match selfupdate::pick_asset(&offer.release, &layout) {
            Ok(a) => a.clone(),
            Err(e) => {
                self.toast(e, true);
                return;
            }
        };
        let to = offer.version();
        let job = SelfJob {
            stage: SelfStage::Downloading,
            version: to.clone(),
            progress: Arc::new(AtomicU64::new(0)),
            total: asset.size,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let (progress, cancel) = (job.progress.clone(), job.cancel.clone());
        self.self_job = Some(job);
        self.self_failed = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let work = self.dirs.self_update();
        std::thread::spawn(move || {
            let running = signature::check(&exe);
            match &layout {
                Layout::Installed { .. } => {
                    selfupdate::clean_work_dir(&work);
                    let r = selfupdate::prepare_installer(
                        &net::WinHttp,
                        &asset,
                        &work,
                        &running,
                        &signature::check,
                        &progress,
                        &cancel,
                    );
                    let _ = tx.send(Msg::SelfSetupReady(r));
                }
                Layout::Portable { dir } | Layout::Bare { dir } => {
                    let exe_name = exe
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| selfupdate::EXE_ASSET.to_string());
                    let staged = selfupdate::prepare_swap(
                        &net::WinHttp,
                        &asset,
                        &layout,
                        &exe_name,
                        &running,
                        &signature::check,
                        &progress,
                        &cancel,
                    );
                    let ok = staged.is_ok();
                    let _ = tx.send(Msg::SelfStaged(staged));
                    ctx.request_repaint();
                    if ok {
                        let r = selfupdate::apply_swap(
                            &selfupdate::ShellLauncher,
                            dir,
                            &exe_name,
                            VERSION,
                            &to,
                            selfupdate::START_TIMEOUT,
                        )
                        .map(|_child| ());
                        let _ = tx.send(Msg::SelfSwapDone(r));
                    }
                }
            }
            ctx.request_repaint();
        });
    }

    fn self_job_failed(&mut self, e: String) {
        self.self_job = None;
        if e == net::NetError::Cancelled.to_string() {
            self.toast("ForgeDock update cancelled.", false);
        } else {
            self.toast(format!("ForgeDock was not updated: {e}"), true);
            self.self_failed = Some(e);
        }
    }

    pub(super) fn self_setup_ready(
        &mut self,
        ctx: &egui::Context,
        result: Result<PathBuf, String>,
    ) {
        let setup = match result {
            Ok(p) => p,
            Err(e) => return self.self_job_failed(e),
        };
        let (Some(Layout::Installed { per_user, .. }), Some(offer), Some(exe)) = (
            self.self_layout.clone(),
            self.self_offer.clone(),
            exe_path(),
        ) else {
            return self.self_job_failed("the update was interrupted".into());
        };
        let asset =
            selfupdate::pick_asset(&offer.release, self.self_layout.as_ref().unwrap()).cloned();
        let Ok(asset) = asset else {
            return self.self_job_failed("the setup is no longer listed".into());
        };
        let work = self.dirs.self_update();
        let plan = selfupdate::HelperPlan {
            wait_pid: std::process::id(),
            setup,
            setup_size: asset.size,
            setup_sha256: asset.sha256.clone().unwrap_or_default(),
            args: selfupdate::setup_args(per_user, &work.join("setup.log")),
            app_exe: exe.clone(),
            from: VERSION.to_string(),
            to: offer.version(),
        };
        match selfupdate::start_helper(&selfupdate::ShellLauncher, &plan, &work, &exe) {
            Ok(()) => {
                if let Some(job) = &mut self.self_job {
                    job.stage = SelfStage::Installing;
                }
                // The helper runs the setup once this window has closed.
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => self.self_job_failed(e),
        }
    }

    pub(super) fn self_staged(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if let Some(job) = &mut self.self_job {
                    job.stage = SelfStage::Starting;
                }
            }
            Err(e) => self.self_job_failed(e),
        }
    }

    pub(super) fn self_swap_done(&mut self, ctx: &egui::Context, result: Result<(), String>) {
        match result {
            // The new version is up and running: this one steps aside.
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.self_job_failed(e),
        }
    }

    // ----------------------------------------------------------------------------------
    // Views
    // ----------------------------------------------------------------------------------

    fn self_offer_shown(&self) -> Option<String> {
        let o = self.self_offer.as_ref()?;
        let v = o.version();
        let skipped = self
            .settings
            .self_skip
            .as_deref()
            .is_some_and(|s| !version::is_newer_semver(&v, s));
        (!self.self_later && !skipped).then_some(v)
    }

    fn per_machine(&self) -> bool {
        matches!(
            self.self_layout,
            Some(Layout::Installed {
                per_user: false,
                ..
            })
        )
    }

    /// A one-line status for Settings and About.
    pub(super) fn self_status(&self) -> String {
        if self.demo {
            return "Demo mode: ForgeDock does not look for updates.".into();
        }
        if self.self_checking {
            return "Checking for a new ForgeDock…".into();
        }
        let now = crate::now_epoch();
        let when = self
            .self_checked_at
            .map(|t| format!(" (checked {})", ago(t, now)))
            .unwrap_or_default();
        match (&self.self_offer, &self.self_error) {
            (Some(o), _) => format!("ForgeDock {} is available{when}.", o.version()),
            (None, Some(e)) => format!("The last check did not work: {e}"),
            (None, None) if self.self_checked_at.is_some() => {
                format!("ForgeDock {VERSION} is the latest version{when}.")
            }
            (None, None) => "Not checked yet.".into(),
        }
    }

    fn banner_frame(ui: &mut Ui, color: egui::Color32, add: impl FnOnce(&mut Ui)) {
        Frame::new()
            .fill(color.gamma_multiply(0.12))
            .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.55)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                add(ui)
            });
        ui.add_space(6.0);
    }

    /// The banner at the top of every page.
    pub(super) fn self_banner(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        if let Some(from) = self.self_updated.clone() {
            Self::banner_frame(ui, p.ok, |ui| {
                widgets::row(ui, 34.0, |ui| {
                    ui.label(RichText::new(Icon::DONE.glyph()).color(p.ok));
                    ui.label(RichText::new(format!("Updated to {VERSION}")).font(semibold(14.5)));
                    ui.label(RichText::new(format!("from {from}")).color(p.muted));
                    widgets::right(ui, |ui| {
                        if widgets::ghost_button(ui, "Dismiss").clicked() {
                            self.pending.push(Action::SelfDismiss);
                        }
                        if widgets::ghost_button(ui, &Icon::DOCUMENT.with("What's new")).clicked() {
                            self.pending
                                .push(Action::Url(selfupdate::CHANGELOG_URL.to_string()));
                        }
                    });
                });
            });
        }
        if let Some(why) = self.self_failed.clone() {
            if self.self_job.is_none() {
                Self::banner_frame(ui, p.danger, |ui| {
                    widgets::row(ui, 34.0, |ui| {
                        ui.label(RichText::new(Icon::WARNING.glyph()).color(p.danger));
                        ui.add(egui::Label::new(RichText::new(why).color(p.text)).truncate())
                            .on_hover_text(self.self_failed.clone().unwrap_or_default());
                        widgets::right(ui, |ui| {
                            if widgets::ghost_button(ui, "Dismiss").clicked() {
                                self.pending.push(Action::SelfDismiss);
                            }
                        });
                    });
                });
            }
        }
        if let Some(job) = &self.self_job {
            let (stage, version) = (job.stage, job.version.clone());
            let done = job.progress.load(Ordering::Relaxed);
            let total = job.total;
            Self::banner_frame(ui, p.accent, |ui| {
                widgets::row(ui, 34.0, |ui| match stage {
                    SelfStage::Downloading => {
                        ui.label(RichText::new(Icon::DOWNLOAD.glyph()).color(p.accent));
                        ui.label(
                            RichText::new(format!("Downloading ForgeDock {version}"))
                                .font(semibold(14.5)),
                        );
                        ui.add(
                            egui::ProgressBar::new((done as f32 / total.max(1) as f32).min(1.0))
                                .desired_width(220.0)
                                .desired_height(10.0)
                                .fill(p.accent),
                        );
                        ui.label(
                            RichText::new(format!("{} of {}", human_size(done), human_size(total)))
                                .color(p.muted),
                        );
                        widgets::right(ui, |ui| {
                            if widgets::ghost_button(ui, "Cancel").clicked() {
                                self.pending.push(Action::SelfCancel);
                            }
                        });
                    }
                    SelfStage::Installing => {
                        ui.add(egui::Spinner::new().size(16.0));
                        ui.label(
                                RichText::new(format!(
                                    "Installing ForgeDock {version}: ForgeDock closes and opens again when it is done."
                                ))
                                .font(semibold(14.5)),
                            );
                    }
                    SelfStage::Starting => {
                        ui.add(egui::Spinner::new().size(16.0));
                        ui.label(
                            RichText::new(format!(
                                "Starting ForgeDock {version}; this window closes when it is up."
                            ))
                            .font(semibold(14.5)),
                        );
                    }
                });
            });
            return;
        }
        let Some(version) = self.self_offer_shown() else {
            return;
        };
        let per_machine = self.per_machine();
        let pre = self.self_offer.as_ref().is_some_and(|o| o.prerelease);
        Self::banner_frame(ui, p.accent, |ui| {
            widgets::row(ui, 34.0, |ui| {
                ui.label(RichText::new(Icon::SYNC.glyph()).color(p.accent));
                ui.label(
                    RichText::new(format!(
                        "ForgeDock {version}{} is available",
                        if pre { " (pre-release)" } else { "" }
                    ))
                    .font(semibold(14.5)),
                );
                ui.label(RichText::new(format!("you have {VERSION}")).color(p.muted));
                widgets::right(ui, |ui| {
                    if widgets::ghost_button(ui, "Skip this version").clicked() {
                        self.pending.push(Action::SelfSkip);
                    }
                    if widgets::ghost_button(ui, "Later").clicked() {
                        self.pending.push(Action::SelfLater);
                    }
                    if widgets::primary_button(ui, &Icon::SYNC.with("Update now"), true).clicked() {
                        self.pending.push(Action::SelfUpdate);
                    }
                    if widgets::ghost_button(ui, "What's new").clicked() {
                        self.pending.push(Action::SelfNotes);
                    }
                });
            });
            if per_machine {
                ui.label(
                    RichText::new(
                        "ForgeDock is installed for all users, so Windows will ask for permission.",
                    )
                    .size(12.5)
                    .color(p.muted),
                );
            }
        });
    }

    /// The entry at the top of the Updates page.
    pub(super) fn self_card(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let Some(offer) = self.self_offer.clone() else {
            return;
        };
        let busy = self.self_job.is_some();
        let size = self
            .self_layout
            .as_ref()
            .and_then(|l| selfupdate::pick_asset(&offer.release, l).ok())
            .map(|a| format!("  ·  {}", human_size(a.size)))
            .unwrap_or_default();
        widgets::card(ui, |ui| {
            widgets::row(ui, 48.0, |ui| {
                if let Some(logo) = &self.logo {
                    ui.add(egui::Image::new(logo).fit_to_exact_size(vec2(48.0, 48.0)));
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("ForgeDock").font(semibold(16.0)));
                        widgets::badge(ui, "This app", p.accent);
                    });
                    ui.label(
                        RichText::new(format!(
                            "{VERSION} → {}  ·  released {}{size}",
                            offer.version(),
                            offer.release.date()
                        ))
                        .size(12.5)
                        .color(p.muted),
                    );
                });
                widgets::right(ui, |ui| {
                    if widgets::primary_button(
                        ui,
                        &Icon::SYNC.with(&format!("Update to {}", offer.version())),
                        !busy,
                    )
                    .clicked()
                    {
                        self.pending.push(Action::SelfUpdate);
                    }
                    if widgets::ghost_button(ui, "What's new").clicked() {
                        self.pending.push(Action::SelfNotes);
                    }
                });
            });
        });
        ui.add_space(6.0);
    }

    /// The card in Settings.
    pub(super) fn self_settings(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        widgets::card(ui, |ui| {
            widgets::section(ui, "FORGEDOCK UPDATES");
            let mut check = self.settings.self_check;
            if ui
                .checkbox(&mut check, "Check for ForgeDock updates automatically")
                .changed()
            {
                self.settings.self_check = check;
                self.save_settings();
            }
            let mut install = self.settings.self_install;
            if ui
                .checkbox(&mut install, "Install ForgeDock updates automatically")
                .changed()
            {
                self.settings.self_install = install;
                self.save_settings();
            }
            let mut beta = self.settings.self_beta;
            if ui
                .checkbox(&mut beta, "Include beta versions (pre-releases)")
                .changed()
            {
                self.settings.self_beta = beta;
                self.save_settings();
            }
            ui.add_space(4.0);
            widgets::row(ui, 36.0, |ui| {
                let busy = self.self_checking || self.self_job.is_some();
                if widgets::primary_button(
                    ui,
                    &Icon::REFRESH.with("Check now"),
                    !busy && !self.demo,
                )
                .clicked()
                {
                    self.pending.push(Action::SelfCheck);
                }
                if self.self_offer.is_some() && widgets::ghost_button(ui, "What's new").clicked() {
                    self.pending.push(Action::SelfNotes);
                }
                ui.label(RichText::new(self.self_status()).color(p.muted));
            });
            if let Some(skip) = self.settings.self_skip.clone() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Version {skip} is skipped; newer ones are offered."
                        ))
                        .color(p.muted),
                    );
                    if widgets::ghost_button(ui, "Offer it again").clicked() {
                        self.settings.self_skip = None;
                        self.save_settings();
                    }
                });
            }
            let how = match &self.self_layout {
                Some(l) => l.describe(),
                None if self.demo => "Demo mode".into(),
                None => "Not known".into(),
            };
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "This copy: {how}. An installed copy is updated by running the new setup \
                         silently; a portable copy or a single EXE swaps in the new files and \
                         keeps the old ones until the new version has started. Files are checked \
                         against the size and SHA-256 GitHub publishes, and the digital signature \
                         must match. Your settings are kept."
                    ))
                    .color(p.muted),
                )
                .wrap(),
            );
        });
    }

    /// The lines in About.
    pub(super) fn self_about(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        ui.horizontal(|ui| {
            let busy = self.self_checking || self.self_job.is_some();
            if widgets::ghost_button(ui, &Icon::REFRESH.with("Check for updates")).clicked()
                && !busy
            {
                self.pending.push(Action::SelfCheck);
            }
            ui.label(RichText::new(self.self_status()).color(p.muted));
        });
    }

    /// "What's new": the release notes of the offered version.
    pub(super) fn self_notes_dialog(&mut self, ctx: &egui::Context) {
        if !self.self_notes {
            return;
        }
        let Some(offer) = self.self_offer.clone() else {
            self.self_notes = false;
            return;
        };
        let p = pal_ctx(ctx);
        let max_h = (ctx.screen_rect().height() - 260.0).max(200.0);
        let mut close = false;
        let busy = self.self_job.is_some();
        let modal = egui::Modal::new(egui::Id::new("self-notes"))
            .frame(Self::modal_frame(ctx, 22))
            .show(ctx, |ui| {
                ui.set_width(620.0);
                ui.label(
                    RichText::new(format!("What's new in ForgeDock {}", offer.version()))
                        .font(semibold(20.0)),
                );
                let date = offer.release.date();
                ui.label(
                    RichText::new(format!(
                        "Released {}{}  ·  you have {VERSION}",
                        if date.is_empty() { "recently".into() } else { date },
                        if offer.prerelease { "  ·  pre-release" } else { "" }
                    ))
                    .color(p.muted),
                );
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| notes(ui, &offer.release.notes));
                if self.per_machine() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "ForgeDock is installed for all users, so Windows will ask for permission.",
                        )
                        .color(p.muted),
                    );
                }
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 36.0),
                    ELayout::right_to_left(Align::Center),
                    |ui| {
                        if widgets::primary_button(ui, &Icon::SYNC.with("Update now"), !busy)
                            .clicked()
                        {
                            self.pending.push(Action::SelfUpdate);
                            close = true;
                        }
                        if widgets::ghost_button(ui, "Close").clicked() {
                            close = true;
                        }
                        if widgets::ghost_button(ui, "Release page").clicked() {
                            self.pending.push(Action::Url(offer.release.page.clone()));
                        }
                    },
                );
            });
        if close || modal.should_close() {
            self.self_notes = false;
        }
    }
}
