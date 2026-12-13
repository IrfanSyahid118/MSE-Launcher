# Changelog

## v1.3.0-beta - 2026-12-13

### Added
- CustomSkinLoader detection and one-click install banner for modded offline instances in Wardrobe.
- Frontend and IPC automated unit tests (`pnpm test:ui`) wired into CI.

### Fixed
- Preserved offline Minecraft UUIDs across skin arm-model switches so local world inventories and server playerdata stay intact.
- Stopped CustomSkinLoader prep from overwriting global `Steve.png` / `Alex.png` textures.
- Parallelized CurseForge modpack metadata resolution (`buffer_unordered(6)`), avoided redundant GitHub API calls when already up to date, and eliminated double directory traversal in storage overview.
- Removed unused IPC commands, hooks, schemas, duplicated base64/byte helpers, and orphaned locale keys.

### Changed
- Version bumped to 1.3.0-beta.

**Full Changelog**: https://github.com/IrfanSyahid118/MSE-Launcher/compare/v1.2.2-beta...v1.3.0-beta

## v1.2.2-beta - 2026-12-06

### Added
- **Linux support (x86_64).** MSE Launcher now ships for Linux as an AppImage, a `.deb` package and a `.tar.gz` of the raw binary.
- Linux builds are produced by the release workflow alongside the Windows builds. CI now checks Ubuntu and Windows.
- Linux token storage is encrypted with AES-256-GCM (`0600` key file).
- Auto-update manifest (`latest.json`) now includes a `linux-x86_64` entry.

### Fixed
- Mod and modpack download fixes, plus hardening of content install, archive extraction and download handling.
- Fixed Windows MSI versioning in the release build.
- Fixed build errors on non-Windows targets: unused `Zeroizing` import, Windows-only Java probe test, `chrono` dependency, and clippy warnings.
- Resolved issues from a full codebase audit (P0-P2) covering authentication, security checks, storage, server list, launch, logs and the updater.

### Changed
- The Windows installer no longer registers itself in the registry.
- UI and screen improvements: instance details, screenshots, browse, skin selector, console and settings.
- Version bumped to 1.2.2-beta.

**Full Changelog**: https://github.com/IrfanSyahid118/MSE-Launcher/compare/v1.2.1-beta...v1.2.2-beta
