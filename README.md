<div align="center">

<img src="docs/assets/forgedock-icon.png" alt="ForgeDock logo" width="128" height="128" />

# ForgeDock

### One place to discover, install and update every Forge app.

The app manager for the Forge family of Windows apps, written in **Rust**.
Browse the apps with descriptions, screenshots and specifications, install them in a click, and see at a glance which ones have an update.

<p>
  <img alt="Platform" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D6?style=for-the-badge&logo=windows11&logoColor=white" />
  <img alt="Rust" src="https://img.shields.io/badge/Rust-stable-B7410E?style=for-the-badge&logo=rust&logoColor=white" />
  <img alt="License" src="https://img.shields.io/badge/License-MIT-6366F1?style=for-the-badge" />
  <img alt="EXE size" src="https://img.shields.io/badge/EXE-6.9%20MB-EC4899?style=for-the-badge" />
</p>

<p>
  <img alt="Apps" src="https://img.shields.io/badge/apps-32%20available-6366F1?style=flat-square" />
  <img alt="Source" src="https://img.shields.io/badge/downloads-GitHub%20releases%20only-10C98F?style=flat-square" />
  <img alt="Setup and portable" src="https://img.shields.io/badge/setup%20%2B%20portable-no%20runtimes-10C98F?style=flat-square" />
  <img alt="No telemetry" src="https://img.shields.io/badge/telemetry-none-10C98F?style=flat-square" />
  <img alt="Made by Zheer Khalid" src="https://img.shields.io/badge/made%20by-Zheer%20Khalid-FF5A4E?style=flat-square" />
</p>

