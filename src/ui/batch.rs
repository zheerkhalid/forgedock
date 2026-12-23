//! Installing several apps at once: the ticks on the cards and rows, "Select
//! all" and "Clear", the selection bar, and the queue panel that shows each
//! app's progress. The queue itself is `crate::queue`; the work of one item
//! is `crate::batch`.

use super::app::{App, AppState, CState, InstallPlan, Method};
use super::theme::{pal, pal_ctx, semibold, Icon};
use super::widgets;
use crate::actions::human_size;
use crate::batch::{ForgeJob, OtherJob, Payload, Worker};
use crate::github::AssetKind;
use crate::queue::{self, Op, Scope, Stage};
use eframe::egui::{
    self, vec2, Align2, Color32, CornerRadius, Frame, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui,
};
use std::sync::atomic::Ordering;

impl App {
    // ----------------------------------------------------------------------------------
    // Which apps can be ticked
    // ----------------------------------------------------------------------------------

    pub(super) fn queued(&self, scope: Scope, id: &str) -> bool {
        self.queue
            .lock()
            .map(|q| q.contains_active(scope, id))
            .unwrap_or(false)
    }

    pub(super) fn queue_busy(&self) -> bool {
        self.queue.lock().map(|q| q.busy()).unwrap_or(false)
    }

    /// What ticking a Forge app would do, if it can be ticked.
    pub(super) fn forge_pick(&self, id: &str) -> Option<Op> {
        let app = self.catalog.apps.iter().find(|a| a.id == id)?;
        let state = self.state(app);
        let downloadable = app.available()
            && app.needs_forgedock(crate::VERSION).is_none()
            && self
                .releases
                .get(id)
                .is_some_and(|r| r.asset(app, AssetKind::Setup).is_some());
        let busy = self.queued(Scope::Forge, id)
            || self.jobs.contains_key(id)
            || self.uninstalling.contains(id);
        queue::selectable(
            matches!(state, AppState::Installed | AppState::Update),
            state == AppState::Update,
            downloadable,
            busy,
        )
    }

    /// What ticking another free app would do, if it can be ticked. Only a
    /// download ForgeDock fetches itself counts (not winget).
    pub(super) fn other_pick(&self, id: &str) -> Option<Op> {
        let e = self.community.get(id)?;
        let methods = self.c_methods(e);
        let downloadable = methods
            .iter()
            .any(|m| matches!(m, Method::Installer | Method::Portable));
        let busy = self.queued(Scope::Other, id)
            || self.c_jobs.contains_key(id)
            || self.c_installing.contains(id);
        queue::selectable(
            self.c_found.contains_key(id),
            self.c_state(e) == CState::Update,
            downloadable,
            busy,
        )
    }

    pub(super) fn pick(&self, scope: Scope, id: &str) -> Option<Op> {
        match scope {
            Scope::Forge => self.forge_pick(id),
            Scope::Other => self.other_pick(id),
        }
    }

    pub(super) fn is_selected(&self, scope: Scope, id: &str) -> bool {
        self.selected.contains(&(scope, id.to_string()))
    }

    /// Drops ticks that no longer apply (installed meanwhile, queued...).
    pub(super) fn prune_selection(&mut self) {
        let keep: Vec<(Scope, String)> = self
            .selected
            .iter()
            .filter(|(s, id)| self.pick(*s, id).is_some())
            .cloned()
            .collect();
        self.selected = keep.into_iter().collect();
    }

    /// The ticked apps of a section in catalogue order: installs, updates.
    pub(super) fn picked(&self, scope: Scope) -> (Vec<String>, Vec<String>) {
        let ids: Vec<String> = match scope {
            Scope::Forge => self.catalog.apps.iter().map(|a| a.id.clone()).collect(),
            Scope::Other => self.community.apps.iter().map(|e| e.id.clone()).collect(),
        };
        let mut installs = Vec::new();
        let mut updates = Vec::new();
        for id in ids {
            if !self.is_selected(scope, &id) {
                continue;
            }
            match self.pick(scope, &id) {
                Some(Op::Install) => installs.push(id),
                Some(Op::Update) => updates.push(id),
                None => {}
            }
        }
        (installs, updates)
    }

