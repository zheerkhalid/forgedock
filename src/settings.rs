//! User settings (`%LOCALAPPDATA%\ForgeDock\settings.json`) and the folders
//! ForgeDock uses.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeChoice {
    Dark,
    Light,
    System,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// Fetch the catalogue and the latest versions when ForgeDock starts.
    pub check_at_start: bool,
    /// Where portable ZIPs are saved; `None` means the Downloads folder.
    pub download_dir: Option<String>,
    /// Look for a newer ForgeDock now and then while it runs.
    pub self_check: bool,
    /// Install a newer ForgeDock as soon as it is found.
    pub self_install: bool,
    /// Also offer ForgeDock pre-releases (beta versions).
    pub self_beta: bool,
    /// A ForgeDock version the user chose to skip; newer ones are offered again.
    pub self_skip: Option<String>,
    /// Update the apps without setup windows (keeping their install options).
    pub quiet_updates: bool,
    /// Update the apps as soon as an update is found, without a click.
    pub auto_update_apps: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemeChoice::Dark,
            check_at_start: true,
            download_dir: None,
            self_check: true,
            self_install: false,
            self_beta: false,
            self_skip: None,
            quiet_updates: true,
            auto_update_apps: false,
        }
    }
}

/// The folders ForgeDock reads and writes.
#[derive(Clone, Debug)]
pub struct Dirs {
    /// `%LOCALAPPDATA%\ForgeDock`
    pub root: PathBuf,
    /// The user's Downloads folder.
    pub downloads: PathBuf,
}

impl Dirs {
    /// `FORGEDOCK_DATA_DIR`, when set to an absolute folder, replaces
    /// `%LOCALAPPDATA%\ForgeDock` (used to try a copy without touching the
    /// settings of the one in daily use).
    pub fn real() -> Dirs {
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let profile = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let root = std::env::var_os("FORGEDOCK_DATA_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| local.join("ForgeDock"));
        Dirs {
            root,
            downloads: profile.join("Downloads"),
        }
    }

    /// Invented folders for demo mode; nothing is read from or written to them.
    pub fn demo() -> Dirs {
        Dirs {
            root: PathBuf::from("C:\\Users\\Alex\\AppData\\Local\\ForgeDock"),
            downloads: PathBuf::from("C:\\Users\\Alex\\Downloads"),
        }
    }

    /// Catalogue, release answers, icons and screenshots.
    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// Downloaded installers.
    pub fn installers(&self) -> PathBuf {
        self.root.join("downloads")
    }

    /// ForgeDock's own updates: downloaded setup, the update helper, notes.
    pub fn self_update(&self) -> PathBuf {
        self.root.join("self-update")
    }

    /// Portable copies of the other free apps, one folder each.
    pub fn apps(&self) -> PathBuf {
        self.root.join("apps")
    }
}

impl Settings {
    pub fn load(dirs: &Dirs) -> Settings {
        let file = dirs.root.join("settings.json");
        for _ in 0..5 {
            match std::fs::read(&file) {
                Ok(bytes) => {
                    return serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                        // Kept for a look; the next save would replace it.
                        let _ = std::fs::copy(&file, dirs.root.join("settings.damaged.json"));
                        Settings::default()
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                // Another program (a backup, a virus scanner) has it open.
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(60)),
            }
        }
        Settings::default()
    }

    pub fn save(&self, dirs: &Dirs) -> Result<(), String> {
        std::fs::create_dir_all(&dirs.root).map_err(|e| e.to_string())?;
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // In one step, so that a crash or a full disk cannot leave half a file.
        let (file, new) = (
            dirs.root.join("settings.json"),
            dirs.root.join("settings.json.new"),
        );
        std::fs::write(&new, json)
            .and_then(|()| std::fs::rename(&new, &file))
            .map_err(|e| format!("Could not save settings: {e}"))
    }

    pub fn portable_dir(&self, dirs: &Dirs) -> PathBuf {
        match &self.download_dir {
            Some(d) if !d.trim().is_empty() => PathBuf::from(d),
            _ => dirs.downloads.clone(),
        }
    }
}

/// Total size of the files under `dir`.
pub fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    if let Ok(read) = std::fs::read_dir(dir) {
        for entry in read.flatten() {
            let path = entry.path();
            match entry.metadata() {
                Ok(m) if m.is_dir() => total += dir_size(&path),
                Ok(m) => total += m.len(),
                Err(_) => {}
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_kept_and_saving_replaces_in_one_step() {
        let root = std::env::temp_dir().join(format!("forgedock-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = Dirs {
            root: root.clone(),
            downloads: root.clone(),
        };
        assert_eq!(Settings::load(&dirs), Settings::default());
        let s = Settings {
            check_at_start: false,
            ..Default::default()
        };
        s.save(&dirs).unwrap();
        s.save(&dirs).unwrap();
        assert_eq!(Settings::load(&dirs), s);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1, "no remains");
        std::fs::write(root.join("settings.json"), b"{\"check_at").unwrap();
        assert_eq!(Settings::load(&dirs), Settings::default());
        let kept = std::fs::read(root.join("settings.damaged.json")).unwrap();
        assert_eq!(kept, b"{\"check_at");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn defaults_and_round_trip() {
        let s = Settings::default();
        assert!(s.check_at_start);
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), s);
        // Unknown or missing fields fall back to defaults.
        let partial: Settings = serde_json::from_str(r#"{"theme":"Light"}"#).unwrap();
        assert_eq!(partial.theme, ThemeChoice::Light);
        assert!(partial.check_at_start);
        // Settings saved by 1.2.0 have no self-update fields: on by default
        // for checking, off for installing and for betas.
        assert!(partial.self_check);
        assert!(!partial.self_install);
        assert!(!partial.self_beta);
        assert_eq!(partial.self_skip, None);
        assert!(partial.quiet_updates);
        assert!(!partial.auto_update_apps);
    }

    #[test]
    fn portable_folder() {
        let dirs = Dirs::demo();
        let mut s = Settings::default();
        assert_eq!(s.portable_dir(&dirs), dirs.downloads);
        s.download_dir = Some("D:\\Tools".into());
        assert_eq!(s.portable_dir(&dirs), PathBuf::from("D:\\Tools"));
    }
}
