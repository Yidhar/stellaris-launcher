# Architecture

This document describes the repository layout, crate and module boundaries, data locations, and cross-module invariants of Stellaris Launcher. Historical design rationale and the original roadmap live in [DESIGN.md](DESIGN.md); specific feature protocols live in their dedicated documents ([PLUGINS.md](PLUGINS.md), [CONFLICTS.md](CONFLICTS.md), [SITE.md](SITE.md)).

## Workspace Layout

The Cargo workspace contains four crates:

```text
crates/
├── stl-core/     Shared library: game discovery, playsets, mods, DLC, plugins, conflicts, updates, Steamworks, site API
├── stl-cli/      `stl.exe` command-line front end over `stl-core`
├── stl-gui/      `stellaris-launcher.exe` native desktop UI (egui/eframe, frosted-glass theme, 9 languages)
└── stl-notice/   `stl_notice.dll` injected into the game after plugins to report loaded status and title-screen toggles
```

Supporting directories:

- `installer/stellaris-launcher.iss` — per-user Inno Setup 7 script (`%LOCALAPPDATA%\Programs\Stellaris Launcher`).
- `scripts/` — release packaging (`package_release.ps1`, `package_installer.ps1`) and mirror signing (`update_key.py`, `publish_mirror.py`).
- `deploy/dl-cn/` — nginx configuration for the mainland China mirror cache.
- `examples/plugins/` — sample plugin layout referenced by documentation and releases.
- `tools/` — development utilities (`asar_extract.py`, `make_icon.py`, `shot_gui.py`).

## Runtime Boundaries

```mermaid
flowchart LR
  GUI["stl-gui (stellaris-launcher.exe)"] --> Core["stl-core"]
  CLI["stl-cli (stl.exe)"] --> Core
  Core --> Data["%APPDATA%\\stellaris-launcher"]
  Core --> GameData["Documents\\Paradox Interactive\\Stellaris"]
  Core --> OfficialDB["Paradox Launcher DB (read-only)"]
  Core --> Steam["Steam / steam_api64.dll"]
  Core --> Net["Mirrors / GitHub Releases / stellarismod.com"]
  Core -->|"spawn + external inject"| Game["stellaris.exe"]
  Game -.->|"loads after playset plugins"| Notice["stl_notice.dll (stl-notice)"]
  Notice -.->|"appends plugin-toggles.txt"| Data
```

## Module Boundaries

### `crates/stl-core/src/`

| Area | Modules | Responsibility |
| --- | --- | --- |
| **Paths & game** | `paths`, `game`, `pe`, `gamesettings`, `textenc` | Locate Documents, Steam libraries, and `stellaris.exe`; parse `launcher-settings.json` and PE link timestamps; read/write game graphics settings and text encodings |
| **Playsets & mods** | `store`, `script`, `mods`, `official`, `import`, `dlc`, `dlcload`, `saves`, `ironman`, `modmake` | Own `playsets.json` and pending in-game toggles; parse Paradox script and `*.mod` descriptors; read-only import of the official database; shared JSON import/export; DLC flags in `dlc_load.json`; Ironman checksum checks; local mod scaffolding |
| **Conflicts** | `conflicts` | Measure and report mod problems, file/definition overrides, and minimal topological load-order fixes ([CONFLICTS.md](CONFLICTS.md)) |
| **Plugins & launch** | `plugins`, `pluginindex`, `configsync`, `updates`, `process`, `launch` | Plugin manifest validation (`stl-plugin.json`), install/link/remove, signed mirror and `plugins.jsonl` index resolution, config defaulting/migration, GitHub release checks, process spawn/suspended `premain` loading and DLL injection ([PLUGINS.md](PLUGINS.md)) |
| **Steam Workshop** | `workshop`, `uploadcheck` | Dynamic loading of the game's `steam_api64.dll` for subscribing, downloading, and uploading Workshop items; pre-flight checks, staging filters, and human-readable failure explanations |
| **Site & updates** | `net`, `signed`, `site`, `bucket`, `relay`, `selfupdate`, `install` | WinHTTP requests, Ed25519 signature verification, `stellarismod.com` API & `stl://` single-instance relay ([SITE.md](SITE.md)), private bucket uploads, staged self-updates, and per-user Windows registration |
| **Diagnostics & feeds** | `crashes`, `minidump`, `recordings`, `news`, `artwork`, `leveldb` | Local crash inspection and minidump summary, optional recording uploads, public Braze news feed, read-only artwork lookup, and read-only LevelDB reader for cached news |