    fn display_name(&self, scope: Scope, id: &str) -> String {
        match scope {
            Scope::Forge => self.find_app(id).map(|a| a.name),
            Scope::Other => self.c_entry(id).map(|e| e.name),
        }
        .unwrap_or_else(|| id.to_string())
    }

    /// The other free apps among `ids` whose installer has no documented
    /// quiet switch, so their own setup opens.
    fn own_window_names(&self, ids: &[String]) -> Vec<String> {
        ids.iter()
            .filter_map(|id| {
                let e = self.community.get(id)?;
                let portable = self.other_method(e) == Some(Method::Portable);
                (!portable && e.quick_args().is_empty()).then(|| e.name.clone())
            })
            .collect()
    }

    /// How a queued other free app is fetched: a portable copy stays
    /// portable; otherwise the installer, or the ZIP when there is no installer.
    fn other_method(&self, e: &crate::community::Entry) -> Option<Method> {
        let methods = self.c_methods(e);
        methods
            .into_iter()
            .find(|m| matches!(m, Method::Installer | Method::Portable))
    }

    // ----------------------------------------------------------------------------------
    // Putting apps in the queue
    // ----------------------------------------------------------------------------------

    /// While the queue runs, nothing else may start a setup.
    pub(super) fn refuse_while_queue(&mut self) -> bool {
        if self.queue_busy() {
            self.toast(
                "Apps are being installed one at a time. Try again when the queue has finished.",
                true,
            );
            return true;
        }
        false
    }

    fn payload(
        &self,
        scope: Scope,
        id: &str,
        op: Op,
        plan: Option<&InstallPlan>,
    ) -> Result<(String, bool, Payload), String> {
        match scope {
            Scope::Forge => {
                let app = self.find_app(id).ok_or("unknown app")?;
                if let Some(min) = app.needs_forgedock(crate::VERSION) {
                    return Err(format!(
                        "{} needs ForgeDock {min} or newer. Update ForgeDock first.",
                        app.name
                    ));
                }
                let release = self.releases.get(id);
                let asset = release
                    .and_then(|r| r.asset(&app, AssetKind::Setup))
                    .cloned()
                    .ok_or_else(|| format!("No download is known for {} yet.", app.name))?;
                let repo = app.repo_name().ok_or("no repository")?.to_string();
                let quiet = app.silent.is_some()
                    && match (op, plan) {
                        (Op::Install, Some(plan)) => plan.quiet,
                        (Op::Install, None) => true,
                        (Op::Update, _) => self.settings.quiet_updates,
                    };
                let payload = if self.demo {
                    Payload::Demo {
                        size: asset.size,
                        fail: None,
                    }
                } else {
                    let exe = self
                        .installed
                        .get(id)
                        .and_then(|inst| crate::installed::open_launch(inst, &app.assets.exe).ok())
                        .map(|l| std::path::PathBuf::from(l.file));
                    Payload::Forge(Box::new(ForgeJob {
                        want: release.map(|r| r.version()),
                        app: app.clone(),
                        asset,
                        repo,
                        quiet,
                        tasks: plan.map(|p| p.tasks.clone()),
                        exe,
                    }))
                };
                Ok((app.name, !quiet, payload))
            }
            Scope::Other => {
                let e = self.c_entry(id).ok_or("unknown app")?;
                let latest = self
                    .c_latest
                    .get(id)
                    .cloned()
                    .ok_or_else(|| format!("No download is known for {} yet.", e.name))?;
                let method = self
                    .other_method(&e)
                    .ok_or_else(|| format!("{} has no download ForgeDock can fetch.", e.name))?;
                let portable = method == Method::Portable;
                let file = if portable {
                    latest.portable.clone()
                } else {
                    latest.setup.clone()
                }
                .ok_or_else(|| format!("No download is known for {} yet.", e.name))?;
                let quick = !portable && !e.quick_args().is_empty();
                let own_window = !portable && !quick;
                let payload = if self.demo {
                    Payload::Demo {
                        size: file.size.unwrap_or(30 << 20),
                        fail: None,
                    }
                } else {
                    Payload::Other(Box::new(OtherJob {
                        entry: e.clone(),
                        file,
                        version: latest.version.clone(),
                        portable,
                        quick,
                    }))
                };
                let _ = op;
                Ok((e.name, own_window, payload))
            }
        }
    }

