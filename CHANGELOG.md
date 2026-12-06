# Changelog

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