[**Features**](#-features) ·
[**The apps**](#-the-apps) ·
[**Other free apps**](#-other-free-apps) ·
[**Screenshots**](#%EF%B8%8F-screenshots) ·
[**Download**](#-download) ·
[**How it works**](#-how-it-works) ·
[**Developer**](#-developer)

<img src="docs/screenshots/discover.png" alt="ForgeDock discover page" width="900" />

</div>

---

## ✨ Features

<table>
<tr>
<td width="50%" valign="top">

### 🛍️ Discover
- Every Forge app as a card: icon, name, what it does, category
- Status on each card: Installed, Update available, Not installed, Coming soon
- Search and category filters
- Dark and light themes

</td>
<td width="50%" valign="top">

### 📄 App pages
- Description and feature list
- **Screenshot gallery**, click to enlarge
- Specifications: platform, licence, whether it needs administrator rights, size
- Installed version, latest version, release date and download size
- Release notes of the latest version

</td>
</tr>
<tr>
<td valign="top">

### ⬇️ Install and update
- **Install** with the setup's own options (shortcuts, start with Windows, Explorer menu…) and **quietly**, without setup windows, or with the normal setup
- **Install several at once**: tick apps (or **Select all**) and press **Install N selected**; they install one at a time, quietly, each Forge app with its setup's default options, with a queue panel that shows every app's progress, cancels a download and tries a failed app again
- **Update** when a newer version is out, and **Update all**, one at a time, quietly and keeping your install options
- **Portable ZIP** download to a folder of your choice
- Open an installed app, or uninstall it (quietly) after a confirmation
- **ForgeDock updates itself**, in the way it was installed (setup, portable folder or EXE)

</td>
<td valign="top">

### 🔒 Careful by design
- Downloads come only from the apps' own GitHub releases, over HTTPS; any other host is refused
- Download size is checked, and the SHA-256 digest when GitHub provides one
- Nothing about you or your PC is sent anywhere
- Works offline with a built-in copy of the catalogue

</td>
</tr>
</table>

## 🧩 The apps

| App | What it does |
|---|---|
| [SnapForge](https://github.com/zheerkhalid/snapforge) | Screen capture, annotation and recording |
| [ReelForge](https://github.com/zheerkhalid/reelforge) | Video and audio converter |
| [UnForge](https://github.com/zheerkhalid/unforge) | Uninstaller that removes leftovers |
| [KeepForge](https://github.com/zheerkhalid/keepforge) | Offline password manager |
| [ShredForge](https://github.com/zheerkhalid/shredforge) | Secure file, folder and disk shredder |
| [BootForge](https://github.com/zheerkhalid/bootforge) | Bootable USB creator |
| [WireForge](https://github.com/zheerkhalid/wireforge) | Network and Wi-Fi monitor |
| [TwinForge](https://github.com/zheerkhalid/twinforge) | Duplicate file and similar-photo finder |
| [RescueForge](https://github.com/zheerkhalid/rescueforge) | File recovery |
| [SpaceForge](https://github.com/zheerkhalid/spaceforge) | Disk space analyzer |
| [FindForge](https://github.com/zheerkhalid/findforge) | Instant file search |
| [PulseForge](https://github.com/zheerkhalid/pulseforge) | Hardware and system monitor |
| [SocketForge](https://github.com/zheerkhalid/socketforge) | Ports viewer and hosts-file editor |
| [HourForge](https://github.com/zheerkhalid/hourforge) | Private automatic time tracker |
| [VeilForge](https://github.com/zheerkhalid/veilforge) | File and folder locker |
| [PrivacyForge](https://github.com/zheerkhalid/privacyforge) | Windows privacy and debloat, with undo |
| [MetaForge](https://github.com/zheerkhalid/metaforge) | Metadata viewer and cleaner |
| [DisplayForge](https://github.com/zheerkhalid/displayforge) | Monitor brightness, night light and profiles |
| [PowerForge](https://github.com/zheerkhalid/powerforge) | Battery health, power plans and sleep diagnostics |
| [EventForge](https://github.com/zheerkhalid/eventforge) | PC problems explained in plain language |
| [DiskForge](https://github.com/zheerkhalid/diskforge) | Drive health, speed test and surface scan in plain language |
| [MailForge](https://github.com/zheerkhalid/mailforge) | Private email client with offline search and OpenPGP |
| [ServeForge](https://github.com/zheerkhalid/serveforge) | Local web stack: Apache or nginx, PHP, databases, HTTPS, mail and FTP |
| [MacroForge](https://github.com/zheerkhalid/macroforge) | Hotkeys, text snippets, key remapping, recorder and macros from steps |
| [PDFKitForge](https://github.com/zheerkhalid/pdfkitforge) | Read, comment, fill, sign, merge, compress, protect, redact and OCR PDFs, offline |
| [ArchiveForge](https://github.com/zheerkhalid/archiveforge) | Open, extract and create zip, 7z, RAR, tar and ISO archives, safely |
| [PlayForge](https://github.com/zheerkhalid/playforge) | Classic media player on libmpv: docked panels, options tree, every key remappable |
| [HostForge](https://github.com/zheerkhalid/hostforge) | Your servers, one double-click away |
| [TintForge](https://github.com/zheerkhalid/tintforge) | See how Windows will look before you change it |
| [GlyphForge](https://github.com/zheerkhalid/glyphforge) | See your fonts write Kurdish, Arabic and Persian, properly |
| [PrintScanForge](https://github.com/zheerkhalid/printscanforge) | Scan, copy, print and fix printers in one place |
| [SendForge](https://github.com/zheerkhalid/sendforge) | Phone to PC and back: scan a code, send the photo |

## 🌍 Other free apps

A separate section in the left bar lists free software **made by other people**, which ForgeDock can download from its official source and install for you:

> These apps are made by other people. ForgeDock downloads them from their official sources; Zheer Khalid doesn't develop or check their code.

| App | Made by | Licence | Comes from |
|---|---|---|---|
| [VLC media player](https://www.videolan.org/vlc/) | VideoLAN | GPL-2.0-or-later | download.videolan.org (SHA-256 and signature checked), or winget |
| [MPC-HC](https://github.com/clsid2/mpc-hc) | clsid2 and the MPC-HC team | GPL-3.0 | GitHub releases, or winget |
| [Mister Download Manager](https://github.com/anefzaoui/misterdownloadmanager) | Ahmed Nefzaoui | GPL-3.0 | GitHub releases |
| [PhotoCraft](https://github.com/storytold/photocraft) | ArtCraft (Learning Machines) | MIT or Apache-2.0 | GitHub releases (MSI, signed) |
| [WordCraft](https://github.com/storytold/wordcraft) | ArtCraft (Learning Machines) | MIT or Apache-2.0 | GitHub releases (MSI, signed) |
| [GridCraft](https://github.com/storytold/gridcraft) | ArtCraft (Learning Machines) | MIT or Apache-2.0 | GitHub releases (MSI, signed) |
| [Firefox](https://www.mozilla.org/firefox/) | Mozilla | MPL-2.0 | download.mozilla.org (SHA-256 from archive.mozilla.org, signed by Mozilla Corporation); quiet `/S` |
| [SumatraPDF](https://www.sumatrapdfreader.org/) | Krzysztof Kowalczyk | GPL-3.0 | sumatrapdfreader.org (no checksum published: signature required); quiet `-install -silent` |
| [7-Zip](https://www.7-zip.org/) | Igor Pavlov | LGPL-2.1-or-later | GitHub releases of ip7z/7zip; quiet `/S` |
| [qBittorrent](https://www.qbittorrent.org/) | The qBittorrent project | GPL-2.0-or-later | GitHub releases (its setup opens: no documented quiet switch) |
| [Everything](https://www.voidtools.com/) | voidtools | Freeware | voidtools.com (SHA-256 published by voidtools, signed by voidtools PTY LTD); quiet `/S` |
| [OBS Studio](https://obsproject.com/) | OBS Project | GPL-2.0-or-later | GitHub releases (signed by OBS Project, LLC; its setup opens: no documented quiet switch) |
| [Microsoft PowerToys](https://github.com/microsoft/PowerToys) | Microsoft | MIT | GitHub releases, per-user installer (signed by Microsoft Corporation); quiet `/quiet` |

- **Before downloading** you see the file, its size, the address it comes from and how it will be checked.
- **After downloading** ForgeDock checks the size and the SHA-256 the publisher published (GitHub's digest, or VideoLAN's `.sha256` file), and the Authenticode signature. A file that fails is deleted; a file signed by someone other than the expected publisher is not opened.
- **Several at once**: tick apps in the list and press **Install N selected**. They install one at a time; apps whose publisher documents a quiet switch install quietly with it, the others open their own setup (the bar says which beforehand).
- **The list is compact**: icon, name, licence (Open source or Freeware), one line, publisher, version and size; click a row for the app's page with every detail, including the page that documents its quiet switch.
- **You are asked again** before the installer opens. It runs normally and may ask for administrator permission. "Quick install" is offered only where the makers document unattended switches (VLC's `/S`, the ArtCraft MSIs' `/qn`).
- **Portable ZIPs** unpack to `%LOCALAPPDATA%\ForgeDock\apps\<app>`, with an optional Start-menu shortcut.
- **Uninstall** starts the app's own uninstaller. Icons are each project's official icon, used only as that app's listing icon: loaded from the project's own repository, or for the apps added in 1.4.0 kept as small PNGs in [`assets/community-icons`](assets/community-icons).
- The list is [`catalog-community.json`](catalog-community.json), separate from the Forge catalogue.

<table>
<tr>
<td width="50%" align="center"><b>Other free apps</b><br><img src="docs/screenshots/other-apps.png" alt="Other free apps" /></td>
<td width="50%" align="center"><b>Before installing</b><br><img src="docs/screenshots/other-apps-install.png" alt="Install confirmation" /></td>
</tr>
</table>

## 🖼️ Screenshots

<table>
<tr>
<td width="50%" align="center"><b>App page</b><br><img src="docs/screenshots/app-page.png" alt="App page" /></td>
<td width="50%" align="center"><b>Screenshot gallery</b><br><img src="docs/screenshots/gallery.png" alt="Gallery" /></td>
</tr>
<tr>
<td colspan="2" align="center"><b>Several apps, one after the other</b><br><img src="docs/screenshots/queue.png" alt="Install queue" /></td>
</tr>
<tr>
<td width="50%" align="center"><b>Installed</b><br><img src="docs/screenshots/installed.png" alt="Installed" /></td>
<td width="50%" align="center"><b>Updates</b><br><img src="docs/screenshots/updates.png" alt="Updates" /></td>
</tr>
<tr>
<td width="50%" align="center"><b>Settings</b><br><img src="docs/screenshots/settings.png" alt="Settings" /></td>
<td width="50%" align="center"><b>Light theme</b><br><img src="docs/screenshots/light-theme.png" alt="Light theme" /></td>
</tr>
</table>

<sub>Screenshots use the built-in demo mode (<code>ForgeDock.exe --demo</code>), with an invented set of installed apps.</sub>

## 📥 Download

Get it from the [**latest release**](https://github.com/zheerkhalid/forgedock/releases/latest):

| File | What it is |
|---|---|
| `ForgeDock-Setup.exe` | Per-user installer with shortcuts and an uninstaller |
| `ForgeDock-x.y.z-portable-x64.zip` | Portable: unzip and run |
| `ForgeDock.exe` | The bare 6.9 MB EXE |

All three update themselves (see [Updating ForgeDock](#-updating-forgedock)). If you have ForgeDock 1.2.0 or older, install 1.3.0 once from the release page; from then on it keeps itself up to date.

## 🔄 Updating ForgeDock

A few seconds after it starts, and every four hours while it runs, ForgeDock asks GitHub for its own latest release. When a newer version is out, a banner appears at the top of the window:

> **ForgeDock 1.3.1 is available** — What's new · Update now · Later · Skip this version

"What's new" shows the release notes, "Later" hides the banner until the next start, "Skip this version" hides it until an even newer version is out. The update is also listed at the top of the **Updates** page, and **Settings → ForgeDock updates** has **Check now**, "Check for ForgeDock updates automatically" (on), "Install ForgeDock updates automatically" (off) and "Include beta versions" (off).

How the update is installed follows how ForgeDock was installed:

| Your copy | What ForgeDock does |
|---|---|
| Installed with `ForgeDock-Setup.exe` | Downloads the new setup, closes, and a small helper runs it silently (`/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS`), then opens ForgeDock again. Per-user installs need no administrator rights; a copy installed for all users says beforehand that Windows will ask for permission. |
| Portable folder (from the ZIP) | Downloads the new ZIP, unpacks it next to itself, keeps the running EXE as `ForgeDock.exe.old`, moves the new files in and starts the new version. If that does not report within 30 seconds that it started, it is stopped and the old files are put back. The `.old` files are deleted once the new version runs. |
| Just `ForgeDock.exe` | The same, with the new `ForgeDock.exe`. |

Before anything is replaced, the download must come over HTTPS from ForgeDock's own GitHub releases (redirects only to GitHub's download hosts), have the announced size and match the SHA-256 that GitHub publishes for it; a file without a published checksum is refused. If the file is digitally signed, the signer must be the same as the running ForgeDock's. Your settings in `%LOCALAPPDATA%\ForgeDock` are never touched. Demo mode never checks.

For scripts:

```powershell
# 0 = up to date, 2 = newer version available, 1 = could not check
(Start-Process ForgeDock.exe --check-self-update -Wait -PassThru).ExitCode
# installs it the way this copy was installed; 0 = up to date or updated, 1 = failed
(Start-Process ForgeDock.exe --self-update -Wait -PassThru).ExitCode
```

Add `--beta` to include pre-releases.

## ⚙️ How it works

- **The catalogue** is [`catalog.json`](catalog.json) in this repository. ForgeDock fetches it when it starts, so a new app appears without a new version of ForgeDock.
- **Versions and downloads** come from each app's latest GitHub release. GitHub allows 60 such requests an hour without an account; ForgeDock caches answers for an hour and says so if the limit is reached.
- **Installed apps** are found from Windows' own list of installed programs.
- **Installing** shows the setup's own options (read from each app's Inno Setup script by [`scripts/install_options.py`](scripts/install_options.py) into the catalogue's `install_options`), then runs the setup quietly: `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS /TASKS=<your choices> /LOG=<file>`. ForgeDock waits for it, checks Windows' list of installed programs and reports success, or the reason and the end of the setup log. Untick "Install quietly" to get the normal setup windows instead.
- **Updating** an app runs the new setup the same way without `/TASKS`, so the options picked at the first install stay. An open app is closed by its setup and opened again afterwards. Settings has "Install app updates quietly" (on) and "Update the apps automatically" (off: nothing is installed without a click unless you turn it on).
- **Several at once** go into a queue that runs one setup at a time, never two side by side; a failure is reported and the next app starts; waiting apps and a download can be cancelled, and a failed app can be tried again. Single installs, "Update all" and automatic updates use the same queue. A download that breaks off is started again up to two times. A setup without a published SHA-256 is refused. ForgeDock asks before it closes while apps are being installed. ForgeDock never updates itself in the middle of a queue.
- **Uninstalling** runs the app's own uninstaller quietly (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`) or, if you untick that, with its windows.
- **An app can require a newer ForgeDock**: a catalogue entry with `"min_forgedock": "1.4.0"` shows *Update ForgeDock to install this* on older copies.

Good to know:

- The Other free apps section was tested with a stand-in for the network and a fake installer runner, and its version checks and signature checks against the real sources; no third-party installer was run while building it.
- Downloading, version checks and installed-app detection have been tested by running them; the Install, Update and Uninstall buttons have not yet been clicked through by hand.
- The install queue was tested with a fake runner (order, one at a time, failures, cancelling, also during a download, apps added while it runs) and in demo mode; the seven apps added in 1.4.0 were downloaded and checked (version, SHA-256, signer) against their real sources, but none of their installers was run.
- Quiet installs were tested with golden command lines built from the real apps' setup scripts, a fake installer runner for Inno's failure exit codes, and one real run of a throwaway two-task Inno setup (installed per user into a temporary folder with `/TASKS=extras,!extras\sub`, updated without `/TASKS` and uninstalled quietly, leaving nothing behind). None of the Forge apps' real setups were run while building it.
- ForgeDock's self-update was tested with a stand-in for GitHub and a fake installer runner, and by swapping real copies of the EXE in temporary portable folders (including a broken new EXE, one that never starts properly, a wrong checksum, a wrong signer, an interrupted download and an older version offered). One portable copy was updated end to end from the real 1.3.0 release. The silent setup path has not been run on a real installation yet.

## 📝 Changelog

See [`CHANGELOG.md`](CHANGELOG.md).

## 🏗️ Build from source

Requires Rust (stable, MSVC toolchain) on Windows.

```powershell
git clone https://github.com/zheerkhalid/forgedock
cd forgedock
cargo build --release
# -> target\release\ForgeDock.exe
cargo test
```

The icon is drawn in code at build time. The C runtime is linked statically, so the EXE runs on a clean Windows install.

## 👨‍💻 Developer

<table>
<tr>
<td align="center" width="140">
  <a href="https://zheer.dev">
    <img src="docs/assets/zheer-logo.png" alt="Zheer Khalid logo" width="110" />
  </a>
</td>
<td>

**Designed and developed by [Zheer Khalid](https://zheer.dev)**

🌐 Website: **[zheer.dev](https://zheer.dev)**  
🐙 GitHub: **[@zheerkhalid](https://github.com/zheerkhalid)**

If ForgeDock is useful to you, a ⭐ on the repo is appreciated.

</td>
</tr>
</table>

## 📄 License

MIT © 2026 [Zheer Khalid](https://zheer.dev). See [`LICENSE`](LICENSE).

<div align="center">
<sub>Built with 🦀 Rust and ❤️ by <a href="https://zheer.dev">zheer.dev</a></sub>
</div>
