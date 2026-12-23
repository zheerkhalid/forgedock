//! The "Other free apps" section: free software by other people, fetched
//! from its official sources. Cards, the banner, and the dialogs that ask
//! before anything is downloaded and again before an installer runs.

use super::app::{Action, App, CDialog, CState, Method, Source};
use super::theme::{pal, pal_ctx, regular, semibold, Icon};
use super::widgets;
use crate::actions::human_size;
use crate::community::{self, Entry, FileInfo};
use crate::queue::Scope;
use eframe::egui::{
    self, pos2, vec2, Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Ui,
};

/// The compact list: rows this tall, this far apart, at least this wide.
pub const ROW_HEIGHT: f32 = 74.0;
pub const ROW_GAP: f32 = 10.0;
pub const ROW_MIN_WIDTH: f32 = 420.0;

/// How many columns of rows fit in `width` (one to three).
pub fn compact_columns(width: f32) -> usize {
    (((width + ROW_GAP) / (ROW_MIN_WIDTH + ROW_GAP)).floor() as usize).clamp(1, 3)
}

/// Where column `i` of a line of rows goes: `width` wide, `ROW_GAP` apart.
pub fn cell_rect(line: Rect, i: usize, width: f32) -> Rect {
    Rect::from_min_size(
        pos2(line.min.x + i as f32 * (width + ROW_GAP), line.min.y),
        vec2(width, ROW_HEIGHT),
    )
}

/// Where the parts of a row go.
pub struct RowLayout {
    pub tick: Rect,
    pub icon: Rect,
    pub line1: Pos2,
    pub line2: Pos2,
    pub line3: Pos2,
    pub text_w: f32,
    pub button: Rect,
}

pub fn row_layout(rect: Rect) -> RowLayout {
    let pad = 12.0;
    let tick = Rect::from_center_size(
        pos2(rect.left() + pad + 10.0, rect.center().y),
        vec2(20.0, 20.0),
    );
    let icon = Rect::from_min_size(
        pos2(tick.right() + 10.0, rect.center().y - 20.0),
        vec2(40.0, 40.0),
    );
    let text_x = icon.right() + 12.0;
    let button = Rect::from_min_max(
        pos2(rect.right() - pad - 118.0, rect.top() + 8.0),
        pos2(rect.right() - pad, rect.bottom() - 8.0),
    );
    RowLayout {
        tick,
        icon,
        line1: pos2(text_x, rect.top() + 9.0),
        line2: pos2(text_x, rect.top() + 32.0),
        line3: pos2(text_x, rect.top() + 52.0),
        text_w: (button.left() - 10.0 - text_x).max(60.0),
        button,
    }
}

