//! Keeping a plugin's settings files (`config\`) in step with the defaults the plugin ships (`defaults\`):
//!
//! - a missing file is made from its default;
//! - a file whose manifest entry has a higher `revision` than the one it was last replaced for is **replaced** by the default, once, after a
//!   copy went to `config\backup\` (never in a linked folder);
//! - an ini file gets the keys the default has and it lacks, each with the comment above it, and a value the user never changed (still what
//!   the default said at the last sync) follows a default that changed. Every other byte stays.
//!
//! What was synced last is remembered in the launcher's own folder, one file a plugin: `plugin-config\<id>.json`. Files are written beside
//! the target and renamed over it; a file that cannot be written stays as it was and is reported, and nothing here keeps the game from
//! starting.

use crate::plugins::{ConfigFile, Plugin};
use crate::textenc::{self, Encoding};
use crate::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// Where replaced settings files are kept, inside `config\`.
pub const BACKUP_DIR: &str = "backup";

/// One at a time: an update on its own thread and the settings window work on the same files.
static LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Who is told what changed. Each is told once, also of what an update did earlier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Teller {
    Settings,
    Launch,
}

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Created,
    /// replaced by the default; the old file is `config\backup\<this>`
    Replaced(String),
    /// keys added, unchanged values that followed a new default
    Merged(usize, usize),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub file: PathBuf,
    pub what: What,
}

impl Change {
    /// In a language: the launcher's code (`zh-Hans`, …) or the game's (`l_simp_chinese`, …); English for any other.
    pub fn text(&self, code: &str) -> String {
        // created, replaced, merged, failed
        let w: [&str; 4] = match code {
            "zh-Hans" | "l_simp_chinese" => ["已生成设置文件", "设置已换成最新默认，旧设置备份在 {0}，改过的选项请重新设置。", "新增 {0} 项，{1} 项跟进了新默认。", "设置没有更新，保留原样：{0}"],
            "zh-Hant" | "l_traditional_chinese" => ["已產生設定檔", "設定已換成最新預設值，舊設定備份在 {0}，改過的選項請重新設定。", "新增 {0} 項，{1} 項跟進了新預設值。", "設定沒有更新，保留原樣：{0}"],
            "ja" | "l_japanese" => ["設定ファイルを作成しました", "設定を最新の既定値に置き換えました。以前の設定は {0} にあります。変更していた項目は設定し直してください。", "{0} 項目を追加し、{1} 項目を新しい既定値に合わせました。", "設定は更新されず、元のままです：{0}"],
            "ko" | "l_korean" => ["설정 파일을 만들었습니다", "설정을 최신 기본값으로 바꿨습니다. 이전 설정은 {0}에 있습니다. 바꿨던 항목은 다시 설정하세요.", "항목 {0}개를 추가하고 {1}개를 새 기본값에 맞췄습니다.", "설정을 업데이트하지 못해 그대로 두었습니다: {0}"],
            "de" | "l_german" => ["Einstellungsdatei erstellt", "Die Einstellungen wurden durch die neuesten Standardwerte ersetzt; die alten liegen in {0}. Geänderte Optionen bitte neu setzen.", "{0} Option(en) hinzugefügt, {1} an neue Standardwerte angepasst.", "Einstellungen nicht aktualisiert, sie bleiben unverändert: {0}"],
            "fr" | "l_french" => ["Fichier de réglages créé", "Les réglages ont été remplacés par les dernières valeurs par défaut ; les anciens sont dans {0}. Refaites vos modifications.", "{0} option(s) ajoutée(s), {1} alignée(s) sur les nouvelles valeurs par défaut.", "Réglages non mis à jour, laissés tels quels : {0}"],
            "es" | "l_spanish" => ["Archivo de ajustes creado", "Los ajustes se han sustituido por los últimos valores predeterminados; los anteriores están en {0}. Vuelve a poner lo que habías cambiado.", "{0} opción(es) añadida(s), {1} actualizada(s) al nuevo valor predeterminado.", "Los ajustes no se han actualizado y siguen como estaban: {0}"],
            "ru" | "l_russian" => ["Файл настроек создан", "Настройки заменены новейшими значениями по умолчанию; прежние сохранены в {0}. Задайте изменённые параметры заново.", "Добавлено параметров: {0}, обновлено до новых значений по умолчанию: {1}.", "Настройки не обновлены и остались прежними: {0}"],
            _ => ["settings file created", "The settings were replaced by the latest defaults; the old ones are in {0}. Set the options you had changed again.", "{0} option(s) added, {1} followed a new default.", "The settings were not updated and stay as they were: {0}"],
        };
        match &self.what {
            What::Created => w[0].to_string(),
            What::Replaced(b) => w[1].replace("{0}", &format!("config\\{BACKUP_DIR}\\{b}")),
            What::Merged(a, f) => w[2].replace("{0}", &a.to_string()).replace("{1}", &f.to_string()),
            What::Failed(e) => w[3].replace("{0}", e),
        }
    }
}

