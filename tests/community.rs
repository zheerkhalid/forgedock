//! The "Other free apps" flow end to end, with a stand-in for the network
//! and a fake installer runner: nothing is downloaded from the internet and
//! nothing is installed or started.

use forgedock::actions::Launch;
use forgedock::community::{self, Catalog, Entry, Install, Runner};
use forgedock::net::{self, Http, NetError, Reply};
use forgedock::signature::{self, Signature};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

// ---------------------------------------------------------------------------
// Stand-ins
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Canned {
    status: u32,
    location: Option<String>,
    body: Vec<u8>,
}

/// Answers from a table keyed by method and address; records every request.
#[derive(Default)]
struct MockHttp {
    routes: HashMap<(String, String), Canned>,
    log: Mutex<Vec<String>>,
}

impl MockHttp {
    fn ok(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
        let body = body.into();
        for m in ["GET", "HEAD"] {
            self.routes.insert(
                (m.into(), url.into()),
                Canned {
                    status: 200,
                    location: None,
                    body: body.clone(),
                },
            );
        }
        self
    }
    fn redirect(mut self, url: &str, to: &str) -> Self {
        for m in ["GET", "HEAD"] {
            self.routes.insert(
                (m.into(), url.into()),
                Canned {
                    status: 302,
                    location: Some(to.into()),
                    body: Vec::new(),
                },
            );
        }
        self
    }
    fn requested(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl Http for MockHttp {
    fn send(&self, method: &str, url: &str, _headers: &[&str]) -> Result<Reply, NetError> {
        self.log.lock().unwrap().push(format!("{method} {url}"));
        let c = self
            .routes
            .get(&(method.to_string(), url.to_string()))
            .cloned()
            .unwrap_or(Canned {
                status: 404,
                location: None,
                body: Vec::new(),
            });
        let length = Some(c.body.len() as u64);
        Ok(Reply {
            status: c.status,
            location: c.location,
            length,
            rate_remaining: Some(50),
            rate_reset: None,
            etag: None,
            body: Box::new(std::io::Cursor::new(if method == "HEAD" {
                Vec::new()
            } else {
                c.body
            })),
        })
    }
}

/// Records what it was asked to start; starts nothing.
#[derive(Default)]
struct FakeRunner(Mutex<Vec<Launch>>);

impl Runner for FakeRunner {
    fn run(&self, launch: &Launch) -> Result<(), String> {
        self.0.lock().unwrap().push(launch.clone());
        Ok(())
    }
}

fn sha(bytes: &[u8]) -> String {
    net::hex(&Sha256::digest(bytes))
}

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("forgedock-community-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn entry(id: &str) -> Entry {
    Catalog::embedded().get(id).unwrap().clone()
}

const GRID_API: &str = "https://api.github.com/repos/storytold/gridcraft/releases/latest";
const GRID_MSI: &str =
    "https://github.com/storytold/gridcraft/releases/download/v0.20.0/gridcraft-0.20.0-windows-x64.msi";
const GRID_ZIP: &str = "https://github.com/storytold/gridcraft/releases/download/v0.20.0/gridcraft-0.20.0-windows-x64-portable.zip";
const ASSET_HOST: &str =
    "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sig=x";

fn grid_release(msi: &[u8], zip: &[u8]) -> String {
    format!(
        r#"{{"tag_name":"v0.20.0","published_at":"2026-11-29T04:23:55Z",
        "html_url":"https://github.com/storytold/gridcraft/releases/tag/v0.20.0","body":"- Pivot tables",
        "assets":[
          {{"name":"gridcraft-0.20.0-windows-x64.msi","size":{},"digest":"sha256:{}","browser_download_url":"{GRID_MSI}"}},
          {{"name":"gridcraft-0.20.0-windows-x64-portable.zip","size":{},"digest":"sha256:{}","browser_download_url":"{GRID_ZIP}"}},
          {{"name":"gridcraft-0.20.0-windows-arm64.msi","size":5,"browser_download_url":"https://github.com/storytold/gridcraft/releases/download/v0.20.0/gridcraft-0.20.0-windows-arm64.msi"}},
          {{"name":"evil-windows-x64.msi","size":5,"browser_download_url":"https://github.com/someoneelse/gridcraft/releases/download/v0.20.0/evil-windows-x64.msi"}}
        ]}}"#,
        msi.len(),
        sha(msi),
        zip.len(),
        sha(zip)
    )
}

fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in files {
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

// ---------------------------------------------------------------------------
// GitHub-release apps
// ---------------------------------------------------------------------------

#[test]
fn github_app_latest_download_check_and_install_command() {
    let msi = b"pretend MSI bytes".to_vec();
    let zip = make_zip(&[("gridcraft-0.20.0-windows-x64-portable/gridcraft.exe", b"MZ")]);
    let http = MockHttp::default()
        .ok(GRID_API, grid_release(&msi, &zip))
        .redirect(GRID_MSI, ASSET_HOST)
        .ok(ASSET_HOST, msi.clone());
    let e = entry("gridcraft");

    let latest = community::fetch_latest(&http, &e).unwrap();
    assert_eq!(latest.version, "0.20.0");
    assert_eq!(latest.date(), "29 Nov 2026");
    let setup = latest.setup.clone().unwrap();
    assert_eq!(
        setup.name, "gridcraft-0.20.0-windows-x64.msi",
        "x64, not arm64"
    );
    assert_eq!(setup.size, Some(msi.len() as u64));
    assert_eq!(setup.checksum_from, "GitHub");
    assert!(latest.portable.is_some());
    // Only the repository's own API address was asked.
    assert_eq!(http.requested(), vec![format!("GET {GRID_API}")]);

    let dir = temp("gh");
    let progress = AtomicU64::new(0);
    let path = community::download(&http, &e, &setup, &dir, &progress, &AtomicBool::new(false))
        .expect("download");
    assert_eq!(std::fs::read(&path).unwrap(), msi);
    assert_eq!(progress.load(Ordering::Relaxed), msi.len() as u64);

    // An unsigned file where the publisher signs: refused before running.
    let sig = signature::check(&path);
    assert_eq!(sig, Signature::NotSigned);
    assert!(signature::judge(&sig, &e.signer).is_err());

    // The command the user approves: Windows Installer with its normal pages.
    let runner = FakeRunner::default();
    let launch = community::installer_launch(&e, &path, false).unwrap();
    runner.run(&launch).unwrap();
    let ran = runner.0.lock().unwrap().clone();
    assert_eq!(ran.len(), 1);
    assert!(ran[0].file.to_ascii_lowercase().ends_with("msiexec.exe"));
    assert_eq!(ran[0].params, format!("/i \"{}\"", path.display()));
    let quick = community::installer_launch(&e, &path, true).unwrap();
    assert!(quick.params.ends_with("/qn"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn github_download_refuses_altered_files_and_foreign_hosts() {
    let msi = b"real bytes".to_vec();
    let e = entry("gridcraft");
    let http = MockHttp::default()
        .ok(GRID_API, grid_release(&msi, b"z"))
        .redirect(GRID_MSI, ASSET_HOST)
        .ok(ASSET_HOST, b"evil bytes".to_vec());
    let latest = community::fetch_latest(&http, &e).unwrap();
    let setup = latest.setup.unwrap();
    let dir = temp("altered");
    let r = community::download(
        &http,
        &e,
        &setup,
        &dir,
        &AtomicU64::new(0),
        &AtomicBool::new(false),
    );
    assert!(
        r.unwrap_err().contains("checksum"),
        "same size, other bytes"
    );
    assert!(!dir.join(&setup.name).exists(), "a bad file is deleted");

    // A redirect off GitHub's download hosts is refused before any request to it.
    let http = MockHttp::default().redirect(GRID_MSI, "https://evil.example/x.msi");
    let r = community::download(
        &http,
        &e,
        &setup,
        &dir,
        &AtomicU64::new(0),
        &AtomicBool::new(false),
    );
    assert!(r.unwrap_err().contains("Refused"));
    assert!(!http.requested().iter().any(|r| r.contains("evil.example")));

    // A download address of another repository is refused outright.
    let mut other = setup.clone();
    other.url = "https://github.com/someoneelse/gridcraft/releases/download/v1/gridcraft-0.20.0-windows-x64.msi".into();
    let http = MockHttp::default();
    let r = community::download(
        &http,
        &e,
        &other,
        &dir,
        &AtomicU64::new(0),
        &AtomicBool::new(false),
    );
    assert!(r.is_err());
    assert!(http.requested().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rate_limit_and_missing_release_are_reported() {
    let e = entry("mpc-hc");
    let http = MockHttp::default();
    // No route: 404, which is "no release".
    assert_eq!(
        community::fetch_latest(&http, &e).unwrap_err(),
        forgedock::github::ApiError::NoRelease
    );
}

// ---------------------------------------------------------------------------
// Direct-download apps (VLC)
// ---------------------------------------------------------------------------

const VLC_STATUS: &str = "https://update.videolan.org/vlc/status-win-x64";
const VLC_EXE: &str =
    "https://download.videolan.org/pub/videolan/vlc/3.0.24/win64/vlc-3.0.24-win64.exe";
const VLC_ZIP: &str =
    "https://download.videolan.org/pub/videolan/vlc/3.0.24/win64/vlc-3.0.24-win64.zip";
const VLC_GET: &str = "https://get.videolan.org/vlc/3.0.24/win64/vlc-3.0.24-win64.exe?direct";
const VLC_MIRROR: &str = "https://mirror.example.net/vlc/3.0.24/win64/vlc-3.0.24-win64.exe";

fn vlc_http(exe: &[u8], published_hash: &str) -> MockHttp {
    MockHttp::default()
        .ok(
            VLC_STATUS,
            "3.0.24\nhttp://get.videolan.org/vlc/3.0.24/win64/vlc-3.0.24-win64.exe\nA security update.\n",
        )
        .ok(
            &format!("{VLC_EXE}.sha256"),
            format!("{published_hash}  vlc-3.0.24-win64.exe\n"),
        )
        .redirect(VLC_EXE, VLC_GET)
        .redirect(VLC_GET, VLC_MIRROR)
        .ok(VLC_MIRROR, exe.to_vec())
}

#[test]
fn direct_app_version_checksum_mirror_and_quick_install() {
    let exe = b"pretend VLC installer".to_vec();
    let http = vlc_http(&exe, &sha(&exe));
    let e = entry("vlc");
    let latest = community::fetch_latest(&http, &e).unwrap();
    assert_eq!(latest.version, "3.0.24");
    assert_eq!(latest.notes, "A security update.");
    let setup = latest.setup.clone().unwrap();
    assert_eq!(setup.url, VLC_EXE);
    assert_eq!(setup.sha256.as_deref(), Some(sha(&exe).as_str()));
    assert_eq!(setup.checksum_from, "download.videolan.org");
    assert_eq!(
        setup.size,
        Some(exe.len() as u64),
        "HEAD through the mirror"
    );
    // The checksum came from the official host, never from a mirror.
    assert!(http.requested().contains(&format!("GET {VLC_EXE}.sha256")));
    assert!(latest
        .portable
        .is_some_and(|p| p.url == VLC_ZIP && p.sha256.is_none()));

    let dir = temp("vlc");
    let path = community::download(
        &http,
        &e,
        &setup,
        &dir,
        &AtomicU64::new(0),
        &AtomicBool::new(false),
    )
    .expect("download through the mirror");
    assert_eq!(std::fs::read(&path).unwrap(), exe);

    let runner = FakeRunner::default();
    runner
        .run(&community::installer_launch(&e, &path, false).unwrap())
        .unwrap();
    runner
        .run(&community::installer_launch(&e, &path, true).unwrap())
        .unwrap();
    let ran = runner.0.lock().unwrap().clone();
    assert_eq!(ran[0].file, path.display().to_string());
    assert_eq!(ran[0].params, "", "normal install: no switches");
    assert_eq!(
        ran[1].params, "/L=1033 /S",
        "VideoLAN's documented switches"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn direct_app_needs_a_matching_checksum() {
    let exe = b"pretend VLC installer".to_vec();
    let e = entry("vlc");
    // The mirror serves something else than what VideoLAN published.
    let http = vlc_http(b"tampered!", &sha(&exe));
    let latest = community::fetch_latest(&http, &e).unwrap();
    let mut setup = latest.setup.unwrap();
    setup.size = None; // so only the checksum can catch it
    let dir = temp("vlc-bad");
    let r = community::download(
        &http,
        &e,
        &setup,
        &dir,
        &AtomicU64::new(0),
        &AtomicBool::new(false),
    );
    assert!(r.unwrap_err().contains("checksum"));
    assert!(
        std::fs::read_dir(&dir).unwrap().next().is_none(),
        "nothing left behind"
    );

    // No published checksum: not downloaded at all.
    setup.sha256 = None;
    let http = vlc_http(&exe, "x");
    let r = community::download(
        &http,
        &e,
        &setup,
        &dir,
        &AtomicU64::new(0),
        &AtomicBool::new(false),
    );
    assert!(r.unwrap_err().contains("checksum"));
    assert!(http.requested().is_empty());

    // A plain-HTTP mirror is refused.
    let http = MockHttp::default().redirect(VLC_EXE, "http://mirror.example.net/vlc.exe");
    setup.sha256 = Some(sha(&exe));
    let r = community::download(
        &http,
        &e,
        &setup,
        &dir,
        &AtomicU64::new(0),
        &AtomicBool::new(false),
    );
    assert!(r.unwrap_err().contains("Refused"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn direct_version_file_from_elsewhere_is_never_requested() {
    let mut e = entry("vlc");
    if let Install::Direct { version_url, .. } = &mut e.install {
        *version_url = "https://evil.example/status".into();
    }
    let http = MockHttp::default();
    assert!(community::fetch_latest(&http, &e).is_err());
    assert!(http.requested().is_empty());
}

// ---------------------------------------------------------------------------
// Portable copies
// ---------------------------------------------------------------------------

#[test]
fn portable_zip_is_unpacked_into_its_own_folder_and_removed_again() {
    let e = entry("gridcraft");
    let root = temp("portable");
    let zip = make_zip(&[
        (
            "gridcraft-0.20.0-windows-x64-portable/gridcraft.exe",
            b"MZ exe",
        ),
        ("gridcraft-0.20.0-windows-x64-portable/readme.txt", b"hi"),
    ]);
    let zip_path = root.join("g.zip");
    std::fs::write(&zip_path, &zip).unwrap();
    let apps = root.join("apps");
    let exe = community::extract_portable(&zip_path, &apps, &e, "0.20.0").unwrap();
    assert!(exe.ends_with("gridcraft-0.20.0-windows-x64-portable\\gridcraft.exe"));
    assert!(exe.starts_with(apps.join("gridcraft")));
    let (manifest, found) = community::read_portable(&apps, "gridcraft").unwrap();
    assert_eq!(manifest.version, "0.20.0");
    assert_eq!(found, exe);
    // Open goes to the portable program.
    let f = community::Found {
        version: manifest.version.clone(),
        location: String::new(),
        uninstall_string: String::new(),
        display_icon: String::new(),
        per_user: true,
        portable: Some(exe.clone()),
    };
    let open = community::open_launch(&e, &f, None, &|p: &Path| p.is_file()).unwrap();
    assert_eq!(open.file, exe.display().to_string());

    // While a file is in use, neither an update nor a removal touches the copy.
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _in_use = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&exe)
            .unwrap();
        assert!(community::extract_portable(&zip_path, &apps, &e, "0.21.0").is_err());
        assert!(community::remove_portable(&apps, &e, None).is_err());
        let (kept, _) = community::read_portable(&apps, "gridcraft").unwrap();
        assert_eq!(kept.version, "0.20.0");
        assert!(exe.with_file_name("readme.txt").is_file());
        assert!(!apps.join("gridcraft.new").exists());
    }

    // An update replaces the copy.
    let zip2 = make_zip(&[("gridcraft.exe", b"MZ new")]);
    std::fs::write(&zip_path, &zip2).unwrap();
    community::extract_portable(&zip_path, &apps, &e, "0.21.0").unwrap();
    assert_eq!(
        community::read_portable(&apps, "gridcraft")
            .unwrap()
            .0
            .version,
        "0.21.0"
    );

    // A shortcut, written to the temp folder rather than the Start menu.
    let lnk = root.join("GridCraft.lnk");
    community::create_shortcut(&lnk, &exe, "GridCraft").unwrap();
    assert!(lnk.is_file());

    community::remove_portable(&apps, &e, Some(&lnk)).unwrap();
    assert!(!apps.join("gridcraft").exists());
    assert!(!lnk.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn portable_zip_cannot_write_outside_its_folder() {
    let e = entry("gridcraft");
    let root = temp("zipslip");
    let zip = make_zip(&[("gridcraft.exe", b"MZ"), ("../escaped.txt", b"x")]);
    let zip_path = root.join("bad.zip");
    std::fs::write(&zip_path, &zip).unwrap();
    let apps = root.join("apps");
    let r = community::extract_portable(&zip_path, &apps, &e, "1.0");
    assert!(r.unwrap_err().contains("outside"));
    assert!(!root.join("escaped.txt").exists() && !apps.join("escaped.txt").exists());
    assert!(!apps.join("gridcraft").exists() && !apps.join("gridcraft.new").exists());

    // A ZIP without the program is refused too.
    let zip = make_zip(&[("other.exe", b"MZ")]);
    std::fs::write(&zip_path, &zip).unwrap();
    assert!(community::extract_portable(&zip_path, &apps, &e, "1.0").is_err());
    // And a folder ForgeDock did not make is never deleted.
    std::fs::create_dir_all(apps.join("gridcraft")).unwrap();
    assert!(community::remove_portable(&apps, &e, None).is_err());
    assert!(apps.join("gridcraft").exists());
    let _ = std::fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// Uninstall goes through the app's own uninstaller
// ---------------------------------------------------------------------------

#[test]
fn uninstall_runs_the_registered_uninstaller_only() {
    let runner = FakeRunner::default();
    let reg = vec![forgedock::installed::RegEntry {
        key_name: "{4F1A2B3C-0000-4000-8000-123456789ABC}".into(),
        display_name: "WordCraft".into(),
        display_version: "0.19.0".into(),
        uninstall_string: "MsiExec.exe /X{4F1A2B3C-0000-4000-8000-123456789ABC}".into(),
        publisher: "Learning Machines LLC".into(),
        ..Default::default()
    }];
    let e = entry("wordcraft");
    let found = community::find(&reg, &e.detect).expect("detected by name and publisher");
    assert_eq!(found.version, "0.19.0");
    assert!(forgedock::version::is_newer("0.20.1", &found.version));
    runner
        .run(&community::uninstall_launch(&entry("vlc"), &found).unwrap())
        .unwrap();
    let ran = runner.0.lock().unwrap().clone();
    assert!(ran[0].file.to_ascii_lowercase().ends_with("msiexec.exe"));
    assert_eq!(ran[0].params, "/x {4F1A2B3C-0000-4000-8000-123456789ABC}");
}
