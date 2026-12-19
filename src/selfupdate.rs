//! ForgeDock updating itself.
//!
//! 1. **Check**: `releases/latest` of `zheerkhalid/forgedock` on the GitHub API
//!    (or the release list when beta updates are on), asked with the ETag of
//!    the previous answer so an unchanged answer costs nothing.
//! 2. **Pick** the file that matches how this copy was installed: the setup
//!    for an installed copy, the portable ZIP for a portable folder, the bare
//!    EXE otherwise. A file without a published SHA-256 is never used.
//! 3. **Download and verify**: HTTPS from the repository's own release
//!    downloads only, redirects only to GitHub's download hosts; size and
//!    SHA-256 must match, and an Authenticode signer must match the running
//!    copy's.
//! 4. **Apply**:
//!    - installed copy: a copy of the running EXE (the helper) waits for
//!      ForgeDock to close, runs the setup silently, waits for it and starts
//!      ForgeDock again;
//!    - portable / bare copy: the new files are staged next to the EXE, the
//!      running EXE is renamed to `ForgeDock.exe.old` (Windows allows that),
//!      the new files are moved in and the new EXE is started. It must report
//!      that it started (a marker file) within [`START_TIMEOUT`]; otherwise it
//!      is stopped and everything is put back. The old files are deleted only
//!      after the new version has started and the old one has exited.
//!
//! Nothing here touches the user's settings or data (`%LOCALAPPDATA%\ForgeDock`
//! holds them; only the program files next to the EXE are replaced).

use crate::catalog::{glob_match, OWNER};
use crate::github::{self, ApiError, Asset, Release};
use crate::installed::RegEntry;
use crate::net::{self, Http, NetError};
use crate::signature::Signature;
use crate::version;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant, SystemTime};

/// The repository ForgeDock is released from.
pub const REPO: &str = "forgedock";
/// ForgeDock's Inno Setup AppId; its uninstall key is `<AppId>_is1`.
pub const APP_ID: &str = "{4D9A2C67-E1B5-4A83-9F20-6C3B8D17A5E4}";
/// The only signer accepted for a signed update when the running copy is
/// not signed (so a future signed release can still be installed).
pub const EXPECTED_PUBLISHER: &str = "Zheer Khalid";
pub const CHANGELOG_URL: &str = "https://github.com/zheerkhalid/forgedock/blob/main/CHANGELOG.md";
pub const SETUP_ASSET: &str = "ForgeDock-Setup.exe";
pub const PORTABLE_ASSET: &str = "ForgeDock-*-portable-x64.zip";
pub const EXE_ASSET: &str = "ForgeDock.exe";
/// Shipped in the portable ZIP: marks a portable folder.
pub const PORTABLE_MARKER: &str = "portable.txt";
/// The folder next to the EXE where a portable update is prepared.
pub const STAGING: &str = ".forgedock-update";
/// No ForgeDock file is anywhere near this big.
pub const MAX_ASSET: u64 = 200 << 20;
/// How long a freshly swapped-in ForgeDock has to report that it started.
pub const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How often a running ForgeDock looks for a new version.
pub const CHECK_EVERY: Duration = Duration::from_secs(4 * 3600);
/// The first look after start.
pub const FIRST_CHECK_AFTER: Duration = Duration::from_secs(8);
/// Inno Setup switches for an unattended update.
pub const SILENT_ARGS: [&str; 4] = [
    "/SILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/CLOSEAPPLICATIONS",
];
/// After this long a pending swap is considered abandoned by whoever started it.
const STALE_AFTER: Duration = Duration::from_secs(120);

pub fn latest_url() -> String {
    github::latest_url(OWNER, REPO)
}

pub fn list_url() -> String {
    format!("https://api.github.com/repos/{OWNER}/{REPO}/releases?per_page=10")
}

// ---------------------------------------------------------------------------
// Check
// ---------------------------------------------------------------------------

/// A newer ForgeDock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub release: Release,
    pub prerelease: bool,
}

