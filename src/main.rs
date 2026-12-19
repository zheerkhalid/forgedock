#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use forgedock::selfupdate;
use forgedock::ui::{self, Options};
use std::path::PathBuf;

const USAGE: &str = "ForgeDock

  ForgeDock.exe                      open the app manager
  ForgeDock.exe --demo               show built-in data; no network, nothing on this PC is changed
  ForgeDock.exe --screenshot <png>   render the window to a PNG and exit
        [--view discover|app|app:<id>|gallery|installed|updates|settings|about|community|
                community-app:<id>|select|community-select|queue] [--light]
        [--live-images]              with --demo: still load screenshots from GitHub
  ForgeDock.exe --check-self-update  is a newer ForgeDock out? exit code 0 = up to date,
                                     2 = newer version available, 1 = could not check
  ForgeDock.exe --self-update        install a newer ForgeDock if there is one, the way this
                                     copy was installed (setup, portable folder or EXE);
                                     exit code 0 = up to date or updated, 1 = failed
        [--beta]                     with the two above: include pre-releases

  From PowerShell, wait for the result with
    (Start-Process ForgeDock.exe --check-self-update -Wait -PassThru).ExitCode";

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if let Some(plan) = value("--self-update-helper") {
        std::process::exit(selfupdate::helper_main(std::path::Path::new(&plan)));
    }
    let cli_update = has("--self-update");
    if cli_update || has("--check-self-update") || has("--help") || has("-h") || has("/?") {
        selfupdate::attach_console();
    }
    if has("--help") || has("-h") || has("/?") {
        println!("{USAGE}");
        return Ok(());
    }
    if cli_update || has("--check-self-update") {
        if has("--demo") {
            eprintln!("Demo mode never checks for or installs updates.");
            std::process::exit(1);
        }
        let code = if cli_update {
            selfupdate::cli_update(has("--beta"))
        } else {
            selfupdate::cli_check(has("--beta"))
        };
        std::process::exit(code);
    }
    let options = Options {
        demo: has("--demo"),
        screenshot: value("--screenshot").map(PathBuf::from),
        view: value("--view"),
        light: has("--light"),
        live_images: has("--live-images"),
        updated_from: value("--updated-from"),
        update_failed: value("--update-failed"),
    };
    ui::run(options, window_icon())
}

fn window_icon() -> egui::IconData {
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/icon-256.png"));
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba = img.into_rgba8();
            let (width, height) = rgba.dimensions();
            egui::IconData {
                rgba: rgba.into_raw(),
                width,
                height,
            }
        }
        Err(_) => egui::IconData::default(),
    }
}
