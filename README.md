<div align="center">

# Stellaris Launcher

**A fast, native Windows launcher for Stellaris — playsets, mods, DLC, conflict checks, and DLL plugins.**

> **Skip the Electron launcher and launch `stellaris.exe` directly.**

[![English](https://img.shields.io/badge/lang-English-blue.svg)](README.md)
[![简体中文](https://img.shields.io/badge/lang-%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-red.svg)](README.zh-CN.md)
[![release](https://img.shields.io/github/v/release/Yidhar/stellaris-launcher?style=flat&color=08C)](https://github.com/Yidhar/stellaris-launcher/releases)
[![platform](https://img.shields.io/badge/platform-Windows%20x64-0078D6?style=flat)](https://github.com/Yidhar/stellaris-launcher/releases)
[![license](https://img.shields.io/github/license/Yidhar/stellaris-launcher?style=flat&color=08C)](LICENSE)
[![GitHub stars](https://img.shields.io/github/stars/Yidhar/stellaris-launcher?style=flat&label=%E2%98%85&color=08C)](https://github.com/Yidhar/stellaris-launcher)

</div>

## Overview

Stellaris Launcher replaces the Paradox Launcher for everyday play on Windows (Stellaris 4.5, x64). Written in Rust as a few-megabyte native binary, it keeps your own playsets, manages mods, DLC, and native DLL plugins in one place, and starts `stellaris.exe` directly with the working directory, `SteamAppId`, and arguments the game expects — without running Electron.

| Surface / Capability | What it provides |
| --- | --- |
| **Play** (`stellaris-launcher.exe`) | Frosted-glass UI over the game's own artwork: active playset picker, **Play** and **Continue** buttons, and the official launcher's public news cards |
| **Playsets** | Ordered mod lists, import/export of Paradox Launcher shared JSON files, one-time read-only import from the official launcher database, per-playset DLC switches (`disabled_dlcs`), and per-playset DLL plugin toggles |
| **Mods & Workshop** | Full mod library, Ironman checksum check, local mod scaffolding, pre-flight checks, and Steam Workshop upload via the running Steam client |
| **DLL Plugins** | First-class native plugins via `stl-plugin.json`, plugin indexes (`plugins.jsonl`) with SHA-256 verification, build-timestamp checks, config syncing, in-game loaded notice (`stl_notice.dll`), and safe external injection |
| **Conflicts & Sorting** | Detects missing mods/dependencies, outdated whole-file overrides, BOM-renamed or duplicated definitions, and patches loaded before targets; suggests a minimal load-order fix |
| **Settings & Diagnostics** | 9 UI languages, graphics settings editor, optional anonymous crash reports with path scrubbing, background self-updates, and full CLI parity (`stl.exe`) |

## Install

Download the latest release from [GitHub Releases](https://github.com/Yidhar/stellaris-launcher/releases):

| Package | Behavior |
| --- | --- |
| **`stellaris-launcher-setup-v….exe`** | Per-user installer (no administrator rights) into `%LOCALAPPDATA%\Programs\Stellaris Launcher`, with a Start menu shortcut (optional desktop icon) and an uninstaller in *Apps & features* that asks whether to keep your data |
| **`stellaris-launcher-v….zip`** | Portable archive — unpack and run `stellaris-launcher.exe` or `stl.exe`. First start registers *Apps & features* and Win+R `stellaris-launcher`; uninstalling (`--uninstall`) removes only files shipped in the zip |

All launcher data (playsets, settings, logs, update staging) lives under `%APPDATA%\stellaris-launcher`. Installed DLL plugins live under `Documents\Paradox Interactive\Stellaris\plugins\<id>\`.

> **Note:** Steam must be running when launching the game or uploading to the Workshop. Paradox account login is intentionally not implemented — online features requiring a Paradox session token still use the official launcher.

## CLI Quick Reference

`stl.exe` exposes the same core workflows for scripts and terminal users (run `stl --help` for full flags):

```text
stl status                                  Game build, active playset, and plugin status
stl import-official                         Copy Paradox Launcher playsets (database read-only)
stl playsets                                List playsets
stl playset show|new|use|remove|rename|...  Manage playsets, import/export shared JSON, edit mods
stl mods [--all] [--ironman]                List installed mods and Ironman compatibility
stl mod new <name> [--tags a,b]             Scaffold a local mod (folder + descriptors)
stl mod upload <mod> [--yes]                Pre-flight check and upload to Steam Workshop
stl dlc [enable|disable <name>…]            Inspect or toggle DLC in the active playset
stl check [--playset X] [--mod Y]           Report mod problems and file/definition overrides
stl sort [--playset X] [--apply]            Compute (and optionally apply) a valid load order
stl plugins / stl plugin install|enable|... Manage DLL plugins and plugin indexes
stl launch [--continue] [--playset X]       Write dlc_load.json, start the game, inject plugins
stl stop                                    Close the running game
stl news [--refresh]                        Read the official launcher's public news feed
stl crash [folder] [--out dir]              Inspect a crash folder and draft report locally
stl open <stl://…> [--yes]                  Handle a stellarismod.com deep link (asks first)
stl import --url <export> | --data <…>      Import a playset from stellarismod.com
stl login [--code …] / logout / account     Sign in to stellarismod.com (no password stored)
stl wiki-entry <mod>                        Create a stellarismod.com wiki entry for a mod
stl self-update [--check]                   Update from signed mirrors or GitHub Releases
```

## stellarismod.com & Updates

- **`stellarismod.com` integration**: Buttons on the site open `stl://` links (handled by a single running window via `relay`) to import playsets, add Workshop mods, install hosted plugins, add plugin indexes, or sign in via approval code. Every link asks for confirmation before acting, and every download is verified against its SHA-256. See [docs/SITE.md](docs/SITE.md).
- **Self-updates**: Checks the signed mirror manifests (`dl-cn.stellarismod.com` / `dl.stellarismod.com`, verified with Ed25519) first and falls back to GitHub Releases. Downloads are checked against SHA-256, staged under `%APPDATA%\stellaris-launcher\update`, and applied on restart (with `.old` backup and rollback). Disable anytime in **Settings → Launcher updates**.

## Documentation

| Document | Purpose |
| --- | --- |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Workspace layout, crate/module boundaries, data locations, and cross-module invariants |
| [docs/DESIGN.md](docs/DESIGN.md) | Design decisions, rationale, and original roadmap |
| [docs/PLUGINS.md](docs/PLUGINS.md) | Compact DLL plugin manifest specification (schema v2) |
| [docs/PLUGIN_HANDBOOK.md](docs/PLUGIN_HANDBOOK.md) | End-to-end plugin developer guide ([简体中文](docs/PLUGIN_HANDBOOK.zh-CN.md)) |
| [docs/CONFLICTS.md](docs/CONFLICTS.md) | Conflict detection rules, measured override behavior, and load-order sorting |
| [docs/SITE.md](docs/SITE.md) | `stellarismod.com` integration (`stl://` links, auth flow, downloads, wiki entries) |
| [docs/FINDINGS.md](docs/FINDINGS.md) | Reverse-engineering notes on how the Paradox Launcher works |
| [docs/PROBLEMS.md](docs/PROBLEMS.md) | Problems log of the official launcher and design discoveries |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Issue reporting, PR workflow, build/test checks, and documentation layering rules |

## Build

Requires Rust (stable) and a Windows x64 toolchain. CI runs on `windows-2022` (see [.github/workflows/build-release.yml](.github/workflows/build-release.yml)):

```powershell
cargo test --workspace --locked
cargo build --release --locked
```

This produces `target\release\stellaris-launcher.exe`, `target\release\stl.exe`, and `target\release\stl_notice.dll`. To package release archives or the Inno Setup installer:

```powershell
pwsh scripts/package_release.ps1 -Version vX.Y.Z
pwsh scripts/package_installer.ps1 -Version vX.Y.Z
```

`.cargo/config.toml` disables HTTP/2 multiplexing for networks where crates.io connections time out. Developer helpers live in `tools/` (`asar_extract.py`, `make_icon.py`, `shot_gui.py`).

## License

Released under the [MIT License](LICENSE). Nothing of Paradox Interactive's is included or redistributed.

## Star History

[![Star History Chart](https://api.star-history.com/svg?repos=Yidhar/stellaris-launcher&type=Date)](https://star-history.com/#Yidhar/stellaris-launcher&Date)
