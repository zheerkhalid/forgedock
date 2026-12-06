//! ForgeDock's self-updater.
//!
//! Network: a stand-in answers every request (GitHub API and downloads);
//! nothing is fetched from the internet. The setup is never run: a fake
//! installer runner records what it was asked to run.
//!
//! Files: the swap tests work on real folders (on D: when it exists, as C:
//! is short of space) holding copies of the ForgeDock.exe that cargo built
//! for these tests, and start those copies for real to see the new version
//! report that it started, or fail to and be rolled back. Every copy runs
//! with `FORGEDOCK_DATA_DIR` pointing into the test folder, so the settings
//! of the ForgeDock in daily use are never read or written; the only
//! processes stopped are the ones these tests started.

use forgedock::github::Release;
use forgedock::installed::RegEntry;
use forgedock::net::{Http, NetError, Reply};
use forgedock::selfupdate::{
    self, Child, HelperPlan, Journal, Launcher, Layout, Outcome, SetupRunner,
};
use forgedock::signature::{self, Signature};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

const LATEST: &str = "https://api.github.com/repos/zheerkhalid/forgedock/releases/latest";
const LIST: &str = "https://api.github.com/repos/zheerkhalid/forgedock/releases?per_page=10";

// ---------------------------------------------------------------------------
// Stand-ins
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct Canned {
    status: u32,
    location: Option<String>,
    body: Vec<u8>,
    etag: Option<String>,
    rate_remaining: Option<u64>,
    rate_reset: Option<u64>,
    /// Break the connection after this many bytes.
    cut_after: Option<usize>,
}

#[derive(Default)]
struct MockHttp {
    routes: HashMap<String, Canned>,
    /// "GET <url>" plus the headers sent.
    log: Mutex<Vec<(String, Vec<String>)>>,
}

impl MockHttp {
    fn route(mut self, url: &str, c: Canned) -> Self {
        self.routes.insert(url.to_string(), c);
        self
    }
    fn ok(self, url: &str, body: impl Into<Vec<u8>>) -> Self {
        self.route(
            url,
            Canned {
                status: 200,
                body: body.into(),
                ..Default::default()
            },
        )
    }
    fn redirect(self, url: &str, to: &str) -> Self {
        self.route(
            url,
            Canned {
                status: 302,
                location: Some(to.into()),
                ..Default::default()
            },
        )
    }
    fn requested(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|(u, _)| u.clone())
            .collect()
    }
    fn headers_of(&self, n: usize) -> Vec<String> {
        self.log.lock().unwrap()[n].1.clone()
    }
}

struct Cut {
    data: std::io::Cursor<Vec<u8>>,
    left: usize,
}

impl Read for Cut {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "connection reset",
            ));
        }
        let n = buf.len().min(self.left);
        let got = self.data.read(&mut buf[..n])?;
        self.left -= got;
        Ok(got)
    }
}

