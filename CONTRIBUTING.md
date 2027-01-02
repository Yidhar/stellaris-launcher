# Contributing

Thank you for contributing to **Stellaris Launcher**!

## Reporting Issues

When opening an issue, include enough context to reproduce and localize the problem:

- **Steps to reproduce**, expected behavior, and actual behavior.
- **Versions**: Launcher version, Stellaris version and PE build timestamp (shown by `stl status` or on the Play page), and Windows version.
- **Surface**: Desktop GUI (`stellaris-launcher.exe`) or CLI (`stl.exe`), plus UI language if layout/text related.
- **Evidence**: Relevant lines from Settings → Log, `%APPDATA%\stellaris-launcher\logs\`, or `stl crash` output (remove personal paths or tokens before pasting).

For large features, new persistent settings, or architectural changes, open an issue to discuss the approach before writing code. Focused bug fixes, tests, and documentation improvements can go straight to a pull request.

## Pull Request Workflow

1. Create a focused branch from `main`.
2. Make minimal changes aligned with existing module boundaries (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)).
3. Run the workspace tests and verify release compilation (on Windows x64):

   ```powershell
   cargo test --workspace --locked
   cargo build --release --locked
   ```

4. In your PR description, summarize the symptom/goal, root cause or design choice, what changed, and which checks were run with their results.
5. CI runs on `windows-2022` via [.github/workflows/build-release.yml](.github/workflows/build-release.yml) for every pull request and push to `main`: it runs `cargo test --workspace --locked`, builds release binaries, packages the portable zip, and builds the Inno Setup installer.

## Packaging & Releases

- Packaging scripts:
  ```powershell
  pwsh scripts/package_release.ps1 -Version vX.Y.Z
  pwsh scripts/package_installer.ps1 -Version vX.Y.Z
  ```
- Tag pushes matching `v*` trigger a GitHub Release automatically. CI enforces that the tag (without leading `v`) matches `version` in root `Cargo.toml` — keep `Cargo.toml` and `Cargo.lock` in sync when cutting a release.

## Conventions & Guardrails

- **Plugin loading**: Keep DLL plugin loading strictly external (no proxy/stand-in DLLs dropped into the game folder).
- **No Paradox credentials**: Do not add code that collects or handles Paradox account passwords or session tokens.
- **`stl_notice.dll` safety**: Release builds use `panic = "abort"`. Code in `crates/stl-notice` must avoid panics (no `unwrap` or unchecked indexing) and communicate toggles only through `plugin-toggles.txt`.
- **i18n parity**: Any string added to `crates/stl-gui/src/i18n.rs`, `site_i18n.rs`, or `upload_i18n.rs` must be present in all 9 languages with matching `{0}`, `{1}` placeholders. Unit tests enforce this.
- **Safety checks**: Preserve SHA-256 verification on downloads, Ed25519 verification on mirror payloads, path scrubbing on crash reports, and confirmation prompts on `stl://` links.

## Documentation Layering

Keep each kind of information in one place so edits stay maintainable:

| Location | Belongs here |
| --- | --- |
| Code comments & docstrings | Exact mechanics, execution order, edge cases, and constants that change with refactoring |
| `README.md` / `README.zh-CN.md` | User-facing overview, installation, CLI quick reference, and document index |
| `docs/ARCHITECTURE.md` | Workspace structure, crate/module boundaries, data paths, and cross-module invariants |
| `docs/DESIGN.md` | Original design rationale and historical roadmap |
| `docs/PLUGINS.md`, `docs/CONFLICTS.md`, `docs/SITE.md` | Subsystem specifications and contracts |
| `CONTRIBUTING.md` | Issue/PR workflow, checks, and contributor guardrails |

When adding user-visible changes, update both `README.md` and `README.zh-CN.md` if the overview, CLI list, or documentation index changes.

## License

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).