/// What was done to a file and not yet told to everyone.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct News {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    backup: Option<String>,
    #[serde(default)]
    added: usize,
    #[serde(default)]
    followed: usize,
    #[serde(default)]
    told_settings: bool,
    #[serde(default)]
    told_launch: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct Entry {
    /// the manifest's `revision` this file was last replaced (or made) for
    #[serde(default)]
    revision: u32,
    /// the default at the last sync, before `{plugin_dir}` and `{config_dir}` were filled in
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    news: Option<News>,
}

/// What the launcher remembers of one plugin's settings files, by lower-case file name.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
struct State {
    #[serde(default)]
    files: BTreeMap<String, Entry>,
}

pub(crate) fn state_dir() -> Result<PathBuf> {
    Ok(crate::paths::app_data_dir()?.join("plugin-config"))
}

/// A linked folder is remembered apart from an installed copy of the same plugin (`@` cannot be in an id).
fn state_path(dir: &Path, id: &str, linked: bool) -> PathBuf {
    dir.join(format!("{id}{}.json", if linked { "@link" } else { "" }))
}

/// Forgets an installed (or linked) plugin's settings files: they went with its folder.
pub(crate) fn forget(state_dir: &Path, id: &str, linked: bool) {
    let _ = std::fs::remove_file(state_path(state_dir, id, linked));
}