### `crates/stl-cli/src/`

- `main` — clap subcommands mapping directly to `stl-core` operations.
- `site_cmd` — interactive confirmation and CLI workflows for `stellarismod.com` (`open`, `import`, `login`/`logout`/`account`, `wiki-entry`).

### `crates/stl-gui/src/`

- `main` — eframe application loop, page views (**Play**, **Playsets**, **Mods**, **Plugins**, **Settings**), action dispatch, and background worker channels.
- `theme` — custom frosted-glass rendering over game artwork, layout helpers, and stroke icons.
- `assets` — worker-thread image decoding and UI-thread texture upload cache.
- `i18n`, `site_i18n`, `upload_i18n` — localized strings across 9 languages (`en`, `zh-Hans`, `zh-Hant`, `ja`, `ko`, `de`, `fr`, `es`, `ru`).
- `editor`, `crash_ui`, `site_ui`, `support_ui` — plugin config syntax highlighting/checks, crash report prompt, `stellarismod.com` confirmation sheets, and author support sheet.

### `crates/stl-notice/src/`

- `lib` — standalone Windows DLL (`stl_notice.dll`) loaded after playset plugins. Renders a non-activating GDI status capsule and title-screen plugin toggle panel on its own thread, reading `%APPDATA%\stellaris-launcher\notice\<pid>.txt` and appending toggle requests to `plugin-toggles.txt`.

## Data Locations

| Path | Ownership & Notes |
| --- | --- |
| `%APPDATA%\stellaris-launcher\playsets.json` | Launcher-owned playsets, active selection, and settings |
| `%APPDATA%\stellaris-launcher\plugin-links.json` | Paths to locally linked development plugins |
| `%APPDATA%\stellaris-launcher\plugin-toggles.txt` | Queued plugin toggle lines written by `stl_notice.dll` and consumed by `Store::load` |
| `%APPDATA%\stellaris-launcher\update\` | Staged self-update archives (never overwrites the running binary directly) |
| `%APPDATA%\stellaris-launcher\cache\`, `logs\`, `notice\` | Cached images, game stderr logs, and per-PID notice payloads |
| `Documents\Paradox Interactive\Stellaris\plugins\<id>\` | Installed DLL plugin directories and their `config\` / `logs\` folders |
| `Documents\Paradox Interactive\Stellaris\dlc_load.json` | Written on launch (`enabled_mods`, and `disabled_dlcs` only when a playset explicitly overrides it) |
| `%LOCALAPPDATA%\Programs\Stellaris Launcher\` | Default per-user install directory for the Inno Setup installer |

## Cross-Module Invariants

1. **Read-only official state**: The Paradox Launcher's database is only ever read from a copy; `dlc_signature` is never modified.
2. **External injection only**: Plugins are never installed into the game directory as proxy/stand-in DLLs. Build compatibility is checked against `stellaris.exe`'s PE timestamp (`exe_timestamps`) before loading.
3. **No Paradox credentials**: The launcher never asks for, stores, or replays Paradox account passwords or session tokens.
4. **Panic-free `stl_notice.dll`**: Because the workspace release profile sets `panic = "abort"`, a panic inside `stl_notice.dll` would terminate the game process. Code in `crates/stl-notice` must not panic (no `unwrap` or unchecked indexing) and must never mutate launcher JSON files directly.
5. **Verified remote artifacts**: Self-updates and plugin index downloads require matching SHA-256 digests; mirror manifests and mirror plugin indexes additionally require valid Ed25519 signatures. Builds executed from Cargo `target\` directories refuse self-replacement and registry registration.
6. **9-language i18n parity**: Every key across `i18n.rs`, `site_i18n.rs`, and `upload_i18n.rs` must exist in all 9 languages with identical `{0}`, `{1}` placeholders (enforced by unit tests).
7. **Privacy by default**: `stl://` links ask before acting; crash reports are never sent automatically and scrub user paths before export/upload; Workshop uploads filter out `.git`, source assets, and archives.
8. **Single source of truth for docs**: Low-level mechanics, paths, and constants live beside the code; this document covers boundaries and invariants; focused topic docs (`PLUGINS.md`, `CONFLICTS.md`, `SITE.md`) hold subsystem contracts; `DESIGN.md` preserves original decision rationale.