    /// Adds apps to the queue and starts it if needed.
    pub(super) fn enqueue(&mut self, ctx: &egui::Context, scope: Scope, ids: &[String], op: Op) {
        self.enqueue_with(ctx, scope, ids, op, None);
    }

    /// [`App::enqueue`] with what was chosen in the install panel.
    pub(super) fn enqueue_with(
        &mut self,
        ctx: &egui::Context,
        scope: Scope,
        ids: &[String],
        op: Op,
        plan: Option<InstallPlan>,
    ) {
        if ids.is_empty() || self.refuse_while_self_updating() {
            return;
        }
        if !self.uninstalling.is_empty() || !self.c_installing.is_empty() {
            self.toast(
                "Another install or removal is still running. Try again when it has finished, so \
                 that setups never run at the same time.",
                true,
            );
            return;
        }
        let mut added = 0;
        let mut problems = Vec::new();
        for id in ids {
            match self.payload(scope, id, op, plan.as_ref()) {
                Ok((name, own_window, payload)) => {
                    if let Ok(mut q) = self.queue.lock() {
                        if q.add(scope, id, &name, op, own_window, payload) {
                            added += 1;
                        }
                    }
                }
                Err(e) => problems.push(e),
            }
            self.selected.remove(&(scope, id.clone()));
        }
        if let Some(p) = problems.first() {
            self.toast(p.clone(), true);
        }
        if added > 0 {
            self.queue_open = true;
            self.queue_announced = false;
            self.start_worker(ctx);
        }
    }