impl Offer {
    pub fn version(&self) -> String {
        self.release.version()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing newer; `latest` is the newest version seen, if any.
    UpToDate {
        latest: Option<String>,
    },
    Available(Offer),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct EtagEntry {
    url: String,
    etag: String,
    body: String,
    fetched_at: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct EtagCache {
    entries: Vec<EtagEntry>,
}

fn load_etags(file: &Path) -> EtagCache {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn store_etags(file: &Path, cache: &EtagCache) {
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string(cache) {
        let _ = std::fs::write(file, json);
    }
}

/// An ETag that is safe to send back as a header.
fn sane_etag(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= 200 && tag.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

#[derive(Deserialize)]
struct Flags {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// The releases in an API answer (one release, or a list), without drafts:
/// `(release, is_prerelease)`.
pub fn candidates(body: &str, list: bool) -> Result<Vec<(Release, bool)>, ApiError> {
    let bad = |e: serde_json::Error| ApiError::BadAnswer(e.to_string());
    let values: Vec<serde_json::Value> = if list {
        serde_json::from_str(body).map_err(bad)?
    } else {
        vec![serde_json::from_str(body).map_err(bad)?]
    };
    let mut out = Vec::new();
    for value in values {
        let Ok(flags) = serde_json::from_value::<Flags>(value.clone()) else {
            continue;
        };
        if flags.draft || version::parse(&flags.tag_name).is_empty() {
            continue;
        }
        let release = github::parse_release_of(&value.to_string(), OWNER, REPO)?;
        let pre = flags.prerelease || version::is_prerelease(&flags.tag_name);
        out.push((release, pre));
    }
    Ok(out)
}

/// The best release for this copy: the highest version, pre-releases only
/// with `beta`. Offered only when it is newer than `current`; an older or
/// equal version is never offered.
pub fn pick(candidates: Vec<(Release, bool)>, current: &str, beta: bool) -> Outcome {
    let best = candidates
        .into_iter()
        .filter(|(_, pre)| beta || !pre)
        .max_by(|a, b| version::compare_semver(&a.0.tag, &b.0.tag));
    match best {
        Some((release, prerelease)) if version::is_newer_semver(&release.tag, current) => {
            Outcome::Available(Offer {
                release,
                prerelease,
            })
        }
        Some((release, _)) => Outcome::UpToDate {
            latest: Some(release.version()),
        },
        None => Outcome::UpToDate { latest: None },
    }
}

/// Asks GitHub whether a newer ForgeDock than `current` exists. Only the
/// one API address is requested; the previous answer's ETag is sent along
/// and a `304 Not Modified` reuses the saved answer (and does not count
/// against GitHub's hourly limit).
pub fn check(
    http: &dyn Http,
    etag_file: &Path,
    current: &str,
    beta: bool,
    now: u64,
) -> Result<Outcome, ApiError> {
    let url = if beta { list_url() } else { latest_url() };
    let mut cache = load_etags(etag_file);
    let saved = cache.entries.iter().find(|e| e.url == url).cloned();
    let mut headers = vec![
        "Accept: application/vnd.github+json".to_string(),
        "X-GitHub-Api-Version: 2022-11-28".to_string(),
    ];
    if let Some(e) = saved.as_ref().filter(|e| sane_etag(&e.etag)) {
        headers.push(format!("If-None-Match: {}", e.etag));
    }
    let refs: Vec<&str> = headers.iter().map(String::as_str).collect();
    let resp = net::get_with(http, &url, &refs, 4 << 20, &|u| u == url).map_err(|e| match e {
        NetError::Unreachable(m) => ApiError::Offline(m),
        other => ApiError::BadAnswer(other.to_string()),
    })?;
    let body = if resp.status == 304 {
        match saved {
            Some(e) => e.body,
            None => return Err(ApiError::BadAnswer("304 without a saved answer".into())),
        }
    } else {
        github::classify(resp.status, resp.rate_remaining, resp.rate_reset)?;
        let text = String::from_utf8_lossy(&resp.body).to_string();
        cache.entries.retain(|e| e.url != url);
        if let Some(tag) = resp.etag.filter(|t| sane_etag(t)) {
            cache.entries.push(EtagEntry {
                url: url.clone(),
                etag: tag,
                body: text.clone(),
                fetched_at: now,
            });
        }
        store_etags(etag_file, &cache);
        text
    };
    Ok(pick(candidates(&body, beta)?, current, beta))
}

// ---------------------------------------------------------------------------
// How this copy was installed
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Installed by ForgeDock-Setup.exe; `per_user` is false for a copy
    /// installed for all users (the update then asks for permission).
    Installed { dir: PathBuf, per_user: bool },
    /// Unpacked from the portable ZIP.
    Portable { dir: PathBuf },
    /// Just the EXE.
    Bare { dir: PathBuf },
}

impl Layout {
    pub fn dir(&self) -> &Path {
        match self {
            Layout::Installed { dir, .. } | Layout::Portable { dir } | Layout::Bare { dir } => dir,
        }
    }

    /// The release file this kind of copy is updated from.
    pub fn asset_pattern(&self) -> &'static str {
        match self {
            Layout::Installed { .. } => SETUP_ASSET,
            Layout::Portable { .. } => PORTABLE_ASSET,
            Layout::Bare { .. } => EXE_ASSET,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Layout::Installed {
                dir,
                per_user: true,
            } => {
                format!("Installed for this user in {}", dir.display())
            }
            Layout::Installed {
                dir,
                per_user: false,
            } => {
                format!("Installed for all users in {}", dir.display())
            }
            Layout::Portable { dir } => format!("Portable copy in {}", dir.display()),
            Layout::Bare { dir } => format!("Single EXE in {}", dir.display()),
        }
    }
}

fn norm_dir(p: &Path) -> String {
    let s = p.display().to_string().replace('/', "\\");
    let s = s.strip_prefix("\\\\?\\").unwrap_or(&s).to_string();
    s.trim_end_matches('\\').to_lowercase()
}

/// True when two paths name the same folder.
pub fn same_dir(a: &Path, b: &Path) -> bool {
    if norm_dir(a) == norm_dir(b) {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => norm_dir(&x) == norm_dir(&y),
        _ => false,
    }
}

/// Works out how the EXE at `exe` was installed: the setup's uninstall entry
/// pointing at its folder, else the portable marker (or the portable ZIP's
/// layout: a `LICENSE.txt` and no uninstaller), else a bare EXE.
pub fn detect_layout(exe: &Path, entries: &[RegEntry]) -> Layout {
    let dir = exe
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let key = format!("{APP_ID}_is1");
    if let Some(e) = entries.iter().find(|e| {
        e.key_name.eq_ignore_ascii_case(&key)
            && !e.install_location.trim().is_empty()
            && same_dir(Path::new(e.install_location.trim()), &dir)
    }) {
        return Layout::Installed {
            dir,
            per_user: e.per_user,
        };
    }
    let has_uninstaller = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten().any(|f| {
                let n = f.file_name().to_string_lossy().to_ascii_lowercase();
                n.starts_with("unins") && n.ends_with(".exe")
            })
        })
        .unwrap_or(false);
    if dir.join(PORTABLE_MARKER).is_file()
        || (dir.join("LICENSE.txt").is_file() && !has_uninstaller)
    {
        return Layout::Portable { dir };
    }
    Layout::Bare { dir }
}

/// The release file for `layout`. It must have a published SHA-256 and a
/// plausible size.
pub fn pick_asset<'a>(release: &'a Release, layout: &Layout) -> Result<&'a Asset, String> {
    let pattern = layout.asset_pattern();
    let asset = release
        .assets
        .iter()
        .find(|a| glob_match(pattern, &a.name))
        .ok_or_else(|| {
            format!(
                "ForgeDock {} has no {} file, which this copy needs.",
                release.version(),
                pattern.replace('*', release.version().as_str())
            )
        })?;
    if asset.sha256.is_none() {
        return Err(format!(
            "GitHub did not publish a SHA-256 checksum for {}, so ForgeDock will not install it.",
            asset.name
        ));
    }
    if asset.size == 0 || asset.size > MAX_ASSET {
        return Err(format!("{} has an implausible size.", asset.name));
    }
    Ok(asset)
}

// ---------------------------------------------------------------------------
// Download and verify
// ---------------------------------------------------------------------------

fn simple_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

/// Downloads a ForgeDock release file into `dir` and checks its size and
/// SHA-256. The first address must be a release download of
/// `zheerkhalid/forgedock` on github.com, every redirect must go to one of
/// GitHub's download hosts, and nothing beyond the announced size is
/// written. A file that fails is deleted.
pub fn download(
    http: &dyn Http,
    asset: &Asset,
    dir: &Path,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    if !simple_name(&asset.name) {
        return Err("The release file has an unexpected name.".into());
    }
    if asset.sha256.is_none() {
        return Err(format!(
            "GitHub did not publish a SHA-256 checksum for {}, so ForgeDock will not install it.",
            asset.name
        ));
    }
    if asset.size == 0 || asset.size > MAX_ASSET {
        return Err(format!("{} has an implausible size.", asset.name));
    }
    let first_ok = |u: &str| net::is_release_asset_url_of(u, OWNER, Some(REPO));
    let redirect_ok = |u: &str| net::is_github_download_host(u);
    let dest = dir.join(&asset.name);
    let got = net::download_with(
        http,
        &asset.url,
        &first_ok,
        &redirect_ok,
        &dest,
        asset.size,
        progress,
        cancel,
    )
    .map_err(|e| e.to_string())?;
    if let Err(e) = crate::actions::verify(&got, asset) {
        let _ = std::fs::remove_file(&dest);
        return Err(e);
    }
    Ok(dest)
}

