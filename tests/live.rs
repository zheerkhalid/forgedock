//! Tests that talk to GitHub. They are ignored by default; run them with
//! `cargo test --test live -- --ignored --nocapture`.
//! Nothing is installed: one small portable ZIP is downloaded to a temporary
//! folder, checked and deleted.

use forgedock::catalog::Catalog;
use forgedock::github::{self, AssetKind};
use forgedock::{actions, net};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[test]
#[ignore = "needs the network"]
fn live_release_lookup_and_one_download() {
    let cat = Catalog::embedded();
    let app = cat.apps.iter().find(|a| a.id == "shredforge").unwrap();
    let repo = app.repo_name().unwrap();
    let release = github::fetch_latest(repo).expect("latest release");
    println!(
        "latest {} {} ({})",
        app.name,
        release.version(),
        release.date()
    );
    assert!(release.asset(app, AssetKind::Setup).is_some());
    assert!(release.asset(app, AssetKind::Exe).is_some());
    let zip = release
        .asset(app, AssetKind::Portable)
        .expect("portable zip");
    println!(
        "asset {} {} bytes sha256 {:?}",
        zip.name, zip.size, zip.sha256
    );

    let dir = std::env::temp_dir().join(format!("forgedock-live-{}", std::process::id()));
    let progress = AtomicU64::new(0);
    let cancel = AtomicBool::new(false);
    let path = actions::download_asset(zip, repo, &dir, &progress, &cancel).expect("download");
    let on_disk = std::fs::metadata(&path).unwrap().len();
    println!("downloaded {} bytes to a temp folder", on_disk);
    assert_eq!(on_disk, zip.size);
    assert_eq!(progress.load(Ordering::Relaxed), zip.size);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "needs the network"]
fn live_catalog_and_icon() {
    // The catalogue may not be published yet; the request itself must work.
    let resp =
        net::get(forgedock::CATALOG_URL, &[], 1 << 20).expect("reach raw.githubusercontent.com");
    println!("catalog.json status {}", resp.status);
    if resp.status == 200 {
        Catalog::parse(&String::from_utf8_lossy(&resp.body)).expect("published catalogue parses");
    }
    let cat = Catalog::embedded();
    for app in cat.apps.iter().filter(|a| a.available()) {
        let icon = net::get(&app.icon, &[], 4 << 20).expect("icon request");
        let shot = net::get(&app.screenshots[0], &[], 12 << 20).expect("screenshot request");
        println!(
            "{}: icon {} ({} bytes), first screenshot {} ({} bytes)",
            app.id,
            icon.status,
            icon.body.len(),
            shot.status,
            shot.body.len()
        );
        assert_eq!(icon.status, 200, "{}", app.icon);
        assert_eq!(shot.status, 200, "{}", app.screenshots[0]);
    }
}

#[test]
#[ignore = "needs the network"]
fn live_other_free_apps_latest_versions() {
    // Asks each app's own source for its latest version; downloads nothing.
    let cat = forgedock::community::Catalog::embedded();
    for e in &cat.apps {
        let latest = forgedock::community::fetch_latest(&net::WinHttp, e).expect("latest");
        let setup = latest.setup.as_ref().expect("an x64 installer");
        println!(
            "{}: {} {} {:?} bytes, sha256 from {:?}, portable {:?}",
            e.id,
            latest.version,
            setup.name,
            setup.size,
            setup.checksum_from,
            latest.portable.as_ref().map(|p| &p.name)
        );
        // A publisher that gives no checksum must sign (the catalogue's rule).
        let vouched = setup.sha256.is_some() || !e.signer.trim().is_empty();
        assert!(vouched, "{}", e.id);
        assert!(setup.size.is_some(), "{}", e.id);
    }
}

#[test]
#[ignore = "needs files downloaded beforehand; set FORGEDOCK_VERIFY_DIR"]
fn signatures_of_downloaded_installers() {
    // Reads (never runs) installers saved in a folder, e.g. D:\fd-verify-tmp.
    let Some(dir) = std::env::var_os("FORGEDOCK_VERIFY_DIR") else {
        return;
    };
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.ends_with(".exe") || name.ends_with(".msi") {
            let sig = forgedock::signature::check(&entry.path());
            println!(
                "{}: {}",
                entry.file_name().to_string_lossy(),
                sig.describe()
            );
        }
    }
}

/// The seven free apps added in 1.4.0, against their real sources: the latest
/// version, the download with its published SHA-256, and the Authenticode
/// signer the catalogue expects. Nothing is run. The files go to
/// `FORGEDOCK_LIVE_DIR` (e.g. a temporary folder on D:) and are deleted.
/// With `FORGEDOCK_DEMO_OUT` set, the answers are written there as JSON (for
/// assets/demo-community.json).
#[test]
#[ignore = "needs the network and about 700 MB of downloads"]
fn live_new_free_apps_download_and_verify() {
    use forgedock::community::{self, Catalog};
    use forgedock::signature;
    let Some(dir) = std::env::var_os("FORGEDOCK_LIVE_DIR") else {
        panic!("set FORGEDOCK_LIVE_DIR to an empty temporary folder");
    };
    let only = std::env::var("FORGEDOCK_LIVE_ONLY").unwrap_or_default();
    let dir = std::path::PathBuf::from(dir).join(format!("fd-live-{}", std::process::id()));
    let cat = Catalog::embedded();
    let mut out = serde_json::Map::new();
    let mut failures = Vec::new();
    for id in [
        "firefox",
        "sumatrapdf",
        "7zip",
        "qbittorrent",
        "everything",
        "obs-studio",
        "powertoys",
    ] {
        if !only.is_empty() && !only.split(',').any(|o| o == id) {
            continue;
        }
        let e = cat.get(id).unwrap();
        let latest = match community::fetch_latest(&net::WinHttp, e) {
            Ok(l) => l,
            Err(err) => {
                failures.push(format!("{id}: latest: {err:?}"));
                continue;
            }
        };
        let setup = latest.setup.clone().expect("an x64 installer");
        println!(
            "{id}: {} {} {:?} bytes, sha256 {} (from {:?}), portable {:?}",
            latest.version,
            setup.name,
            setup.size,
            setup.sha256.is_some(),
            setup.checksum_from,
            latest.portable.as_ref().map(|p| &p.name)
        );
        let progress = AtomicU64::new(0);
        let cancel = AtomicBool::new(false);
        match community::download(&net::WinHttp, e, &setup, &dir, &progress, &cancel) {
            Ok(path) => {
                let sig = signature::check(&path);
                let verdict = signature::judge(&sig, &e.signer);
                println!(
                    "  downloaded and checked; {} -> {:?}",
                    sig.describe(),
                    verdict
                );
                if let Err(why) = verdict {
                    failures.push(format!("{id}: {why}"));
                }
                if e.signer.is_empty() {
                    println!("  (no signer recorded; seen: {})", sig.describe());
                }
                let _ = std::fs::remove_file(&path);
            }
            Err(err) => failures.push(format!("{id}: download: {err}")),
        }
        out.insert(id.to_string(), serde_json::to_value(&latest).unwrap());
    }
    let _ = std::fs::remove_dir_all(&dir);
    if let Some(file) = std::env::var_os("FORGEDOCK_DEMO_OUT") {
        std::fs::write(file, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