    fn start_worker(&mut self, ctx: &egui::Context) {
        let claimed = self
            .queue
            .lock()
            .map(|mut q| q.claim_worker())
            .unwrap_or(false);
        if !claimed {
            return;
        }
        let shared = self.queue.clone();
        let worker = Worker {
            installers: self.dirs.installers(),
            logs: self.dirs.installers().join("logs"),
            apps_root: self.dirs.apps(),
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            queue::work(&shared, &worker, &|| ctx.request_repaint());
        });
    }

    /// Called every frame: look at the registry again when an item ended,
    /// say when the queue is done, and update ForgeDock itself if that was
    /// held back.
    pub(super) fn queue_tick(&mut self, ctx: &egui::Context) {
        let (ended, finished, summary, busy, only) = match self.queue.lock() {
            Ok(q) => {
                let s = q.summary();
                let only = match q.items.as_slice() {
                    [one] => Some((one.name.clone(), one.op, one.stage.clone())),
                    _ => None,
                };
                (s.done + s.failed, q.finished(), s, q.busy(), only)
            }
            Err(_) => return,
        };
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        if ended != self.queue_ended {
            self.queue_ended = ended;
            if !self.demo {
                self.registry = crate::installed::scan();
                self.recompute_installed();
            }
        }
        if finished && !self.queue_announced {
            self.queue_announced = true;
            let text = match &only {
                Some((name, op, stage)) => single_text(name, *op, stage),
                None => summary_text(&summary),
            };
            self.toast(text, summary.failed > 0);
            if self.self_after_queue {
                self.self_after_queue = false;
                self.self_update(ctx);
            }
        }
        self.prune_selection();
    }

    // ----------------------------------------------------------------------------------
    // Ticks, "Select all", the selection bar
    // ----------------------------------------------------------------------------------

    /// A tick box painted at `rect`; true when clicked.
    pub(super) fn tick_box(&mut self, ui: &mut Ui, rect: Rect, scope: Scope, id: &str) -> bool {
        let p = pal(ui);
        let on = self.is_selected(scope, id);
        let resp = ui
            .interact(
                rect.expand(4.0),
                ui.id().with(("tick", scope, id)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let resp = if on {
            resp.on_hover_text("Selected for installing")
        } else {
            resp.on_hover_text("Select to install with others")
        };
        let radius = CornerRadius::same(5);
        if on {
            ui.painter().rect_filled(rect, radius, p.accent);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                Icon::CHECK.glyph(),
                super::theme::regular(rect.height() * 0.62),
                p.on_accent,
            );
        } else {
            let fill = if resp.hovered() { p.hover } else { p.card };
            ui.painter().rect_filled(rect, radius, fill);
            ui.painter().rect_stroke(
                rect,
                radius,
                Stroke::new(1.5_f32, if resp.hovered() { p.accent } else { p.faint }),
                StrokeKind::Inside,
            );
        }
        if resp.clicked() {
            let key = (scope, id.to_string());
            if !self.selected.remove(&key) {
                self.selected.insert(key);
            }
            return true;
        }
        false
    }

    /// "Select all" (of what is shown) and "Clear".
    pub(super) fn selection_tools(&mut self, ui: &mut Ui, scope: Scope, shown: &[String]) {
        let can: Vec<String> = shown
            .iter()
            .filter(|id| self.pick(scope, id).is_some())
            .cloned()
            .collect();
        let any = self.selected.iter().any(|(s, _)| *s == scope);
        let all_on = !can.is_empty() && can.iter().all(|id| self.is_selected(scope, id));
        let r = ui
            .add_enabled(
                !can.is_empty() && !all_on,
                egui::Button::new(Icon::CHECK.with("Select all"))
                    .min_size(vec2(0.0, 30.0))
                    .corner_radius(CornerRadius::same(15)),
            )
            .on_hover_text("Tick every app shown here that can be installed or updated")
            .on_disabled_hover_text("Nothing here can be installed or updated right now");
        if r.clicked() {
            for id in can {
                self.selected.insert((scope, id));
            }
        }
        if ui
            .add_enabled(
                any,
                egui::Button::new("Clear")
                    .min_size(vec2(0.0, 30.0))
                    .corner_radius(CornerRadius::same(15)),
            )
            .clicked()
        {
            self.selected.retain(|(s, _)| *s != scope);
        }
    }

    /// The bar at the bottom of a section while apps are ticked.
    pub(super) fn selection_bar(&mut self, ui: &mut Ui, scope: Scope) {
        let (installs, updates) = self.picked(scope);
        if installs.is_empty() && updates.is_empty() {
            return;
        }
        let p = pal(ui);
        let forge_installs = if scope == Scope::Forge {
            installs.len()
        } else {
            0
        };
        let own: Vec<String> = if scope == Scope::Other {
            let mut all = installs.clone();
            all.extend(updates.iter().cloned());
            self.own_window_names(&all)
        } else {
            // Forge apps whose setup cannot run quietly (none today).
            installs
                .iter()
                .chain(updates.iter())
                .filter(|id| self.find_app(id).is_some_and(|a| a.silent.is_none()))
                .map(|id| self.display_name(scope, id))
                .collect()
        };
        let note = queue::bar_note(forge_installs, &own);
        let mut go: Option<Op> = None;
        let mut clear = false;
        egui::TopBottomPanel::bottom(ui.id().with(("selection-bar", scope)))
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin {
                left: 0,
                right: 8,
                top: 8,
                bottom: 0,
            }))
            .show_inside(ui, |ui| {
                Frame::new()
                    .fill(p.selected)
                    .stroke(Stroke::new(1.0_f32, p.accent.gamma_multiply(0.55)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        widgets::row(ui, 36.0, |ui| {
                            let n = installs.len() + updates.len();
                            ui.label(
                                RichText::new(format!("{n} selected"))
                                    .font(semibold(15.0))
                                    .color(p.text),
                            );
                            ui.add_space(6.0);
                            let warn = !own.is_empty();
                            let (icon, color) = if warn {
                                (Icon::WARNING, p.warn)
                            } else {
                                (Icon::INFO, p.muted)
                            };
                            ui.label(RichText::new(icon.glyph()).color(color));
                            let width = (ui.available_width() - 380.0).max(120.0);
                            let g = widgets::galley(
                                ui,
                                &note,
                                super::theme::regular(13.0),
                                if warn { p.text } else { p.muted },
                                width,
                                2,
                            );
                            ui.label(g).on_hover_text(&note);
                            widgets::right(ui, |ui| {
                                if !installs.is_empty()
                                    && widgets::primary_button(
                                        ui,
                                        &Icon::DOWNLOAD
                                            .with(&format!("Install {} selected", installs.len())),
                                        true,
                                    )
                                    .clicked()
                                {
                                    go = Some(Op::Install);
                                }
                                if !updates.is_empty() {
                                    let text = Icon::SYNC
                                        .with(&format!("Update {} selected", updates.len()));
                                    let clicked = if installs.is_empty() {
                                        widgets::primary_button(ui, &text, true).clicked()
                                    } else {
                                        widgets::ghost_button(ui, &text).clicked()
                                    };
                                    if clicked {
                                        go = Some(Op::Update);
                                    }
                                }
                                if widgets::ghost_button(ui, "Clear").clicked() {
                                    clear = true;
                                }
                            });
                        });
                    });
            });
        if clear {
            self.selected.retain(|(s, _)| *s != scope);
        }
        match go {
            Some(Op::Install) => self.enqueue(ui.ctx(), scope, &installs, Op::Install),
            Some(Op::Update) => self.enqueue(ui.ctx(), scope, &updates, Op::Update),
            None => {}
        }
    }

    /// A short state for a queued app (badges on cards and rows).
    pub(super) fn queue_badge(&self, ui: &Ui, scope: Scope, id: &str) -> Option<(String, Color32)> {
        let p = pal(ui);
        let q = self.queue.lock().ok()?;
        let item = q.get(scope, id)?;
        Some(match &item.stage {
            Stage::Waiting => ("Waiting in queue".to_string(), p.muted),
            Stage::Downloading => match item.fraction() {
                Some(f) => (format!("Downloading {:.0}%", f * 100.0), p.accent),
                None => ("Downloading…".to_string(), p.accent),
            },
            Stage::Verifying => ("Checking…".to_string(), p.accent),
            Stage::Installing => (
                if item.op == Op::Update {
                    "Updating…".to_string()
                } else {
                    "Installing…".to_string()
                },
                p.accent,
            ),
            _ => return None,
        })
    }

    // ----------------------------------------------------------------------------------
    // The queue panel
    // ----------------------------------------------------------------------------------

    pub(super) fn queue_panel(&mut self, ctx: &egui::Context) {
        let rows: Vec<RowView> = match self.queue.lock() {
            Ok(q) if !q.items.is_empty() => q
                .items
                .iter()
                .map(|i| RowView {
                    scope: i.scope,
                    id: i.id.clone(),
                    name: i.name.clone(),
                    op: i.op,
                    stage: i.stage.clone(),
                    fraction: i.fraction(),
                    done: i.progress.load(Ordering::Relaxed),
                    total: i.total,
                    own_window: i.own_window,
                    chosen: matches!(&i.payload, Payload::Forge(j) if j.tasks.is_some()),
                })
                .collect(),
            _ => return,
        };
        let (summary, finished) = {
            let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            (q.summary(), q.finished())
        };
        let p = pal_ctx(ctx);
        let mut cancel: Vec<(Scope, String)> = Vec::new();
        let mut cancel_all = false;
        let mut again: Option<(Scope, String, Op)> = None;
        let mut details: Option<(String, String, String)> = None;
        let mut close = false;
        // A fixed height: the header, and up to five rows when open.
        let shown_rows = rows.len().min(5) as f32;
        // Frame margins (10 + 10), the header row and, when open, the rows
        // with the spacing between them.
        let height = 20.0
            + 34.0
            + if self.queue_open {
                16.0 + shown_rows * ROW_H
            } else {
                0.0
            };
        egui::TopBottomPanel::bottom("queue-panel")
            .resizable(false)
            .exact_height(height)
            .show_separator_line(true)
            .frame(
                Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .inner_margin(Margin::symmetric(20, 10)),
            )
            .show(ctx, |ui| {
                widgets::row(ui, 34.0, |ui| {
                    let (icon, color) = if !finished {
                        (Icon::DOWNLOAD, p.accent)
                    } else if summary.failed > 0 {
                        (Icon::WARNING, p.warn)
                    } else {
                        (Icon::DONE, p.ok)
                    };
                    ui.label(RichText::new(icon.glyph()).size(16.0).color(color));
                    let title = if finished {
                        summary_text(&summary)
                    } else {
                        let total = rows.len() - summary.cancelled;
                        let at = summary.done + summary.failed + summary.running;
                        format!("Installing one at a time: {at} of {total}")
                    };
                    ui.label(RichText::new(title).font(semibold(15.0)));
                    if !finished {
                        if let Some(cur) = rows.iter().find(|r| {
                            !r.stage.is_final() && r.stage != Stage::Waiting
                        }) {
                            ui.label(
                                RichText::new(format!("·  {}: {}", cur.name, stage_text(cur)))
                                    .color(p.muted),
                            );
                        }
                    }
                    widgets::right(ui, |ui| {
                        if finished {
                            if widgets::ghost_button(ui, "Close").clicked() {
                                close = true;
                            }
                        } else if summary.waiting > 0
                            && widgets::ghost_button(ui, "Cancel waiting")
                                .on_hover_text("The app being installed now finishes; the rest are not started")
                                .clicked()
                        {
                            cancel_all = true;
                        }
                        let label = if self.queue_open {
                            Icon::CHEVRON_DOWN.with("Hide details")
                        } else {
                            Icon::SORT_UP.with("Show details")
                        };
                        if widgets::ghost_button(ui, &label).clicked() {
                            self.queue_open = !self.queue_open;
                        }
                    });
                });
                if !self.queue_open {
                    return;
                }
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("queue-rows")
                    .max_height(5.0 * ROW_H)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for r in &rows {
                            widgets::row(ui, ROW_H - ui.spacing().item_spacing.y, |ui| {
                                let (dot, color) = stage_look(&p, &r.stage);
                                ui.label(RichText::new(dot.glyph()).color(color));
                                fixed(ui, 210.0, |ui| {
                                    ui.add(
                                        egui::Label::new(RichText::new(&r.name).font(semibold(13.5)))
                                            .truncate(),
                                    );
                                });
                                let what = match (r.op, r.scope, r.own_window) {
                                    (Op::Update, _, _) => "update",
                                    (Op::Install, _, false) if r.chosen => "install, your options",
                                    (Op::Install, Scope::Forge, false) => "install, default options",
                                    (Op::Install, _, true) => "install, shows its own setup",
                                    (Op::Install, Scope::Other, false) => "quiet install",
                                };
                                fixed(ui, 200.0, |ui| {
                                    ui.add(
                                        egui::Label::new(RichText::new(what).size(12.5).color(p.faint))
                                            .truncate(),
                                    );
                                });
                                if r.stage == Stage::Downloading {
                                    ui.add(
                                        egui::ProgressBar::new(r.fraction.unwrap_or(0.0))
                                            .desired_width(160.0)
                                            .desired_height(8.0)
                                            .fill(p.accent),
                                    );
                                }
                                let text = stage_text(r);
                                // One line, with room for the buttons after it.
                                let line = text.lines().next().unwrap_or_default();
                                let width = (ui.available_width() - 190.0).max(60.0);
                                let shown = fixed(ui, width, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(line).size(13.0).color(color),
                                        )
                                        .truncate(),
                                    )
                                });
                                if matches!(r.stage, Stage::Failed(_)) {
                                    shown.on_hover_text(&text);
                                }
                                widgets::right(ui, |ui| {
                                    // Buttons that fit in the row's height.
                                    ui.spacing_mut().button_padding.y = 1.0;
                                    ui.spacing_mut().interact_size.y = 22.0;
                                    if matches!(r.stage, Stage::Waiting | Stage::Downloading)
                                        && small_button(ui, "Cancel")
                                    {
                                        cancel.push((r.scope, r.id.clone()));
                                    }
                                    if matches!(r.stage, Stage::Failed(_) | Stage::Cancelled)
                                        && small_button(ui, "Try again")
                                    {
                                        again = Some((r.scope, r.id.clone(), r.op));
                                    }
                                    if let Stage::Failed(why) = &r.stage {
                                        if small_button(ui, "Details") {
                                            details =
                                                Some((r.id.clone(), r.name.clone(), why.clone()));
                                        }
                                    }
                                    if r.stage == Stage::Downloading && r.total > 0 {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} of {}",
                                                human_size(r.done),
                                                human_size(r.total)
                                            ))
                                            .size(12.5)
                                            .color(p.faint),
                                        );
                                    }
                                });
                            });
                        }
                    });
            });
        if let Ok(mut q) = self.queue.lock() {
            for (scope, id) in cancel {
                q.cancel(scope, &id);
            }
            if cancel_all {
                q.cancel_waiting();
            }
            if close && q.finished() {
                q.clear_finished();
            }
        }
        if let Some((scope, id, op)) = again {
            // With the options picked before, and the newest release.
            let plan = self.queue.lock().ok().and_then(|q| {
                let Payload::Forge(job) = &q.get(scope, &id)?.payload else {
                    return None;
                };
                Some(InstallPlan {
                    quiet: job.quiet,
                    tasks: job.tasks.clone()?,
                })
            });
            self.enqueue_with(ctx, scope, &[id], op, plan);
        }
        if let Some((id, name, why)) = details {
            let log = newest_log(&self.dirs.installers().join("logs"), &id);
            self.failure = Some((format!("{name}: what went wrong"), why, log));
        }
    }

    /// Closing while apps are being installed drops the ones that wait, so
    /// ForgeDock asks first.
    pub(super) fn close_tick(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested())
            && !self.close_confirmed
            && !self.demo
            && self.queue_busy()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_asked = true;
        }
        if !self.close_asked {
            return;
        }
        // The queue ended while the question was open: no reason to ask.
        let mut answer = (!self.queue_busy()).then_some(true);
        let modal = egui::Modal::new(egui::Id::new("close-while-installing"))
            .frame(Self::modal_frame(ctx, 22))
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new("Apps are still being installed").font(semibold(18.0)));
                ui.add_space(4.0);
                ui.label(
                    "If ForgeDock closes now, a setup that is already running finishes by itself. \
                     Downloads stop, and apps that are waiting are not installed.",
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if widgets::primary_button(ui, "Keep installing", true).clicked() {
                        answer = Some(false);
                    }
                    if widgets::ghost_button(ui, "Close ForgeDock").clicked() {
                        answer = Some(true);
                    }
                });
            });
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        if let Some(close) = answer {
            self.close_asked = false;
            self.close_confirmed = close;
            if close {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

impl App {
    /// Screenshots: a few apps ticked (demo data).
    pub(super) fn demo_selection(&mut self, scope: Scope) {
        let ids: Vec<String> = match scope {
            Scope::Forge => self.catalog.apps.iter().map(|a| a.id.clone()).collect(),
            Scope::Other => self.community.apps.iter().map(|e| e.id.clone()).collect(),
        };
        let mut installs = 0;
        for id in ids {
            match self.pick(scope, &id) {
                Some(Op::Install) if installs < 4 => {
                    installs += 1;
                    self.selected.insert((scope, id));
                }
                Some(Op::Update) => {
                    self.selected.insert((scope, id));
                }
                _ => {}
            }
        }
    }

    /// Screenshots: the queue part-way through (demo data, nothing runs).
    pub(super) fn demo_queue(&mut self) {
        let forge: Vec<(String, String)> = self
            .catalog
            .apps
            .iter()
            .filter(|a| self.forge_pick(&a.id) == Some(Op::Install))
            .take(3)
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        let other: Vec<(String, String, bool)> = self
            .community
            .apps
            .iter()
            .filter(|e| self.other_pick(&e.id) == Some(Op::Install))
            .take(3)
            .map(|e| (e.id.clone(), e.name.clone(), e.quick_args().is_empty()))
            .collect();
        let Ok(mut q) = self.queue.lock() else { return };
        let demo = || Payload::Demo {
            size: 0,
            fail: None,
        };
        for (id, name) in &forge {
            q.add(Scope::Forge, id, name, Op::Install, false, demo());
        }
        for (id, name, own) in &other {
            q.add(Scope::Other, id, name, Op::Install, *own, demo());
        }
        let stages = [
            Stage::Done("version 1.0.0".into()),
            Stage::Failed("the setup could not continue (files in use, or a requirement not met) (exit code 7).".into()),
            Stage::Done("version 2.1.0".into()),
            Stage::Downloading,
            Stage::Waiting,
            Stage::Waiting,
        ];
        for (item, stage) in q.items.iter_mut().zip(stages) {
            item.stage = stage;
        }
        if let Some(item) = q.items.get_mut(3) {
            item.total = 97_467_448;
            item.progress.store(41_200_000, Ordering::Relaxed);
        }
        self.queue_open = true;
    }
}

/// The latest setup log of an app.
fn newest_log(dir: &std::path::Path, id: &str) -> Option<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(&format!("{id}-"))
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// Height of one row of the queue panel.
const ROW_H: f32 = 30.0;

/// A left-aligned cell of fixed width.
fn fixed<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(
        vec2(width, 20.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            add(ui)
        },
    )
    .inner
}

fn small_button(ui: &mut Ui, text: &str) -> bool {
    ui.add(
        egui::Button::new(text)
            .min_size(vec2(0.0, 22.0))
            .corner_radius(CornerRadius::same(7)),
    )
    .clicked()
}

/// How the only app in the queue ended.
fn single_text(name: &str, op: Op, stage: &Stage) -> String {
    let what = if op == Op::Update {
        "updated"
    } else {
        "installed"
    };
    match stage {
        Stage::Done(note) if note.is_empty() => format!("{name} is {what}."),
        Stage::Done(note) => format!("{name} is {what}: {note}."),
        Stage::Failed(why) => format!(
            "{name} was not {what}: {}",
            why.lines().next().unwrap_or_default()
        ),
        _ => format!("{name} was not {what}: cancelled."),
    }
}

struct RowView {
    scope: Scope,
    id: String,
    name: String,
    op: Op,
    stage: Stage,
    fraction: Option<f32>,
    done: u64,
    total: u64,
    own_window: bool,
    /// Options were picked in the install panel.
    chosen: bool,
}

fn stage_text(r: &RowView) -> String {
    match &r.stage {
        Stage::Waiting => "Waiting".into(),
        Stage::Downloading => match r.fraction {
            Some(f) => format!("Downloading {:.0}%", f * 100.0),
            None => format!("Downloading {}", human_size(r.done)),
        },
        Stage::Verifying => "Checking the download".into(),
        Stage::Installing if r.own_window => "Installing: finish the steps in its setup".into(),
        Stage::Installing if r.op == Op::Update => "Updating…".into(),
        Stage::Installing => "Installing…".into(),
        Stage::Done(note) if note.is_empty() => "Done".into(),
        Stage::Done(note) => format!("Done: {note}"),
        Stage::Failed(why) => format!("Failed: {why}"),
        Stage::Cancelled => "Cancelled".into(),
    }
}

fn stage_look(p: &super::theme::Palette, stage: &Stage) -> (Icon, Color32) {
    match stage {
        Stage::Waiting => (Icon::CLOCK, p.faint),
        Stage::Downloading | Stage::Verifying | Stage::Installing => (Icon::SYNC, p.accent),
        Stage::Done(_) => (Icon::DONE, p.ok),
        Stage::Failed(_) => (Icon::ERROR, p.danger),
        Stage::Cancelled => (Icon::CLOSE, p.faint),
    }
}

/// "3 installed, 1 failed, 1 cancelled".
pub(super) fn summary_text(s: &queue::Summary) -> String {
    let mut parts = vec![format!("{} done", s.done)];
    if s.failed > 0 {
        parts.push(format!("{} failed", s.failed));
    }
    if s.cancelled > 0 {
        parts.push(format!("{} cancelled", s.cancelled));
    }
    format!("Queue finished: {}", parts.join(", "))
}
