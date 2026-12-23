//! What ForgeDock does on the user's behalf: download a release file, check
//! it, start an installer, an uninstaller or an app, open a page.

use crate::github::Asset;
use crate::net::{self, Downloaded};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// A program to start through the shell (so elevation prompts work).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub file: String,
    pub params: String,
}

/// Checks a finished download against what the API promised.
pub fn verify(got: &Downloaded, asset: &Asset) -> Result<(), String> {
    if got.size != asset.size {
        return Err(format!(
            "The download is incomplete or altered: {} bytes arrived, {} were expected.",
            got.size, asset.size
        ));
    }
    if let Some(want) = &asset.sha256 {
        if !want.eq_ignore_ascii_case(&got.sha256) {
            return Err(
                "The download does not match the checksum published with the release. It was deleted."
                    .to_string(),
            );
        }
    }
    Ok(())
}

/// Downloads `asset` of `repo` into `dir` and verifies size and checksum.
/// A file that fails the check is deleted; one that is already there is only
/// replaced by a checked one.
pub fn download_asset(
    asset: &Asset,
    repo: &str,
    dir: &Path,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let pause = Duration::from_secs(2);
    download_asset_with(&net::WinHttp, asset, repo, dir, progress, cancel, pause)
}

/// [`download_asset`] over any transport. A connection that breaks off after
/// the download began is tried again after `pause`.
pub fn download_asset_with(
    http: &dyn net::Http,
    asset: &Asset,
    repo: &str,
    dir: &Path,
    progress: &AtomicU64,
    cancel: &AtomicBool,
    pause: Duration,
) -> Result<PathBuf, String> {
    if asset.name.contains(['\\', '/', ':']) || asset.name.starts_with('.') {
        return Err("The release file has an unexpected name.".to_string());
    }
    let dest = dir.join(&asset.name);
    let have = asset
        .sha256
        .as_deref()
        .is_some_and(|sha| crate::selfupdate::file_matches(&dest, asset.size, sha));
    if have {
        progress.store(asset.size, Ordering::Relaxed);
        return Ok(dest);
    }
    let unchecked = dir.join(format!("{}.unchecked", asset.name));
    // A little slack over the announced size; the exact size is checked after.
    let cap = asset.size.saturating_add(1024);
    let got = net::download_retrying(
        http,
        &asset.url,
        &|u| net::is_release_asset_url(u, Some(repo)),
        &net::is_allowed_redirect,
        &unchecked,
        cap,
        Some(asset.size),
        progress,
        cancel,
        pause,
    )
    .map_err(|e| e.to_string())?;
    let result = verify(&got, asset).and_then(|()| {
        std::fs::rename(&unchecked, &dest).map_err(|e| format!("Could not save the file: {e}"))
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&unchecked);
    }
    result.map(|()| dest)
}

/// Deletes what an interrupted ForgeDock left in its downloads folder: files
/// (not folders) that nobody has touched for `age`.
pub fn clean_downloads(dir: &Path, age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|passed| passed >= age);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The command that starts a downloaded installer. The user completes the
/// installer in its own window; nothing is run silently.
pub fn installer_launch(path: &Path) -> Result<Launch, String> {
    let name = path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !name.ends_with("-setup.exe") || !path.is_absolute() {
        return Err(format!("Not an installer: {}", path.display()));
    }
    Ok(Launch {
        file: path.display().to_string(),
        params: String::new(),
    })
}

/// Pages ForgeDock opens in the browser: the publisher's GitHub and site.
pub fn is_allowed_page(url: &str) -> bool {
    let Some((host, path)) = net::parse_https(url) else {
        return false;
    };
    match host.as_str() {
        "github.com" => {
            path == format!("/{}", crate::catalog::OWNER)
                || path.starts_with(&format!("/{}/", crate::catalog::OWNER))
        }
        "zheer.dev" => true,
        _ => false,
    }
}

fn shell_execute(file: &str, params: &str) -> Result<(), String> {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let file_w = HSTRING::from(file);
    let params_w = HSTRING::from(params);
    // SAFETY: the strings outlive the call.
    let result = unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("open"),
            &file_w,
            if params.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(params_w.as_ptr())
            },
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err(format!("Windows could not start {file}."))
    }
}

/// Starts a program.
pub fn run(launch: &Launch) -> Result<(), String> {
    if !Path::new(&launch.file).is_file() {
        return Err(format!("{} was not found.", launch.file));
    }
    shell_execute(&launch.file, &launch.params)
}

/// Starts a program given by its full path; app execution aliases (such as
/// winget.exe) count as present.
pub fn run_program(launch: &Launch) -> Result<(), String> {
    let path = Path::new(&launch.file);
    if !path.is_absolute() || std::fs::symlink_metadata(path).is_err() {
        return Err(format!("{} was not found.", launch.file));
    }
    shell_execute(&launch.file, &launch.params)
}

/// Opens an HTTPS page of another publisher. The caller checks that the
/// address is one listed in the catalogue.
pub fn open_https(url: &str) -> Result<(), String> {
    if net::parse_https(url).is_none() {
        return Err("That address is not one ForgeDock opens.".to_string());
    }
    shell_execute(url, "")
}

/// Opens one of the publisher's pages in the default browser.
pub fn open_page(url: &str) -> Result<(), String> {
    if !is_allowed_page(url) {
        return Err("That address is not one ForgeDock opens.".to_string());
    }
    shell_execute(url, "")
}

/// Opens a folder in Explorer.
pub fn open_folder(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("{} does not exist yet.", dir.display()));
    }
    shell_execute(&dir.display().to_string(), "")
}