fn read_state(path: &Path) -> Result<State> {
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).with_context(|| format!("{} is damaged (delete it to start over)", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// A state written beside its place, not yet in it. Dropped without `commit`, it is gone and the old state stands.
pub(crate) struct Staged {
    tmp: PathBuf,
    path: PathBuf,
}

impl Staged {
    fn write(path: &Path, s: &State) -> Result<Staged> {
        let tmp = path.with_extension("json.tmp");
        std::fs::create_dir_all(path.parent().context("no folder")?)?;
        std::fs::write(&tmp, serde_json::to_vec_pretty(s)?).with_context(|| format!("cannot write {}", tmp.display()))?;
        Ok(Staged { tmp, path: path.to_path_buf() })
    }

    pub(crate) fn commit(self) -> Result<()> {
        std::fs::rename(&self.tmp, &self.path).with_context(|| format!("cannot write {}", self.path.display()))
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        // after `commit` there is nothing left to remove
        let _ = std::fs::remove_file(&self.tmp);
    }
}

fn local_stamp() -> String {
    let t = unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Copies `file` into `config\backup\` under a name with the date and time that is not taken. Returns that name.
fn back_up(file: &Path, bytes: &[u8]) -> Result<String> {
    use std::io::Write;
    let dir = file.parent().context("no folder")?.join(BACKUP_DIR);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot make {}", dir.display()))?;
    let part = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let (stem, ext) = (part(file.file_stem()), part(file.extension()));
    let stamp = local_stamp();
    for n in 1..1000 {
        let again = if n == 1 { String::new() } else { format!("-{n}") };
        let name = format!("{stem}.{stamp}{again}{}{ext}", if ext.is_empty() { "" } else { "." });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&name)) {
            Ok(mut f) => {
                if let Err(e) = f.write_all(bytes).and_then(|_| f.sync_all()) {
                    drop(f);
                    let _ = std::fs::remove_file(dir.join(&name));
                    return Err(e).with_context(|| format!("cannot write the backup {name}"));
                }
                return Ok(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e).with_context(|| format!("cannot write the backup {name}")),
        }
    }
    bail!("no free name for a backup in {}", dir.display())
}

/// Writes `bytes` in the place of `file`: beside it first, then renamed over it.
fn put(file: &Path, bytes: &[u8]) -> Result<()> {
    if std::fs::metadata(file).is_ok_and(|m| m.permissions().readonly()) {
        bail!("{} is read-only", file.display());
    }
    let tmp = file.with_file_name(format!(".{}.stl-tmp", file.file_name().unwrap_or_default().to_string_lossy()));
    let done = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, file));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done.with_context(|| format!("cannot write {}", file.display()))
}

/// The text with `{plugin_dir}` and `{config_dir}` filled in for a plugin in `dir`.
fn fill(text: &str, dir: &Path) -> String {
    text.replace("{plugin_dir}", &dir.to_string_lossy()).replace("{config_dir}", &dir.join(crate::plugins::CONFIG_DIR).to_string_lossy())
}

/// A default as shipped, and as it goes into `config\`.
struct Shipped {
    raw: String,
    bytes: Vec<u8>,
}

fn read_default(plugin: &Plugin, c: &ConfigFile, default: &str, final_dir: &Path) -> Result<Shipped> {
    let from = plugin.dir.join(default);
    let bytes = std::fs::read(&from).with_context(|| format!("cannot read {}", from.display()))?;
    let (raw, enc) = textenc::decode_raw(&bytes);
    let bytes = if c.substitute { textenc::encode_raw(&fill(&raw, final_dir), enc)? } else { bytes };
    Ok(Shipped { raw, bytes })
}

/// How the files of an install are looked at; `None` for a plugin in its place.
pub(crate) struct Installing<'a> {
    /// where the prepared folder will be
    pub final_dir: &'a Path,
    /// the plugin it replaces, still in its place
    pub old: Option<&'a Plugin>,
}

/// Brings the settings files of `plugin` (its folder, or the folder an install is preparing) up to date. The new state is written beside the
/// old one: the caller commits it once the files are in their place. An `Err` is a file that is missing and could not be made.
pub(crate) fn sync(plugin: &Plugin, state_dir: &Path, installing: Option<&Installing>) -> Result<(Vec<Change>, Option<Staged>)> {
    let final_dir = installing.map_or(plugin.dir.as_path(), |i| i.final_dir);
    let path = state_path(state_dir, &plugin.manifest.id, plugin.linked);
    let mut changes = Vec::new();
    let mut missing: Option<anyhow::Error> = None;
    // without a readable, writable record only missing files are made: a replacement that is not remembered would be done again
    let (mut state, usable) = match read_state(&path).and_then(|s| Staged::write(&path, &s).map(|_| s)) {
        Ok(s) => (s, true),
        Err(e) => {
            changes.push(Change { file: path.clone(), what: What::Failed(format!("{e:#}")) });
            (State::default(), false)
        }
    };
    let before = state.clone();
    for c in &plugin.manifest.config {
        let Some(default) = &c.default else { continue };
        let file = plugin.config_dir().join(&c.file);
        let shown = final_dir.join(crate::plugins::CONFIG_DIR).join(&c.file);
        let key = c.file.to_lowercase();
        let fresh = match installing {
            // a file the package itself brings is no user's
            Some(i) => !i.final_dir.join(crate::plugins::CONFIG_DIR).join(&c.file).exists(),
            None => !file.exists(),
        };
        let d = match read_default(plugin, c, default, final_dir) {
            Ok(d) => d,
            Err(e) => {
                changes.push(Change { file: shown, what: What::Failed(format!("{e:#}")) });
                if !file.exists() {
                    missing = missing.or(Some(e));
                }
                continue;
            }
        };
        if fresh {
            if !file.exists() {
                if let Err(e) = std::fs::create_dir_all(plugin.config_dir()).map_err(Into::into).and_then(|_| put(&file, &d.bytes)) {
                    changes.push(Change { file: shown, what: What::Failed(format!("{e:#}")) });
                    missing = missing.or(Some(e));
                    continue;
                }
                changes.push(Change { file: shown, what: What::Created });
            }
            state.files.insert(key, Entry { revision: c.revision, default: Some(d.raw), news: None });
            continue;
        }
        if !usable {
            continue;
        }
        let entry = state.files.entry(key).or_default();
        let done = (|| -> Result<What> {
            let have = std::fs::read(&file).with_context(|| format!("cannot read {}", file.display()))?;
            if !plugin.linked && c.revision > entry.revision {
                if have == d.bytes {
                    return Ok(What::Merged(0, 0));
                }
                if std::fs::metadata(&file)?.permissions().readonly() {
                    bail!("{} is read-only", file.display());
                }
                let name = back_up(&file, &have)?;
                if let Err(e) = put(&file, &d.bytes) {
                    let _ = std::fs::remove_file(plugin.config_dir().join(BACKUP_DIR).join(name));
                    return Err(e);
                }
                return Ok(What::Replaced(name));
            }
            if !is_ini(&c.file) {
                return Ok(What::Merged(0, 0));
            }
            // the default at the last sync; without a record, that of the version being replaced
            let base = entry.default.clone().or_else(|| installing.and_then(|i| i.old).and_then(|old| shipped_default(old, &c.file)));
            // up to 0.1.19 an install filled in the folder it was preparing instead of the plugin's own; such a value was not the user's
            let bases: Vec<String> = match &base {
                Some(b) if c.substitute => {
                    let staging = final_dir.with_file_name(format!(".{}.new", plugin.manifest.id));
                    vec![fill(b, final_dir), fill(b, &staging)]
                }
                Some(b) => vec![b.clone()],
                None => vec![],
            };
            let (now, _) = textenc::decode_raw(&d.bytes);
            let (text, enc) = textenc::decode_raw(&have);
            if textenc::encode_raw(&text, enc).ok().as_deref() != Some(&have) {
                bail!("{} is not text in one encoding", file.display());
            }
            let m = merge(&text, &now, &bases, enc);
            if m.added + m.followed > 0 {
                put(&file, &textenc::encode_raw(&m.text, enc)?)?;
            }
            Ok(What::Merged(m.added, m.followed))
        })();
        match done {
            Err(e) => changes.push(Change { file: shown, what: What::Failed(format!("{e:#}")) }),
            Ok(what) => {
                if !plugin.linked {
                    entry.revision = entry.revision.max(c.revision);
                }
                entry.default = Some(d.raw);
                match what {
                    What::Replaced(b) => entry.news = Some(News { backup: Some(b), ..Default::default() }),
                    What::Merged(a, f) if a + f > 0 => {
                        let old = entry.news.take().unwrap_or_default();
                        // what everyone was told already is not told again
                        let old = if old.told_settings && old.told_launch { News::default() } else { old };
                        entry.news = Some(News { backup: old.backup, added: old.added + a, followed: old.followed + f, ..Default::default() });
                    }
                    _ => {}
                }
            }
        }
    }
    let staged = if usable && state != before { Some(Staged::write(&path, &state)?) } else { None };
    match missing {
        Some(e) if installing.is_some() => Err(e),
        _ => Ok((changes, staged)),
    }
}

/// `sync` for a plugin in its place, with what `who` was not told yet (an update may have done it).
pub(crate) fn sync_in_place(plugin: &Plugin, state_dir: &Path, who: Teller) -> Vec<Change> {
    let path = state_path(state_dir, &plugin.manifest.id, plugin.linked);
    let failed = |e: anyhow::Error| Change { file: path.clone(), what: What::Failed(format!("{e:#}")) };
    let mut changes = match sync(plugin, state_dir, None) {
        Ok((c, None)) => c,
        Ok((mut c, Some(s))) => {
            if let Err(e) = s.commit() {
                c.push(failed(e));
            }
            c
        }
        Err(e) => return vec![failed(e)],
    };
    let Ok(mut state) = read_state(&path) else { return changes };
    let mut told = false;
    for c in &plugin.manifest.config {
        let Some(n) = state.files.get_mut(&c.file.to_lowercase()).and_then(|e| e.news.as_mut()) else { continue };
        let seen = match who {
            Teller::Settings => &mut n.told_settings,
            Teller::Launch => &mut n.told_launch,
        };
        if std::mem::replace(seen, true) {
            continue;
        }
        told = true;
        let file = plugin.config_dir().join(&c.file);
        if let Some(b) = &n.backup {
            changes.push(Change { file: file.clone(), what: What::Replaced(b.clone()) });
        }
        if n.added + n.followed > 0 {
            changes.push(Change { file, what: What::Merged(n.added, n.followed) });
        }
    }
    if told {
        for e in state.files.values_mut() {
            if e.news.as_ref().is_some_and(|n| n.told_settings && n.told_launch) {
                e.news = None;
            }
        }
        if let Err(e) = Staged::write(&path, &state).and_then(Staged::commit) {
            changes.push(failed(e));
        }
    }
    changes
}

/// The default an installed plugin ships for a settings file.
fn shipped_default(p: &Plugin, file: &str) -> Option<String> {
    let c = p.manifest.config.iter().find(|c| c.file.eq_ignore_ascii_case(file))?;
    let bytes = std::fs::read(p.dir.join(c.default.as_ref()?)).ok()?;
    Some(textenc::decode_raw(&bytes).0)
}

fn is_ini(name: &str) -> bool {
    let n = name.to_lowercase();
    [".ini", ".cfg", ".conf"].iter().any(|e| n.ends_with(e))
}

/// A line of an ini file, by what it is.
enum Line<'a> {
    Section(String),
    /// the key (lower case) and its value
    Key(String, &'a str),
    /// a comment, an empty line, or something else
    Other,
}

fn line_kind(line: &str) -> Line<'_> {
    let t = line.trim();
    if t.is_empty() || t.starts_with(';') || t.starts_with('#') || t.starts_with("//") {
        return Line::Other;
    }
    if let Some(r) = t.strip_prefix('[') {
        return r.split_once(']').map_or(Line::Other, |(n, _)| Line::Section(n.trim().to_lowercase()));
    }
    match t.split_once('=') {
        Some((k, v)) if !k.trim().is_empty() => Line::Key(k.trim().to_lowercase(), v.trim()),
        _ => Line::Other,
    }
}

/// One section of a default: the lines from the previous key to its header, then its keys, each with the lines above it.
struct Section<'a> {
    name: String,
    head: Vec<&'a str>,
    keys: Vec<(String, Vec<&'a str>)>,
}

fn sections(text: &str) -> Vec<Section<'_>> {
    let mut out = vec![Section { name: String::new(), head: vec![], keys: vec![] }];
    let mut block = Vec::new();
    for line in text.lines() {
        block.push(line);
        match line_kind(line) {
            Line::Section(name) => out.push(Section { name, head: std::mem::take(&mut block), keys: vec![] }),
            Line::Key(k, _) => out.last_mut().unwrap().keys.push((k, std::mem::take(&mut block))),
            Line::Other => {}
        }
    }
    out
}

/// The values of a file by section and key; `None` for a key that is there more than once.
fn values(text: &str) -> HashMap<(String, String), Option<String>> {
    let mut out: HashMap<(String, String), Option<String>> = HashMap::new();
    let mut section = String::new();
    for line in text.lines() {
        match line_kind(line) {
            Line::Section(n) => section = n,
            Line::Key(k, v) => {
                out.entry((section.clone(), k)).and_modify(|x| *x = None).or_insert_with(|| Some(v.to_string()));
            }
            Line::Other => {}
        }
    }
    out
}

struct Merged {
    text: String,
    added: usize,
    followed: usize,
}

/// `user` with the keys of `new` it lacks, and with the values it has unchanged from a `base` moved on to those of `new`.
fn merge(user: &str, new: &str, bases: &[String], enc: Encoding) -> Merged {
    let mut lines: Vec<String> = user.split_inclusive('\n').map(String::from).collect();
    let eol = if user.contains("\r\n") || (!user.contains('\n') && new.contains("\r\n")) { "\r\n" } else { "\n" };
    let have = values(user);
    // a key above the first section header stands for that key of whatever section
    let place = |section: &str, key: &str| {
        let at = (section.to_string(), key.to_string());
        let top = (String::new(), key.to_string());
        if !have.contains_key(&at) && have.contains_key(&top) { top } else { at }
    };

    // values that follow the default
    let (new_values, base_values) = (values(new), bases.iter().map(|b| values(b)).collect::<Vec<_>>());
    let mut follow: HashMap<(String, String), &str> = HashMap::new();
    for ((s, k), v) in &new_values {
        let at = place(s, k);
        let (Some(v), Some(Some(mine))) = (v, have.get(&at)) else { continue };
        if mine != v && base_values.iter().any(|b| b.get(&(s.clone(), k.clone())).is_some_and(|b| b.as_ref() == Some(mine))) && fits(v, enc) {
            follow.insert(at, v);
        }
    }
    let mut section = String::new();
    let mut followed = 0;
    for line in &mut lines {
        let set = match line_kind(line) {
            Line::Section(n) => {
                section = n;
                None
            }
            Line::Key(k, _) => follow.get(&(section.clone(), k)).copied(),
            Line::Other => None,
        };
        if let Some(v) = set {
            let (key, rest) = line.split_once('=').unwrap_or((line, ""));
            let start = rest.len() - rest.trim_start().len();
            // an empty value: its line end is all there is, and stays behind the new value
            let (lead, tail) = if rest.trim().is_empty() {
                let t = rest.trim_end_matches(['\r', '\n']).len();
                (&rest[..t], &rest[t..])
            } else {
                (&rest[..start], &rest[rest.trim_end().len()..])
            };
            *line = format!("{key}={lead}{v}{tail}");
            followed += 1;
        }
    }

    // keys the file lacks
    let mut added = 0;
    for s in sections(new) {
        let lacking: HashSet<&String> = s.keys.iter().map(|(k, _)| k).filter(|k| !have.contains_key(&place(&s.name, k))).collect();
        if lacking.is_empty() {
            continue;
        }
        let there = s.name.is_empty() || lines.iter().any(|l| matches!(line_kind(l), Line::Section(n) if n == s.name));
        if !there {
            // the whole section, at the end
            let mut block: Vec<&str> = s.head.clone();
            for (_, b) in s.keys.iter().filter(|(k, _)| lacking.contains(k)) {
                if b.last().is_some_and(|l| fits(l, enc)) {
                    block.extend(b);
                    added += 1;
                }
            }
            let at = lines.len();
            insert(&mut lines, at, &block, eol, enc);
            continue;
        }
        // after the key before it, or else after the section's header
        let mut after: Option<String> = None;
        for (k, block) in &s.keys {
            if lacking.contains(k) && block.last().is_some_and(|l| fits(l, enc)) {
                let mut at = position(&lines, &s.name, after.as_deref());
                // its comment may be there already, its line deleted
                let mut block = block.as_slice();
                let above = &block[..block.len() - 1];
                if !above.is_empty() && lines.len() >= at + above.len() && above.iter().zip(&lines[at..]).all(|(a, b)| a.trim() == b.trim()) {
                    at += above.len();
                    block = &block[block.len() - 1..];
                }
                insert(&mut lines, at, block, eol, enc);
                added += 1;
            }
            after = Some(k.clone());
        }
    }
    Merged { text: lines.concat(), added, followed }
}

/// The line after the last `key` of a section, or after the section's (first) header.
fn position(lines: &[String], section: &str, key: Option<&str>) -> usize {
    let mut now = String::new();
    let mut header = section.is_empty().then_some(0);
    let mut last = None;
    for (i, l) in lines.iter().enumerate() {
        match line_kind(l) {
            Line::Section(n) => {
                if n == section && header.is_none() {
                    header = Some(i + 1);
                }
                now = n;
            }
            Line::Key(k, _) if now == section && Some(k.as_str()) == key => last = Some(i + 1),
            _ => {}
        }
    }
    last.or(header).unwrap_or(lines.len())
}

/// Puts `block` at line `at`; a comment the file's encoding cannot hold is left out.
fn insert(lines: &mut Vec<String>, at: usize, block: &[&str], eol: &str, enc: Encoding) {
    if at > 0 && !lines[at - 1].ends_with('\n') {
        lines[at - 1].push_str(eol);
    }
    let new: Vec<String> = block.iter().filter(|l| fits(l, enc)).map(|l| format!("{}{eol}", l.trim_end_matches('\r'))).collect();
    lines.splice(at..at, new);
}

fn fits(s: &str, enc: Encoding) -> bool {
    enc != Encoding::Ansi || textenc::encode_raw(s, enc).is_ok_and(|b| textenc::ansi_to_string(&b).as_deref() == Some(s))
}

#[cfg(test)]
#[path = "configsync_tests.rs"]
mod tests;
