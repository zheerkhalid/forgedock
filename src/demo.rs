//! Demo mode: the built-in catalogue, a snapshot of release information taken
//! when this build was made, and an invented set of installed apps. Nothing
//! is read from the network or the registry and nothing on the PC changes.

use crate::github::{parse_release, Release};
use crate::installed::RegEntry;
use std::collections::HashMap;

const RELEASES: &str = include_str!("../assets/demo-releases.json");
/// The other free apps' latest versions, recorded from their sources.
const COMMUNITY: &str = include_str!("../assets/demo-community.json");

/// Latest versions of the other free apps, by id.
pub fn community_latest() -> HashMap<String, crate::community::Latest> {
    serde_json::from_str(COMMUNITY).unwrap_or_default()
}

/// Release information by repository name.
pub fn releases() -> HashMap<String, Release> {
    let raw: HashMap<String, serde_json::Value> =
        serde_json::from_str(RELEASES).unwrap_or_default();
    raw.into_iter()
        .filter_map(|(repo, value)| {
            parse_release(&value.to_string(), &repo)
                .ok()
                .map(|r| (repo, r))
        })
        .collect()
}

/// Invented uninstall entries: five apps installed, two of them out of date.
pub fn registry() -> Vec<RegEntry> {
    let entry = |name: &str, version: &str, per_user: bool| {
        let folder = if per_user {
            format!("C:\\Users\\Alex\\AppData\\Local\\Programs\\{name}")
        } else {
            format!("C:\\Program Files\\{name}")
        };
        RegEntry {
            key_name: format!("{{DEMO-{name}}}_is1"),
            display_name: format!("{name} {version}"),
            display_version: version.to_string(),
            uninstall_string: format!("\"{folder}\\unins000.exe\""),
            install_location: format!("{folder}\\"),
            per_user,
            publisher: "Zheer Khalid".to_string(),
            display_icon: format!("{folder}\\{name}.exe"),
        }
    };
    vec![
        entry("SnapForge", "0.1.1", true),
        entry("UnForge", "1.0.0", false),
        entry("KeepForge", "1.0.0", true),
        entry("WireForge", "1.0.0", true),
        entry("TwinForge", "1.0.0", true),
        // Three of the other free apps: VLC and 7-Zip one version behind, MPC-HC current.
        RegEntry {
            key_name: "VLC media player".into(),
            display_name: "VLC media player".into(),
            display_version: "3.0.23".into(),
            install_location: "C:\\Program Files\\VideoLAN\\VLC".into(),
            uninstall_string: "\"C:\\Program Files\\VideoLAN\\VLC\\uninstall.exe\"".into(),
            per_user: false,
            publisher: "VideoLAN".into(),
            display_icon: "C:\\Program Files\\VideoLAN\\VLC\\vlc.exe,0".into(),
        },
        RegEntry {
            key_name: "{2ACBF1FA-F5C3-4B19-A774-B22A31F231B9}_is1".into(),
            display_name: "MPC-HC 2.8.5 (64-bit)".into(),
            display_version: "2.8.5".into(),
            install_location: "C:\\Program Files\\MPC-HC\\".into(),
            uninstall_string: "\"C:\\Program Files\\MPC-HC\\unins000.exe\"".into(),
            per_user: false,
            publisher: "MPC-HC Team".into(),
            display_icon: "C:\\Program Files\\MPC-HC\\mpc-hc64.exe".into(),
        },
        RegEntry {
            key_name: "7-Zip".into(),
            display_name: "7-Zip 26.05 (x64)".into(),
            display_version: "26.05".into(),
            install_location: "C:\\Program Files\\7-Zip\\".into(),
            uninstall_string: "\"C:\\Program Files\\7-Zip\\Uninstall.exe\"".into(),
            per_user: false,
            publisher: "Igor Pavlov".into(),
            display_icon: "C:\\Program Files\\7-Zip\\7zFM.exe".into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;
    use crate::github::AssetKind;

    #[test]
    fn demo_data_covers_every_published_app() {
        let cat = Catalog::embedded();
        let rel = releases();
        for app in cat.apps.iter().filter(|a| a.available()) {
            let r = rel.get(app.repo_name().unwrap()).expect("release");
            assert!(r.asset(app, AssetKind::Setup).is_some(), "{}", app.id);
            assert!(r.asset(app, AssetKind::Portable).is_some(), "{}", app.id);
            assert!(r.asset(app, AssetKind::Exe).is_some(), "{}", app.id);
        }
        let reg = registry();
        let installed = cat
            .apps
            .iter()
            .filter(|a| crate::installed::find(&reg, &a.detect).is_some())
            .count();
        assert_eq!(installed, 5);
    }

    #[test]
    fn demo_data_covers_every_other_free_app() {
        let cat = crate::community::Catalog::embedded();
        let latest = community_latest();
        let reg = registry();
        for e in &cat.apps {
            let l = latest.get(&e.id).expect("recorded release");
            assert!(crate::version::parse(&l.version).len() >= 2, "{}", e.id);
            let setup = l.setup.as_ref().expect("installer");
            // A published SHA-256, or (SumatraPDF) a required signature.
            assert!(setup.sha256.is_some() || !e.signer.is_empty(), "{}", e.id);
            assert!(setup.size.is_some(), "{}", e.id);
        }
        // 7-Zip is one version behind in the demo.
        let seven = crate::community::find(&reg, &cat.get("7zip").unwrap().detect).unwrap();
        assert!(crate::version::is_newer(
            &latest["7zip"].version,
            &seven.version
        ));
        let vlc = crate::community::find(&reg, &cat.get("vlc").unwrap().detect).unwrap();
        assert!(crate::version::is_newer(
            &latest["vlc"].version,
            &vlc.version
        ));
        assert!(crate::community::find(&reg, &cat.get("mpc-hc").unwrap().detect).is_some());
        assert!(crate::community::find(&reg, &cat.get("photocraft").unwrap().detect).is_none());
    }
}