/// Re-checks a file already on disk against size and SHA-256.
pub fn file_matches(path: &Path, size: u64, sha256: &str) -> bool {
    lock_verified(path, size, sha256).is_ok()
}

/// Opens `path` so that nobody can change, replace or delete it while the
/// returned handle is open (others may still read and run it), then checks
/// size and SHA-256 through that handle. Keep the handle until the program
/// has finished: what was checked is then exactly what runs.
pub fn lock_verified(path: &Path, size: u64, sha256: &str) -> Result<std::fs::File, String> {
    if sha256.is_empty() {
        return Err("no checksum is known for the downloaded file".into());
    }
    lock_checked(path, size, Some(sha256))
}

/// [`lock_verified`] when the release may not publish a SHA-256 (older
/// releases of the apps): then only the size is checked again.
pub fn lock_checked(path: &Path, size: u64, sha256: Option<&str>) -> Result<std::fs::File, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let changed = || "the downloaded file changed after it was checked".to_string();
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|e| format!("the downloaded file cannot be opened ({e})"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n as u64;
                hasher.update(&buf[..n]);
            }
            Err(_) => return Err(changed()),
        }
    }
    let digest_ok =
        sha256.is_none_or(|want| net::hex(&hasher.finalize()).eq_ignore_ascii_case(want));
    if total == size && digest_ok {
        Ok(f)
    } else {
        Err(changed())
    }
}

/// Whether an update signed as `new` may replace a copy signed as
/// `running`. A broken signature is always refused. A signed copy accepts
/// only the same signer. An unsigned copy accepts an unsigned update, or one
/// signed by [`EXPECTED_PUBLISHER`]; never anyone else.
pub fn judge_signer(running: &Signature, new: &Signature) -> Result<(), String> {
    match (running, new) {
        (_, Signature::Invalid(why)) => Err(format!(
            "Windows does not accept the update's digital signature ({why}). Nothing was changed."
        )),
        (Signature::Invalid(why), _) => Err(format!(
            "The signature of the running ForgeDock is not valid ({why}), so its signer cannot be \
             compared. Nothing was changed."
        )),
        (Signature::Signed(a), Signature::Signed(b)) if a.eq_ignore_ascii_case(b) => Ok(()),
        (Signature::Signed(a), Signature::Signed(b)) => Err(format!(
            "The update is signed by {b}, but this ForgeDock is signed by {a}. Nothing was changed."
        )),
        (Signature::Signed(a), Signature::NotSigned) => Err(format!(
            "The update is not signed, but this ForgeDock is signed by {a}. Nothing was changed."
        )),
        (Signature::NotSigned, Signature::NotSigned) => Ok(()),
        (Signature::NotSigned, Signature::Signed(b))
            if b.eq_ignore_ascii_case(EXPECTED_PUBLISHER) =>
        {
            Ok(())
        }
        (Signature::NotSigned, Signature::Signed(b)) => Err(format!(
            "The update is signed by {b}, not by {EXPECTED_PUBLISHER}. Nothing was changed."
        )),
    }
}

fn looks_like_exe(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 2];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"MZ"
}

// ---------------------------------------------------------------------------
// Portable and bare copies: stage, swap, confirm or roll back
// ---------------------------------------------------------------------------

/// What a swap did, kept in the staging folder so it can be finished or
/// undone even if ForgeDock is interrupted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    pub from: String,
    pub to: String,
    /// The EXE's file name in the folder.
    pub exe: String,
    /// Files that existed and now have a `.old` copy.
    pub replaced: Vec<String>,
    /// Files that did not exist before.
    pub added: Vec<String>,
    /// Set by the old ForgeDock once the new one reported that it started.
    pub confirmed: bool,
}

pub fn staging_dir(dir: &Path) -> PathBuf {
    dir.join(STAGING)
}

fn new_files_dir(dir: &Path) -> PathBuf {
    staging_dir(dir).join("new")
}

fn journal_path(dir: &Path) -> PathBuf {
    staging_dir(dir).join("journal.json")
}

/// The file the new ForgeDock writes once its window is up.
pub fn marker_path(dir: &Path, version: &str) -> PathBuf {
    let v: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
        .collect();
    staging_dir(dir).join(format!("started-{v}"))
}

pub fn read_journal(dir: &Path) -> Option<Journal> {
    let text = std::fs::read_to_string(journal_path(dir)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_journal(dir: &Path, j: &Journal) -> Result<(), String> {
    let json = serde_json::to_string_pretty(j).map_err(|e| e.to_string())?;
    let tmp = staging_dir(dir).join("journal.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("Could not write the update journal: {e}"))?;
    // Replaced in one step: the new ForgeDock polls the journal, and a moment
    // without one would read as "finished" and leave the .old files behind.
    std::fs::rename(&tmp, journal_path(dir))
        .map_err(|e| format!("Could not write the update journal: {e}"))
}

fn old_name(name: &str) -> String {
    format!("{name}.old")
}

/// Retries a file operation for a while: a process that was just stopped
/// can hold its EXE for a moment.
fn retry<T>(tries: u32, mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut last = None;
    for i in 0..tries.max(1) {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => last = Some(e),
        }
        if i + 1 < tries {
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("failed")))
}

fn modified_ago(path: &Path) -> Option<Duration> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(m).ok()
}

/// Empties the staging folder for a new update. Refused while another
/// update's journal is there and young (it may still be in progress).
pub fn fresh_staging(dir: &Path) -> Result<PathBuf, String> {
    let staging = staging_dir(dir);
    if journal_path(dir).exists()
        && modified_ago(&journal_path(dir)).is_none_or(|age| age < STALE_AFTER)
    {
        return Err(
            "Another ForgeDock update is still being finished in this folder. Try again in a \
             minute."
                .into(),
        );
    }
    if let Some(j) = read_journal(dir) {
        // An old, unfinished swap: put the previous files back first.
        rollback(dir, &j)?;
    }
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(new_files_dir(dir)).map_err(|e| {
        format!(
            "ForgeDock cannot write to its folder ({}): {e}",
            dir.display()
        )
    })?;
    Ok(staging)
}

/// Unpacks a portable ZIP into the staging folder. Only plain files at the
/// top of the ZIP are accepted, and `ForgeDock.exe` must be one of them; it
/// is staged under `exe_name` (the running EXE's file name).
pub fn stage_zip(zip_path: &Path, dir: &Path, exe_name: &str) -> Result<Vec<String>, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| format!("Could not open the ZIP: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Not a readable ZIP: {e}"))?;
    if archive.is_empty() || archive.len() > 32 {
        return Err("The ZIP does not have the expected contents.".into());
    }
    let out_dir = new_files_dir(dir);
    let mut names = Vec::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Damaged ZIP: {e}"))?;
        if entry.is_dir() {
            return Err("The ZIP has folders; a ForgeDock ZIP has none.".into());
        }
        let raw = entry
            .name()
            .map(|n| n.to_string())
            .unwrap_or_else(|_| "an unreadable name".into());
        let rel = entry
            .enclosed_name()
            .ok_or_else(|| format!("The ZIP holds an unsafe path ({raw})."))?;
        if rel.components().count() != 1 {
            return Err(format!("The ZIP holds a file in a folder ({raw})."));
        }
        let name = rel.to_string_lossy().to_string();
        if !simple_name(&name) || name.to_ascii_lowercase().ends_with(".old") {
            return Err(format!("The ZIP holds an unexpected file ({raw})."));
        }
        let target = if name.eq_ignore_ascii_case(EXE_ASSET) {
            exe_name.to_string()
        } else {
            name
        };
        if names
            .iter()
            .any(|n: &String| n.eq_ignore_ascii_case(&target))
        {
            return Err(format!("The ZIP holds {target} twice."));
        }
        total = total.saturating_add(entry.size());
        if total > MAX_ASSET * 4 {
            return Err("The ZIP unpacks to an implausible size.".into());
        }
        let mut f = std::fs::File::create(out_dir.join(&target))
            .map_err(|e| format!("Could not unpack the update: {e}"))?;
        std::io::copy(&mut entry, &mut f)
            .map_err(|e| format!("Could not unpack the update: {e}"))?;
        names.push(target);
    }
    if !names.iter().any(|n| n.eq_ignore_ascii_case(exe_name)) {
        return Err("ForgeDock.exe is missing from the ZIP.".into());
    }
    Ok(names)
}