/// `6133367` -> `5.8 MB`.
pub fn human_size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(size: u64, sha: Option<&str>) -> Asset {
        Asset {
            name: "X-Setup.exe".into(),
            size,
            url: "https://github.com/zheerkhalid/x/releases/download/v1/X-Setup.exe".into(),
            sha256: sha.map(str::to_string),
        }
    }

    #[test]
    fn verifies_size_and_checksum() {
        let got = Downloaded {
            size: 10,
            sha256: "ab".repeat(32),
        };
        assert!(verify(&got, &asset(10, None)).is_ok());
        assert!(verify(&got, &asset(10, Some(&"AB".repeat(32)))).is_ok());
        assert!(verify(&got, &asset(11, None)).is_err());
        assert!(verify(&got, &asset(10, Some(&"cd".repeat(32)))).is_err());
    }

    /// Serves the given bodies one after the other; `false` breaks off.
    struct Net(std::sync::Mutex<Vec<(Vec<u8>, bool)>>);

    struct Body(std::io::Cursor<Vec<u8>>, bool);

    impl std::io::Read for Body {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match std::io::Read::read(&mut self.0, buf)? {
                0 if !self.1 => Err(std::io::Error::other("connection reset")),
                n => Ok(n),
            }
        }
    }

    use net::NetError;

    impl net::Http for Net {
        fn send(&self, _: &str, _: &str, _: &[&str]) -> Result<net::Reply, NetError> {
            let mut left = self.0.lock().unwrap();
            if left.is_empty() {
                return Err(NetError::Unreachable("offline".into()));
            }
            let (bytes, whole) = left.remove(0);
            Ok(net::Reply {
                status: 200,
                location: None,
                length: None,
                rate_remaining: None,
                rate_reset: None,
                etag: None,
                body: Box::new(Body(std::io::Cursor::new(bytes), whole)),
            })
        }
    }

    fn fetch(answers: Vec<(&[u8], bool)>, dir: &Path) -> (Result<PathBuf, String>, usize) {
        use sha2::{Digest, Sha256};
        let http = Net(std::sync::Mutex::new(
            answers.iter().map(|(b, w)| (b.to_vec(), *w)).collect(),
        ));
        let r = download_asset_with(
            &http,
            &asset(8, Some(&net::hex(&Sha256::digest(b"the file")))),
            "x",
            dir,
            &AtomicU64::new(0),
            &AtomicBool::new(false),
            Duration::ZERO,
        );
        let left = http.0.lock().unwrap().len();
        (r, left)
    }

    #[test]
    fn a_broken_download_is_tried_again() {
        let dir = std::env::temp_dir().join(format!("forgedock-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Broken off, then cut short, then whole.
        let answers = vec![(&b"the"[..], false), (b"the fi", true), (b"the file", true)];
        let (r, _) = fetch(answers, &dir);
        let file = r.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"the file");
        // Already there and correct: nothing is downloaded.
        let (r, left) = fetch(vec![(b"other", true)], &dir);
        assert!(r.is_ok());
        assert_eq!(left, 1);
        std::fs::remove_file(&file).unwrap();
        // Three breaks are enough; offline from the start is not repeated.
        let (r, left) = fetch(vec![(b"t", false); 5], &dir);
        assert!(r.is_err());
        assert_eq!(left, 2);
        assert!(fetch(vec![], &dir).0.is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "no remains");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_download_does_not_replace_a_file_that_is_there() {
        let dir = std::env::temp_dir().join(format!("forgedock-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mine = dir.join("X-Setup.exe");
        std::fs::write(&mine, b"older").unwrap();
        let (r, _) = fetch(vec![(b"the fake", true)], &dir);
        assert!(r.unwrap_err().contains("checksum"));
        assert_eq!(std::fs::read(&mine).unwrap(), b"older");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // Old remains are cleared, recent files are not.
        clean_downloads(&dir, Duration::from_secs(3600));
        assert!(mine.exists());
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        clean_downloads(&dir, Duration::ZERO);
        assert!(!mine.exists() && dir.join("logs").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn installer_command_construction() {
        let ok = installer_launch(Path::new("C:\\Temp\\dl\\SnapForge-Setup.exe")).unwrap();
        assert_eq!(ok.file, "C:\\Temp\\dl\\SnapForge-Setup.exe");
        assert_eq!(
            ok.params, "",
            "never silent: the user completes the installer"
        );
        assert!(installer_launch(Path::new("C:\\Temp\\dl\\SnapForge.exe")).is_err());
        assert!(installer_launch(Path::new("C:\\Temp\\dl\\notes.zip")).is_err());
        assert!(installer_launch(Path::new("SnapForge-Setup.exe")).is_err());
    }

    #[test]
    fn odd_asset_names_are_refused_before_any_request() {
        let mut a = asset(1, None);
        a.name = "..\\evil.exe".into();
        let r = download_asset(
            &a,
            "x",
            &std::env::temp_dir(),
            &AtomicU64::new(0),
            &AtomicBool::new(false),
        );
        assert!(r.is_err());
    }

    #[test]
    fn pages() {
        assert!(is_allowed_page("https://github.com/zheerkhalid/snapforge"));
        assert!(is_allowed_page(
            "https://github.com/zheerkhalid/snapforge/releases/tag/v0.1.2"
        ));
        assert!(is_allowed_page("https://github.com/zheerkhalid"));
        assert!(is_allowed_page("https://zheer.dev"));
        assert!(!is_allowed_page("https://github.com/zheerkhalidx/a"));
        assert!(!is_allowed_page("https://example.com/zheerkhalid/"));
        assert!(!is_allowed_page("http://zheer.dev"));
        assert!(!is_allowed_page("file:///C:/x.exe"));
        assert!(!is_allowed_page("C:\\Windows\\System32\\calc.exe"));
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(6133367), "5.8 MB");
        assert_eq!(human_size(2048), "2 KB");
    }
}
