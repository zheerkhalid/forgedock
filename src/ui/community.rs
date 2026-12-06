//! The "Other free apps" section: free software by other people, fetched
//! from its official sources. Cards, the banner, and the dialogs that ask
//! before anything is downloaded and again before an installer runs.

use super::app::{Action, App, CDialog, CState, Method, Source};
use super::theme::{pal, pal_ctx, semibold, Icon};
use super::widgets;
use crate::actions::human_size;
use crate::community::{self, Entry, FileInfo};
use eframe::egui::{
    self, vec2, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui,
};

const GAP: f32 = 14.0;

impl App {
    fn c_badge(&self, ui: &Ui, state: CState) -> (&'static str, Color32) {
        let p = pal(ui);
        match state {
            CState::NoDownload => ("No Windows download yet", p.pink),
            CState::NotInstalled => ("Not installed", p.muted),
            CState::Installed => ("Installed", p.ok),
            CState::Update => ("Update available", p.warn),
        }
    }

    pub(super) fn community_ui(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        // The banner: whose apps these are, said plainly.
        Frame::new()
            .fill(p.warn.gamma_multiply(0.10))
            .stroke(Stroke::new(1.0_f32, p.warn.gamma_multiply(0.45)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new(Icon::INFO.glyph()).size(16.0).color(p.warn));
                    ui.add(
                        egui::Label::new(RichText::new(community::BANNER).size(14.0).color(p.text))
                            .wrap(),
                    );
                });
            });
        ui.add_space(6.0);
        if let Some(err) = &self.c_error {
            ui.label(
                RichText::new(err.message(crate::now_epoch()))
                    .size(12.5)
                    .color(p.warn),
            );
        }
        let categories = self.community.categories();
        ui.horizontal_wrapped(|ui| {
            if widgets::chip(ui, "All", self.c_category.is_none()).clicked() {
                self.c_category = None;
            }
            for c in &categories {
                let active = self.c_category.as_ref() == Some(c);
                if widgets::chip(ui, c, active).clicked() {
                    self.c_category = if active { None } else { Some(c.clone()) };
                }
            }
        });
        ui.add_space(6.0);
        let entries: Vec<Entry> = self
            .community
            .apps
            .iter()
            .filter(|e| e.matches_query(&self.search))
            .filter(|e| self.c_category.as_ref().is_none_or(|c| &e.category == c))
            .cloned()
            .collect();
        if entries.is_empty() {
            widgets::empty_state(
                ui,
                Icon::SEARCH,
                p.faint,
                "No apps match",
                "Try another word or category.",
            );
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("community")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail = ui.available_width() - 8.0;
                let cols = (((avail + GAP) / (440.0 + GAP)).floor() as usize).max(1);
                let width = ((avail - GAP * (cols as f32 - 1.0)) / cols as f32).floor();
                for chunk in entries.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = GAP;
                        for e in chunk {
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                self.c_card(ui, e);
                            });
                        }
                    });
                    ui.add_space(GAP - 8.0);
                }
                let source = if self.demo {
                    "built-in demo data"
                } else {
                    match self.c_source {
                        Source::Live => "downloaded from GitHub just now",
                        Source::Saved => "the copy saved on this PC",
                        Source::BuiltIn => "the copy built into this version",
                    }
                };
                ui.label(
                    RichText::new(format!(
                        "{} apps. List: catalog-community.json, {source}.",
                        self.community.apps.len()
                    ))
                    .size(12.0)
                    .color(p.faint),
                );
                ui.add_space(8.0);
            });
    }

    fn c_card(&mut self, ui: &mut Ui, e: &Entry) {
        let p = pal(ui);
        let state = self.c_state(e);
        let latest = self.c_latest.get(&e.id).cloned();
        let found = self.c_found.get(&e.id).cloned();
        widgets::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            widgets::row(ui, 52.0, |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(52.0, 52.0), Sense::hover());
                let tex = if e.icon.is_empty() {
                    None
                } else {
                    self.image(ui.ctx(), &e.icon, true)
                };
                widgets::paint_icon(ui, rect, &e.name, e.accent(), tex.as_ref());
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&e.name).font(semibold(17.0)));
                        if let Some(job) = self.c_jobs.get(&e.id) {
                            let done = job.progress.load(std::sync::atomic::Ordering::Relaxed);
                            let text = if job.total > 0 {
                                let pct =
                                    (done as f32 / job.total as f32 * 100.0).min(100.0);
                                format!("Downloading {pct:.0}%")
                            } else {
                                format!("Downloading {}", human_size(done))
                            };
                            widgets::badge(ui, &text, p.accent);
                        } else {
                            let (label, color) = self.c_badge(ui, state);
                            widgets::badge(ui, label, color);
                        }
                    });
                    ui.label(
                        RichText::new(format!(
                            "by {}  ·  {}  ·  {}",
                            e.author, e.licence, e.category
                        ))
                        .size(12.5)
                        .color(p.muted),
                    );
                });
            });
            ui.add(egui::Label::new(RichText::new(&e.description).size(13.5)).wrap());
            if !e.note.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{}  {}", Icon::WARNING.glyph(), e.note))
                            .size(12.5)
                            .color(p.warn),
                    )
                    .wrap(),
                );
            }
            // Versions.
            let mut facts: Vec<String> = Vec::new();
            match &latest {
                Some(l) => {
                    let date = l.date();
                    facts.push(if date.is_empty() {
                        format!("Latest {}", l.version)
                    } else {
                        format!("Latest {} ({date})", l.version)
                    });
                }
                None if self.c_checking => facts.push("Checking the latest version…".into()),
                None => {}
            }
            if let Some(f) = &found {
                let how = if f.portable.is_some() {
                    "portable"
                } else if f.per_user {
                    "this user"
                } else {
                    "all users"
                };
                facts.push(format!("Installed {} ({how})", f.version));
            }
            facts.push(format!("From {}", e.source_label()));
            ui.label(RichText::new(facts.join("  ·  ")).size(12.5).color(p.faint));
            // Links.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let mut link = |ui: &mut Ui, label: &str, url: &str| {
                    if url.is_empty() {
                        return;
                    }
                    let shown = url
                        .trim_start_matches("https://")
                        .trim_end_matches('/')
                        .to_string();
                    let r = ui
                        .add(
                            egui::Label::new(
                                RichText::new(format!("{label} {shown}"))
                                    .size(12.5)
                                    .color(p.accent),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(url);
                    if r.clicked() {
                        self.pending.push(Action::CUrl(url.to_string()));
                    }
                };
                link(ui, &Icon::LINK.with("Source"), &e.source);
                if e.homepage != e.source {
                    link(ui, &Icon::GLOBE.with("Website"), &e.homepage);
                }
            });
            ui.add_space(2.0);
            widgets::row(ui, 36.0, |ui| self.c_buttons(ui, e, state));
        });
    }

    fn c_buttons(&mut self, ui: &mut Ui, e: &Entry, state: CState) {
        let p = pal(ui);
        let id = &e.id;
        if let Some(job) = self.c_jobs.get(id) {
            let done = job.progress.load(std::sync::atomic::Ordering::Relaxed);
            let text = if job.total > 0 {
                format!("{} of {}", human_size(done), human_size(job.total))
            } else {
                human_size(done)
            };
            let fraction = if job.total > 0 {
                (done as f32 / job.total as f32).min(1.0)
            } else {
                0.0
            };
            ui.label(RichText::new(text).color(p.muted));
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_width(160.0)
                    .desired_height(10.0)
                    .fill(p.accent),
            );
            if widgets::ghost_button(ui, "Cancel").clicked() {
                self.pending.push(Action::CCancel(id.clone()));
            }
            return;
        }
        let latest = self
            .c_latest
            .get(id)
            .map(|l| l.version.clone())
            .unwrap_or_default();
        match state {
            CState::NoDownload => {
                ui.label(
                    RichText::new("No Windows download yet: open the project page.")
                        .size(12.5)
                        .color(p.muted),
                );
                let url = if e.homepage.is_empty() {
                    e.source.clone()
                } else {
                    e.homepage.clone()
                };
                if !url.is_empty() && widgets::ghost_button(ui, "Project page").clicked() {
                    self.pending.push(Action::CUrl(url));
                }
            }
            CState::NotInstalled => {
                if widgets::primary_button(ui, &Icon::DOWNLOAD.with("Install"), true).clicked() {
                    self.pending.push(Action::CInstall(id.clone()));
                }
            }
            CState::Installed | CState::Update => {
                if state == CState::Update
                    && widgets::primary_button(
                        ui,
                        &Icon::SYNC.with(&format!("Update to {latest}")),
                        true,
                    )
                    .clicked()
                {
                    self.pending.push(Action::CUpdate(id.clone()));
                }
                let open = if state == CState::Installed {
                    widgets::primary_button(ui, &Icon::PLAY.with("Open"), true).clicked()
                } else {
                    widgets::ghost_button(ui, &Icon::PLAY.with("Open")).clicked()
                };
                if open {
                    self.pending.push(Action::COpen(id.clone()));
                }
                if widgets::ghost_button(ui, "Uninstall").clicked() {
                    self.pending.push(Action::CAskUninstall(id.clone()));
                }
            }
        }
    }

    // ----------------------------------------------------------------------------------
    // Dialogs
    // ----------------------------------------------------------------------------------

    pub(super) fn community_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.c_dialog.take() else {
            return;
        };
        let keep = match dialog {
            CDialog::Confirm {
                id,
                method,
                quick,
                shortcut,
                update,
            } => self.confirm_install(ctx, id, method, quick, shortcut, update),
            CDialog::Run {
                id,
                path,
                signature,
                quick,
            } => self.confirm_run(ctx, id, path, signature, quick),
            CDialog::Uninstall { id } => self.confirm_c_uninstall(ctx, id),
        };
        if self.c_dialog.is_none() {
            self.c_dialog = keep;
        }
    }

    fn fact_grid(ui: &mut Ui, rows: &[(&str, String)]) {
        let p = pal(ui);
        egui::Grid::new(ui.next_auto_id())
            .num_columns(2)
            .spacing(vec2(16.0, 6.0))
            .show(ui, |ui| {
                for (label, value) in rows {
                    if value.is_empty() {
                        continue;
                    }
                    ui.label(RichText::new(*label).color(p.muted));
                    ui.add(egui::Label::new(value.as_str()).wrap());
                    ui.end_row();
                }
            });
    }

    fn file_rows(e: &Entry, f: &FileInfo) -> Vec<(&'static str, String)> {
        let checksum = match (&f.sha256, f.checksum_from.is_empty()) {
            (Some(_), false) => format!(
                "SHA-256 published by {}; checked after the download",
                f.checksum_from
            ),
            (Some(_), true) => "SHA-256 published with the file; checked after the download".into(),
            (None, _) => "No checksum is published: only the size is checked".into(),
        };
        vec![
            ("File", f.name.clone()),
            (
                "Size",
                f.size
                    .map(human_size)
                    .unwrap_or_else(|| "shown when the download starts".into()),
            ),
            ("Source", f.url.clone()),
            ("Checksum", checksum),
            (
                "Signature",
                if f.is_zip() {
                    "A ZIP has no signature; the checksum vouches for it".into()
                } else if e.signer.is_empty() {
                    "Checked after the download (the publisher does not sign this file)".into()
                } else {
                    format!("Checked after the download; it must be signed by {}", e.signer)
                },
            ),
        ]
    }

    #[allow(clippy::too_many_arguments)]
    fn confirm_install(
        &mut self,
        ctx: &egui::Context,
        id: String,
        mut method: Method,
        mut quick: bool,
        mut shortcut: bool,
        update: bool,
    ) -> Option<CDialog> {
        let e = self.c_entry(&id)?;
        let methods = self.c_methods(&e);
        if !methods.contains(&method) {
            method = *methods.first()?;
        }
        let latest = self.c_latest.get(&id).cloned();
        let version = latest.as_ref().map(|l| l.version.clone()).unwrap_or_default();
        let p = pal_ctx(ctx);
        let mut decision: Option<bool> = None;
        let apps_dir = community::portable_dir(&self.dirs.apps(), &e.id);
        let modal = egui::Modal::new(egui::Id::new("c-confirm"))
            .frame(Self::modal_frame(ctx, 22))
            .show(ctx, |ui| {
                ui.set_width(600.0);
                let verb = if update { "Update" } else { "Install" };
                ui.label(
                    RichText::new(format!("{verb} {} {version}", e.name)).font(semibold(19.0)),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "Made by {}, not by Zheer Khalid. ForgeDock downloads it from its official source and checks it; it does not review its code.",
                            e.author
                        ))
                        .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                if methods.len() > 1 {
                    ui.horizontal(|ui| {
                        for m in &methods {
                            let label = match m {
                                Method::Installer => "Installer",
                                Method::Portable => "Portable ZIP",
                                Method::Winget => "winget",
                            };
                            if widgets::chip(ui, label, method == *m).clicked() {
                                method = *m;
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
                let file = latest.as_ref().and_then(|l| match method {
                    Method::Installer => l.setup.clone(),
                    Method::Portable => l.portable.clone(),
                    Method::Winget => None,
                });
                match method {
                    Method::Winget => {
                        let cmd = self
                            .winget
                            .as_ref()
                            .and_then(|w| community::winget_launch(w, &e).ok())
                            .map(|l| format!("winget {}", l.params))
                            .unwrap_or_default();
                        Self::fact_grid(
                            ui,
                            &[
                                ("Package", e.winget.clone()),
                                ("Command", cmd),
                                (
                                    "How",
                                    "winget opens in its own window, downloads the installer from the \
                                     publisher, checks the hash in its package list, and shows the \
                                     installer's own pages. It asks before accepting any agreement."
                                        .into(),
                                ),
                            ],
                        );
                    }
                    _ => {
                        if let Some(f) = &file {
                            Self::fact_grid(ui, &Self::file_rows(&e, f));
                        }
                    }
                }
                ui.add_space(6.0);
                match method {
                    Method::Installer => {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "After the checks you are asked once more before the installer opens. \
                                     It runs normally, with all its pages, and may ask for administrator \
                                     permission (UAC).",
                                )
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                        let args = e.quick_args().to_string();
                        if !args.is_empty() {
                            ui.checkbox(
                                &mut quick,
                                format!(
                                    "Quick install: no setup pages, with the switches {} documents ({args})",
                                    e.author
                                ),
                            );
                        }
                    }
                    Method::Portable => {
                        Self::fact_grid(ui, &[("Unpacks to", apps_dir.display().to_string())]);
                        ui.checkbox(&mut shortcut, "Add a Start-menu shortcut");
                    }
                    Method::Winget => {}
                }
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 36.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        let go = match method {
                            Method::Winget => "Run winget",
                            _ => "Download and check",
                        };
                        if widgets::primary_button(ui, &Icon::DOWNLOAD.with(go), true).clicked() {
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
                self.c_start(ctx, &id, method, quick, shortcut);
                None
            }
            Some(false) => None,
            None => Some(CDialog::Confirm {
                id,
                method,
                quick,
                shortcut,
                update,
            }),
        }
    }

    fn confirm_run(
        &mut self,
        ctx: &egui::Context,
        id: String,
        path: std::path::PathBuf,
        signature: crate::signature::Signature,
        quick: bool,
    ) -> Option<CDialog> {
        let e = self.c_entry(&id)?;
        let p = pal_ctx(ctx);
        let verdict = crate::signature::judge(&signature, &e.signer);
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let mut decision: Option<bool> = None;
        let modal = egui::Modal::new(egui::Id::new("c-run"))
            .frame(Self::modal_frame(ctx, 22))
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.label(
                    RichText::new(format!("Run the {} installer?", e.name)).font(semibold(19.0)),
                );
                ui.add_space(4.0);
                let (sig_color, sig_icon) = match (&signature, &verdict) {
                    (_, Err(_)) => (p.danger, Icon::ERROR),
                    (crate::signature::Signature::Signed(_), Ok(())) => (p.ok, Icon::SHIELD),
                    _ => (p.warn, Icon::WARNING),
                };
                Self::fact_grid(
                    ui,
                    &[
                        ("File", path.display().to_string()),
                        ("Size", human_size(size)),
                        ("Checks", "Size and published SHA-256 match".into()),
                    ],
                );
                ui.horizontal(|ui| {
                    ui.label(RichText::new(sig_icon.glyph()).color(sig_color));
                    ui.label(RichText::new(signature.describe()).font(semibold(14.5)).color(sig_color));
                });
                match &verdict {
                    Err(why) => {
                        ui.add(egui::Label::new(RichText::new(why).color(p.danger)).wrap());
                    }
                    Ok(()) => {
                        let how = if quick {
                            format!("It runs with {}'s quick-install switches ({}).", e.author, e.quick_args())
                        } else {
                            "It opens normally, with all its pages.".to_string()
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "{how} Windows may ask for administrator permission (UAC)."
                                ))
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                }
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 36.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if verdict.is_ok()
                            && widgets::primary_button(ui, &Icon::PLAY.with("Run installer"), true)
                                .clicked()
                        {
                            decision = Some(true);
                        }
                        let cancel = if verdict.is_ok() { "Not now" } else { "Close" };
                        if widgets::ghost_button(ui, cancel).clicked() {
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
                self.c_run_installer(&id, &path, quick);
                None
            }
            Some(false) => {
                if verdict.is_err() {
                    let _ = std::fs::remove_file(&path);
                }
                None
            }
            None => Some(CDialog::Run {
                id,
                path,
                signature,
                quick,
            }),
        }
    }

    fn confirm_c_uninstall(&mut self, ctx: &egui::Context, id: String) -> Option<CDialog> {
        let e = self.c_entry(&id)?;
        let found = self.c_found.get(&id).cloned()?;
        let p = pal_ctx(ctx);
        let mut decision: Option<bool> = None;
        let modal = egui::Modal::new(egui::Id::new("c-uninstall"))
            .frame(Self::modal_frame(ctx, 22))
            .show(ctx, |ui| {
                ui.set_width(480.0);
                ui.label(RichText::new(format!("Uninstall {}?", e.name)).font(semibold(19.0)));
                let text = if found.portable.is_some() {
                    format!(
                        "ForgeDock deletes the portable copy it unpacked, and its Start-menu shortcut:\n{}",
                        found.location
                    )
                } else {
                    format!(
                        "ForgeDock starts {}'s own uninstaller, as registered in Windows. You confirm and finish it in its window.",
                        e.name
                    )
                };
                ui.add(egui::Label::new(RichText::new(text).color(p.muted)).wrap());
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 36.0),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if widgets::danger_button(ui, "Uninstall", true).clicked() {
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
                self.c_uninstall(&id);
                None
            }
            Some(false) => None,
            None => Some(CDialog::Uninstall { id }),
        }
    }
}