/// Stages a downloaded bare `ForgeDock.exe` under `exe_name`.
pub fn stage_exe(file: &Path, dir: &Path, exe_name: &str) -> Result<Vec<String>, String> {
    let target = new_files_dir(dir).join(exe_name);
    std::fs::rename(file, &target)
        .or_else(|_| std::fs::copy(file, &target).map(|_| ()))
        .map_err(|e| format!("Could not stage the update: {e}"))?;
    Ok(vec![exe_name.to_string()])
}

/// Checks the staged EXE: a Windows program, signed acceptably.
pub fn check_staged(
    dir: &Path,
    exe_name: &str,
    running: &Signature,
    signature_of: &dyn Fn(&Path) -> Signature,
) -> Result<(), String> {
    let exe = new_files_dir(dir).join(exe_name);
    if !looks_like_exe(&exe) {
        return Err("The downloaded ForgeDock.exe is not a Windows program.".into());
    }
    judge_signer(running, &signature_of(&exe))
}

/// Moves the staged files into `dir`. Each file that exists is first renamed
/// to `<name>.old` (the running EXE included: Windows allows renaming it).
/// If any step fails, everything done so far is undone.
pub fn swap_in(dir: &Path, exe_name: &str, from: &str, to: &str) -> Result<Journal, String> {
    let new_dir = new_files_dir(dir);
    let mut names: Vec<String> = std::fs::read_dir(&new_dir)
        .map_err(|e| format!("The staged update is missing: {e}"))?
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    if !names.iter().any(|n| n.eq_ignore_ascii_case(exe_name)) {
        return Err("The staged update has no ForgeDock.exe.".into());
    }
    // The EXE last: until then the folder still starts the old version.
    names.sort_by_key(|n| n.eq_ignore_ascii_case(exe_name));
    let mut journal = Journal {
        from: from.to_string(),
        to: to.to_string(),
        exe: exe_name.to_string(),
        replaced: Vec::new(),
        added: Vec::new(),
        confirmed: false,
    };
    write_journal(dir, &journal)?;
    for name in &names {
        let target = dir.join(name);
        let step = (|| -> Result<(), String> {
            if target.exists() {
                let old = dir.join(old_name(name));
                if old.exists() {
                    retry(5, || std::fs::remove_file(&old)).map_err(|e| {
                        format!("Could not remove an earlier {}: {e}", old_name(name))
                    })?;
                }
                retry(5, || std::fs::rename(&target, &old))
                    .map_err(|e| format!("Could not set {name} aside: {e}"))?;
                journal.replaced.push(name.clone());
            } else {
                journal.added.push(name.clone());
            }
            write_journal(dir, &journal)?;
            retry(5, || std::fs::rename(new_dir.join(name), &target))
                .map_err(|e| format!("Could not move the new {name} in place: {e}"))
        })();
        if let Err(e) = step {
            let undo = rollback(dir, &journal);
            return Err(match undo {
                Ok(()) => format!("{e} The previous version was kept."),
                Err(u) => format!("{e} Putting the previous version back also failed: {u}"),
            });
        }
    }
    Ok(journal)
}

