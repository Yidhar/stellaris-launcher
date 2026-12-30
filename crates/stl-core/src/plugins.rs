//! DLL plugins ("DLL mods"): native libraries loaded into the game, described by a small manifest, `stl-plugin.json`, that sits next to the DLL.
//! Installed plugins live in `%APPDATA%\stellaris-launcher\plugins\<id>\` (a copy), or are *linked* (the folder stays where it is, which is how a
//! plugin under development is used). The game folder is not touched except for files a manifest asks to seed (an ini the plugin reads).

use crate::configsync::{self, Change, Installing, Teller};
use crate::game::Game;
use crate::{bail, paths, pe, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "stl-plugin.json";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GameReq {
    /// PE timestamps of the `stellaris.exe` builds the DLL was made for (`"0x6AB5181D"`); empty = it checks for itself or works with any.
    #[serde(default)]
    pub exe_timestamps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadSpec {
    /// `window` (default): when the game's window exists; `none`: as soon as the process is up; `premain`: before the game's first
    /// instruction, on its main thread (`process::Suspended`). Any other value is taken as `window`.
    #[serde(default = "default_wait")]
    pub wait: String,
    /// further wait after that, in milliseconds
    #[serde(default)]
    pub delay_ms: u64,
}

fn default_wait() -> String {
    "window".into()
}

/// The environment variable the game is started with when plugins were loaded before it started: their ids, separated by commas. A
/// `premain` plugin that does not find its id there was loaded late (a launcher from before 0.1.15, or `stl inject`) and must not do what
/// only works before the game starts.
pub const EARLY_ENV: &str = "STL_EARLY_PLUGINS";

impl LoadSpec {
    /// Loaded before the game starts, or not at all.
    pub fn is_premain(&self) -> bool {
        self.wait == "premain"
    }
}

impl Default for LoadSpec {
    fn default() -> Self {
        LoadSpec { wait: default_wait(), delay_ms: 0 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedFile {
    /// relative to the plugin folder
    pub from: String,
    /// relative to the game folder
    pub to: String,
    /// only when `to` does not exist (default true)
    #[serde(default = "yes")]
    pub if_missing: bool,
    /// replace `{plugin_dir}` and `{game_dir}` in the text
    #[serde(default)]
    pub substitute: bool,
}

fn yes() -> bool {
    true
}

/// A settings file of the plugin, in its `config` folder. The launcher makes it from `default` when it is missing, keeps it in step with
/// that (`configsync`), and lets the user edit it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConfigFile {
    /// the file name inside `config/`
    pub file: String,
    /// a file in the plugin folder to start from (`defaults/<name>`); with none the file is only listed when it exists
    #[serde(default)]
    pub default: Option<String>,
    /// what the editor calls it; the file name when empty
    #[serde(default)]
    pub title: String,
    /// replace `{plugin_dir}` and `{config_dir}` in the default's text
    #[serde(default)]
    pub substitute: bool,
    /// raised when old settings do harm: a user's file replaced for a lower number is backed up and replaced by the default, once
    #[serde(default)]
    pub revision: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(default)]
    pub schema: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// the DLL, relative to the plugin folder
    pub dll: String,
    #[serde(default)]
    pub game: GameReq,
    #[serde(default)]
    pub load: LoadSpec,
    /// deprecated (schema 1): files written into the game folder. Settings belong in `config` now
    #[serde(default)]
    pub seed_files: Vec<SeedFile>,
    #[serde(default)]
    pub config: Vec<ConfigFile>,
    /// where updates come from: GitHub releases of a repository
    #[serde(default)]
    pub update: Option<UpdateSpec>,
    /// a page for people (the repository, a forum thread); the GitHub repository is used when this is empty
    #[serde(default)]
    pub homepage: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UpdateSpec {
    /// `owner/repo` (or its github.com URL)
    pub github: String,
    /// the release asset to install, `*` as a wildcard (default `*.zip`); a `<asset>.sha256` beside it is checked when present
    #[serde(default)]
    pub asset: Option<String>,
}

/// The folder of a plugin's settings, inside its own folder.
pub const CONFIG_DIR: &str = "config";

#[derive(Debug, Clone, PartialEq)]
pub enum Compat {
    Ok,
    /// the manifest names no builds
    Unchecked,
    Mismatch { declared: Vec<u32>, game: u32 },
    MissingDll(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Plugin {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub linked: bool,
}

impl Plugin {
    pub fn dll_path(&self) -> PathBuf {
        self.dir.join(&self.manifest.dll)
    }

    pub fn config_dir(&self) -> PathBuf {
        self.dir.join(CONFIG_DIR)
    }

    /// Brings the settings files up to date with the plugin's defaults (`configsync`): makes missing ones, replaces those a higher `revision`
    /// asks for, adds new options to the rest. Returns what `who` has not been told yet; nothing here fails the caller.
    pub fn sync_config(&self, who: Teller) -> Vec<Change> {
        let _one = configsync::lock();
        match configsync::state_dir() {
            Ok(d) => configsync::sync_in_place(self, &d, who),
            Err(e) => vec![Change { file: self.config_dir(), what: configsync::What::Failed(format!("{e:#}")) }],
        }
    }

    /// The settings files to offer for editing: the declared ones that exist, then any other file in `config/`.
    pub fn config_files(&self) -> Vec<PathBuf> {
        let dir = self.config_dir();
        let mut out: Vec<PathBuf> = self.manifest.config.iter().map(|c| dir.join(&c.file)).filter(|p| p.is_file()).collect();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut extra: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && !out.contains(p)).collect();
            extra.sort();
            out.extend(extra);
        }
        out
    }

    /// The default a settings file was made from, if the manifest names one.
    pub fn config_default(&self, file: &Path) -> Option<PathBuf> {
        let name = file.file_name()?.to_string_lossy().to_string();
        self.manifest.config.iter().find(|c| c.file == name).and_then(|c| c.default.as_ref()).map(|d| self.dir.join(d))
    }

    pub fn compat(&self, game: &Game) -> Compat {
        let dll = self.dll_path();
        if !dll.is_file() {
            return Compat::MissingDll(dll);
        }
        let declared: Vec<u32> = self.manifest.game.exe_timestamps.iter().filter_map(|s| pe::parse_timestamp(s)).collect();
        if declared.is_empty() {
            Compat::Unchecked
        } else if declared.contains(&game.exe_timestamp) {
            Compat::Ok
        } else {
            Compat::Mismatch { declared, game: game.exe_timestamp }
        }
    }

    pub fn sha256(&self) -> Result<String> {
        let bytes = std::fs::read(self.dll_path())?;
        Ok(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
    }
}

pub fn parse_manifest(text: &str) -> Result<Manifest> {
    let m: Manifest = serde_json::from_str(text.trim_start_matches('\u{feff}')).context("the manifest is not valid")?;
    if m.id.is_empty() || !m.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.') {
        bail!("the plugin id {:?} must be letters, digits, - _ and .", m.id);
    }
    if m.dll.is_empty() || m.dll.contains("..") || Path::new(&m.dll).is_absolute() {
        bail!("`dll` must be a path inside the plugin folder");
    }
    for s in &m.seed_files {
        if s.from.contains("..") || s.to.contains("..") || Path::new(&s.from).is_absolute() || Path::new(&s.to).is_absolute() {
            bail!("seed file paths must stay inside the plugin folder and the game folder");
        }
    }
    for c in &m.config {
        let bad = |p: &str| p.is_empty() || p.contains("..") || Path::new(p).is_absolute();
        if bad(&c.file) || c.file.contains('/') || c.file.contains('\\') || c.default.as_deref().is_some_and(bad) {
            bail!("config entries name a file in config/ and a default inside the plugin folder");
        }
    }
    Ok(m)
}

/// Where plugins live: `Documents\Paradox Interactive\Stellaris\plugins\<id>\`, next to the game's own `mod` folder, so that a plugin (or its
/// loader) finds itself and its settings without the launcher.
pub fn plugins_dir() -> Result<PathBuf> {
    // for tests: install somewhere other than the user's own plugins
    if let Some(d) = std::env::var_os("STL_PLUGINS_DIR").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    Ok(paths::documents_dir()?.join("Paradox Interactive").join("Stellaris").join("plugins"))
}

/// The launcher's list of plugins that are used where they are (linked, for development); this is the launcher's own state.
fn links_path() -> Result<PathBuf> {
    Ok(paths::app_data_dir()?.join("plugin-links.json"))
}

/// Moves what an earlier version kept in `%APPDATA%\stellaris-launcher\plugins` to the plugins folder (once; a plugin already there wins).
fn migrate_legacy() {
    let (Ok(old), Ok(new)) = (paths::app_data_dir().map(|d| d.join("plugins")), plugins_dir()) else { return };
    if !old.is_dir() {
        return;
    }
    if let Ok(links) = std::fs::read_to_string(old.join("links.json")) {
        if let Ok(to) = links_path() {
            if !to.exists() {
                let _ = std::fs::write(to, links);
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(&old) {
        for e in rd.flatten() {
            let to = new.join(e.file_name());
            if e.path().is_dir() && !to.exists() {
                let _ = copy_dir(&e.path(), &to);
            }
        }
    }
    let _ = std::fs::rename(&old, old.with_file_name("plugins.migrated"));
}

fn read_links() -> Vec<PathBuf> {
    links_path()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

fn write_links(links: &[PathBuf]) -> Result<()> {
    let p = links_path()?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(p, serde_json::to_string_pretty(&links.iter().map(|l| l.to_string_lossy().to_string()).collect::<Vec<_>>())?)?;
    Ok(())
}

fn load_dir(dir: &Path, linked: bool) -> Result<Plugin> {
    let text = std::fs::read_to_string(dir.join(MANIFEST)).with_context(|| format!("no {MANIFEST} in {}", dir.display()))?;
    let manifest = parse_manifest(&text).with_context(|| format!("{}", dir.join(MANIFEST).display()))?;
    Ok(Plugin { manifest, dir: dir.to_path_buf(), linked })
}

/// Installed and linked plugins; a folder that cannot be read is reported in the second list.
pub fn list() -> Result<(Vec<Plugin>, Vec<String>)> {
    migrate_legacy();
    let mut plugins = Vec::new();
    let mut problems = Vec::new();
    let dir = plugins_dir()?;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                // what an earlier replacement left while the game still held it; gone once the game has let go
                if name.ends_with(".old") || name.ends_with(".removed") {
                    let _ = std::fs::remove_dir_all(e.path());
                }
                continue;
            }
            if e.path().is_dir() {
                match load_dir(&e.path(), false) {
                    Ok(p) => plugins.push(p),
                    Err(err) => problems.push(format!("{}: {err:#}", e.path().display())),
                }
            }
        }
    }
    for l in read_links() {
        match load_dir(&l, true) {
            Ok(p) => {
                if !plugins.iter().any(|x| x.manifest.id == p.manifest.id) {
                    plugins.push(p);
                }
            }
            Err(err) => problems.push(format!("{}: {err:#}", l.display())),
        }
    }
    plugins.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    Ok((plugins, problems))
}

pub fn find(id: &str) -> Result<Plugin> {
    let (plugins, _) = list()?;
    plugins.into_iter().find(|p| p.manifest.id.eq_ignore_ascii_case(id)).with_context(|| format!("no plugin called {id} is installed (stl plugins)"))
}

fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &to)?;
        } else {
            std::fs::copy(e.path(), &to).with_context(|| format!("cannot copy {}", e.path().display()))?;
        }
    }
    Ok(())
}

/// Installs a plugin from a folder holding `stl-plugin.json`: a copy, or with `link` a reference to the folder.
pub fn install(src: &Path, link: bool) -> Result<Plugin> {
    let src = src.canonicalize().with_context(|| format!("cannot find {}", src.display()))?;
    let src = PathBuf::from(src.to_string_lossy().trim_start_matches(r"\\?\"));
    let probe = load_dir(&src, link)?;
    if !src.join(&probe.manifest.dll).is_file() {
        bail!("{} does not contain {}", src.display(), probe.manifest.dll);
    }
    if link {
        let mut links = read_links();
        if !links.contains(&src) {
            links.push(src.clone());
        }
        write_links(&links)?;
        return Ok(probe);
    }
    install_copy(&src, &probe, &plugins_dir()?, &configsync::state_dir()?)
}

/// Installs the plugin in `src` into `root`; what was done to its settings files is remembered in `state_dir`.
pub(crate) fn install_copy(src: &Path, probe: &Plugin, root: &Path, state_dir: &Path) -> Result<Plugin> {
    let _one = configsync::lock();
    std::fs::create_dir_all(root)?;
    let dst = root.join(&probe.manifest.id);
    // Everything is prepared beside the installed plugin first, and the two folders are then swapped by renaming, so that a failure at any
    // point (a DLL the game holds, a full disk) leaves the installed plugin and its settings exactly as they were.
    let staging = root.join(format!(".{}.new", probe.manifest.id));
    let _ = std::fs::remove_dir_all(&staging);
    let prepared = (|| {
        copy_dir(src, &staging)?;
        // an update keeps the user's settings: the installed config/ goes over the package's; and what the plugin wrote (logs/)
        for kept in [CONFIG_DIR, "logs"] {
            let old = dst.join(kept);
            if old.is_dir() {
                copy_dir(&old, &staging.join(kept))?;
            }
        }
        // then the settings are brought up to date with the new defaults, here, so that the installed ones stand if the swap fails
        let old = load_dir(&dst, false).ok();
        configsync::sync(&load_dir(&staging, false)?, state_dir, Some(&Installing { final_dir: &dst, old: old.as_ref() }))
    })();
    let state = match prepared {
        Ok((_, state)) => state,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e.context(format!("{} was not changed", dst.display())));
        }
    };
    if let Err(e) = swap_in(&staging, &dst) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    if let Some(s) = state {
        // the plugin is installed; without this record its unchanged settings are found equal to the defaults the next time
        let _ = s.commit();
    }
    load_dir(&dst, false)
}

/// Puts `staging` in the place of `dst`: `dst` is first renamed aside (which fails, changing nothing, while the game holds a file in it), then
/// `staging` renamed to `dst`, then the old folder deleted (or left as `.<id>.old` if something still holds it; the next install removes it).
fn swap_in(staging: &Path, dst: &Path) -> Result<()> {
    let name = dst.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let aside = dst.with_file_name(format!(".{name}.old"));
    if aside.exists() {
        std::fs::remove_dir_all(&aside).with_context(|| format!("an earlier replaced copy {} is still in use (close the game)", aside.display()))?;
    }
    let had_old = dst.exists();
    if had_old {
        std::fs::rename(dst, &aside).with_context(|| format!("cannot replace {}: a file in it is in use (close the game first); nothing was changed", dst.display()))?;
    }
    if let Err(e) = std::fs::rename(staging, dst) {
        if had_old {
            let _ = std::fs::rename(&aside, dst);
        }
        return Err(anyhow::Error::from(e).context(format!("cannot put the new version in {}; the installed one was kept", dst.display())));
    }
    if had_old {
        let _ = std::fs::remove_dir_all(&aside);
    }
    Ok(())
}

pub fn remove(id: &str) -> Result<()> {
    let _one = configsync::lock();
    let p = find(id)?;
    if p.linked {
        let links: Vec<PathBuf> = read_links().into_iter().filter(|l| *l != p.dir).collect();
        write_links(&links)?;
    } else {
        // renamed aside first, so that a held file makes the removal fail whole instead of half-way
        let name = p.dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let aside = p.dir.with_file_name(format!(".{name}.removed"));
        let _ = std::fs::remove_dir_all(&aside);
        std::fs::rename(&p.dir, &aside).with_context(|| format!("cannot remove {}: a file in it is in use (close the game first); nothing was changed", p.dir.display()))?;
        let _ = std::fs::remove_dir_all(&aside);
    }
    if let Ok(d) = configsync::state_dir() {
        configsync::forget(&d, &p.manifest.id, p.linked);
    }
    Ok(())
}

/// Creates the files the manifest wants in the game folder (an ini the plugin reads, say). Returns what it created.
pub fn seed(plugin: &Plugin, game: &Game) -> Result<Vec<PathBuf>> {
    let mut created = Vec::new();
    for s in &plugin.manifest.seed_files {
        let from = plugin.dir.join(&s.from);
        let to = game.dir.join(&s.to);
        if s.if_missing && to.exists() {
            continue;
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if s.substitute {
            let text = std::fs::read_to_string(&from).with_context(|| format!("cannot read {}", from.display()))?;
            let text = text.replace("{plugin_dir}", &plugin.dir.to_string_lossy()).replace("{game_dir}", &game.dir.to_string_lossy());
            std::fs::write(&to, text)?;
        } else {
            std::fs::copy(&from, &to).with_context(|| format!("cannot copy {}", from.display()))?;
        }
        created.push(to);
    }
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{ "schema": 1, "id": "stellaris-live2d", "name": "Live2D portraits", "version": "0.1.0", "dll": "stellaris_live2d.dll",
        "game": { "exe_timestamps": ["0x6AB5181D"] }, "load": { "wait": "window", "delay_ms": 3000 },
        "seed_files": [ { "from": "stellaris_live2d.default.ini", "to": "stellaris_live2d.ini", "substitute": true } ] }"#;

    #[test]
    fn parses_a_manifest() {
        let m = parse_manifest(GOOD).unwrap();
        assert_eq!(m.id, "stellaris-live2d");
        assert_eq!(m.load.delay_ms, 3000);
        assert!(m.seed_files[0].if_missing, "if_missing defaults to true");
        assert_eq!(parse_manifest(r#"{"id":"x","name":"x","dll":"x.dll"}"#).unwrap().load.wait, "window");
        assert!(!m.load.is_premain());
        assert!(parse_manifest(r#"{"id":"x","name":"x","dll":"x.dll","load":{"wait":"premain"}}"#).unwrap().load.is_premain());
    }

    #[test]
    fn lists_settings_files_and_their_defaults() {
        let dir = std::env::temp_dir().join(format!("stl-test-plugin-config-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("defaults")).unwrap();
        std::fs::write(dir.join("defaults/p.ini"), "path={plugin_dir}\n").unwrap();
        std::fs::write(dir.join("p.dll"), b"x").unwrap();
        let m = parse_manifest(r#"{"schema":2,"id":"p","name":"P","dll":"p.dll","config":[{"file":"p.ini","default":"defaults/p.ini","substitute":true}]}"#).unwrap();
        let p = Plugin { manifest: m, dir: dir.clone(), linked: false };
        std::fs::create_dir_all(dir.join("config/backup")).unwrap();
        std::fs::write(dir.join("config/backup/p.20260101-000000.ini"), "old").unwrap();
        std::fs::write(dir.join("config/p.ini"), "mine").unwrap();
        std::fs::write(dir.join("config/extra.json"), "{}").unwrap();
        assert_eq!(p.config_files(), vec![dir.join("config/p.ini"), dir.join("config/extra.json")]);
        assert_eq!(p.config_default(&dir.join("config/p.ini")), Some(dir.join("defaults/p.ini")));
        assert!(parse_manifest(r#"{"id":"p","name":"P","dll":"p.dll","config":[{"file":"../x.ini"}]}"#).is_err());
        assert!(parse_manifest(r#"{"id":"p","name":"P","dll":"p.dll","config":[{"file":"sub/x.ini"}]}"#).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_held_file_leaves_the_installed_folder_untouched() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("stl-test-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dst = root.join("p");
        let staging = root.join(".p.new");
        std::fs::create_dir_all(dst.join("config")).unwrap();
        std::fs::write(dst.join("p.dll"), b"old").unwrap();
        std::fs::write(dst.join("config/p.ini"), b"mine").unwrap();
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("p.dll"), b"new").unwrap();
        {
            // held the way a loaded DLL is: no sharing of delete
            let _held = std::fs::OpenOptions::new().read(true).share_mode(1).open(dst.join("p.dll")).unwrap();
            assert!(swap_in(&staging, &dst).is_err());
            assert_eq!(std::fs::read(dst.join("p.dll")).unwrap(), b"old");
            assert_eq!(std::fs::read(dst.join("config/p.ini")).unwrap(), b"mine");
        }
        swap_in(&staging, &dst).unwrap();
        assert_eq!(std::fs::read(dst.join("p.dll")).unwrap(), b"new");
        assert!(!staging.exists() && !root.join(".p.old").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn refuses_unsafe_manifests() {
        assert!(parse_manifest(r#"{"id":"../evil","name":"x","dll":"x.dll"}"#).is_err());
        assert!(parse_manifest(r#"{"id":"x","name":"x","dll":"..\\x.dll"}"#).is_err());
        assert!(parse_manifest(r#"{"id":"x","name":"x","dll":"C:\\x.dll"}"#).is_err());
        assert!(parse_manifest(r#"{"id":"x","name":"x","dll":"x.dll","seed_files":[{"from":"a","to":"..\\b"}]}"#).is_err());
        assert!(parse_manifest("not json").is_err());
    }

    #[test]
    fn compat_checks_the_build() {
        let game = crate::game::Game {
            dir: PathBuf::new(),
            exe: PathBuf::new(),
            exe_args: vec![],
            settings: Default::default(),
            data_dir: PathBuf::new(),
            mod_dir: PathBuf::new(),
            exe_timestamp: 0x6AB5181D,
        };
        let dir = std::env::temp_dir().join(format!("stl-test-plugin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("p.dll"), b"MZ").unwrap();
        let mut p = Plugin { manifest: parse_manifest(r#"{"id":"p","name":"p","dll":"p.dll","game":{"exe_timestamps":["0x6AB5181D"]}}"#).unwrap(), dir: dir.clone(), linked: false };
        assert_eq!(p.compat(&game), Compat::Ok);
        p.manifest.game.exe_timestamps = vec!["0x11111111".into()];
        assert!(matches!(p.compat(&game), Compat::Mismatch { .. }));
        p.manifest.game.exe_timestamps.clear();
        assert_eq!(p.compat(&game), Compat::Unchecked);
        p.manifest.dll = "gone.dll".into();
        assert!(matches!(p.compat(&game), Compat::MissingDll(_)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