impl Http for MockHttp {
    fn send(&self, method: &str, url: &str, headers: &[&str]) -> Result<Reply, NetError> {
        self.log.lock().unwrap().push((
            format!("{method} {url}"),
            headers.iter().map(|h| h.to_string()).collect(),
        ));
        let c = self.routes.get(url).cloned().unwrap_or(Canned {
            status: 404,
            ..Default::default()
        });
        // Conditional requests.
        if let Some(tag) = &c.etag {
            if headers.contains(&format!("If-None-Match: {tag}").as_str()) {
                return Ok(Reply {
                    status: 304,
                    location: None,
                    length: Some(0),
                    rate_remaining: c.rate_remaining,
                    rate_reset: c.rate_reset,
                    etag: Some(tag.clone()),
                    body: Box::new(std::io::Cursor::new(Vec::new())),
                });
            }
        }
        let body: Box<dyn Read + Send> = match c.cut_after {
            Some(n) => Box::new(Cut {
                data: std::io::Cursor::new(c.body.clone()),
                left: n,
            }),
            None => Box::new(std::io::Cursor::new(c.body.clone())),
        };
        Ok(Reply {
            status: c.status,
            location: c.location,
            length: Some(c.body.len() as u64),
            rate_remaining: c.rate_remaining.or(Some(55)),
            rate_reset: c.rate_reset,
            etag: c.etag,
            body,
        })
    }
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn asset_url(tag: &str, name: &str) -> String {
    format!("https://github.com/zheerkhalid/forgedock/releases/download/{tag}/{name}")
}

fn cdn_url(name: &str) -> String {
    format!("https://release-assets.githubusercontent.com/github-production-release-asset/1/{name}?sig=x")
}

/// One release as the API describes it. `digest: None` leaves the field out.
fn release_value(
    tag: &str,
    assets: &[(&str, &[u8], Option<String>)],
    draft: bool,
    prerelease: bool,
) -> serde_json::Value {
    let assets: Vec<serde_json::Value> = assets
        .iter()
        .map(|(name, bytes, digest)| {
            let mut a = serde_json::json!({
                "name": name,
                "size": bytes.len(),
                "browser_download_url": asset_url(tag, name),
            });
            if let Some(d) = digest {
                a["digest"] = serde_json::Value::String(d.clone());
            }
            a
        })
        .collect();
    serde_json::json!({
        "tag_name": tag,
        "name": format!("ForgeDock {}", tag.trim_start_matches('v')),
        "draft": draft,
        "prerelease": prerelease,
        "published_at": "2026-12-06T12:00:00Z",
        "html_url": format!("https://github.com/zheerkhalid/forgedock/releases/tag/{tag}"),
        "body": "### Added\n- **ForgeDock updates itself**\n- A banner when a new version is out",
        "assets": assets,
    })
}

fn good(bytes: &[u8]) -> Option<String> {
    Some(format!("sha256:{}", sha(bytes)))
}

/// A mock serving `latest` and, for each asset, a redirect to GitHub's
/// download host and the file there.
fn serve(release: &serde_json::Value, files: &[(&str, &[u8])]) -> MockHttp {
    let tag = release["tag_name"].as_str().unwrap().to_string();
    let mut m = MockHttp::default().ok(LATEST, release.to_string());
    for (name, bytes) in files {
        m = m
            .redirect(&asset_url(&tag, name), &cdn_url(name))
            .ok(&cdn_url(name), bytes.to_vec());
    }
    m
}

fn offer_of(m: &MockHttp, current: &str) -> Release {
    let dir = scratch("offer");
    match selfupdate::check(m, &dir.join("etag.json"), current, false, 1_000).unwrap() {
        Outcome::Available(o) => o.release,
        other => panic!("expected an offer, got {other:?}"),
    }
}

struct FakeChild {
    alive: Arc<AtomicBool>,
    killed: Arc<AtomicBool>,
}

impl Child for FakeChild {
    fn running(&mut self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
    fn kill(&mut self) {
        self.killed.store(true, Ordering::SeqCst);
        self.alive.store(false, Ordering::SeqCst);
    }
    fn pid(&self) -> u32 {
        4242
    }
}

/// Records what it was asked to start. `on_start` decides what the "new
/// process" does: write the marker, exit, or nothing.
struct FakeLauncher {
    started: Mutex<Vec<(PathBuf, Vec<String>)>>,
    behaviour: Behaviour,
    killed: Arc<AtomicBool>,
}

#[derive(Clone, Copy)]
enum Behaviour {
    /// Reports that it started after a short while, then keeps running.
    StartsFine,
    /// Exits at once without reporting.
    Crashes,
    /// Runs but never reports.
    Hangs,
    /// Windows refuses to start it.
    Refused,
}

impl FakeLauncher {
    fn new(behaviour: Behaviour) -> Self {
        FakeLauncher {
            started: Mutex::new(Vec::new()),
            behaviour,
            killed: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Launcher for FakeLauncher {
    fn start(&self, exe: &Path, args: &[String]) -> Result<Box<dyn Child>, String> {
        self.started
            .lock()
            .unwrap()
            .push((exe.to_path_buf(), args.to_vec()));
        let alive = Arc::new(AtomicBool::new(true));
        match self.behaviour {
            Behaviour::Refused => return Err("not a valid application".into()),
            Behaviour::Crashes => alive.store(false, Ordering::SeqCst),
            Behaviour::Hangs => {}
            Behaviour::StartsFine => {
                let dir = exe.parent().unwrap().to_path_buf();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(300));
                    let j = selfupdate::read_journal(&dir).unwrap();
                    selfupdate::mark_started(&dir, &j.to);
                });
            }
        }
        Ok(Box::new(FakeChild {
            alive,
            killed: self.killed.clone(),
        }))
    }
}

struct FakeRunner {
    code: Result<u32, String>,
    ran: Mutex<Vec<(PathBuf, Vec<String>)>>,
    /// What "installing" does: replace the app's EXE.
    install_to: Option<(PathBuf, Vec<u8>)>,
}

impl SetupRunner for FakeRunner {
    fn run_and_wait(&self, exe: &Path, args: &[String]) -> Result<u32, String> {
        self.ran
            .lock()
            .unwrap()
            .push((exe.to_path_buf(), args.to_vec()));
        if let (Ok(0), Some((path, bytes))) = (&self.code, &self.install_to) {
            std::fs::write(path, bytes).unwrap();
        }
        self.code.clone()
    }
}

// ---------------------------------------------------------------------------
// Folders
// ---------------------------------------------------------------------------

static COUNTER: AtomicUsize = AtomicUsize::new(0);
static ENV: Once = Once::new();
/// Tests that start real processes run one at a time.
static REAL: Mutex<()> = Mutex::new(());

fn test_root() -> PathBuf {
    let d = Path::new("D:\\");
    let base = if d.is_dir() {
        d.join("ForgeDockTests")
    } else {
        std::env::temp_dir().join("ForgeDockTests")
    };
    base.join(format!("run-{}", std::process::id()))
}

/// A test folder, deleted when the test passes (kept for a look when it fails).
struct Tmp(PathBuf);

impl std::ops::Deref for Tmp {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn scratch(name: &str) -> Tmp {
    ENV.call_once(|| {
        // Folders of earlier runs.
        if let Some(base) = test_root().parent() {
            if let Ok(rd) = std::fs::read_dir(base) {
                for e in rd.flatten() {
                    if e.path() != test_root() {
                        let _ = std::fs::remove_dir_all(e.path());
                    }
                }
            }
        }
        // Every ForgeDock these tests start keeps its data in the test folder.
        // SAFETY (edition 2021: safe fn): set once, before any process starts.
        std::env::set_var("FORGEDOCK_DATA_DIR", test_root().join("data"));
        // ...and stays off the network, so GitHub's hourly limit is not used up.
        let _ = std::fs::create_dir_all(test_root().join("data"));
        let _ = std::fs::write(
            test_root().join("data").join("settings.json"),
            r#"{"check_at_start": false, "self_check": false}"#,
        );
    });
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = test_root().join(format!("{name}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Tmp(dir)
}

fn built_exe() -> Vec<u8> {
    std::fs::read(env!("CARGO_BIN_EXE_ForgeDock")).expect("the ForgeDock.exe cargo built")
}

const NEW_TAG: &[u8] = b"\0FORGEDOCK-TEST-NEW-BUILD\0";

/// The built EXE with a tag appended (data after the image is ignored by
/// Windows), so the "new version" can be told from the old one on disk.
fn new_exe() -> Vec<u8> {
    let mut b = built_exe();
    b.extend_from_slice(NEW_TAG);
    b
}

/// A portable folder of the "old version": the built EXE, the licence and
/// the portable marker.
fn portable_folder(name: &str) -> Tmp {
    let dir = scratch(name);
    std::fs::write(dir.join("ForgeDock.exe"), built_exe()).unwrap();
    std::fs::write(dir.join("LICENSE.txt"), b"old licence").unwrap();
    std::fs::write(dir.join("portable.txt"), b"old marker").unwrap();
    std::fs::write(dir.join("my-notes.txt"), b"user file, must survive").unwrap();
    dir
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut out);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in files {
            z.start_file(*name, opts).unwrap();
            z.write_all(bytes).unwrap();
        }
        z.finish().unwrap();
    }
    out.into_inner()
}

fn listing(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    v.sort();
    v
}

fn assert_old_intact(dir: &Path) {
    assert_eq!(
        std::fs::read(dir.join("ForgeDock.exe")).unwrap(),
        built_exe()
    );
    assert_eq!(
        std::fs::read(dir.join("LICENSE.txt")).unwrap(),
        b"old licence"
    );
    assert_eq!(
        std::fs::read(dir.join("portable.txt")).unwrap(),
        b"old marker"
    );
    assert_eq!(
        std::fs::read(dir.join("my-notes.txt")).unwrap(),
        b"user file, must survive"
    );
    assert_eq!(
        listing(dir),
        vec![
            "ForgeDock.exe",
            "LICENSE.txt",
            "my-notes.txt",
            "portable.txt"
        ],
        "no .old files and no staging folder left behind"
    );
}

fn wait_until(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    f()
}

fn progress() -> (AtomicU64, AtomicBool) {
    (AtomicU64::new(0), AtomicBool::new(false))
}

// ---------------------------------------------------------------------------
// Check
// ---------------------------------------------------------------------------

#[test]
fn offers_a_newer_version_and_never_an_older_one() {
    let rel = release_value(
        "v1.3.0",
        &[("ForgeDock.exe", b"x", good(b"x"))],
        false,
        false,
    );
    let m = MockHttp::default().ok(LATEST, rel.to_string());
    let dir = scratch("check");
    let file = dir.join("etag.json");
    match selfupdate::check(&m, &file, "1.2.0", false, 1).unwrap() {
        Outcome::Available(o) => {
            assert_eq!(o.version(), "1.3.0");
            assert!(!o.prerelease);
            assert!(o.release.notes.contains("updates itself"));
        }
        other => panic!("{other:?}"),
    }
    // The same version, and an older one offered to a newer copy.
    assert_eq!(
        selfupdate::check(&m, &file, "1.3.0", false, 2).unwrap(),
        Outcome::UpToDate {
            latest: Some("1.3.0".into())
        }
    );
    assert_eq!(
        selfupdate::check(&m, &file, "1.4.2", false, 3).unwrap(),
        Outcome::UpToDate {
            latest: Some("1.3.0".into())
        }
    );
    // Only the one API address was ever asked; nothing was downloaded.
    assert!(m.requested().iter().all(|r| r == &format!("GET {LATEST}")));
}

#[test]
fn drafts_are_ignored_and_prereleases_need_beta() {
    let list = serde_json::json!([
        release_value("v1.5.0", &[], true, false),
        release_value("v1.4.0-beta.1", &[], false, true),
        release_value("v1.3.0", &[], false, false),
        release_value("nightly", &[], false, false),
    ]);
    let m = MockHttp::default()
        .ok(
            LATEST,
            release_value("v1.3.0", &[], false, false).to_string(),
        )
        .ok(LIST, list.to_string());
    let dir = scratch("beta");
    let file = dir.join("etag.json");
    // Without beta updates: releases/latest only.
    match selfupdate::check(&m, &file, "1.2.0", false, 1).unwrap() {
        Outcome::Available(o) => assert_eq!(o.version(), "1.3.0"),
        other => panic!("{other:?}"),
    }
    // With beta updates: the release list; the draft is never offered.
    match selfupdate::check(&m, &file, "1.2.0", true, 2).unwrap() {
        Outcome::Available(o) => {
            assert_eq!(o.version(), "1.4.0-beta.1");
            assert!(o.prerelease);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        m.requested(),
        vec![format!("GET {LATEST}"), format!("GET {LIST}")]
    );
    // A pre-release answered on the "latest" address is still not offered
    // without beta updates.
    let m2 = MockHttp::default().ok(
        LATEST,
        release_value("v1.4.0-rc.1", &[], false, true).to_string(),
    );
    assert!(matches!(
        selfupdate::check(&m2, &dir.join("e2.json"), "1.3.0", false, 1).unwrap(),
        Outcome::UpToDate { .. }
    ));
    // The release itself is preferred to its pre-release.
    let pick = selfupdate::pick(
        selfupdate::candidates(
            &serde_json::json!([
                release_value("v1.4.0-rc.2", &[], false, true),
                release_value("v1.4.0", &[], false, false)
            ])
            .to_string(),
            true,
        )
        .unwrap(),
        "1.3.0",
        true,
    );
    assert!(matches!(pick, Outcome::Available(o) if o.version() == "1.4.0"));
}

#[test]
fn etag_makes_repeat_checks_free() {
    let rel = release_value("v1.3.0", &[], false, false);
    let m = MockHttp::default().route(
        LATEST,
        Canned {
            status: 200,
            body: rel.to_string().into_bytes(),
            etag: Some("W/\"abc123\"".into()),
            ..Default::default()
        },
    );
    let dir = scratch("etag");
    let file = dir.join("etag.json");
    let first = selfupdate::check(&m, &file, "1.2.0", false, 1).unwrap();
    assert!(!m
        .headers_of(0)
        .iter()
        .any(|h| h.starts_with("If-None-Match")));
    let second = selfupdate::check(&m, &file, "1.2.0", false, 2).unwrap();
    assert!(m
        .headers_of(1)
        .contains(&"If-None-Match: W/\"abc123\"".to_string()));
    assert_eq!(first, second, "a 304 answer reuses the saved release");
}

#[test]
fn rate_limit_is_reported_with_its_reset_time() {
    let m = MockHttp::default().route(
        LATEST,
        Canned {
            status: 403,
            rate_remaining: Some(0),
            rate_reset: Some(1_900_000_000),
            ..Default::default()
        },
    );
    let dir = scratch("limit");
    let r = selfupdate::check(&m, &dir.join("e.json"), "1.2.0", false, 1);
    assert_eq!(
        r,
        Err(forgedock::github::ApiError::RateLimited {
            reset: Some(1_900_000_000)
        })
    );
}

// ---------------------------------------------------------------------------
// Assets, download and verification
// ---------------------------------------------------------------------------

#[test]
fn the_file_matches_the_kind_of_copy_and_needs_a_digest() {
    let rel_v = release_value(
        "v1.3.0",
        &[
            ("ForgeDock-Setup.exe", b"setup", good(b"setup")),
            ("ForgeDock-1.3.0-portable-x64.zip", b"zip", good(b"zip")),
            ("ForgeDock.exe", b"exe", None),
        ],
        false,
        false,
    );
    let rel = selfupdate::candidates(&rel_v.to_string(), false).unwrap()[0]
        .0
        .clone();
    let d = PathBuf::from("D:\\x");
    let inst = Layout::Installed {
        dir: d.clone(),
        per_user: true,
    };
    assert_eq!(
        selfupdate::pick_asset(&rel, &inst).unwrap().name,
        "ForgeDock-Setup.exe"
    );
    let port = Layout::Portable { dir: d.clone() };
    assert_eq!(
        selfupdate::pick_asset(&rel, &port).unwrap().name,
        "ForgeDock-1.3.0-portable-x64.zip"
    );
    // No digest published for the bare EXE: refused.
    let err = selfupdate::pick_asset(&rel, &Layout::Bare { dir: d }).unwrap_err();
    assert!(err.contains("SHA-256"), "{err}");
}

#[test]
fn downloads_follow_only_github_redirects_and_must_match() {
    let bytes = b"MZ pretend program".to_vec();
    let rel = release_value(
        "v1.3.0",
        &[("ForgeDock.exe", &bytes, good(&bytes))],
        false,
        false,
    );
    let m = serve(&rel, &[("ForgeDock.exe", &bytes)]);
    let release = offer_of(&m, "1.2.0");
    let asset = release.assets[0].clone();
    let dir = scratch("dl");
    let (p, c) = progress();
    let file = selfupdate::download(&m, &asset, &dir, &p, &c).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    assert_eq!(p.load(Ordering::Relaxed), bytes.len() as u64);

    // Wrong SHA-256: refused and deleted.
    let mut wrong = asset.clone();
    wrong.sha256 = Some(sha(b"something else"));
    let dir2 = scratch("dl-hash");
    let err = selfupdate::download(&m, &wrong, &dir2, &p, &c).unwrap_err();
    assert!(err.contains("checksum"), "{err}");
    assert!(listing(&dir2).is_empty());

    // Wrong size.
    let mut short = asset.clone();
    short.size += 5;
    let dir3 = scratch("dl-size");
    assert!(selfupdate::download(&m, &short, &dir3, &p, &c).is_err());
    assert!(listing(&dir3).is_empty());

    // No digest: refused before any request.
    let mut nodigest = asset.clone();
    nodigest.sha256 = None;
    let before = m.requested().len();
    assert!(selfupdate::download(&m, &nodigest, &dir3, &p, &c).is_err());
    assert_eq!(m.requested().len(), before);

    // A redirect anywhere but GitHub's download hosts is refused before it is followed.
    let evil = MockHttp::default().redirect(&asset.url, "https://evil.example/ForgeDock.exe");
    let dir4 = scratch("dl-evil");
    let err = selfupdate::download(&evil, &asset, &dir4, &p, &c).unwrap_err();
    assert!(err.contains("Refused"), "{err}");
    assert!(!evil.requested().iter().any(|r| r.contains("evil.example")));
    // Plain HTTP is refused, even on GitHub's host.
    let http = MockHttp::default().redirect(
        &asset.url,
        "http://release-assets.githubusercontent.com/x/ForgeDock.exe",
    );
    assert!(selfupdate::download(&http, &asset, &dir4, &p, &c).is_err());
    // An asset address outside the repository is refused outright.
    let mut foreign = asset.clone();
    foreign.url =
        "https://github.com/someoneelse/forgedock/releases/download/v1.3.0/ForgeDock.exe".into();
    assert!(selfupdate::download(&m, &foreign, &dir4, &p, &c).is_err());
    assert!(listing(&dir4).is_empty());
}

#[test]
fn interrupted_download_leaves_nothing() {
    let bytes = vec![7u8; 300_000];
    let rel = release_value(
        "v1.3.0",
        &[("ForgeDock.exe", &bytes, good(&bytes))],
        false,
        false,
    );
    let m = serve(&rel, &[]).route(
        &cdn_url("ForgeDock.exe"),
        Canned {
            status: 200,
            body: bytes.clone(),
            cut_after: Some(100_000),
            ..Default::default()
        },
    );
    let m = m.redirect(
        &asset_url("v1.3.0", "ForgeDock.exe"),
        &cdn_url("ForgeDock.exe"),
    );
    let release = offer_of(&m, "1.2.0");
    let dir = scratch("cut");
    let (p, c) = progress();
    let err = selfupdate::download(&m, &release.assets[0], &dir, &p, &c).unwrap_err();
    assert!(
        err.contains("reach the server") || err.contains("reset"),
        "{err}"
    );
    assert!(listing(&dir).is_empty(), "no partial file is kept");
}

// ---------------------------------------------------------------------------
// Kind of copy
// ---------------------------------------------------------------------------

fn reg(dir: &Path, per_user: bool) -> RegEntry {
    RegEntry {
        key_name: format!("{}_is1", selfupdate::APP_ID.to_lowercase()),
        display_name: "ForgeDock 1.2.0".into(),
        display_version: "1.2.0".into(),
        install_location: format!("{}\\", dir.display()),
        uninstall_string: format!("\"{}\\unins000.exe\"", dir.display()),
        per_user,
        ..Default::default()
    }
}

#[test]
fn detects_installed_portable_and_bare_copies() {
    let inst = scratch("layout-inst");
    std::fs::write(inst.join("ForgeDock.exe"), b"MZ").unwrap();
    std::fs::write(inst.join("LICENSE.txt"), b"l").unwrap();
    std::fs::write(inst.join("unins000.exe"), b"MZ").unwrap();
    let exe = inst.join("ForgeDock.exe");
    assert_eq!(
        selfupdate::detect_layout(&exe, &[reg(&inst, true)]),
        Layout::Installed {
            dir: inst.clone(),
            per_user: true
        }
    );
    assert_eq!(
        selfupdate::detect_layout(&exe, &[reg(&inst, false)]),
        Layout::Installed {
            dir: inst.clone(),
            per_user: false
        }
    );
    // The same files, but the registry points elsewhere: not this copy.
    let elsewhere = scratch("layout-else");
    assert_eq!(
        selfupdate::detect_layout(&exe, &[reg(&elsewhere, true)]),
        Layout::Bare { dir: inst.clone() }
    );

    let port = scratch("layout-port");
    std::fs::write(port.join("ForgeDock.exe"), b"MZ").unwrap();
    std::fs::write(port.join("portable.txt"), b"p").unwrap();
    assert_eq!(
        selfupdate::detect_layout(&port.join("ForgeDock.exe"), &[reg(&inst, true)]),
        Layout::Portable { dir: port.clone() }
    );
    // 1.2.0's portable ZIP had no marker: ForgeDock.exe and LICENSE.txt.
    let old_port = scratch("layout-port-120");
    std::fs::write(old_port.join("ForgeDock.exe"), b"MZ").unwrap();
    std::fs::write(old_port.join("LICENSE.txt"), b"l").unwrap();
    assert_eq!(
        selfupdate::detect_layout(&old_port.join("ForgeDock.exe"), &[]),
        Layout::Portable {
            dir: old_port.to_path_buf()
        }
    );
    let bare = scratch("layout-bare");
    std::fs::write(bare.join("ForgeDock.exe"), b"MZ").unwrap();
    assert_eq!(
        selfupdate::detect_layout(&bare.join("ForgeDock.exe"), &[]),
        Layout::Bare {
            dir: bare.to_path_buf()
        }
    );
}

// ---------------------------------------------------------------------------
// Installed copy: setup through the helper, with a fake installer runner
// ---------------------------------------------------------------------------

#[test]
fn installed_copy_runs_the_setup_silently_and_relaunches() {
    let setup_bytes = b"MZ pretend setup".to_vec();
    let rel = release_value(
        "v1.3.0",
        &[("ForgeDock-Setup.exe", &setup_bytes, good(&setup_bytes))],
        false,
        false,
    );
    let m = serve(&rel, &[("ForgeDock-Setup.exe", &setup_bytes)]);
    let release = offer_of(&m, "1.2.0");
    let app_dir = scratch("installed-app");
    let app_exe = app_dir.join("ForgeDock.exe");
    std::fs::write(&app_exe, b"MZ old").unwrap();
    let layout = Layout::Installed {
        dir: app_dir.clone(),
        per_user: true,
    };
    let asset = selfupdate::pick_asset(&release, &layout).unwrap().clone();
    let work = scratch("installed-work");
    let (p, c) = progress();
    let setup = selfupdate::prepare_installer(
        &m,
        &asset,
        &work,
        &Signature::NotSigned,
        &|_| Signature::NotSigned,
        &p,
        &c,
    )
    .unwrap();
    let plan = HelperPlan {
        wait_pid: 999_999,
        setup: setup.clone(),
        setup_size: asset.size,
        setup_sha256: asset.sha256.clone().unwrap(),
        args: selfupdate::setup_args(true, &work.join("setup.log")),
        app_exe: app_exe.clone(),
        from: "1.2.0".into(),
        to: "1.3.0".into(),
    };
    // The helper is a copy of the running EXE outside the install folder.
    let launcher = FakeLauncher::new(Behaviour::Hangs);
    selfupdate::start_helper(&launcher, &plan, &work, &app_exe).unwrap();
    let (helper, args) = launcher.started.lock().unwrap()[0].clone();
    assert_eq!(helper, work.join(selfupdate::HELPER_EXE));
    assert_eq!(std::fs::read(&helper).unwrap(), b"MZ old");
    assert_eq!(args[0], "--self-update-helper");
    let saved: HelperPlan =
        serde_json::from_str(&std::fs::read_to_string(&args[1]).unwrap()).unwrap();
    assert_eq!(saved, plan);

    // The helper: waits for ForgeDock, runs the setup silently, relaunches.
    let waited = Mutex::new(Vec::new());
    let runner = FakeRunner {
        code: Ok(0),
        ran: Mutex::new(Vec::new()),
        install_to: Some((app_exe.clone(), b"MZ new".to_vec())),
    };
    let relauncher = FakeLauncher::new(Behaviour::Hangs);
    let code = selfupdate::run_helper(
        &plan,
        &|pid, _| {
            waited.lock().unwrap().push(pid);
            true
        },
        &runner,
        &relauncher,
    )
    .unwrap();
    assert_eq!(code, 0);
    assert_eq!(*waited.lock().unwrap(), vec![999_999]);
    let (ran, setup_args) = runner.ran.lock().unwrap()[0].clone();
    assert_eq!(ran, setup);
    assert_eq!(
        &setup_args[..4],
        &[
            "/SILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/CLOSEAPPLICATIONS"
        ]
    );
    assert!(!setup_args.contains(&"/ALLUSERS".to_string()));
    assert_eq!(
        relauncher.started.lock().unwrap()[0],
        (
            app_exe.clone(),
            vec!["--updated-from".to_string(), "1.2.0".to_string()]
        )
    );
    assert_eq!(std::fs::read(&app_exe).unwrap(), b"MZ new");
}

#[test]
fn helper_reports_a_failed_or_tampered_setup() {
    let work = scratch("helper-fail");
    let setup = work.join("ForgeDock-Setup.exe");
    std::fs::write(&setup, b"MZ setup").unwrap();
    let app_exe = work.join("ForgeDock.exe");
    std::fs::write(&app_exe, b"MZ old").unwrap();
    let plan = HelperPlan {
        wait_pid: 1,
        setup: setup.clone(),
        setup_size: 8,
        setup_sha256: sha(b"MZ setup"),
        args: selfupdate::setup_args(false, &work.join("setup.log")),
        app_exe: app_exe.clone(),
        from: "1.2.0".into(),
        to: "1.3.0".into(),
    };
    assert!(plan.args.contains(&"/ALLUSERS".to_string()));
    // The setup fails: ForgeDock is started again and told so.
    let runner = FakeRunner {
        code: Ok(5),
        ran: Mutex::new(Vec::new()),
        install_to: None,
    };
    let l = FakeLauncher::new(Behaviour::Hangs);
    assert_eq!(
        selfupdate::run_helper(&plan, &|_, _| true, &runner, &l),
        Ok(5)
    );
    let args = l.started.lock().unwrap()[0].1.clone();
    assert_eq!(args[0], "--update-failed");
    assert!(args[1].contains("code 5"));
    // The setup changed after it was checked: never run.
    std::fs::write(&setup, b"MZ evil!").unwrap();
    let runner2 = FakeRunner {
        code: Ok(0),
        ran: Mutex::new(Vec::new()),
        install_to: None,
    };
    let l2 = FakeLauncher::new(Behaviour::Hangs);
    assert!(selfupdate::run_helper(&plan, &|_, _| true, &runner2, &l2).is_err());
    assert!(runner2.ran.lock().unwrap().is_empty());
    assert_eq!(l2.started.lock().unwrap()[0].1[0], "--update-failed");
}

#[test]
fn setup_signed_by_someone_else_is_refused() {
    let setup_bytes = b"MZ pretend setup".to_vec();
    let rel = release_value(
        "v1.3.0",
        &[("ForgeDock-Setup.exe", &setup_bytes, good(&setup_bytes))],
        false,
        false,
    );
    let m = serve(&rel, &[("ForgeDock-Setup.exe", &setup_bytes)]);
    let release = offer_of(&m, "1.2.0");
    let work = scratch("setup-signer");
    let (p, c) = progress();
    let err = selfupdate::prepare_installer(
        &m,
        &release.assets[0],
        &work,
        &Signature::NotSigned,
        &|_| Signature::Signed("Mallory Ltd".into()),
        &p,
        &c,
    )
    .unwrap_err();
    assert!(err.contains("Mallory Ltd"), "{err}");
    assert!(listing(&work).is_empty(), "the refused setup is deleted");
}

// ---------------------------------------------------------------------------
// Swap logic with a fake launcher
// ---------------------------------------------------------------------------

fn staged_folder(name: &str) -> Tmp {
    let dir = scratch(name);
    std::fs::write(dir.join("ForgeDock.exe"), b"MZ old").unwrap();
    std::fs::write(dir.join("LICENSE.txt"), b"old licence").unwrap();
    selfupdate::fresh_staging(&dir).unwrap();
    let zip = dir.join("u.zip");
    std::fs::write(
        &zip,
        zip_of(&[
            ("ForgeDock.exe", b"MZ new"),
            ("LICENSE.txt", b"new licence"),
            ("portable.txt", b"new marker"),
        ]),
    )
    .unwrap();
    selfupdate::stage_zip(&zip, &dir, "ForgeDock.exe").unwrap();
    std::fs::remove_file(&zip).unwrap();
    dir
}

#[test]
fn swap_confirmed_by_the_new_version() {
    let dir = staged_folder("swap-ok");
    let l = FakeLauncher::new(Behaviour::StartsFine);
    let child = selfupdate::apply_swap(
        &l,
        &dir,
        "ForgeDock.exe",
        "1.2.0",
        "1.3.0",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(child.pid(), 4242);
    let (exe, args) = l.started.lock().unwrap()[0].clone();
    assert_eq!(exe, dir.join("ForgeDock.exe"));
    assert_eq!(args, vec!["--updated-from", "1.2.0"]);
    assert_eq!(std::fs::read(dir.join("ForgeDock.exe")).unwrap(), b"MZ new");
    assert_eq!(
        std::fs::read(dir.join("ForgeDock.exe.old")).unwrap(),
        b"MZ old"
    );
    let j: Journal = selfupdate::read_journal(&dir).unwrap();
    assert!(j.confirmed);
    assert_eq!(j.added, vec!["portable.txt"]);
    // The new version tidies up once the old one has gone.
    assert!(selfupdate::finish_when_ready(&dir, Duration::from_secs(5)));
    assert_eq!(
        listing(&dir),
        vec!["ForgeDock.exe", "LICENSE.txt", "portable.txt"]
    );
}

#[test]
fn swap_rolled_back_when_the_new_version_fails() {
    for (name, behaviour, timeout) in [
        ("refused", Behaviour::Refused, 10),
        ("crashes", Behaviour::Crashes, 10),
        ("hangs", Behaviour::Hangs, 1),
    ] {
        let dir = staged_folder(&format!("swap-{name}"));
        let l = FakeLauncher::new(behaviour);
        let err = selfupdate::apply_swap(
            &l,
            &dir,
            "ForgeDock.exe",
            "1.2.0",
            "1.3.0",
            Duration::from_secs(timeout),
        )
        .err()
        .expect("must fail");
        assert!(err.contains("undone"), "{name}: {err}");
        assert_eq!(
            std::fs::read(dir.join("ForgeDock.exe")).unwrap(),
            b"MZ old",
            "{name}"
        );
        assert_eq!(
            std::fs::read(dir.join("LICENSE.txt")).unwrap(),
            b"old licence"
        );
        assert_eq!(
            listing(&dir),
            vec!["ForgeDock.exe", "LICENSE.txt"],
            "{name}"
        );
        if matches!(behaviour, Behaviour::Hangs) {
            assert!(
                l.killed.load(Ordering::SeqCst),
                "the silent new version is stopped"
            );
        }
    }
}

#[test]
fn startup_housekeeping() {
    // Left-over .old files without a journal are deleted.
    let dir = scratch("house");
    std::fs::write(dir.join("ForgeDock.exe"), b"MZ").unwrap();
    std::fs::write(dir.join("ForgeDock.exe.old"), b"MZ old").unwrap();
    std::fs::write(dir.join("LICENSE.txt.old"), b"old").unwrap();
    assert_eq!(
        selfupdate::housekeeping(&dir, "1.3.0"),
        selfupdate::Startup::Tidied
    );
    assert_eq!(listing(&dir), vec!["ForgeDock.exe"]);

    // The new version of a pending swap recognises itself.
    let dir = staged_folder("house-new");
    selfupdate::swap_in(&dir, "ForgeDock.exe", "1.2.0", "1.3.0").unwrap();
    assert_eq!(
        selfupdate::housekeeping(&dir, "1.3.0"),
        selfupdate::Startup::NewVersion {
            from: "1.2.0".into()
        }
    );
    // An abandoned swap to another version is undone.
    let journal = dir.join(".forgedock-update").join("journal.json");
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(&journal)
        .unwrap();
    f.set_modified(std::time::SystemTime::now() - Duration::from_secs(600))
        .unwrap();
    drop(f);
    assert_eq!(
        selfupdate::housekeeping(&dir, "1.2.0"),
        selfupdate::Startup::Tidied
    );
    assert_eq!(std::fs::read(dir.join("ForgeDock.exe")).unwrap(), b"MZ old");
    assert_eq!(listing(&dir), vec!["ForgeDock.exe", "LICENSE.txt"]);
}

#[test]
fn unsafe_zips_are_refused() {
    let dir = scratch("zips");
    selfupdate::fresh_staging(&dir).unwrap();
    for (what, files) in [
        ("folder", vec![("sub/ForgeDock.exe", &b"MZ"[..])]),
        ("escape", vec![("../ForgeDock.exe", &b"MZ"[..])]),
        ("no exe", vec![("LICENSE.txt", &b"l"[..])]),
        (
            "old",
            vec![("ForgeDock.exe", &b"MZ"[..]), ("x.old", &b"o"[..])],
        ),
    ] {
        let zip = dir.join("t.zip");
        std::fs::write(&zip, zip_of(&files)).unwrap();
        assert!(
            selfupdate::stage_zip(&zip, &dir, "ForgeDock.exe").is_err(),
            "{what}"
        );
    }
}

// ---------------------------------------------------------------------------
// Real folders, real ForgeDock.exe copies
// ---------------------------------------------------------------------------

/// Download, verify and stage through the stand-in network, as ForgeDock
/// does for a portable copy.
fn prepare_portable(
    dir: &Path,
    zip: &[u8],
    digest: Option<String>,
    m_extra: impl FnOnce(MockHttp) -> MockHttp,
) -> Result<(), String> {
    let name = "ForgeDock-1.3.0-portable-x64.zip";
    let rel = release_value("v1.3.0", &[(name, zip, digest)], false, false);
    let m = m_extra(serve(&rel, &[(name, zip)]));
    let release =
        match selfupdate::check(&m, &scratch("etag").join("e.json"), "1.2.9", false, 1).unwrap() {
            Outcome::Available(o) => o.release,
            other => panic!("{other:?}"),
        };
    let layout = selfupdate::detect_layout(&dir.join("ForgeDock.exe"), &[]);
    assert_eq!(
        layout,
        Layout::Portable {
            dir: dir.to_path_buf()
        }
    );
    // pick_asset refuses a missing digest; go through download for the rest.
    let asset = selfupdate::pick_asset(&release, &layout)?.clone();
    let (p, c) = progress();
    selfupdate::prepare_swap(
        &m,
        &asset,
        &layout,
        "ForgeDock.exe",
        &signature::check(&dir.join("ForgeDock.exe")),
        &signature::check,
        &p,
        &c,
    )
}

fn good_zip() -> Vec<u8> {
    zip_of(&[
        ("ForgeDock.exe", &new_exe()),
        ("LICENSE.txt", b"new licence"),
        ("portable.txt", b"new marker"),
    ])
}

#[test]
fn real_portable_update_starts_the_new_exe_and_cleans_up() {
    let _one = REAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = portable_folder("real-ok");
    prepare_portable(&dir, &good_zip(), good(&good_zip()), |m| m).unwrap();
    // Staged, nothing replaced yet.
    assert_eq!(
        std::fs::read(dir.join("ForgeDock.exe")).unwrap(),
        built_exe()
    );
    let version = forgedock::VERSION;
    let mut child = selfupdate::apply_swap(
        &selfupdate::ShellLauncher,
        &dir,
        "ForgeDock.exe",
        "1.2.9",
        version,
        Duration::from_secs(60),
    )
    .expect("the new ForgeDock reports that it started");
    assert!(child.running());
    assert_eq!(std::fs::read(dir.join("ForgeDock.exe")).unwrap(), new_exe());
    assert_eq!(
        std::fs::read(dir.join("LICENSE.txt")).unwrap(),
        b"new licence"
    );
    // The "old process" here is this test, not the old EXE, so the new
    // ForgeDock can delete the .old files straight away.
    let tidy = wait_until(Duration::from_secs(30), || {
        listing(&dir)
            == vec![
                "ForgeDock.exe",
                "LICENSE.txt",
                "my-notes.txt",
                "portable.txt",
            ]
    });
    child.kill();
    assert!(tidy, "left: {:?}", listing(&dir));
    assert_eq!(
        std::fs::read(dir.join("my-notes.txt")).unwrap(),
        b"user file, must survive"
    );
}

#[test]
fn real_bare_exe_update() {
    let _one = REAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch("real-bare");
    std::fs::write(dir.join("ForgeDock.exe"), built_exe()).unwrap();
    let new = new_exe();
    let rel = release_value(
        "v1.3.0",
        &[("ForgeDock.exe", &new, good(&new))],
        false,
        false,
    );
    let m = serve(&rel, &[("ForgeDock.exe", &new)]);
    let release = offer_of(&m, "1.2.9");
    let layout = selfupdate::detect_layout(&dir.join("ForgeDock.exe"), &[]);
    assert_eq!(layout, Layout::Bare { dir: dir.clone() });
    let asset = selfupdate::pick_asset(&release, &layout).unwrap().clone();
    let (p, c) = progress();
    selfupdate::prepare_swap(
        &m,
        &asset,
        &layout,
        "ForgeDock.exe",
        &Signature::NotSigned,
        &signature::check,
        &p,
        &c,
    )
    .unwrap();
    let mut child = selfupdate::apply_swap(
        &selfupdate::ShellLauncher,
        &dir,
        "ForgeDock.exe",
        "1.2.9",
        forgedock::VERSION,
        Duration::from_secs(60),
    )
    .unwrap();
    let tidy = wait_until(Duration::from_secs(30), || {
        listing(&dir) == vec!["ForgeDock.exe"]
    });
    child.kill();
    assert!(tidy, "left: {:?}", listing(&dir));
    assert_eq!(std::fs::read(dir.join("ForgeDock.exe")).unwrap(), new);
}

#[test]
fn real_rollback_when_the_new_exe_is_broken() {
    let _one = REAL.lock().unwrap_or_else(|e| e.into_inner());
    // A truncated EXE: Windows refuses to start it.
    let dir = portable_folder("real-broken");
    let mut broken = new_exe();
    broken.truncate(4096);
    let zip = zip_of(&[("ForgeDock.exe", &broken), ("LICENSE.txt", b"new licence")]);
    prepare_portable(&dir, &zip, good(&zip), |m| m).unwrap();
    let err = selfupdate::apply_swap(
        &selfupdate::ShellLauncher,
        &dir,
        "ForgeDock.exe",
        "1.2.9",
        forgedock::VERSION,
        Duration::from_secs(30),
    )
    .err()
    .unwrap();
    assert!(
        err.contains("could not be started") && err.contains("undone"),
        "{err}"
    );
    assert_old_intact(&dir);
}

#[test]
fn real_rollback_when_the_new_exe_exits_at_once() {
    let _one = REAL.lock().unwrap_or_else(|e| e.into_inner());
    // A real program that is not ForgeDock: it starts, complains about the
    // arguments and exits without ever reporting.
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let whoami = std::fs::read(Path::new(&sys).join("System32").join("whoami.exe")).unwrap();
    let dir = portable_folder("real-exits");
    let zip = zip_of(&[("ForgeDock.exe", &whoami)]);
    prepare_portable(&dir, &zip, good(&zip), |m| m).unwrap();
    let err = selfupdate::apply_swap(
        &selfupdate::ShellLauncher,
        &dir,
        "ForgeDock.exe",
        "1.2.9",
        forgedock::VERSION,
        Duration::from_secs(30),
    )
    .err()
    .unwrap();
    assert!(err.contains("closed before"), "{err}");
    assert_old_intact(&dir);
}

#[test]
fn real_rollback_when_the_new_exe_never_reports() {
    let _one = REAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = portable_folder("real-silent");
    prepare_portable(&dir, &good_zip(), good(&good_zip()), |m| m).unwrap();
    // A debug build honours FORGEDOCK_TEST_NO_READY: its window opens but
    // it never reports, like a version that hangs while starting.
    std::env::set_var("FORGEDOCK_TEST_NO_READY", "1");
    let r = selfupdate::apply_swap(
        &selfupdate::ShellLauncher,
        &dir,
        "ForgeDock.exe",
        "1.2.9",
        forgedock::VERSION,
        Duration::from_secs(8),
    );
    std::env::remove_var("FORGEDOCK_TEST_NO_READY");
    let err = r.err().unwrap();
    assert!(err.contains("did not start within 8 seconds"), "{err}");
    assert_old_intact(&dir);
}

#[test]
fn real_refusals_change_nothing() {
    let _one = REAL.lock().unwrap_or_else(|e| e.into_inner());
    // Wrong SHA-256.
    let dir = portable_folder("real-hash");
    let zip = good_zip();
    let err = prepare_portable(&dir, &zip, good(b"not the zip"), |m| m).unwrap_err();
    assert!(err.contains("checksum"), "{err}");
    assert_old_intact(&dir);

    // No digest published.
    let dir = portable_folder("real-nodigest");
    let err = prepare_portable(&dir, &zip, None, |m| m).unwrap_err();
    assert!(err.contains("SHA-256"), "{err}");
    assert_old_intact(&dir);

    // Interrupted download.
    let dir = portable_folder("real-cut");
    let err = prepare_portable(&dir, &zip, good(&zip), |m| {
        m.route(
            &cdn_url("ForgeDock-1.3.0-portable-x64.zip"),
            Canned {
                status: 200,
                body: zip.clone(),
                cut_after: Some(zip.len() / 2),
                ..Default::default()
            },
        )
    })
    .unwrap_err();
    assert!(!err.is_empty());
    assert_old_intact(&dir);

    // Signed by someone else (a genuinely signed program from this PC).
    let signed = Path::new("C:\\Program Files\\Git\\git-bash.exe");
    if signed.is_file() && matches!(signature::check(signed), Signature::Signed(_)) {
        let dir = portable_folder("real-signer");
        let zip = zip_of(&[("ForgeDock.exe", &std::fs::read(signed).unwrap())]);
        let err = prepare_portable(&dir, &zip, good(&zip), |m| m).unwrap_err();
        assert!(err.contains("signed by"), "{err}");
        assert_old_intact(&dir);
    } else {
        eprintln!("skipped the real wrong-signer case: no signed program found");
    }
}

#[test]
fn real_older_version_offered_changes_nothing() {
    let dir = portable_folder("real-older");
    let zip = good_zip();
    let name = "ForgeDock-1.2.0-portable-x64.zip";
    let rel = release_value("v1.2.0", &[(name, &zip, good(&zip))], false, false);
    let m = serve(&rel, &[(name, &zip)]);
    let out =
        selfupdate::check(&m, &scratch("etag").join("older.json"), "1.2.9", false, 1).unwrap();
    assert_eq!(
        out,
        Outcome::UpToDate {
            latest: Some("1.2.0".into())
        }
    );
    assert!(m.requested().iter().all(|r| r.contains("api.github.com")));
    assert_old_intact(&dir);
}
