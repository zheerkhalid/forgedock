# Changelog

## [1.5.2] - 2026-12-25

### Added
- **SendForge** is built into the catalogue with its icon, so it also shows without an internet connection.

## [1.5.1] - 2026-12-23

### Added
- **PrintScanForge** is built into the catalogue with its icon, so it also shows without an internet connection.

### Changed
- The EXE no longer contains the folder names of the PC it was built on.

## [1.5.0] - 2026-12-23

### Added
- **Cancel a download in the queue.** An app that is downloading can be cancelled like one that waits, in the queue panel and on its card; the next app starts at once. A setup that has started always runs to its end.
- **Try again and Details** for apps that failed or were cancelled, right in the queue panel. Details shows the full reason and opens the setup's log folder. The options picked for the app are kept.
- **A download that breaks off is tried again** by itself, up to two more times, before it is reported as failed. This covers the Forge apps and the Other free apps.
- **ForgeDock asks before it closes** while apps are still being installed, because the ones that wait would be dropped.

### Changed
- **Every install and update goes through the queue**, single ones too. Before, two installs started one after the other could run their setups side by side. An installer of the Other free apps is waited for as well, and nothing else starts meanwhile.
- **A Forge setup without a published SHA-256 is refused**, as ForgeDock's own updates already were. Every current release has one.
- "Update the apps automatically" tries each new version once, instead of failing again at every check when an app is open.

### Fixed
- An installer of the Other free apps is checked again right before it runs and cannot be changed while it runs, as was already the case for the Forge apps and the queue.
- The question before such an installer runs said that the published SHA-256 matched even for a publisher that gives none (SumatraPDF). It now says that the signature is checked instead.
- Saving a portable ZIP again replaced the file in your folder before the new download was checked, and deleted it when the download failed. The old file now stays until the new one has passed.
- Downloaded setups stayed on disk after an install, and after ForgeDock was closed in the middle of a download. They are deleted after use, and leftovers older than a day are cleared at the start.
- Updating or removing a portable copy of the Other free apps while it was running deleted some of its files and then stopped, which left it broken. It is now replaced or removed whole, or not touched.
- HostForge, TintForge and GlyphForge had no icon without an internet connection.
- "Clear cache" could delete the files of a running queue.
- A damaged settings file is kept as `settings.damaged.json` instead of being lost, and settings are saved in one step, so a crash or a full disk cannot leave half a file.

## [1.4.1] - 2026-12-21

### Fixed
- **Other free apps:** the two columns of rows almost touched. The buttons inside a row moved the layout cursor and used up the gap; each row now gets its own exact cell, so the space between columns matches the space between rows (10 points).
- A catalog test still expected 27 published Forge apps; HostForge makes 28.

## [1.4.0] - 2026-12-19