/// Puts the previous files back and removes the staging folder.
pub fn rollback(dir: &Path, journal: &Journal) -> Result<(), String> {
    let mut problems = Vec::new();
    for name in &journal.added {
        let p = dir.join(name);
        if p.exists() {
            if let Err(e) = retry(20, || std::fs::remove_file(&p)) {
                problems.push(format!("{name}: {e}"));
            }
        }
    }
    for name in &journal.replaced {
        let old = dir.join(old_name(name));
        if !old.exists() {
            continue;
        }
        let p = dir.join(name);
        let restored = retry(20, || {
            if p.exists() {
                std::fs::remove_file(&p)?;
            }
            std::fs::rename(&old, &p)
        });
        if let Err(e) = restored {
            problems.push(format!("{name}: {e}"));
        }
    }
    if problems.is_empty() {
        let _ = std::fs::remove_dir_all(staging_dir(dir));
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// Deletes the `.old` files of a finished swap and the staging folder. Fails
/// (and changes nothing else) while the old EXE is still running.
pub fn finish(dir: &Path, journal: &Journal) -> Result<(), String> {
    let exe_old = dir.join(old_name(&journal.exe));
    if exe_old.exists() {
        std::fs::remove_file(&exe_old).map_err(|e| format!("{}: {e}", exe_old.display()))?;
    }
    for name in &journal.replaced {
        let _ = std::fs::remove_file(dir.join(old_name(name)));
    }
    let _ = std::fs::remove_dir_all(staging_dir(dir));
    Ok(())
}

/// Called by the new ForgeDock when its window is up: writes the marker the
/// old one waits for.
pub fn mark_started(dir: &Path, version: &str) {
    if read_journal(dir).is_some_and(|j| version::compare_semver(&j.to, version).is_eq()) {
        let _ = std::fs::write(marker_path(dir, version), version);
    }
}

/// What a starting ForgeDock found in its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Startup {
    Nothing,
    /// This is the new version of a swap: report the start, then finish it.
    NewVersion {
        from: String,
    },
    /// Leftovers of an earlier update were removed or undone.
    Tidied,
}

/// Run when ForgeDock starts from `dir` as `version`.
pub fn housekeeping(dir: &Path, version: &str) -> Startup {
    if let Some(j) = read_journal(dir) {
        if version::compare_semver(&j.to, version).is_eq() {
            return Startup::NewVersion { from: j.from };
        }
        // A swap to another version that nobody finished: undo it once it is
        // clearly abandoned.
        if modified_ago(&journal_path(dir)).is_some_and(|age| age > STALE_AFTER) {
            let _ = rollback(dir, &j);
            return Startup::Tidied;
        }
        return Startup::Nothing;
    }
    let mut tidied = false;
    let staging = staging_dir(dir);
    if staging.exists() && modified_ago(&staging).is_some_and(|age| age > STALE_AFTER) {
        let _ = std::fs::remove_dir_all(&staging);
        tidied = true;
    }
    for name in [EXE_ASSET, "LICENSE.txt", PORTABLE_MARKER] {
        let old = dir.join(old_name(name));
        if old.is_file() && std::fs::remove_file(&old).is_ok() {
            tidied = true;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(name) = exe.file_name() {
            let old = dir.join(old_name(&name.to_string_lossy()));
            if old.is_file() && std::fs::remove_file(&old).is_ok() {
                tidied = true;
            }
        }
    }
    if tidied {
        Startup::Tidied
    } else {
        Startup::Nothing
    }
}

/// For the new ForgeDock, in the background: once the old one has confirmed
/// the start (or given up waiting) and exited, delete the `.old` files.
pub fn finish_when_ready(dir: &Path, limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        let Some(j) = read_journal(dir) else {
            return true;
        };
        let stale = modified_ago(&journal_path(dir)).is_some_and(|age| age > STALE_AFTER);
        if (j.confirmed || stale) && finish(dir, &j).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

/// A started program.
pub trait Child: Send {
    fn running(&mut self) -> bool;
    fn kill(&mut self);
    fn pid(&self) -> u32;
}

/// Starts programs. The real one goes through the Windows shell; tests can
/// use a fake.
pub trait Launcher: Sync {
    fn start(&self, exe: &Path, args: &[String]) -> Result<Box<dyn Child>, String>;
}

/// Starts the swapped-in EXE and waits for it to report that it started.
/// If it cannot be started, exits early or stays silent for `timeout`, it is
/// stopped and the previous version is put back. On success the journal is
/// marked confirmed (the new process then deletes the old files once this
/// one has exited) and the running child is returned.
pub fn launch_and_confirm(
    launcher: &dyn Launcher,
    dir: &Path,
    journal: &Journal,
    args: &[String],
    timeout: Duration,
) -> Result<Box<dyn Child>, String> {
    let exe = dir.join(&journal.exe);
    let marker = marker_path(dir, &journal.to);
    let undo = |why: String| -> String {
        match rollback(dir, journal) {
            Ok(()) => format!(
                "{why} The update was undone; ForgeDock {} is still here.",
                journal.from
            ),
            Err(e) => format!(
                "{why} Putting ForgeDock {} back also failed ({e}); rename ForgeDock.exe.old to \
                 ForgeDock.exe by hand.",
                journal.from
            ),
        }
    };
    let mut child = match launcher.start(&exe, args) {
        Ok(c) => c,
        Err(e) => {
            return Err(undo(format!(
                "ForgeDock {} could not be started ({e}).",
                journal.to
            )))
        }
    };
    let start = Instant::now();
    loop {
        if marker.exists() {
            let mut done = journal.clone();
            done.confirmed = true;
            let _ = write_journal(dir, &done);
            return Ok(child);
        }
        if !child.running() {
            if marker.exists() {
                continue;
            }
            return Err(undo(format!(
                "ForgeDock {} closed before it finished starting.",
                journal.to
            )));
        }
        if start.elapsed() > timeout {
            child.kill();
            return Err(undo(format!(
                "ForgeDock {} did not start within {} seconds.",
                journal.to,
                timeout.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// Downloads and checks a portable or bare update and stages it next to the
/// EXE. Nothing in the folder is replaced yet.
#[allow(clippy::too_many_arguments)]
pub fn prepare_swap(
    http: &dyn Http,
    asset: &Asset,
    layout: &Layout,
    exe_name: &str,
    running: &Signature,
    signature_of: &dyn Fn(&Path) -> Signature,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let dir = layout.dir();
    let staging = fresh_staging(dir)?;
    let result = (|| {
        let file = download(http, asset, &staging, progress, cancel)?;
        match layout {
            Layout::Portable { .. } => {
                stage_zip(&file, dir, exe_name)?;
                let _ = std::fs::remove_file(&file);
            }
            Layout::Bare { .. } => {
                stage_exe(&file, dir, exe_name)?;
            }
            Layout::Installed { .. } => {
                return Err("An installed copy is updated by its setup.".into())
            }
        }
        check_staged(dir, exe_name, running, signature_of)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// Swaps the staged files in, starts the new EXE with `--updated-from` and
/// waits for it (see [`launch_and_confirm`]).
pub fn apply_swap(
    launcher: &dyn Launcher,
    dir: &Path,
    exe_name: &str,
    from: &str,
    to: &str,
    timeout: Duration,
) -> Result<Box<dyn Child>, String> {
    let journal = swap_in(dir, exe_name, from, to)?;
    let args = vec!["--updated-from".to_string(), from.to_string()];
    launch_and_confirm(launcher, dir, &journal, &args, timeout)
}

// ---------------------------------------------------------------------------
// Installed copies: the setup, run by a helper
// ---------------------------------------------------------------------------

/// What the helper does, written as JSON next to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperPlan {
    /// ForgeDock's process, which the helper waits for.
    pub wait_pid: u32,
    pub setup: PathBuf,
    pub setup_size: u64,
    pub setup_sha256: String,
    pub args: Vec<String>,
    /// Started again when the setup has finished.
    pub app_exe: PathBuf,
    pub from: String,
    pub to: String,
}

/// The switches for the setup: unattended, no message boxes, no restart,
/// closing a running ForgeDock; `/ALLUSERS` for a copy installed for all
/// users (Windows then asks for permission). A log goes to `log`.
pub fn setup_args(per_user: bool, log: &Path) -> Vec<String> {
    let mut args: Vec<String> = SILENT_ARGS.iter().map(|s| s.to_string()).collect();
    if !per_user {
        args.push("/ALLUSERS".into());
    }
    args.push(format!("/LOG={}", log.display()));
    args
}

/// Runs an installer and waits for it. The real one goes through the
/// Windows shell (so a permission prompt can appear); tests use a fake.
pub trait SetupRunner {
    fn run_and_wait(&self, exe: &Path, args: &[String]) -> Result<u32, String>;
}

/// Downloads and checks the setup for an installed copy.
pub fn prepare_installer(
    http: &dyn Http,
    asset: &Asset,
    work_dir: &Path,
    running: &Signature,
    signature_of: &dyn Fn(&Path) -> Signature,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(work_dir).map_err(|e| format!("Could not create a folder: {e}"))?;
    let setup = download(http, asset, work_dir, progress, cancel)?;
    if !looks_like_exe(&setup) {
        let _ = std::fs::remove_file(&setup);
        return Err("The downloaded setup is not a Windows program.".into());
    }
    if let Err(e) = judge_signer(running, &signature_of(&setup)) {
        let _ = std::fs::remove_file(&setup);
        return Err(e);
    }
    Ok(setup)
}

pub const HELPER_EXE: &str = "ForgeDock-update-helper.exe";
pub const HELPER_PLAN: &str = "helper.json";

/// Copies the running EXE out of the install folder (the setup replaces the
/// original), writes the plan and starts the copy as the helper.
pub fn start_helper(
    launcher: &dyn Launcher,
    plan: &HelperPlan,
    work_dir: &Path,
    running_exe: &Path,
) -> Result<(), String> {
    std::fs::create_dir_all(work_dir).map_err(|e| format!("Could not create a folder: {e}"))?;
    let helper = work_dir.join(HELPER_EXE);
    let _ = std::fs::remove_file(&helper);
    std::fs::copy(running_exe, &helper)
        .map_err(|e| format!("Could not prepare the update helper: {e}"))?;
    let plan_path = work_dir.join(HELPER_PLAN);
    let json = serde_json::to_string_pretty(plan).map_err(|e| e.to_string())?;
    std::fs::write(&plan_path, json)
        .map_err(|e| format!("Could not write the update plan: {e}"))?;
    launcher
        .start(
            &helper,
            &[
                "--self-update-helper".to_string(),
                plan_path.display().to_string(),
            ],
        )
        .map(|_| ())
}

/// The helper: waits for ForgeDock to close, re-checks and runs the setup,
/// then starts ForgeDock again (`--updated-from <old>` after success,
/// `--update-failed <reason>` otherwise, so the user is told).
pub fn run_helper(
    plan: &HelperPlan,
    wait_for_exit: &dyn Fn(u32, Duration) -> bool,
    runner: &dyn SetupRunner,
    launcher: &dyn Launcher,
) -> Result<u32, String> {
    // ForgeDock closes itself right after starting the helper; if it hangs,
    // the setup's /CLOSEAPPLICATIONS closes it.
    let _ = wait_for_exit(plan.wait_pid, Duration::from_secs(60));
    // Checked and run under one lock, so the file cannot be swapped between.
    let outcome = match lock_verified(&plan.setup, plan.setup_size, &plan.setup_sha256) {
        Err(_) => Err("the downloaded setup changed after it was checked".to_string()),
        Ok(lock) => {
            let r = runner.run_and_wait(&plan.setup, &plan.args);
            drop(lock);
            r
        }
    };
    let args = match &outcome {
        Ok(0) => vec!["--updated-from".to_string(), plan.from.clone()],
        Ok(code) => vec![
            "--update-failed".to_string(),
            format!(
                "{} (exit code {code})",
                crate::quiet::setup_exit_message(*code)
            ),
        ],
        Err(e) => vec!["--update-failed".to_string(), e.clone()],
    };
    let relaunched = launcher.start(&plan.app_exe, &args).map(|_| ());
    match (outcome, relaunched) {
        (Ok(code), Ok(())) => Ok(code),
        (Ok(_), Err(e)) => Err(format!("ForgeDock could not be started again: {e}")),
        (Err(e), _) => Err(e),
    }
}

/// Removes the helper, its plan and the setup left by an earlier update.
pub fn clean_work_dir(work_dir: &Path) -> bool {
    let mut ok = true;
    if let Ok(rd) = std::fs::read_dir(work_dir) {
        for f in rd.flatten() {
            let p = f.path();
            let gone = if p.is_dir() {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            };
            ok &= gone.is_ok();
        }
    }
    ok
}

// ---------------------------------------------------------------------------
// Windows: processes and the console
// ---------------------------------------------------------------------------

/// Quotes one command-line argument the way the C runtime splits them.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

pub fn join_args(args: &[String]) -> String {
    args.iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

mod win {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessId, OpenProcess, TerminateProcess, WaitForSingleObject,
        PROCESS_SYNCHRONIZE,
    };

    pub struct Proc(pub HANDLE);

    // SAFETY: a process handle may be used from any thread; it is used by
    // one owner at a time and closed once.
    unsafe impl Send for Proc {}

    impl Drop for Proc {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: the handle is owned and closed once.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    impl Proc {
        pub fn wait(&self, ms: u32) -> bool {
            // SAFETY: valid process handle.
            unsafe { WaitForSingleObject(self.0, ms) == WAIT_OBJECT_0 }
        }
        pub fn running(&self) -> bool {
            // SAFETY: valid process handle.
            unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
        }
        pub fn exit_code(&self) -> Option<u32> {
            let mut code = 0u32;
            // SAFETY: valid process handle and out pointer.
            unsafe { GetExitCodeProcess(self.0, &mut code).ok().map(|_| code) }
        }
        pub fn kill(&self) {
            // SAFETY: valid process handle.
            unsafe {
                let _ = TerminateProcess(self.0, 1);
            }
        }
        pub fn pid(&self) -> u32 {
            // SAFETY: valid process handle.
            unsafe { GetProcessId(self.0) }
        }
    }

    /// Starts a program through the shell and keeps its process handle.
    pub fn shell_start(file: &str, params: &str) -> Result<Proc, String> {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::System::Com::{
            CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        };
        use windows::Win32::UI::Shell::{
            ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
            SHELLEXECUTEINFOW,
        };
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let file_w = HSTRING::from(file);
        let params_w = HSTRING::from(params);
        // The folder of the program as its working folder.
        let dir = std::path::Path::new(file)
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let dir_w = HSTRING::from(dir.as_str());
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file_w.as_ptr()),
            lpParameters: if params.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(params_w.as_ptr())
            },
            lpDirectory: if dir.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(dir_w.as_ptr())
            },
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: every string outlives the call; `info` is fully initialised.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            ShellExecuteExW(&mut info).map_err(|e| e.message().trim().to_string())?;
        }
        if info.hProcess.is_invalid() {
            return Err("Windows did not start it.".into());
        }
        Ok(Proc(info.hProcess))
    }

    /// Waits up to `ms` for process `pid` to end. True when it has ended (or
    /// was not running).
    pub fn wait_pid(pid: u32, ms: u32) -> bool {
        // SAFETY: the handle, if opened, is closed by `Proc`.
        unsafe {
            match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                Ok(h) => Proc(h).wait(ms),
                Err(_) => true,
            }
        }
    }

    pub fn attach_console() -> bool {
        use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        // SAFETY: plain call.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() }
    }
}

struct ShellChild(win::Proc);

impl Child for ShellChild {
    fn running(&mut self) -> bool {
        self.0.running()
    }
    fn kill(&mut self) {
        self.0.kill();
        self.0.wait(5000);
    }
    fn pid(&self) -> u32 {
        self.0.pid()
    }
}

/// The real launcher: the Windows shell, no handles inherited.
pub struct ShellLauncher;

impl Launcher for ShellLauncher {
    fn start(&self, exe: &Path, args: &[String]) -> Result<Box<dyn Child>, String> {
        if !exe.is_absolute() || !exe.is_file() {
            return Err(format!("{} was not found.", exe.display()));
        }
        let proc = win::shell_start(&exe.display().to_string(), &join_args(args))?;
        Ok(Box::new(ShellChild(proc)))
    }
}

/// The real setup runner: the Windows shell, so the setup's own request for
/// permission can appear; waits up to half an hour.
pub struct ShellSetupRunner;

impl SetupRunner for ShellSetupRunner {
    fn run_and_wait(&self, exe: &Path, args: &[String]) -> Result<u32, String> {
        let proc = win::shell_start(&exe.display().to_string(), &join_args(args))
            .map_err(|e| format!("the setup could not be started ({e})"))?;
        if !proc.wait(30 * 60 * 1000) {
            return Err("the setup did not finish within 30 minutes".into());
        }
        proc.exit_code()
            .ok_or_else(|| "the setup's result is unknown".to_string())
    }
}

/// Starts a program with a ready-made parameter string through the shell and
/// waits for it (up to an hour); its exit code.
pub fn run_and_wait_raw(file: &Path, params: &str) -> Result<u32, String> {
    if !file.is_absolute() || !file.is_file() {
        return Err(format!("{} was not found.", file.display()));
    }
    let proc = win::shell_start(&file.display().to_string(), params)
        .map_err(|e| format!("it could not be started ({e})"))?;
    if !proc.wait(60 * 60 * 1000) {
        return Err("it did not finish within an hour".into());
    }
    proc.exit_code()
        .ok_or_else(|| "its result is unknown".to_string())
}

/// Waits for a process to end (up to `limit`).
pub fn wait_for_pid(pid: u32, limit: Duration) -> bool {
    win::wait_pid(pid, limit.as_millis().min(u32::MAX as u128) as u32)
}

/// Lets a command-line run print to the console it was started from.
pub fn attach_console() -> bool {
    win::attach_console()
}

// ---------------------------------------------------------------------------
// Command line: --check-self-update, --self-update, the helper
// ---------------------------------------------------------------------------

/// Where the ETag and last answer of the update check are kept.
pub fn etag_file(dirs: &crate::settings::Dirs) -> PathBuf {
    dirs.cache().join("self-update.json")
}

fn cli_offer(beta_flag: bool) -> Result<(crate::settings::Dirs, Option<Offer>), i32> {
    let dirs = crate::settings::Dirs::real();
    let settings = crate::settings::Settings::load(&dirs);
    let beta = beta_flag || settings.self_beta;
    let now = crate::now_epoch();
    match check(&net::WinHttp, &etag_file(&dirs), crate::VERSION, beta, now) {
        Ok(Outcome::Available(offer)) => Ok((dirs, Some(offer))),
        Ok(Outcome::UpToDate { latest }) => {
            match latest {
                Some(l) if l != crate::VERSION => println!(
                    "ForgeDock {} is up to date (the latest release is {l}).",
                    crate::VERSION
                ),
                _ => println!("ForgeDock {} is up to date.", crate::VERSION),
            }
            Ok((dirs, None))
        }
        Err(ApiError::NoRelease) => {
            println!("No ForgeDock release is published.");
            Ok((dirs, None))
        }
        Err(e) => {
            eprintln!("Could not check for a new ForgeDock: {}", e.message(now));
            Err(1)
        }
    }
}

/// `--check-self-update`: exit code 0 when up to date, 2 when a newer
/// ForgeDock is available, 1 when the check failed.
pub fn cli_check(beta_flag: bool) -> i32 {
    match cli_offer(beta_flag) {
        Ok((_, Some(offer))) => {
            println!(
                "ForgeDock {} is available (this is {}{}).",
                offer.version(),
                crate::VERSION,
                if offer.prerelease {
                    "; it is a pre-release"
                } else {
                    ""
                }
            );
            println!("{}", offer.release.page);
            2
        }
        Ok((_, None)) => 0,
        Err(code) => code,
    }
}

/// `--self-update`: checks and, when a newer ForgeDock exists, installs it
/// the way this copy was installed. Exit code 0 when up to date or updated,
/// 1 on failure.
pub fn cli_update(beta_flag: bool) -> i32 {
    let (dirs, offer) = match cli_offer(beta_flag) {
        Ok((dirs, Some(offer))) => (dirs, offer),
        Ok((_, None)) => return 0,
        Err(code) => return code,
    };
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Could not find this program's file: {e}");
            return 1;
        }
    };
    let layout = detect_layout(&exe, &crate::installed::scan());
    let to = offer.version();
    println!(
        "Updating ForgeDock {} to {to}. {}.",
        crate::VERSION,
        layout.describe()
    );
    let result = (|| -> Result<String, String> {
        let asset = pick_asset(&offer.release, &layout)?;
        println!(
            "Downloading {} ({} bytes, SHA-256 {})",
            asset.name,
            asset.size,
            asset.sha256.as_deref().unwrap_or("")
        );
        let running = crate::signature::check(&exe);
        let progress = AtomicU64::new(0);
        let cancel = AtomicBool::new(false);
        match &layout {
            Layout::Installed { per_user, .. } => {
                if !per_user {
                    println!(
                        "ForgeDock is installed for all users: Windows will ask for permission."
                    );
                }
                let work = dirs.self_update();
                clean_work_dir(&work);
                let setup = prepare_installer(
                    &net::WinHttp,
                    asset,
                    &work,
                    &running,
                    &crate::signature::check,
                    &progress,
                    &cancel,
                )?;
                println!("Checked size, SHA-256 and signature.");
                let plan = HelperPlan {
                    wait_pid: std::process::id(),
                    setup,
                    setup_size: asset.size,
                    setup_sha256: asset.sha256.clone().unwrap_or_default(),
                    args: setup_args(*per_user, &work.join("setup.log")),
                    app_exe: exe.clone(),
                    from: crate::VERSION.to_string(),
                    to: to.clone(),
                };
                start_helper(&ShellLauncher, &plan, &work, &exe)?;
                Ok(format!(
                    "The setup of ForgeDock {to} runs now; ForgeDock opens again when it is done."
                ))
            }
            Layout::Portable { dir } | Layout::Bare { dir } => {
                let exe_name = exe
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| EXE_ASSET.to_string());
                prepare_swap(
                    &net::WinHttp,
                    asset,
                    &layout,
                    &exe_name,
                    &running,
                    &crate::signature::check,
                    &progress,
                    &cancel,
                )?;
                println!(
                    "Checked size, SHA-256 and signature. Replacing the files and starting {to}…"
                );
                let child = apply_swap(
                    &ShellLauncher,
                    dir,
                    &exe_name,
                    crate::VERSION,
                    &to,
                    START_TIMEOUT,
                )?;
                Ok(format!(
                    "Updated to {to}. ForgeDock {to} started (process {}); the old files are \
                     removed once this command has ended.",
                    child.pid()
                ))
            }
        }
    })();
    match result {
        Ok(msg) => {
            println!("{msg}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// `--self-update-helper <plan>`: the helper process (see [`run_helper`]).
pub fn helper_main(plan_path: &Path) -> i32 {
    let log_path = plan_path.with_file_name("helper.log");
    let log = |line: &str| {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = writeln!(f, "{} {line}", crate::now_epoch());
        }
    };
    let plan: HelperPlan = match std::fs::read_to_string(plan_path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
    {
        Ok(p) => p,
        Err(e) => {
            log(&format!("cannot read the plan: {e}"));
            return 1;
        }
    };
    let setup_ok = plan
        .setup
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(SETUP_ASSET))
        && plan.setup.is_absolute();
    let app_ok = plan.app_exe.is_absolute()
        && plan
            .app_exe
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !setup_ok || !app_ok {
        log("the plan names unexpected files");
        return 1;
    }
    log(&format!(
        "waiting for {} to close, then installing {} -> {}",
        plan.wait_pid, plan.from, plan.to
    ));
    match run_helper(&plan, &wait_for_pid, &ShellSetupRunner, &ShellLauncher) {
        Ok(code) => {
            log(&format!("setup ended with {code}; ForgeDock started again"));
            if code == 0 {
                0
            } else {
                1
            }
        }
        Err(e) => {
            log(&format!("failed: {e}"));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signer_rules() {
        let me = Signature::Signed("Zheer Khalid".into());
        let other = Signature::Signed("Someone Else".into());
        let bad = Signature::Invalid("altered".into());
        let none = Signature::NotSigned;
        // Unsigned today: unsigned, or the expected publisher, only.
        assert!(judge_signer(&none, &none).is_ok());
        assert!(judge_signer(&none, &me).is_ok());
        assert!(judge_signer(&none, &other).is_err());
        assert!(judge_signer(&none, &bad).is_err());
        // Signed: the same signer only.
        assert!(judge_signer(&me, &me).is_ok());
        assert!(judge_signer(&me, &Signature::Signed("zheer khalid".into())).is_ok());
        assert!(judge_signer(&me, &other).is_err());
        assert!(judge_signer(&me, &none).is_err());
        assert!(judge_signer(&other, &me).is_err());
        assert!(judge_signer(&bad, &none).is_err());
    }

    #[test]
    fn quoting() {
        assert_eq!(quote_arg("--updated-from"), "--updated-from");
        assert_eq!(
            quote_arg("C:\\Program Files\\x"),
            "\"C:\\Program Files\\x\""
        );
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("a\"b"), "\"a\\\"b\"");
        assert_eq!(
            quote_arg("C:\\dir with space\\"),
            "\"C:\\dir with space\\\\\""
        );
        assert_eq!(
            join_args(&["--x".into(), "the setup ended".into()]),
            "--x \"the setup ended\""
        );
    }

    #[test]
    fn setup_switches() {
        let log = Path::new("C:\\Users\\A\\AppData\\Local\\ForgeDock\\self-update\\setup.log");
        let user = setup_args(true, log);
        assert_eq!(
            &user[..4],
            &[
                "/SILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/CLOSEAPPLICATIONS"
            ]
        );
        assert!(!user.contains(&"/ALLUSERS".to_string()));
        assert!(user.last().unwrap().starts_with("/LOG="));
        assert!(setup_args(false, log).contains(&"/ALLUSERS".to_string()));
    }

    fn temp_dir(name: &str) -> PathBuf {
        let base = if Path::new("D:\\").is_dir() {
            PathBuf::from("D:\\ForgeDockTests")
        } else {
            std::env::temp_dir().join("ForgeDockTests")
        };
        let d = base.join(format!("unit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The new ForgeDock polls the journal while the old one rewrites it
    /// (confirmed = true). It must never see it missing: that reads as
    /// "finished" and leaves the .old files and the journal behind.
    #[test]
    fn journal_is_never_missing_while_rewritten() {
        let dir = temp_dir("journal");
        std::fs::create_dir_all(staging_dir(&dir)).unwrap();
        let j = Journal {
            from: "1.3.0".into(),
            to: "1.3.1".into(),
            exe: "ForgeDock.exe".into(),
            replaced: vec!["ForgeDock.exe".into()],
            added: vec![],
            confirmed: false,
        };
        write_journal(&dir, &j).unwrap();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let reader = {
            let (dir, stop) = (dir.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut missing = 0;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    if read_journal(&dir).is_none() {
                        missing += 1;
                    }
                }
                missing
            })
        };
        for i in 0..400 {
            let mut k = j.clone();
            k.confirmed = i % 2 == 0;
            write_journal(&dir, &k).unwrap();
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(reader.join().unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A checked setup cannot be changed, replaced or deleted while it is
    /// held for running, and a wrong size or checksum is refused.
    #[test]
    fn verified_file_is_locked_until_released() {
        use sha2::{Digest, Sha256};
        let dir = temp_dir("lock");
        let f = dir.join("X-Setup.exe");
        std::fs::write(&f, b"MZ setup").unwrap();
        let sha = net::hex(&Sha256::digest(b"MZ setup"));
        assert!(lock_verified(&f, 9, &sha).is_err(), "size");
        assert!(lock_verified(&f, 8, &"0".repeat(64)).is_err(), "checksum");
        assert!(lock_verified(&f, 8, "").is_err(), "no checksum");
        assert!(lock_checked(&f, 8, None).is_ok(), "size only");
        let lock = lock_verified(&f, 8, &sha.to_uppercase()).unwrap();
        assert!(std::fs::write(&f, b"MZ evil!").is_err());
        assert!(std::fs::OpenOptions::new().append(true).open(&f).is_err());
        assert!(std::fs::rename(&f, dir.join("moved.exe")).is_err());
        assert!(std::fs::remove_file(&f).is_err());
        // Reading (which running it needs) still works.
        assert_eq!(std::fs::read(&f).unwrap(), b"MZ setup");
        drop(lock);
        std::fs::write(&f, b"MZ evil!").unwrap();
        assert!(!file_matches(&f, 8, &sha));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn marker_names_are_plain() {
        let m = marker_path(Path::new("D:\\x"), "1.3.0\\..\\evil");
        assert_eq!(
            m,
            Path::new("D:\\x\\.forgedock-update\\started-1.3.0..evil")
        );
    }
}