/// A smaller button for the rows.
fn compact_button(ui: &mut Ui, text: &str, primary: bool) -> egui::Response {
    let p = pal(ui);
    let (fill, fg, stroke) = if primary {
        let fill = if p.dark {
            Color32::from_rgb(0x6d, 0x5d, 0xf5)
        } else {
            p.accent
        };
        (fill, p.on_accent, Stroke::NONE)
    } else {
        (Color32::TRANSPARENT, p.text, Stroke::new(1.0_f32, p.border))
    };
    ui.add(
        egui::Button::new(RichText::new(text).font(semibold(13.0)).color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(7))
            .min_size(vec2(0.0, 30.0)),
    )
}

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
        let shown: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Tick apps to install several at once, one after the other.")
                    .size(12.5)
                    .color(p.faint),
            );
            self.selection_tools(ui, Scope::Other, &shown);
        });
        ui.add_space(4.0);
        self.selection_bar(ui, Scope::Other);
        egui::ScrollArea::vertical()
            .id_salt("community")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let avail = ui.available_width() - 8.0;
                let cols = compact_columns(avail);
                let width = ((avail - ROW_GAP * (cols as f32 - 1.0)) / cols as f32).floor();
                for chunk in entries.chunks(cols) {
                    // Each row gets an exact cell. A horizontal layout would let
                    // the buttons inside a row move the cursor and eat the gap.
                    let (_, line) = ui.allocate_space(vec2(avail, ROW_HEIGHT));
                    for (i, e) in chunk.iter().enumerate() {
                        let cell = cell_rect(line, i, width);
                        ui.scope_builder(egui::UiBuilder::new().max_rect(cell), |ui| {
                            self.c_row(ui, e, width);
                        });
                    }
                    ui.add_space(ROW_GAP - ui.spacing().item_spacing.y);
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

    pub(super) fn c_icon(&mut self, ctx: &egui::Context, e: &Entry) -> Option<egui::TextureHandle> {
        if let Some(t) = self.c_icons.get(&e.id) {
            return Some(t.clone());
        }
        if e.icon.is_empty() {
            None
        } else {
            self.image(ctx, &e.icon, true)
        }
    }

    /// One app in the compact list: tick, icon, name with its licence,
    /// one line of description, publisher, version and size, and a button.
    /// The row opens the app's page.
    fn c_row(&mut self, ui: &mut Ui, e: &Entry, width: f32) {
        let p = pal(ui);
        let (rect, resp) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let fill = if resp.hovered() { p.hover } else { p.card };
        let radius = CornerRadius::same(10);
        let selected = self.is_selected(Scope::Other, &e.id);
        ui.painter().rect_filled(rect, radius, fill);
        ui.painter().rect_stroke(
            rect,
            radius,
            Stroke::new(
                1.0_f32,
                if selected {
                    p.accent.gamma_multiply(0.8)
                } else if resp.hovered() {
                    p.faint
                } else {
                    p.border
                },
            ),
            StrokeKind::Inside,
        );
        let l = row_layout(rect);
        // The tick, only where installing or updating is possible.
        let mut ticked = false;
        if self.other_pick(&e.id).is_some() || selected {
            ticked = self.tick_box(ui, l.tick, Scope::Other, &e.id);
        }
        let tex = self.c_icon(ui.ctx(), e);
        widgets::paint_icon(ui, l.icon, &e.name, e.accent(), tex.as_ref());
        // Line 1: name and licence.
        let name = widgets::galley(ui, &e.name, semibold(15.0), p.text, l.text_w * 0.62, 1);
        let name_w = name.size().x;
        ui.painter().galley(l.line1, name, p.text);
        let badge_x = l.line1.x + name_w + 8.0;
        let lic = e.licence_badge();
        let lic_color = if lic == "Freeware" { p.pink } else { p.ok };
        widgets::paint_badge(ui, pos2(badge_x, l.line1.y + 10.0), lic, lic_color);
        // Line 2: what it does.
        let desc = widgets::galley(ui, &e.description, regular(13.0), p.muted, l.text_w, 1);
        ui.painter().galley(l.line2, desc, p.muted);
        // Line 3: publisher, version, size, state.
        let latest = self.c_latest.get(&e.id);
        let mut facts = vec![e.author.clone()];
        if let Some(lt) = latest {
            facts.push(format!("v{}", lt.version));
            if let Some(size) = lt
                .setup
                .as_ref()
                .or(lt.portable.as_ref())
                .and_then(|f| f.size)
            {
                facts.push(human_size(size));
            }
        }
        if let Some(f) = self.c_found.get(&e.id) {
            facts.push(format!("installed {}", f.version));
        }
        let meta = widgets::galley(
            ui,
            &facts.join("  ·  "),
            regular(12.0),
            p.faint,
            l.text_w,
            1,
        );
        ui.painter().galley(l.line3, meta, p.faint);
        // The button or the state, on the right.
        let mut clicked_button = false;
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(l.button)
                .layout(Layout::right_to_left(Align::Center)),
            |ui| {
                clicked_button = self.c_row_action(ui, e);
            },
        );
        if resp.clicked() && !ticked && !clicked_button {
            self.c_page = Some(e.id.clone());
        }
    }

    /// The right-hand side of a row: progress, or the one most useful button.
    fn c_row_action(&mut self, ui: &mut Ui, e: &Entry) -> bool {
        let p = pal(ui);
        if let Some((text, color)) = self.queue_badge(ui, Scope::Other, &e.id) {
            widgets::badge(ui, &text, color);
            return false;
        }
        if let Some(job) = self.c_jobs.get(&e.id) {
            let done = job.progress.load(std::sync::atomic::Ordering::Relaxed);
            let text = if job.total > 0 {
                format!(
                    "Downloading {:.0}%",
                    (done as f32 / job.total as f32 * 100.0).min(100.0)
                )
            } else {
                format!("Downloading {}", human_size(done))
            };
            widgets::badge(ui, &text, p.accent);
            return false;
        }
        if self.c_installing.contains(&e.id) {
            widgets::badge(ui, "Installing…", p.accent);
            return false;
        }
        let state = self.c_state(e);
        let (label, action, primary) = match state {
            CState::NotInstalled => (
                Icon::DOWNLOAD.with("Install"),
                Action::CInstall(e.id.clone()),
                true,
            ),
            CState::Update => (
                Icon::SYNC.with("Update"),
                Action::CUpdate(e.id.clone()),
                true,
            ),
            CState::Installed => (Icon::PLAY.with("Open"), Action::COpen(e.id.clone()), false),
            CState::NoDownload => {
                widgets::badge(ui, "No Windows download", p.pink);
                return false;
            }
        };
        let r = compact_button(ui, &label, primary);
        if r.clicked() {
            self.pending.push(action);
            return true;
        }
        false
    }

    // ----------------------------------------------------------------------------------
    // An app's page
    // ----------------------------------------------------------------------------------

    pub(super) fn c_app_page(&mut self, ui: &mut Ui, e: &Entry) {
        let p = pal(ui);
        let state = self.c_state(e);
        let latest = self.c_latest.get(&e.id).cloned();
        let found = self.c_found.get(&e.id).cloned();
        egui::ScrollArea::vertical()
            .id_salt("community-page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width() - 8.0);
                widgets::card(ui, |ui| {
                    widgets::row(ui, 80.0, |ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(80.0, 80.0), Sense::hover());
                        let tex = self.c_icon(ui.ctx(), e);
                        widgets::paint_icon(ui, rect, &e.name, e.accent(), tex.as_ref());
                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&e.name).font(semibold(26.0)));
                                let lic = e.licence_badge();
                                widgets::badge(
                                    ui,
                                    lic,
                                    if lic == "Freeware" { p.pink } else { p.ok },
                                );
                                if let Some((text, color)) =
                                    self.queue_badge(ui, Scope::Other, &e.id)
                                {
                                    widgets::badge(ui, &text, color);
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
                                .size(13.0)
                                .color(p.muted),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(RichText::new(&e.description).size(14.5)).wrap());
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
                    ui.add_space(4.0);
                    widgets::row(ui, 36.0, |ui| self.c_buttons(ui, e, state));
                });
                ui.add_space(4.0);
                widgets::card(ui, |ui| {
                    widgets::section(ui, "DETAILS");
                    let file = latest
                        .as_ref()
                        .and_then(|l| l.setup.clone().or(l.portable.clone()));
                    let checked = match &file {
                        Some(f) => match (&f.sha256, f.checksum_from.is_empty()) {
                            (Some(_), false) => format!("SHA-256 published by {}", f.checksum_from),
                            (Some(_), true) => "SHA-256 published with the file".into(),
                            (None, _) if !e.signer.is_empty() => {
                                "No checksum is published: the publisher's signature is required"
                                    .into()
                            }
                            (None, _) => "Size only".into(),
                        },
                        None => String::new(),
                    };
                    let quiet = if e.quick_args().is_empty() {
                        "Not documented by the publisher: its setup opens normally".to_string()
                    } else {
                        format!("{} (documented by {})", e.quick_args(), e.author)
                    };
                    let rows: Vec<(&str, String)> = vec![
                        (
                            "Latest version",
                            match &latest {
                                Some(l) if !l.date().is_empty() => {
                                    format!("{} ({})", l.version, l.date())
                                }
                                Some(l) => l.version.clone(),
                                None if self.c_checking => "Checking…".into(),
                                None => "—".into(),
                            },
                        ),
                        (
                            "Installed",
                            match &found {
                                Some(f) => format!(
                                    "{} ({})",
                                    f.version,
                                    if f.portable.is_some() {
                                        "portable"
                                    } else if f.per_user {
                                        "this user"
                                    } else {
                                        "all users"
                                    }
                                ),
                                None => "Not installed".into(),
                            },
                        ),
                        (
                            "Download",
                            file.as_ref()
                                .map(|f| match f.size {
                                    Some(s) => format!("{}, {}", f.name, human_size(s)),
                                    None => f.name.clone(),
                                })
                                .unwrap_or_default(),
                        ),
                        ("Comes from", e.source_label()),
                        ("Checked with", checked),
                        (
                            "Signature",
                            if e.signer.is_empty() {
                                "Checked by Windows; the publisher does not sign with a fixed name"
                                    .into()
                            } else {
                                format!("Must be signed by {}", e.signer)
                            },
                        ),
                        ("Quiet install", quiet),
                        ("Licence", e.licence.clone()),
                    ];
                    Self::fact_grid(ui, &rows);
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        let mut link = |ui: &mut Ui, label: &str, url: &str| {
                            if url.is_empty() {
                                return;
                            }
                            let r = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(label).size(13.0).color(p.accent),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(url);
                            if r.clicked() {
                                self.pending.push(Action::CUrl(url.to_string()));
                            }
                        };
                        link(ui, &Icon::GLOBE.with("Website"), &e.homepage);
                        if e.source != e.homepage {
                            link(ui, &Icon::LINK.with("Source"), &e.source);
                        }
                        link(
                            ui,
                            &Icon::DOCUMENT.with("Quiet-install documentation"),
                            &e.quiet_doc,
                        );
                    });
                });
                if let Some(l) = latest.as_ref().filter(|l| !l.notes.trim().is_empty()) {
                    ui.add_space(4.0);
                    widgets::card(ui, |ui| {
                        widgets::section(
                            ui,
                            &format!("WHAT'S NEW IN {}", l.version.to_uppercase()),
                        );
                        for (heading, bullet, text) in
                            crate::github::note_lines(&l.notes).into_iter().take(40)
                        {
                            if heading {
                                ui.label(RichText::new(text).font(semibold(14.5)));
                            } else if bullet {
                                ui.horizontal_top(|ui| {
                                    ui.label(RichText::new("•").color(p.accent));
                                    ui.add(egui::Label::new(text).wrap());
                                });
                            } else {
                                ui.add(egui::Label::new(text).wrap());
                            }
                        }
                    });
                }
                ui.add_space(10.0);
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
                sha256,
                signature,
                quick,
            } => self.confirm_run(ctx, id, path, sha256, signature, quick),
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
                    format!(
                        "Checked after the download; it must be signed by {}",
                        e.signer
                    )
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
        let version = latest
            .as_ref()
            .map(|l| l.version.clone())
            .unwrap_or_default();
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
        sha256: Option<String>,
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
                        (
                            "Checks",
                            if sha256.is_some() {
                                "Size and published SHA-256 match".into()
                            } else if e.signer.trim().is_empty() {
                                "Size matches; no SHA-256 is published".into()
                            } else {
                                "No SHA-256 is published; the signature is checked".into()
                            },
                        ),
                    ],
                );
                ui.horizontal(|ui| {
                    ui.label(RichText::new(sig_icon.glyph()).color(sig_color));
                    ui.label(
                        RichText::new(signature.describe())
                            .font(semibold(14.5))
                            .color(sig_color),
                    );
                });
                match &verdict {
                    Err(why) => {
                        ui.add(egui::Label::new(RichText::new(why).color(p.danger)).wrap());
                    }
                    Ok(()) => {
                        let how = if quick {
                            format!(
                                "It runs with {}'s quick-install switches ({}).",
                                e.author,
                                e.quick_args()
                            )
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
            Some(true) if self.c_run_installer(ctx, &id, &path, sha256.as_deref(), quick) => None,
            Some(false) => {
                let _ = std::fs::remove_file(&path);
                None
            }
            // Not now: the question stays until it can run.
            _ => Some(CDialog::Run {
                id,
                path,
                sha256,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The list area of the 1280 x 800 window: about 1000 x 560 points under
    /// the header, banner and category chips.
    const LIST: (f32, f32) = (1000.0, 560.0);

    #[test]
    fn columns_keep_their_gap() {
        let line = Rect::from_min_size(pos2(0.0, 0.0), vec2(LIST.0, ROW_HEIGHT));
        let cols = compact_columns(LIST.0);
        let width = ((LIST.0 - ROW_GAP * (cols as f32 - 1.0)) / cols as f32).floor();
        for i in 1..cols {
            let gap = cell_rect(line, i, width).left() - cell_rect(line, i - 1, width).right();
            assert_eq!(gap, ROW_GAP);
        }
        assert!(cell_rect(line, cols - 1, width).right() <= line.right());
    }

    #[test]
    fn columns_follow_the_width() {
        assert_eq!(compact_columns(400.0), 1);
        assert_eq!(compact_columns(LIST.0), 2);
        assert_eq!(compact_columns(1400.0), 3);
        assert_eq!(compact_columns(4000.0), 3, "never more than three");
    }

    #[test]
    fn about_three_times_as_many_apps_per_screen() {
        // Before 1.4.0: cards at least 440 wide and about 230 tall.
        let old_cols = (((LIST.0 + 14.0) / (440.0 + 14.0)).floor()).max(1.0);
        let old = old_cols * (LIST.1 / (230.0 + 6.0));
        let cols = compact_columns(LIST.0) as f32;
        let new = cols * (LIST.1 / (ROW_HEIGHT + ROW_GAP));
        let ratio = new / old;
        assert!(
            (2.0..=4.0).contains(&ratio),
            "{new:.1} rows vs {old:.1} cards: {ratio:.2}x"
        );
    }

    #[test]
    fn row_parts_do_not_overlap() {
        for width in [ROW_MIN_WIDTH, 495.0, 700.0] {
            let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(width, ROW_HEIGHT));
            let l = row_layout(rect);
            assert!(
                rect.contains_rect(l.tick)
                    && rect.contains_rect(l.icon)
                    && rect.contains_rect(l.button)
            );
            assert!(l.tick.right() < l.icon.left());
            assert!(l.icon.right() < l.line1.x);
            assert!(
                l.line1.x + l.text_w < l.button.left(),
                "text stops before the button"
            );
            assert!(l.text_w >= 150.0, "room for a readable line at {width}");
            // Three lines of text, top to bottom, inside the row.
            assert!(l.line1.y < l.line2.y && l.line2.y < l.line3.y);
            assert!(l.line3.y + 15.0 <= rect.bottom());
        }
    }
}