### Added
- **Install several apps at once.** Every Forge app card and every row of Other free apps has a tick box, with **Select all** (what is shown) and **Clear**. While apps are ticked a bar at the bottom says how many and offers **Install N selected** (and **Update N selected** when ticked apps have updates). Apps that are installed and up to date, coming soon, or have nothing ForgeDock can download cannot be ticked.
- **One at a time, quietly.** Ticked apps go into a queue that runs a single setup at a time, never two side by side. Forge apps install quietly with their setup's **default options** (there is no options panel in this mode; the bar says so). Other free apps use the quiet switch their publisher documents; apps without one (OBS Studio, qBittorrent, MPC-HC, Mister Download Manager) open their own setup, and the bar warns about them beforehand. Every download is checked exactly as for a single install (size, SHA-256, Authenticode signer) and checked again under a lock right before it runs.
- **The queue panel** at the bottom of the window shows each app's state: waiting, downloading with its percentage, checking, installing, done, or failed with the reason. Waiting apps can be cancelled one by one or all at once ("Cancel waiting"); a failure does not stop the rest. When the queue is done it shows a summary ("Queue finished: 4 done, 1 failed").
- **Seven new free apps** in Other free apps, each downloaded from its official source:
  - **Firefox** (Mozilla, MPL-2.0): `download.mozilla.org` (firefox-latest-ssl, win64, en-US), the version from Mozilla's product-details, the SHA-256 from `archive.mozilla.org`'s SHA256SUMS, signed by Mozilla Corporation; quiet install `/S`.
  - **SumatraPDF** (GPL-3.0): sumatrapdfreader.org. It publishes no checksum, so its signature (Krzysztof Kowalczyk) is required; quiet install `-install -silent`.
  - **7-Zip** (LGPL-2.1-or-later): GitHub releases of ip7z/7zip with GitHub's SHA-256; quiet install `/S`.
  - **qBittorrent** (GPL-2.0-or-later): GitHub releases with GitHub's SHA-256; no documented quiet switch, so its setup opens.
  - **Everything** (voidtools, freeware): voidtools.com with the SHA-256 file voidtools publishes, signed by voidtools PTY LTD; quiet install `/S`.
  - **OBS Studio** (GPL-2.0-or-later): GitHub releases with GitHub's SHA-256, signed by OBS Project, LLC, also as a portable ZIP; no documented quiet switch, so its setup opens.
  - **Microsoft PowerToys** (MIT): the per-user installer from GitHub releases with GitHub's SHA-256, signed by Microsoft Corporation; quiet install `/quiet`.
  Each entry names the page that documents its quiet switch (shown on the app's page). Their official icons are kept in the repository as small PNGs.
- An app page for each of the other free apps (click a row): version, size, where it comes from, how it is checked, the signer it must have, the quiet switch and its documentation, release notes.

### Changed
- **Other free apps is a compact list**: icon, name, licence (Open source or Freeware), one line about it, publisher, version and size, and one button, in two columns on a normal window: about three times as many apps on screen as before. The Forge apps' cards are unchanged.
- **Update all runs the updates one at a time** through the same queue (before, the setups could run side by side), and so do automatic app updates.
- ForgeDock never updates itself in the middle of a queue: an update found meanwhile waits until the queue is done. Single installs and uninstalls wait for the queue too.
- A Windows Installer bundle's exit code 3010 ("done, restart later") counts as success for documented quiet installs.
- Versions written as `release-5.3.1` (qBittorrent's tags) are understood.
- Dependencies: eframe/egui 0.32 and zip 9, and `cargo update` (cargo-deny advisories and sources checks pass); Rust 1.89 or newer is needed to build.

## [1.3.1] - 2026-12-06

### Fixed
- **Quiet updates of HourForge, DisplayForge, MacroForge and PowerForge while they are open.** Their setups ask a running copy to exit (`--quit`) before replacing files, but ForgeDock only looked at `CloseApplications=no` and refused with "its setup cannot close it", so these tray apps (usually running) were never updated quietly, automatic app updates included. `scripts/install_options.py` now reads this from the setup's `PrepareToInstall` and the catalogue says so (`quits_app`). KeepForge (AppMutex) and EventForge (its setup stops only the background watcher) still ask you to close them first.
- **A downloaded setup is checked again right before it runs, and cannot be changed while it runs.** Quiet installs and updates of the apps, and the helper that installs a ForgeDock update, now open the setup so that nothing can write, replace or delete it, check its size and SHA-256 through that same handle, and keep it locked until the setup has ended. Before, the file was checked and then started by name, leaving a moment in which it could be swapped.
- **Portable updates could leave `ForgeDock.exe.old` behind and say "Updated to …" again at the next start.** The update journal was deleted and then re-created when the old ForgeDock confirmed the new one; if the new ForgeDock looked in between, it took the update as finished. The journal is now replaced in one step.
- **ForgeDock no longer restarts to update itself in the middle of a quiet uninstall or an other-app quick install** (only downloads were waited for, so their result was lost), and no install, update or removal can be started while ForgeDock is updating itself.
- A failed ForgeDock setup is reported in words ("the setup was cancelled while installing (exit code 5)") instead of only a number.
- `scripts/package.ps1` and the installer script read the build from `CARGO_TARGET_DIR` when it is set; before, they packaged whatever was in `.\target`, which could be an older build.

## [1.3.0] - 2026-12-06

### Added
- **ForgeDock updates itself.** A few seconds after it starts, and every four hours while it runs, ForgeDock asks GitHub whether a newer ForgeDock is out (with the previous answer's ETag, so an unchanged answer costs nothing against GitHub's hourly limit). Drafts are never offered; pre-releases only with the new "Include beta versions" setting. An older or equal version is never offered.
- A banner at the top of the window when a new version is out: **ForgeDock 1.3.1 is available — What's new · Update now · Later · Skip this version**. "What's new" shows the release notes. "Later" hides the banner until ForgeDock starts again; "Skip this version" hides it until a newer version comes out. The update is also listed at the top of the Updates page.
- How the update is installed depends on how ForgeDock was installed:
  - **Installed with the setup**: ForgeDock downloads `ForgeDock-Setup.exe`, closes, and a small helper runs the setup silently (`/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS`) and opens ForgeDock again when it is done. A copy installed for all users says beforehand that Windows will ask for permission.
  - **Portable folder or the bare EXE**: ForgeDock downloads the portable ZIP (or `ForgeDock.exe`), unpacks it next to itself, keeps the running EXE as `ForgeDock.exe.old`, moves the new files in and starts the new version. If the new version does not report within 30 seconds that it started, it is stopped and the previous files are put back. The `.old` files are deleted once the new version is running.
- Every update is checked before anything is replaced: HTTPS from ForgeDock's own GitHub releases only, redirects only to GitHub's download hosts, the size, and the SHA-256 that GitHub publishes for the file (a file without one is refused). If the file is digitally signed, the signer must be the same as the running ForgeDock's; another signer is never accepted. Your settings are never touched.
- After an update: "Updated to x.y.z", with a link to this changelog.
- Settings: "Check for ForgeDock updates automatically" (on), "Install ForgeDock updates automatically" (off), "Include beta versions" (off), and **Check now**. About has a "Check for updates" button too.
- Command line, for scripts: `ForgeDock.exe --check-self-update` (exit code 0 up to date, 2 newer version available, 1 could not check) and `ForgeDock.exe --self-update` (0 up to date or updated, 1 failed); `--beta` includes pre-releases.
- Catalogue entries can name the oldest ForgeDock they need (`min_forgedock`); such an app shows **Update ForgeDock to install this** instead of Install on an older ForgeDock.
- The portable ZIP holds a `portable.txt` that marks the folder as a portable copy.
- **Quiet installs with the apps' own options.** Install now opens a small panel with the setup's options (for example "Start SnapForge with Windows", "Create a desktop shortcut", "Add to the Explorer right-click menu"), ticked as the setup would tick them, and **Install quietly (no setup windows)**, on by default. ForgeDock downloads and checks the setup, runs it with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS /TASKS=<your choices> /LOG=<file>`, shows "Installing quietly…", waits for it, reads Windows' list of installed programs again and says whether it worked. If the setup fails, the reason (from Inno Setup's exit code) and the end of its log are shown. Apps installed for all users say beforehand that Windows will ask for permission.
- **Quiet updates.** Update and Update all run the new setup the same way but without `/TASKS`, so the options chosen at the first install are kept. An app that was open is closed by its setup and opened again afterwards; an app whose setup cannot close it asks you to close it first. New settings: "Install app updates quietly" (on) and "Update the apps automatically (quietly) when an update is found" (off; without it nothing is installed without a click).
- **Quiet uninstall**: the uninstall confirmation has "Uninstall quietly (no uninstaller windows)" (on), which runs the app's own uninstaller with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART` and confirms the app is gone.
- Other free apps: "Quick install" (only for apps whose makers document quiet switches: VLC's `/S`, `msiexec /qn` for MSI packages) now waits for the installer and reports its result; 3010 from an MSI counts as success.
- The catalogue lists each app's setup options (`install_options`) and how its setup runs quietly (`silent`), generated from the apps' Inno Setup scripts by `scripts/install_options.py`.

### Note
- ForgeDock 1.2.0 and older cannot update themselves: install 1.3.0 once by hand (setup, ZIP or EXE from the release page). From then on ForgeDock updates itself.

## [1.2.0] - 2026-12-06

### Added
- A new section in the left bar, **Other free apps**: free software made by other people, which ForgeDock can install from its official source. It starts with VLC media player, MPC-HC, Mister Download Manager, PhotoCraft, WordCraft and GridCraft.
- A clear notice at the top of the section: these apps are made by other people, and Zheer Khalid doesn't develop or check their code.
- Each app shows its author, licence, a short description, a link to its source, the latest version and whether it is installed or has an update. Install, Update, Open and Uninstall work from the card; search and categories work as in Discover.
- Before downloading, ForgeDock shows the file, its size, the address it comes from and how it will be checked. After downloading, it checks the size and the SHA-256 the publisher published, and the digital signature ("Signed by VideoLAN", or "Not signed"), and asks once more before the installer opens. The installer runs normally; a "Quick install" box appears only for apps whose makers document unattended install switches.
- Apps with a portable ZIP can be unpacked to `%LOCALAPPDATA%\ForgeDock\apps\<app>`, with an optional Start-menu shortcut, and removed again from ForgeDock.
- winget is offered as another way to install VLC and MPC-HC when winget is on the PC.
- Uninstall starts the app's own registered uninstaller.
- The list is a separate file, `catalog-community.json`, fetched like the main catalogue, with a built-in copy for offline use.

### Changed
- The built-in offline catalogue holds all 27 Forge apps, with their icons.

## [1.1.0] - 2026-11-24

### Added
- Five new apps in the catalogue: PrivacyForge, MetaForge, DisplayForge, PowerForge and EventForge.
- The new features of the updated apps are listed on their pages (SnapForge 0.2, WireForge 1.1 with its firewall, and the 1.1 releases of the others).

### Changed
- The built-in offline catalogue now holds 20 apps.

## [1.0.1] - 2026-11-21

### Added
- VeilForge in the built-in catalogue.

## [1.0.0] - 2026-11-20

- First release: discover, install and update the Forge apps.
