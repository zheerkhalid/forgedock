//! Application state, background work and the window frame.

use super::theme::{self, pal, pal_ctx, semibold, Icon};
use super::widgets;
use crate::actions;
use crate::catalog::{App as CatApp, Catalog};
use crate::community::{self, Found, Latest};
use crate::github::{self, ApiError, AssetKind, Cached, Release};
use crate::installed::{self, Installed, RegEntry};
use crate::net;
use crate::selfupdate::{self, Layout as SelfLayout, Offer};
use crate::settings::{Dirs, Settings};
use crate::signature::Signature;
use crate::{demo, version};
use eframe::egui::{
    self, vec2, Align, Align2, CornerRadius, Frame, Layout, Margin, Rect, RichText, Sense, Stroke,
    TextureHandle,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct Options {
    /// Built-in data only: no network, no registry, nothing written.
    pub demo: bool,
    pub screenshot: Option<PathBuf>,
    pub view: Option<String>,
    /// Force the light theme (for screenshots).
    pub light: bool,
    /// With `demo`: still load screenshots from GitHub.
    pub live_images: bool,
    /// Started by an update of ForgeDock itself, from this version.
    pub updated_from: Option<String>,
    /// Started again after an update of ForgeDock that did not complete.
    pub update_failed: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Discover,
    Installed,
    Updates,
    Community,
    Settings,
    About,
}

/// How an app of the "Other free apps" section is installed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Method {
    Installer,
    Portable,
    Winget,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CState {
    NoDownload,
    NotInstalled,
    Installed,
    Update,
}

/// The dialogs of the "Other free apps" section.
pub(super) enum CDialog {
    /// Before anything is downloaded: what, from where, how big, how checked.
    Confirm {
        id: String,
        method: Method,
        quick: bool,
        shortcut: bool,
        update: bool,
    },
    /// After download and checks: ask before the installer runs.
    Run {
        id: String,
        path: PathBuf,
        signature: Signature,
        quick: bool,
    },
    Uninstall {
        id: String,
    },
}

pub(super) enum CReady {
    Installer {
        path: PathBuf,
        signature: Signature,
        quick: bool,
    },
    Portable {
        exe: PathBuf,
        shortcut: Option<Result<(), String>>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum JobKind {
    Install,
    Update,
    Portable,
}

pub(super) struct Job {
    pub kind: JobKind,
    pub progress: Arc<AtomicU64>,
    pub total: u64,
    pub cancel: Arc<AtomicBool>,
    /// Downloaded; the setup now runs without windows.
    pub installing: bool,
    /// The release file being downloaded (size and SHA-256 are checked
    /// again, under a lock, right before a quiet setup runs).
    pub asset: Option<crate::github::Asset>,
}

/// The install options panel of a Forge app.
pub(super) struct InstallDialog {
    pub id: String,
    pub quiet: bool,
    pub selected: Vec<String>,
}

/// What the user chose in the install panel, used once the download is in.
#[derive(Clone)]
pub(super) struct InstallPlan {
    pub quiet: bool,
    pub tasks: Vec<String>,
}

pub(super) enum Img {
    Loading,
    Ready(TextureHandle),
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Live,
    Saved,
    BuiltIn,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AppState {
    ComingSoon,
    NotInstalled,
    Installed,
    Update,
}

pub(super) enum Action {
    OpenPage(String),
    Install(String),
    Update(String),
    UpdateAll,
    Portable(String),
    Launch(String),
    AskUninstall(String),
    Url(String),
    Cancel(String),
    Refresh,
    CInstall(String),
    CUpdate(String),
    COpen(String),
    CAskUninstall(String),
    CUrl(String),
    CCancel(String),
    /// ForgeDock's own updates.
    SelfCheck,
    SelfUpdate,
    SelfLater,
    SelfSkip,
    SelfNotes,
    SelfCancel,
    SelfDismiss,
}

/// What an update of ForgeDock itself is doing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SelfStage {
    Downloading,
    /// The setup runs after ForgeDock has closed.
    Installing,
    /// The new EXE was swapped in and is starting.
    Starting,
}

pub(super) struct SelfJob {
    pub stage: SelfStage,
    pub version: String,
    pub progress: Arc<AtomicU64>,
    pub total: u64,
    pub cancel: Arc<AtomicBool>,
}

pub(super) enum Msg {
    Catalog(Box<Catalog>, Source),
    Release {
        id: String,
        release: Option<Box<Release>>,
        error: Option<ApiError>,
    },
    ReleasesDone,
    Registry(Vec<RegEntry>),
    Image(String, Option<egui::ColorImage>),
    JobDone(String, JobKind, Result<PathBuf, String>),
    CCatalog(Box<community::Catalog>, Source),
    CLatest {
        id: String,
        latest: Option<Box<Latest>>,
        error: Option<ApiError>,
    },
    CDone,
    CJobDone(String, Result<CReady, String>),
    SelfChecked(Result<selfupdate::Outcome, ApiError>, bool),
    SelfSetupReady(Result<PathBuf, String>),
    SelfStaged(Result<(), String>),
    SelfSwapDone(Result<(), String>),
    /// A quiet setup finished; `relaunch` is the app to start again.
    Installed {
        id: String,
        kind: JobKind,
        result: Result<(), String>,
        relaunch: Option<PathBuf>,
        log: PathBuf,
    },
    Uninstalled(String, Result<(), String>),
    CInstalled(String, Result<(), String>),
}

struct Toast {
    text: String,
    error: bool,
    born: Instant,
}

pub(super) struct Shot {
    path: PathBuf,
    frames: u32,
    requested: bool,
}

pub struct App {
    pub(super) dirs: Dirs,
    pub(super) demo: bool,
    net_images: bool,
    pub(super) settings: Settings,
    pub(super) catalog: Arc<Catalog>,
    pub(super) source: Source,
    pub(super) releases: HashMap<String, Release>,
    pub(super) api_error: Option<ApiError>,
    pub(super) checking: bool,
    pub(super) registry: Vec<RegEntry>,
    pub(super) installed: HashMap<String, Installed>,
    last_scan: Instant,
    scanning: bool,
    pub(super) tab: Tab,
    pub(super) page: Option<String>,
    pub(super) search: String,
    focus_search: bool,
    pub(super) category: Option<String>,
    pub(super) jobs: HashMap<String, Job>,
    images: HashMap<String, Img>,
    icons: HashMap<String, TextureHandle>,
    pub(super) lightbox: Option<(String, usize)>,
    confirm_uninstall: Option<String>,
    pub(super) pending: Vec<Action>,
    pub(super) cache_size: Option<u64>,
    toasts: Vec<Toast>,
    pub(super) tx: Sender<Msg>,
    rx: Receiver<Msg>,
    pub(super) logo: Option<TextureHandle>,
    pub(super) shot: Option<Shot>,
    pub(super) community: Arc<community::Catalog>,
    pub(super) c_source: Source,
    pub(super) c_latest: HashMap<String, Latest>,
    pub(super) c_found: HashMap<String, Found>,
    pub(super) c_error: Option<ApiError>,
    pub(super) c_checking: bool,
    pub(super) c_category: Option<String>,
    pub(super) c_jobs: HashMap<String, Job>,
    pub(super) c_dialog: Option<CDialog>,
    pub(super) winget: Option<PathBuf>,
    /// Icons of the other free apps: exact addresses from their entries.
    extra_images: HashSet<String>,
    /// ForgeDock's own updates.
    pub(super) self_layout: Option<SelfLayout>,
    pub(super) self_offer: Option<Offer>,
    pub(super) self_latest: Option<String>,
    pub(super) self_checking: bool,
    pub(super) self_checked_at: Option<u64>,
    pub(super) self_error: Option<String>,
    /// "Later": no banner until ForgeDock starts again.
    pub(super) self_later: bool,
    pub(super) self_job: Option<SelfJob>,
    pub(super) self_next_check: Instant,
    pub(super) self_blocked_until: u64,
    pub(super) self_notes: bool,
    /// Just updated, from this version.
    pub(super) self_updated: Option<String>,
    /// An update that did not complete, and why.
    pub(super) self_failed: Option<String>,
    /// Report "started" (for a swap in progress) after the first frame.
    pub(super) self_mark: Option<String>,
    /// Quiet installs, updates and removals.
    pub(super) install_dialog: Option<InstallDialog>,
    pub(super) install_plans: HashMap<String, InstallPlan>,
    pub(super) confirm_quiet: bool,
    pub(super) uninstalling: HashSet<String>,
    pub(super) c_installing: HashSet<String>,
    /// A failure worth reading in full: title, text, log file.
    pub(super) failure: Option<(String, String, Option<PathBuf>)>,
    /// Several apps at once: the queue, the ticked apps and the panel.
    pub(super) queue: crate::queue::Shared<crate::batch::Payload>,
    pub(super) selected: HashSet<(crate::queue::Scope, String)>,
    pub(super) queue_open: bool,
    pub(super) queue_announced: bool,
    pub(super) queue_ended: usize,
    /// An update of ForgeDock waits for the queue to finish.
    pub(super) self_after_queue: bool,
    /// The page of one of the other free apps.
    pub(super) c_page: Option<String>,
    /// Icons of the other free apps built into this version.
    pub(super) c_icons: HashMap<String, TextureHandle>,
}

/// Starts the window.
pub fn run(options: Options, icon: egui::IconData) -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title(if options.demo {
            "ForgeDock (demo)"
        } else {
            "ForgeDock"
        })
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([980.0, 620.0])
        .with_icon(icon.clone());
    let native = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "ForgeDock",
        native,
        Box::new(move |cc| Ok(Box::new(App::new(cc, options, icon)))),
    )
}

fn decode(bytes: &[u8], max_width: Option<u32>) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = match max_width {
        Some(w) if img.width() > w => {
            let h = (img.height() as f32 * w as f32 / img.width() as f32).round() as u32;
            img.resize_exact(w, h.max(1), image::imageops::FilterType::Triangle)
        }
        _ => img,
    };
    let rgba = img.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &rgba))
}

/// FNV-1a, for cache file names.
fn hash_name(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, options: Options, icon: egui::IconData) -> Self {
        let ctx = &cc.egui_ctx;
        theme::install(ctx);
        let dirs = if options.demo {
            Dirs::demo()
        } else {
            Dirs::real()
        };
        let mut settings = if options.demo {
            Settings::default()
        } else {
            Settings::load(&dirs)
        };
        if options.light {
            settings.theme = crate::settings::ThemeChoice::Light;
        }
        theme::apply_choice(ctx, settings.theme);

        let logo = (icon.width > 0).then(|| {
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
        });
        let catalog = Arc::new(Catalog::embedded());
        let mut icons = HashMap::new();
        for app in &catalog.apps {
            if let Some(image) = crate::embedded_icon(&app.id).and_then(|b| decode(b, Some(160))) {
                let name = format!("icon-{}", app.id);
                icons.insert(
                    app.id.clone(),
                    ctx.load_texture(name, image, egui::TextureOptions::LINEAR),
                );
            }
        }
        let community = Arc::new(community::Catalog::embedded());
        let mut c_icons = HashMap::new();
        for e in &community.apps {
            if let Some(image) = community::embedded_icon(&e.id).and_then(|b| decode(b, Some(128)))
            {
                c_icons.insert(
                    e.id.clone(),
                    ctx.load_texture(
                        format!("c-icon-{}", e.id),
                        image,
                        egui::TextureOptions::LINEAR,
                    ),
                );
            }
        }
        let (tx, rx) = channel();
        let mut app = App {
            dirs,
            demo: options.demo,
            net_images: !options.demo || options.live_images,
            settings,
            catalog,
            source: Source::BuiltIn,
            releases: HashMap::new(),
            api_error: None,
            checking: false,
            registry: Vec::new(),
            installed: HashMap::new(),
            last_scan: Instant::now(),
            scanning: false,
            tab: Tab::Discover,
            page: None,
            search: String::new(),
            focus_search: false,
            category: None,
            jobs: HashMap::new(),
            images: HashMap::new(),
            icons,
            lightbox: None,
            confirm_uninstall: None,
            pending: Vec::new(),
            cache_size: None,
            toasts: Vec::new(),
            tx,
            rx,
            logo,
            shot: options.screenshot.clone().map(|path| Shot {
                path,
                frames: 0,
                requested: false,
            }),
            community,
            c_source: Source::BuiltIn,
            c_latest: HashMap::new(),
            c_found: HashMap::new(),
            c_error: None,
            c_checking: false,
            c_category: None,
            c_jobs: HashMap::new(),
            c_dialog: None,
            winget: None,
            extra_images: HashSet::new(),
            self_layout: None,
            self_offer: None,
            self_latest: None,
            self_checking: false,
            self_checked_at: None,
            self_error: None,
            self_later: false,
            self_job: None,
            self_next_check: Instant::now() + selfupdate::FIRST_CHECK_AFTER,
            self_blocked_until: 0,
            self_notes: false,
            self_updated: None,
            self_failed: None,
            self_mark: None,
            install_dialog: None,
            install_plans: HashMap::new(),
            confirm_quiet: true,
            uninstalling: HashSet::new(),
            c_installing: HashSet::new(),
            failure: None,
            queue: Arc::new(std::sync::Mutex::new(crate::queue::Queue::default())),
            selected: HashSet::new(),
            queue_open: true,
            queue_announced: true,
            queue_ended: 0,
            self_after_queue: false,
            c_page: None,
            c_icons,
        };
        app.allow_community_icons();
        if app.demo {
            let by_repo = demo::releases();
            for a in &app.catalog.apps {
                if let Some(r) = a.repo_name().and_then(|n| by_repo.get(n)) {
                    app.releases.insert(a.id.clone(), r.clone());
                }
            }
            app.registry = demo::registry();
            app.c_latest = demo::community_latest();
            app.winget = Some(PathBuf::from(
                "C:\\Users\\Alex\\AppData\\Local\\Microsoft\\WindowsApps\\winget.exe",
            ));
            app.recompute_installed();
        } else {
            app.registry = installed::scan();
            app.winget = community::winget_path();
            app.recompute_installed();
            if options.screenshot.is_none() {
                app.self_startup(&options);
            } else {
                // A screenshot shows the result of a check, made at once.
                app.self_next_check = Instant::now();
                app.self_layout = std::env::current_exe()
                    .ok()
                    .map(|exe| selfupdate::detect_layout(&exe, &app.registry));
            }
            let online = app.settings.check_at_start;
            app.refresh(ctx, github::CACHE_SECONDS, online);
        }
        app.apply_view(options.view.as_deref().unwrap_or("discover"));
        app
    }

    fn apply_view(&mut self, view: &str) {
        let (name, arg) = view.split_once(':').unwrap_or((view, "snapforge"));
        match name {
            "app" | "gallery" => {
                if self.catalog.apps.iter().any(|a| a.id == arg) {
                    self.page = Some(arg.to_string());
                    if name == "gallery" {
                        self.lightbox = Some((arg.to_string(), 0));
                    }
                }
            }
            "installed" => self.tab = Tab::Installed,
            "community" => self.tab = Tab::Community,
            "community-app" => {
                self.tab = Tab::Community;
                if self.community.get(arg).is_some() {
                    self.c_page = Some(arg.to_string());
                }
            }
            // Screenshots of installing several apps at once (demo data).
            "select" => self.demo_selection(crate::queue::Scope::Forge),
            "community-select" => {
                self.tab = Tab::Community;
                self.demo_selection(crate::queue::Scope::Other);
            }
            "queue" => self.demo_queue(),
            "community-install" => {
                self.tab = Tab::Community;
                if self.community.get(arg).is_some() {
                    self.pending.push(Action::CInstall(arg.to_string()));
                }
            }
            "updates" => self.tab = Tab::Updates,
            "settings" => self.tab = Tab::Settings,
            "about" => self.tab = Tab::About,
            _ => self.tab = Tab::Discover,
        }
    }

    // ----------------------------------------------------------------------------------
    // State
    // ----------------------------------------------------------------------------------

    pub(super) fn recompute_installed(&mut self) {
        self.installed = self
            .catalog
            .apps
            .iter()
            .filter_map(|a| installed::find(&self.registry, &a.detect).map(|i| (a.id.clone(), i)))
            .collect();
        let apps_root = self.dirs.apps();
        self.c_found = self
            .community
            .apps
            .iter()
            .filter_map(|e| {
                let found = community::find(&self.registry, &e.detect).or_else(|| {
                    if self.demo {
                        return None;
                    }
                    community::read_portable(&apps_root, &e.id).map(|(m, exe)| Found {
                        version: m.version,
                        location: community::portable_dir(&apps_root, &e.id)
                            .display()
                            .to_string(),
                        uninstall_string: String::new(),
                        display_icon: String::new(),
                        per_user: true,
                        portable: Some(exe),
                    })
                });
                found.map(|f| (e.id.clone(), f))
            })
            .collect();
    }

    fn allow_community_icons(&mut self) {
        self.extra_images = self
            .community
            .apps
            .iter()
            .filter(|e| !e.icon.is_empty() && e.icon_allowed(&e.icon))
            .map(|e| e.icon.clone())
            .collect();
    }

    pub(super) fn c_state(&self, e: &community::Entry) -> CState {
        match (self.c_found.get(&e.id), self.c_latest.get(&e.id)) {
            (Some(f), Some(l)) if version::is_newer(&l.version, &f.version) => CState::Update,
            (Some(_), _) => CState::Installed,
            (None, _) if self.c_methods(e).is_empty() && !self.c_checking => CState::NoDownload,
            (None, _) => CState::NotInstalled,
        }
    }

    pub(super) fn c_entry(&self, id: &str) -> Option<community::Entry> {
        self.community.get(id).cloned()
    }

    pub(super) fn state(&self, app: &CatApp) -> AppState {
        match self.installed.get(&app.id) {
            Some(inst) => match self.releases.get(&app.id) {
                Some(rel) if version::is_newer(&rel.tag, &inst.version) => AppState::Update,
                _ => AppState::Installed,
            },
            None if !app.available() => AppState::ComingSoon,
            None => AppState::NotInstalled,
        }
    }

    pub(super) fn update_count(&self) -> usize {
        self.catalog
            .apps
            .iter()
            .filter(|a| self.state(a) == AppState::Update)
            .count()
    }

    pub(super) fn find_app(&self, id: &str) -> Option<CatApp> {
        self.catalog.apps.iter().find(|a| a.id == id).cloned()
    }

    pub(super) fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toasts.push(Toast {
            text: text.into(),
            error,
            born: Instant::now(),
        });
    }

    // ----------------------------------------------------------------------------------
    // Background work
    // ----------------------------------------------------------------------------------

    /// Loads the catalogue and the latest releases. Answers younger than
    /// `max_age` seconds come from the cache; with `online` false nothing is
    /// requested at all.
    pub(super) fn refresh(&mut self, ctx: &egui::Context, max_age: u64, online: bool) {
        self.refresh_community(ctx, max_age, online);
        if self.demo || self.checking {
            return;
        }
        self.checking = true;
        self.api_error = None;
        self.images.retain(|_, v| !matches!(v, Img::Failed));
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let cache = self.dirs.cache();
        let current = self.catalog.clone();
        std::thread::spawn(move || {
            let saved = cache.join("catalog.json");
            let mut catalog: Option<(Catalog, Source)> = None;
            if online {
                if let Ok(resp) = net::get(crate::CATALOG_URL, &[], 1 << 20) {
                    if resp.status == 200 {
                        let text = String::from_utf8_lossy(&resp.body);
                        if let Ok(cat) = Catalog::parse(&text) {
                            let _ = std::fs::create_dir_all(&cache);
                            let _ = std::fs::write(&saved, text.as_bytes());
                            catalog = Some((cat, Source::Live));
                        }
                    }
                }
            }
            if catalog.is_none() {
                catalog = std::fs::read_to_string(&saved)
                    .ok()
                    .and_then(|t| Catalog::parse(&t).ok())
                    .map(|c| (c, Source::Saved));
            }
            let apps = match &catalog {
                Some((c, _)) => c.apps.clone(),
                None => current.apps.clone(),
            };
            if let Some((c, source)) = catalog {
                let _ = tx.send(Msg::Catalog(Box::new(c), source));
            }
            let now = crate::now_epoch();
            let mut blocked: Option<ApiError> = None;
            for app in apps.iter().filter(|a| a.available()) {
                let Some(repo) = app.repo_name() else {
                    continue;
                };
                let cached = github::load_cached(&cache, repo);
                let fresh = cached.as_ref().is_some_and(|c| c.is_fresh(now, max_age));
                let (release, error) = if fresh || !online {
                    (cached.map(|c| c.release), None)
                } else if let Some(e) = &blocked {
                    (cached.map(|c| c.release), Some(e.clone()))
                } else {
                    match github::fetch_latest(repo) {
                        Ok(release) => {
                            let entry = Cached {
                                fetched_at: now,
                                release,
                            };
                            github::store_cached(&cache, repo, &entry);
                            (Some(entry.release), None)
                        }
                        Err(e) => {
                            if matches!(e, ApiError::Offline(_) | ApiError::RateLimited { .. }) {
                                blocked = Some(e.clone());
                            }
                            (cached.map(|c| c.release), Some(e))
                        }
                    }
                };
                let _ = tx.send(Msg::Release {
                    id: app.id.clone(),
                    release: release.map(Box::new),
                    error,
                });
                ctx.request_repaint();
            }
            let _ = tx.send(Msg::ReleasesDone);
            ctx.request_repaint();
        });
    }

    /// The "Other free apps" list and the latest versions from each app's
    /// own source, cached like the Forge apps' answers.
    fn refresh_community(&mut self, ctx: &egui::Context, max_age: u64, online: bool) {
        if self.demo || self.c_checking {
            return;
        }
        self.c_checking = true;
        self.c_error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let cache = self.dirs.cache();
        let current = self.community.clone();
        std::thread::spawn(move || {
            let saved = cache.join("catalog-community.json");
            let mut catalog: Option<(community::Catalog, Source)> = None;
            if online {
                if let Ok(resp) = net::get(community::CATALOG_URL, &[], 1 << 20) {
                    if resp.status == 200 {
                        let text = String::from_utf8_lossy(&resp.body);
                        if let Ok(cat) = community::Catalog::parse(&text) {
                            let _ = std::fs::create_dir_all(&cache);
                            let _ = std::fs::write(&saved, text.as_bytes());
                            catalog = Some((cat, Source::Live));
                        }
                    }
                }
            }
            if catalog.is_none() {
                catalog = std::fs::read_to_string(&saved)
                    .ok()
                    .and_then(|t| community::Catalog::parse(&t).ok())
                    .map(|c| (c, Source::Saved));
            }
            let apps = match &catalog {
                Some((c, _)) => c.apps.clone(),
                None => current.apps.clone(),
            };
            if let Some((c, source)) = catalog {
                let _ = tx.send(Msg::CCatalog(Box::new(c), source));
            }
            let now = crate::now_epoch();
            let mut blocked: Option<ApiError> = None;
            for e in &apps {
                if matches!(
                    e.install,
                    community::Install::None | community::Install::Winget
                ) {
                    continue;
                }
                let cached = community::load_cached(&cache, &e.id);
                let fresh = cached
                    .as_ref()
                    .is_some_and(|c| now >= c.fetched_at && now - c.fetched_at < max_age);
                let (latest, error) = if fresh || !online {
                    (cached.map(|c| c.latest), None)
                } else if let Some(err) = &blocked {
                    (cached.map(|c| c.latest), Some(err.clone()))
                } else {
                    match community::fetch_latest(&net::WinHttp, e) {
                        Ok(latest) => {
                            let entry = community::Cached {
                                fetched_at: now,
                                latest,
                            };
                            community::store_cached(&cache, &e.id, &entry);
                            (Some(entry.latest), None)
                        }
                        Err(err) => {
                            if matches!(err, ApiError::Offline(_) | ApiError::RateLimited { .. }) {
                                blocked = Some(err.clone());
                            }
                            (cached.map(|c| c.latest), Some(err))
                        }
                    }
                };
                let _ = tx.send(Msg::CLatest {
                    id: e.id.clone(),
                    latest: latest.map(Box::new),
                    error,
                });
                ctx.request_repaint();
            }
            let _ = tx.send(Msg::CDone);
            ctx.request_repaint();
        });
    }

    fn rescan_registry(&mut self, ctx: &egui::Context) {
        if self.demo || self.scanning {
            return;
        }
        self.scanning = true;
        self.last_scan = Instant::now();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Registry(installed::scan()));
            ctx.request_repaint();
        });
    }

    /// A screenshot or icon by address: loaded lazily, cached on disk.
    /// `thumb` asks for a reduced copy to keep memory low.
    pub(super) fn image(
        &mut self,
        ctx: &egui::Context,
        url: &str,
        thumb: bool,
    ) -> Option<TextureHandle> {
        let key = format!("{}|{url}", if thumb { "t" } else { "f" });
        match self.images.get(&key) {
            Some(Img::Ready(t)) => return Some(t.clone()),
            Some(_) => return None,
            None => {}
        }
        let allowed = net::is_allowed_fetch(url) || self.extra_images.contains(url);
        if !allowed || !self.net_images {
            self.images.insert(key, Img::Failed);
            return None;
        }
        self.images.insert(key.clone(), Img::Loading);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let url = url.to_string();
        // Demo mode never touches the disk.
        let file = (!self.demo).then(|| {
            self.dirs
                .cache()
                .join("img")
                .join(format!("{}.png", hash_name(&url)))
        });
        std::thread::spawn(move || {
            let cached = file.as_ref().and_then(|f| std::fs::read(f).ok());
            let bytes = cached.or_else(|| {
                let resp = net::get_with(&net::WinHttp, &url, &[], 12 << 20, &|u| u == url).ok()?;
                (resp.status == 200).then_some(resp.body).inspect(|body| {
                    if let Some(f) = &file {
                        if let Some(parent) = f.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        let _ = std::fs::write(f, body);
                    }
                })
            });
            let image = bytes.and_then(|b| decode(&b, thumb.then_some(560)));
            let _ = tx.send(Msg::Image(key, image));
            ctx.request_repaint();
        });
        None
    }

    pub(super) fn image_failed(&self, url: &str, thumb: bool) -> bool {
        let key = format!("{}|{url}", if thumb { "t" } else { "f" });
        matches!(self.images.get(&key), Some(Img::Failed))
    }

    pub(super) fn icon(&mut self, ctx: &egui::Context, app: &CatApp) -> Option<TextureHandle> {
        if let Some(t) = self.icons.get(&app.id) {
            return Some(t.clone());
        }
        if app.icon.is_empty() {
            return None;
        }
        self.image(ctx, &app.icon, true)
    }

    fn drain_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Catalog(cat, source) => {
                    self.catalog = Arc::new(*cat);
                    self.source = source;
                    self.recompute_installed();
                }
                Msg::Release { id, release, error } => {
                    if let Some(r) = release {
                        self.releases.insert(id, *r);
                    }
                    if let Some(e) = error {
                        let serious =
                            matches!(e, ApiError::Offline(_) | ApiError::RateLimited { .. });
                        if serious || self.api_error.is_none() {
                            // A missing release is normal for a brand-new repository.
                            if e != ApiError::NoRelease {
                                self.api_error = Some(e);
                            }
                        }
                    }
                }
                Msg::ReleasesDone => {
                    self.checking = false;
                    self.auto_update_apps(ctx);
                }
                Msg::Registry(entries) => {
                    self.scanning = false;
                    if entries != self.registry {
                        self.registry = entries;
                        self.recompute_installed();
                    }
                }
                Msg::Image(key, image) => {
                    let state = match image {
                        Some(img) => Img::Ready(ctx.load_texture(
                            key.clone(),
                            img,
                            egui::TextureOptions::LINEAR,
                        )),
                        None => Img::Failed,
                    };
                    self.images.insert(key, state);
                }
                Msg::JobDone(id, kind, result) => self.job_done(&id, kind, result),
                Msg::CCatalog(cat, source) => {
                    self.community = Arc::new(*cat);
                    self.c_source = source;
                    self.allow_community_icons();
                    self.recompute_installed();
                }
                Msg::CLatest { id, latest, error } => {
                    if let Some(l) = latest {
                        self.c_latest.insert(id, *l);
                    }
                    if let Some(e) = error {
                        let serious =
                            matches!(e, ApiError::Offline(_) | ApiError::RateLimited { .. });
                        if (serious || self.c_error.is_none()) && e != ApiError::NoRelease {
                            self.c_error = Some(e);
                        }
                    }
                }
                Msg::CDone => self.c_checking = false,
                Msg::CJobDone(id, result) => self.c_job_done(&id, result),
                Msg::SelfChecked(result, manual) => self.self_checked(ctx, result, manual),
                Msg::SelfSetupReady(result) => self.self_setup_ready(ctx, result),
                Msg::SelfStaged(result) => self.self_staged(result),
                Msg::SelfSwapDone(result) => self.self_swap_done(ctx, result),
                Msg::Installed {
                    id,
                    kind,
                    result,
                    relaunch,
                    log,
                } => self.quiet_done(&id, kind, result, relaunch, log),
                Msg::Uninstalled(id, result) => self.uninstall_done(&id, result),
                Msg::CInstalled(id, result) => self.c_install_done(&id, result),
            }
        }
    }

    // ----------------------------------------------------------------------------------
    // Actions
    // ----------------------------------------------------------------------------------

    /// While ForgeDock downloads and installs its own update it is about to
    /// close: nothing else may start, or its result would be lost.
    pub(super) fn refuse_while_self_updating(&mut self) -> bool {
        if self.self_job.is_some() {
            self.toast(
                "ForgeDock is updating itself and restarts in a moment. Try again after that.",
                true,
            );
            return true;
        }
        false
    }

    pub(super) fn start_job(&mut self, ctx: &egui::Context, id: &str, kind: JobKind) {
        if self.jobs.contains_key(id) || self.refuse_while_self_updating() {
            return;
        }
        // A portable ZIP is only saved; a setup waits for the queue.
        if kind != JobKind::Portable && self.refuse_while_queue() {
            return;
        }
        let Some(app) = self.find_app(id) else { return };
        if self.demo {
            self.toast("Demo mode: nothing is downloaded or installed.", false);
            return;
        }
        if let Some(min) = app.needs_forgedock(crate::VERSION) {
            self.toast(
                format!(
                    "{} needs ForgeDock {min} or newer. Update ForgeDock first.",
                    app.name
                ),
                true,
            );
            return;
        }
        let asset_kind = if kind == JobKind::Portable {
            AssetKind::Portable
        } else {
            AssetKind::Setup
        };
        let asset = self
            .releases
            .get(id)
            .and_then(|r| r.asset(&app, asset_kind))
            .cloned();
        let (Some(asset), Some(repo)) = (asset, app.repo_name().map(str::to_string)) else {
            self.toast(
                format!(
                    "No download is known for {} yet. Press Refresh and try again.",
                    app.name
                ),
                true,
            );
            return;
        };
        let dir = if kind == JobKind::Portable {
            self.settings.portable_dir(&self.dirs)
        } else {
            self.dirs.installers()
        };
        let job = Job {
            kind,
            progress: Arc::new(AtomicU64::new(0)),
            total: asset.size,
            cancel: Arc::new(AtomicBool::new(false)),
            installing: false,
            asset: Some(asset.clone()),
        };
        let (progress, cancel) = (job.progress.clone(), job.cancel.clone());
        self.jobs.insert(id.to_string(), job);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let id = id.to_string();
        std::thread::spawn(move || {
            let result = actions::download_asset(&asset, &repo, &dir, &progress, &cancel);
            let _ = tx.send(Msg::JobDone(id, kind, result));
            ctx.request_repaint();
        });
    }

    fn job_done(&mut self, id: &str, kind: JobKind, result: Result<PathBuf, String>) {
        let asset = self.jobs.remove(id).and_then(|j| j.asset);
        let name = self
            .find_app(id)
            .map(|a| a.name)
            .unwrap_or_else(|| id.to_string());
        match result {
            Ok(path) if kind == JobKind::Portable => {
                let folder = path
                    .parent()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let file = path
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default();
                self.toast(format!("Saved {file} to {folder}"), false);
            }
            Ok(path) if self.quiet_wanted(id, kind) => match asset {
                Some(asset) => self.run_quiet(id, kind, path, asset),
                None => self.toast(format!("{name}: the download was not checked."), true),
            },
            Ok(path) => {
                self.install_plans.remove(id);
                let started = actions::installer_launch(&path).and_then(|l| actions::run(&l));
                match started {
                    Ok(()) => self.toast(
                        format!("The {name} installer is open. Finish the steps there."),
                        false,
                    ),
                    Err(e) => self.toast(e, true),
                }
            }
            Err(e) if e == net::NetError::Cancelled.to_string() => {
                self.toast(format!("{name}: download cancelled."), false)
            }
            Err(e) => self.toast(format!("{name}: {e}"), true),
        }
    }

    fn act(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::OpenPage(id) => self.page = Some(id),
            Action::Install(id) => self.open_install_dialog(&id),
            Action::Update(id) => {
                if self.queue_busy() {
                    self.enqueue(
                        ctx,
                        crate::queue::Scope::Forge,
                        &[id],
                        crate::queue::Op::Update,
                    );
                } else {
                    self.start_job(ctx, &id, JobKind::Update);
                }
            }
            Action::Portable(id) => self.start_job(ctx, &id, JobKind::Portable),
            Action::UpdateAll => {
                let ids: Vec<String> = self
                    .catalog
                    .apps
                    .iter()
                    .filter(|a| self.state(a) == AppState::Update)
                    .filter(|a| self.forge_pick(&a.id) == Some(crate::queue::Op::Update))
                    .map(|a| a.id.clone())
                    .collect();
                if self.demo {
                    self.toast("Demo mode: nothing is downloaded or installed.", false);
                }
                // One at a time, like any other queue.
                self.enqueue(
                    ctx,
                    crate::queue::Scope::Forge,
                    &ids,
                    crate::queue::Op::Update,
                );
            }
            Action::Launch(id) => {
                if self.demo {
                    self.toast("Demo mode: nothing is started.", false);
                    return;
                }
                let launch = match (self.find_app(&id), self.installed.get(&id)) {
                    (Some(app), Some(inst)) => installed::open_launch(inst, &app.assets.exe),
                    _ => Err("This app is not installed.".to_string()),
                };
                if let Err(e) = launch.and_then(|l| actions::run(&l)) {
                    self.toast(e, true);
                }
            }
            Action::AskUninstall(id) => self.confirm_uninstall = Some(id),
            Action::Url(url) => {
                if self.demo {
                    self.toast(format!("Demo mode: would open {url}"), false);
                } else if let Err(e) = actions::open_page(&url) {
                    self.toast(e, true);
                }
            }
            Action::Cancel(id) => {
                if let Some(job) = self.jobs.get(&id) {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            }
            Action::CInstall(id) => self.c_open_confirm(&id, false),
            Action::CUpdate(id) => self.c_open_confirm(&id, true),
            Action::COpen(id) => self.c_launch(&id),
            Action::CAskUninstall(id) => {
                if self.c_found.contains_key(&id) {
                    self.c_dialog = Some(CDialog::Uninstall { id });
                }
            }
            Action::CUrl(url) => {
                let listed = self.community.apps.iter().any(|e| e.pages().contains(&url))
                    || self.c_latest.values().any(|l| l.page == url);
                if !listed {
                    self.toast("That address is not one ForgeDock opens.", true);
                } else if self.demo {
                    self.toast(format!("Demo mode: would open {url}"), false);
                } else if let Err(e) = actions::open_https(&url) {
                    self.toast(e, true);
                }
            }
            Action::CCancel(id) => {
                if let Some(job) = self.c_jobs.get(&id) {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            }
            Action::SelfCheck => self.self_check(ctx, true),
            Action::SelfUpdate => self.self_update(ctx),
            Action::SelfLater => self.self_later = true,
            Action::SelfSkip => {
                if let Some(o) = &self.self_offer {
                    self.settings.self_skip = Some(o.version());
                    self.save_settings();
                }
            }
            Action::SelfNotes => self.self_notes = true,
            Action::SelfCancel => {
                if let Some(job) = &self.self_job {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            }
            Action::SelfDismiss => {
                self.self_updated = None;
                self.self_failed = None;
            }
            Action::Refresh => {
                if self.demo {
                    self.toast("Demo mode: built-in data, nothing to refresh.", false);
                } else {
                    self.rescan_registry(ctx);
                    // A manual refresh asks again for anything older than five minutes.
                    self.refresh(ctx, 300, true);
                }
            }
        }
    }

    fn uninstall(&mut self, ctx: &egui::Context, id: &str) {
        if self.demo {
            self.toast("Demo mode: nothing is uninstalled.", false);
            return;
        }
        if self.refuse_while_self_updating() || self.refuse_while_queue() {
            return;
        }
        if self.confirm_quiet {
            self.uninstall_quietly(ctx, id);
            return;
        }
        let result = self
            .installed
            .get(id)
            .ok_or_else(|| "This app is not installed.".to_string())
            .and_then(installed::uninstall_launch)
            .and_then(|l| actions::run(&l));
        match result {
            Ok(()) => self.toast("The uninstaller is open. Finish the steps there.", false),
            Err(e) => self.toast(e, true),
        }
    }

    // ----------------------------------------------------------------------------------
    // Keyboard and screenshots
    // ----------------------------------------------------------------------------------

    // ----------------------------------------------------------------------------------
    // Other free apps: install, update, open, uninstall
    // ----------------------------------------------------------------------------------

    /// The ways an entry can be installed right now, best first.
    pub(super) fn c_methods(&self, e: &community::Entry) -> Vec<Method> {
        let latest = self.c_latest.get(&e.id);
        let mut out = Vec::new();
        if latest.is_some_and(|l| l.setup.is_some()) {
            out.push(Method::Installer);
        }
        if latest.is_some_and(|l| l.portable.is_some()) && !e.exe.is_empty() {
            out.push(Method::Portable);
        }
        if !e.winget.is_empty() && self.winget.is_some() {
            out.push(Method::Winget);
        }
        // An app installed as a portable copy is updated the same way.
        if self
            .c_found
            .get(&e.id)
            .is_some_and(|f| f.portable.is_some())
        {
            out.sort_by_key(|m| *m != Method::Portable);
        }
        out
    }

    fn c_open_confirm(&mut self, id: &str, update: bool) {
        let Some(e) = self.c_entry(id) else { return };
        if self.c_jobs.contains_key(id) || self.refuse_while_queue() {
            return;
        }
        match self.c_methods(&e).first() {
            Some(&method) => {
                self.c_dialog = Some(CDialog::Confirm {
                    id: id.to_string(),
                    method,
                    quick: false,
                    shortcut: true,
                    update,
                })
            }
            None => self.toast(
                format!(
                    "No Windows download of {} is known yet. Press Refresh, or open the project page.",
                    e.name
                ),
                true,
            ),
        }
    }

    /// Starts the download (and checks) chosen in the confirmation dialog.
    pub(super) fn c_start(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        method: Method,
        quick: bool,
        shortcut: bool,
    ) {
        let Some(e) = self.c_entry(id) else { return };
        if self.demo {
            self.toast("Demo mode: nothing is downloaded or installed.", false);
            return;
        }
        if method == Method::Winget {
            let result = self
                .winget
                .clone()
                .ok_or_else(|| "winget is not available on this PC.".to_string())
                .and_then(|w| community::winget_launch(&w, &e))
                .and_then(|l| community::Runner::run(&community::ShellRunner, &l));
            match result {
                Ok(()) => self.toast(
                    format!("winget is installing {} in its own window.", e.name),
                    false,
                ),
                Err(err) => self.toast(err, true),
            }
            return;
        }
        let latest = self.c_latest.get(id).cloned();
        let file = latest.as_ref().and_then(|l| {
            if method == Method::Portable {
                l.portable.clone()
            } else {
                l.setup.clone()
            }
        });
        let (Some(file), Some(latest)) = (file, latest) else {
            self.toast(
                format!("No download is known for {} yet. Press Refresh.", e.name),
                true,
            );
            return;
        };
        let kind = if method == Method::Portable {
            JobKind::Portable
        } else {
            JobKind::Install
        };
        let job = Job {
            kind,
            progress: Arc::new(AtomicU64::new(0)),
            total: file.size.unwrap_or(0),
            cancel: Arc::new(AtomicBool::new(false)),
            installing: false,
            asset: None,
        };
        let (progress, cancel) = (job.progress.clone(), job.cancel.clone());
        self.c_jobs.insert(id.to_string(), job);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let id = id.to_string();
        let dir = self.dirs.installers().join("other");
        let apps_root = self.dirs.apps();
        std::thread::spawn(move || {
            let result = community::download(&net::WinHttp, &e, &file, &dir, &progress, &cancel)
                .and_then(|path| {
                    if method == Method::Portable {
                        let exe =
                            community::extract_portable(&path, &apps_root, &e, &latest.version);
                        let _ = std::fs::remove_file(&path);
                        let exe = exe?;
                        let shortcut = shortcut.then(|| {
                            community::shortcut_path(&e)
                                .ok_or_else(|| "No Start menu folder.".to_string())
                                .and_then(|lnk| community::create_shortcut(&lnk, &exe, &e.name))
                        });
                        Ok(CReady::Portable { exe, shortcut })
                    } else {
                        let signature = crate::signature::check(&path);
                        Ok(CReady::Installer {
                            path,
                            signature,
                            quick,
                        })
                    }
                });
            let _ = tx.send(Msg::CJobDone(id, result));
            ctx.request_repaint();
        });
    }

    fn c_job_done(&mut self, id: &str, result: Result<CReady, String>) {
        self.c_jobs.remove(id);
        let name = self
            .c_entry(id)
            .map(|e| e.name)
            .unwrap_or_else(|| id.to_string());
        match result {
            Ok(CReady::Installer {
                path,
                signature,
                quick,
            }) => {
                self.c_dialog = Some(CDialog::Run {
                    id: id.to_string(),
                    path,
                    signature,
                    quick,
                });
            }
            Ok(CReady::Portable { exe, shortcut }) => {
                let folder = exe
                    .parent()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                self.toast(format!("{name} is ready in {folder}"), false);
                if let Some(Err(e)) = shortcut {
                    self.toast(e, true);
                }
                self.recompute_installed();
            }
            Err(e) if e == net::NetError::Cancelled.to_string() => {
                self.toast(format!("{name}: download cancelled."), false)
            }
            Err(e) => self.toast(format!("{name}: {e}"), true),
        }
    }

    /// Runs a checked installer after the user said yes.
    pub(super) fn c_run_installer(&mut self, id: &str, path: &std::path::Path, quick: bool) {
        let Some(e) = self.c_entry(id) else { return };
        if self.refuse_while_queue() {
            return;
        }
        if quick {
            self.c_install_quietly(&e, path);
            return;
        }
        let result = community::installer_launch(&e, path, quick)
            .and_then(|l| community::Runner::run(&community::ShellRunner, &l));
        match result {
            Ok(()) => self.toast(
                format!("The {} installer is open. Finish the steps there.", e.name),
                false,
            ),
            Err(err) => self.toast(err, true),
        }
    }

    fn c_launch(&mut self, id: &str) {
        if self.demo {
            self.toast("Demo mode: nothing is started.", false);
            return;
        }
        let result = match (self.c_entry(id), self.c_found.get(id)) {
            (Some(e), Some(f)) => {
                community::open_launch(&e, f, community::app_path(&e.exe), &|p| p.is_file())
            }
            _ => Err("This app is not installed.".to_string()),
        };
        if let Err(e) = result.and_then(|l| community::Runner::run(&community::ShellRunner, &l)) {
            self.toast(e, true);
        }
    }

    pub(super) fn c_uninstall(&mut self, id: &str) {
        if self.demo {
            self.toast("Demo mode: nothing is uninstalled.", false);
            return;
        }
        let (Some(e), Some(found)) = (self.c_entry(id), self.c_found.get(id).cloned()) else {
            return;
        };
        if self.refuse_while_queue() {
            return;
        }
        if found.portable.is_some() {
            let lnk = community::shortcut_path(&e);
            match community::remove_portable(&self.dirs.apps(), &e, lnk.as_deref()) {
                Ok(()) => {
                    self.toast(format!("{} was removed.", e.name), false);
                    self.recompute_installed();
                }
                Err(err) => self.toast(err, true),
            }
            return;
        }
        let result = community::uninstall_launch(&e, &found)
            .and_then(|l| community::Runner::run(&community::ShellRunner, &l));
        match result {
            Ok(()) => self.toast(
                format!("{}'s uninstaller is open. Finish the steps there.", e.name),
                false,
            ),
            Err(err) => self.toast(err, true),
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let (esc, left, right, find, f5) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.modifiers.command && i.key_pressed(egui::Key::F),
                i.key_pressed(egui::Key::F5),
            )
        });
        if let Some((id, index)) = self.lightbox.clone() {
            let count = self
                .find_app(&id)
                .map(|a| a.screenshots.len())
                .unwrap_or(0)
                .max(1);
            if esc {
                self.lightbox = None;
            } else if left {
                self.lightbox = Some((id, (index + count - 1) % count));
            } else if right {
                self.lightbox = Some((id, (index + 1) % count));
            }
            return;
        }
        if esc && self.self_notes {
            self.self_notes = false;
            return;
        }
        if esc && self.confirm_uninstall.is_none() && self.c_dialog.is_none() {
            if self.page.is_some() {
                self.page = None;
            } else if self.c_page.is_some() {
                self.c_page = None;
            }
        }
        if find {
            self.page = None;
            self.c_page = None;
            if matches!(self.tab, Tab::Settings | Tab::About) {
                self.tab = Tab::Discover;
            }
            self.focus_search = true;
        }
        if f5 {
            self.pending.push(Action::Refresh);
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let busy = self.checking
            || self.self_checking
            || self.c_checking
            || self.images.values().any(|i| matches!(i, Img::Loading));
        let Some(shot) = &mut self.shot else { return };
        ctx.request_repaint();
        shot.frames += 1;
        if shot.frames == 1 {
            ctx.set_pixels_per_point(1.0);
        }
        if shot.frames == 3 {
            // Now that one point is one pixel, this gives an exact 1280 x 800 image.
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(1280.0, 800.0)));
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let [w, h] = image.size;
            if let Some(parent) = shot.path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let result = image::save_buffer(
                &shot.path,
                image.as_raw(),
                w as u32,
                h as u32,
                image::ColorType::Rgba8,
            );
            if let Err(e) = result {
                eprintln!("screenshot failed: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            self.shot = None;
            return;
        }
        if !shot.requested && shot.frames > 40 && (!busy || shot.frames > 2400) {
            shot.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
    }

    // ----------------------------------------------------------------------------------
    // Frame: navigation, header, banners
    // ----------------------------------------------------------------------------------

    fn rail(&mut self, ctx: &egui::Context) {
        let p = pal_ctx(ctx);
        egui::SidePanel::left("rail")
            .exact_width(212.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.rail)
                    .inner_margin(Margin::symmetric(10, 14)),
            )
            .show(ctx, |ui| {
                let full = ui.max_rect();
                ui.painter().vline(
                    full.right() + 10.0,
                    full.y_range().expand(14.0),
                    Stroke::new(1.0_f32, p.border),
                );
                ui.spacing_mut().item_spacing.y = 4.0;
                widgets::row(ui, 40.0, |ui| {
                    ui.add_space(6.0);
                    if let Some(logo) = &self.logo {
                        ui.add(egui::Image::new(logo).fit_to_exact_size(vec2(30.0, 30.0)));
                    }
                    ui.label(RichText::new("ForgeDock").font(semibold(18.0)));
                    if self.demo {
                        widgets::badge(ui, "Demo", p.pink);
                    }
                });
                ui.add_space(12.0);
                let installed = self.installed.len();
                let updates = self.update_count();
                let c_updates = self
                    .community
                    .apps
                    .iter()
                    .filter(|e| self.c_state(e) == CState::Update)
                    .count();
                let items: [(Tab, Icon, &str, Option<usize>); 6] = [
                    (Tab::Discover, Icon::SHOP, "Discover", None),
                    (Tab::Installed, Icon::APPS, "Installed", Some(installed)),
                    (Tab::Updates, Icon::SYNC, "Updates", Some(updates)),
                    (
                        Tab::Community,
                        Icon::GLOBE,
                        "Other free apps",
                        Some(c_updates),
                    ),
                    (Tab::Settings, Icon::SETTINGS, "Settings", None),
                    (Tab::About, Icon::INFO, "About", None),
                ];
                for (tab, icon, label, count) in items {
                    if tab == Tab::Community {
                        ui.add_space(8.0);
                        let (line, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                        ui.painter().rect_filled(line, CornerRadius::ZERO, p.border);
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("   BY OTHER PEOPLE")
                                .font(semibold(11.0))
                                .color(p.faint),
                        );
                    }
                    if tab == Tab::Settings {
                        ui.add_space(8.0);
                        let (line, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                        ui.painter().rect_filled(line, CornerRadius::ZERO, p.border);
                        ui.add_space(8.0);
                    }
                    let active = self.tab == tab && self.page.is_none() && self.c_page.is_none();
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                    if active {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(9), p.selected);
                        let bar = Rect::from_min_size(
                            rect.left_center() - vec2(0.0, 9.0),
                            vec2(3.0, 18.0),
                        );
                        ui.painter()
                            .rect_filled(bar, CornerRadius::same(2), p.accent);
                    } else if resp.hovered() {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(9), p.hover);
                    }
                    let fg = if active { p.text } else { p.muted };
                    ui.painter().text(
                        rect.left_center() + vec2(16.0, 0.0),
                        Align2::LEFT_CENTER,
                        icon.glyph(),
                        theme::regular(16.0),
                        if active { p.accent } else { p.muted },
                    );
                    ui.painter().text(
                        rect.left_center() + vec2(46.0, 0.0),
                        Align2::LEFT_CENTER,
                        label,
                        if active {
                            semibold(14.0)
                        } else {
                            theme::regular(14.0)
                        },
                        fg,
                    );
                    if let Some(n) = count {
                        if matches!(tab, Tab::Updates | Tab::Community) && n > 0 {
                            let text = n.to_string();
                            let pill = Rect::from_center_size(
                                rect.right_center() - vec2(22.0, 0.0),
                                vec2(24.0, 20.0),
                            );
                            ui.painter()
                                .rect_filled(pill, CornerRadius::same(10), p.warn);
                            ui.painter().text(
                                pill.center(),
                                Align2::CENTER_CENTER,
                                text,
                                semibold(12.0),
                                egui::Color32::from_rgb(0x1c, 0x14, 0x02),
                            );
                        } else if tab == Tab::Installed {
                            ui.painter().text(
                                rect.right_center() - vec2(14.0, 0.0),
                                Align2::RIGHT_CENTER,
                                n.to_string(),
                                theme::regular(12.5),
                                p.faint,
                            );
                        }
                    }
                    if resp.clicked() {
                        self.tab = tab;
                        self.page = None;
                        self.c_page = None;
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.add_space(2.0);
                    let source = if self.demo {
                        "Built-in demo data"
                    } else {
                        match self.source {
                            Source::Live => "Catalogue: up to date",
                            Source::Saved => "Catalogue: saved copy",
                            Source::BuiltIn => "Catalogue: built-in copy",
                        }
                    };
                    ui.label(
                        RichText::new(format!("  {source}"))
                            .size(12.0)
                            .color(p.faint),
                    );
                });
            });
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        let page = self.page.clone().and_then(|id| self.find_app(&id));
        let c_page = self
            .c_page
            .clone()
            .filter(|_| self.tab == Tab::Community)
            .and_then(|id| self.c_entry(&id));
        widgets::row(ui, 40.0, |ui| {
            match (&page, &c_page) {
                (Some(app), _) => {
                    if widgets::ghost_button(ui, &Icon::BACK.with("Back")).clicked() {
                        self.page = None;
                    }
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("{}  /  {}", app.category, app.name)).color(p.muted),
                    );
                }
                (None, Some(e)) => {
                    if widgets::ghost_button(ui, &Icon::BACK.with("Back")).clicked() {
                        self.c_page = None;
                    }
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("Other free apps  /  {}", e.name)).color(p.muted),
                    );
                }
                (None, None) => {
                    let title = match self.tab {
                        Tab::Discover => "Discover",
                        Tab::Installed => "Installed",
                        Tab::Updates => "Updates",
                        Tab::Community => "Other free apps",
                        Tab::Settings => "Settings",
                        Tab::About => "About",
                    };
                    ui.label(RichText::new(title).font(semibold(24.0)));
                }
            }
            widgets::right(ui, |ui| {
                if self.checking || self.c_checking {
                    ui.add(egui::Spinner::new().size(18.0));
                    ui.label(RichText::new("Checking…").color(p.muted));
                } else if widgets::icon_button(ui, Icon::REFRESH, "Check for new versions (F5)")
                    .clicked()
                {
                    self.pending.push(Action::Refresh);
                }
                let searchable = page.is_none()
                    && c_page.is_none()
                    && matches!(
                        self.tab,
                        Tab::Discover | Tab::Installed | Tab::Updates | Tab::Community
                    );
                if searchable {
                    let edit = egui::TextEdit::singleline(&mut self.search)
                        .hint_text(Icon::SEARCH.with("Search apps"))
                        .desired_width(240.0)
                        .margin(Margin::symmetric(10, 7));
                    let resp = ui.add(edit);
                    if self.focus_search {
                        resp.request_focus();
                        self.focus_search = false;
                    }
                }
            });
        });
        ui.add_space(4.0);
        self.self_banner(ui);
        if let Some(err) = &self.api_error {
            let (icon, color) = match err {
                ApiError::Offline(_) => (Icon::OFFLINE, p.warn),
                ApiError::RateLimited { .. } => (Icon::CLOCK, p.warn),
                _ => (Icon::WARNING, p.danger),
            };
            let text = err.message(crate::now_epoch());
            Frame::new()
                .fill(color.gamma_multiply(0.12))
                .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.5)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon.glyph()).color(color));
                        ui.add(egui::Label::new(RichText::new(text).color(p.text)).wrap());
                    });
                });
            ui.add_space(6.0);
        }
    }

    // ----------------------------------------------------------------------------------
    // Dialogs and toasts
    // ----------------------------------------------------------------------------------

    pub(super) fn modal_frame(ctx: &egui::Context, margin: i8) -> Frame {
        let p = pal_ctx(ctx);
        Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::same(margin))
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_uninstall.clone() else {
            return;
        };
        let Some(app) = self.find_app(&id) else {
            self.confirm_uninstall = None;
            return;
        };
        let p = pal_ctx(ctx);
        let location = self
            .installed
            .get(&id)
            .map(|i| i.location.clone())
            .unwrap_or_default();
        let mut decision: Option<bool> = None;
        let modal = egui::Modal::new(egui::Id::new("confirm-uninstall"))
            .frame(Self::modal_frame(ctx, 22))
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(format!("Uninstall {}?", app.name)).font(semibold(19.0)));
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(if self.confirm_quiet {
                            format!(
                                "ForgeDock runs {}'s own uninstaller without windows and tells you when it is done. Your files made with the app stay.",
                                app.name
                            )
                        } else {
                            format!(
                                "ForgeDock starts {}'s own uninstaller. You confirm and finish it in its window.",
                                app.name
                            )
                        })
                        .color(p.muted),
                    )
                    .wrap(),
                );
                if !location.is_empty() {
                    ui.add(egui::Label::new(RichText::new(location).color(p.faint)).wrap());
                }
                ui.add_space(4.0);
                ui.checkbox(
                    &mut self.confirm_quiet,
                    "Uninstall quietly (no uninstaller windows)",
                );
                ui.add_space(10.0);
                // A fixed-height row: a bare right-to-left layout would stretch the modal.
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
                self.confirm_uninstall = None;
                self.uninstall(ctx, &id);
            }
            Some(false) => self.confirm_uninstall = None,
            None => {}
        }
    }

    fn lightbox_dialog(&mut self, ctx: &egui::Context) {
        let Some((id, index)) = self.lightbox.clone() else {
            return;
        };
        let shots = self
            .find_app(&id)
            .map(|a| a.screenshots)
            .unwrap_or_default();
        if shots.is_empty() {
            self.lightbox = None;
            return;
        }
        let index = index.min(shots.len() - 1);
        let url = shots[index].clone();
        let tex = self.image(ctx, &url, false);
        let failed = self.image_failed(&url, false);
        let p = pal_ctx(ctx);
        let screen = ctx.screen_rect().size();
        let max = vec2((screen.x - 140.0).max(320.0), (screen.y - 170.0).max(200.0));
        let size = match &tex {
            Some(t) => {
                let s = t.size_vec2();
                s * (max.x / s.x).min(max.y / s.y).min(1.0)
            }
            None => vec2(max.x.min(880.0), max.y.min(550.0)),
        };
        let mut go: Option<isize> = None;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("lightbox"))
            .frame(Self::modal_frame(ctx, 14))
            .show(ctx, |ui| {
                ui.set_width(size.x);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                match &tex {
                    Some(t) => {
                        egui::Image::new(t)
                            .corner_radius(CornerRadius::same(8))
                            .paint_at(ui, rect);
                    }
                    None => {
                        ui.painter().rect_filled(rect, CornerRadius::same(8), p.bg);
                        let text = if failed {
                            "This screenshot could not be loaded."
                        } else {
                            "Loading…"
                        };
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            text,
                            theme::regular(14.0),
                            p.muted,
                        );
                    }
                }
                ui.add_space(2.0);
                ui.allocate_ui_with_layout(
                    vec2(size.x, 36.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if widgets::ghost_button(ui, &Icon::CHEVRON_LEFT.with("Previous")).clicked()
                        {
                            go = Some(-1);
                        }
                        if widgets::ghost_button(ui, &Icon::CHEVRON_RIGHT.with("Next")).clicked() {
                            go = Some(1);
                        }
                        ui.label(
                            RichText::new(format!("{} of {}", index + 1, shots.len()))
                                .color(p.muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::ghost_button(ui, "Close").clicked() {
                                close = true;
                            }
                        });
                    },
                );
            });
        if close || modal.should_close() {
            self.lightbox = None;
        } else if let Some(step) = go {
            let n = shots.len() as isize;
            self.lightbox = Some((id, ((index as isize + step + n) % n) as usize));
        }
    }

    fn toasts_ui(&mut self, ctx: &egui::Context) {
        self.toasts
            .retain(|t| t.born.elapsed().as_secs_f32() < if t.error { 9.0 } else { 4.5 });
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let p = pal_ctx(ctx);
        egui::Area::new(egui::Id::new("toasts"))
            .anchor(Align2::RIGHT_BOTTOM, vec2(-18.0, -18.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                    for t in self.toasts.iter().rev().take(4) {
                        let color = if t.error { p.danger } else { p.ok };
                        Frame::new()
                            .fill(p.card)
                            .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.7)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_max_width(440.0);
                                ui.horizontal(|ui| {
                                    let icon = if t.error { Icon::ERROR } else { Icon::DONE };
                                    ui.label(RichText::new(icon.glyph()).color(color));
                                    ui.add(egui::Label::new(t.text.as_str()).wrap());
                                });
                            });
                    }
                });
            });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_messages(ctx);
        self.handle_keys(ctx);
        self.handle_screenshot(ctx);
        if !self.demo {
            self.self_tick(ctx);
        }
        self.queue_tick(ctx);

        // Installers and uninstallers run outside ForgeDock: look again now and then.
        if !self.demo && self.shot.is_none() {
            let focused = ctx.input(|i| i.focused);
            if focused && self.last_scan.elapsed() > Duration::from_secs(4) {
                self.rescan_registry(ctx);
            }
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        if !self.jobs.is_empty()
            || !self.c_jobs.is_empty()
            || self.self_job.is_some()
            || !self.uninstalling.is_empty()
            || !self.c_installing.is_empty()
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        self.rail(ctx);
        self.queue_panel(ctx);
        let p = pal_ctx(ctx);
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(p.bg)
                    .inner_margin(Margin::symmetric(24, 18)),
            )
            .show(ctx, |ui| {
                self.header(ui);
                match self.page.clone().and_then(|id| self.find_app(&id)) {
                    Some(app) => self.app_page(ui, &app),
                    None => match self.tab {
                        Tab::Discover => self.discover_ui(ui),
                        Tab::Installed => self.installed_ui(ui),
                        Tab::Updates => self.updates_ui(ui),
                        Tab::Community => {
                            match self.c_page.clone().and_then(|id| self.c_entry(&id)) {
                                Some(e) => self.c_app_page(ui, &e),
                                None => self.community_ui(ui),
                            }
                        }
                        Tab::Settings => self.settings_ui(ui),
                        Tab::About => self.about_ui(ui),
                    },
                }
            });

        self.lightbox_dialog(ctx);
        self.confirm_dialog(ctx);
        self.community_dialog(ctx);
        self.self_notes_dialog(ctx);
        self.install_dialog_ui(ctx);
        self.failure_dialog(ctx);
        self.toasts_ui(ctx);

        for action in std::mem::take(&mut self.pending) {
            self.act(ctx, action);
        }
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // Screenshots must not depend on where the mouse happens to be:
        // no hover highlights, no tooltips.
        if self.shot.is_some() {
            raw_input.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::PointerMoved(_)
                        | egui::Event::MouseMoved(_)
                        | egui::Event::PointerButton { .. }
                        | egui::Event::MouseWheel { .. }
                )
            });
            raw_input.events.push(egui::Event::PointerGone);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        for job in self.jobs.values().chain(self.c_jobs.values()) {
            job.cancel.store(true, Ordering::Relaxed);
        }
        if let Ok(q) = self.queue.lock() {
            q.stop.store(true, Ordering::Relaxed);
        }
    }
}
