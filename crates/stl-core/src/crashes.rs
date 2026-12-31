//! Crash reports: after the game has crashed, what it left is read here, on this computer, and the user may send a report of it.
//!
//! The game writes a folder a crash, `crashes\stellaris_<date>_<time>` beside its saves, with a minidump, its error log and a summary.
//! `take_new` finds one nobody has been asked about yet, `read` says which module it crashed in (the game, a DLL plugin, a driver), and
//! `report` puts together what would be sent. Nothing is sent without the user's click (`send`), and what would be sent can be looked at
//! first (`Report::write_to`).
//!
//! A report holds no save game. The dump in it is a cut-down copy (`minidump::Dump::slim`: threads, stacks and modules, without the
//! environment and the rest of the memory), and the names of the Windows user and the computer are blanked in every file, as are the
//! values of environment variables that look like secrets.

use crate::bucket::{self, Handed};
use crate::minidump::{Dump, Place};
use crate::{dlcload, mods, paths, plugins, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The site's endpoint for crash reports.
pub const ENDPOINT: &str = "/crashes";
/// How much of the end of `error.log` goes along.
const LOG_TAIL: u64 = 256 * 1024;
/// How much of the other text files: the game's `exception.txt`, `meta.yml`, …, and a plugin's settings and logs.
const MAX_TEXT: u64 = 64 * 1024;
/// A dump larger than this is not read (the game's are 30 to 90 MB).
const MAX_DUMP: u64 = 1024 * 1024 * 1024;
/// The largest report sent.
const MAX_REPORT: usize = 32 * 1024 * 1024;
/// The game may still be writing a folder changed this recently.
const SETTLED: Duration = Duration::from_secs(3);
/// How many places of the stack are looked at for a plugin, and listed in the report.
const STACK: usize = 40;

// ---------------------------------------------------------------------------------------------------------------------------------
// which crashes are new
// ---------------------------------------------------------------------------------------------------------------------------------

/// What became of the crash folders seen so far (`crashes.json`), by name: `old` (there before the launcher looked for the first time),
/// `passed` (a newer one was shown instead, or asking is off), `asked`, `declined`, `sent`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Ledger {
    #[serde(default)]
    folders: BTreeMap<String, String>,
}

fn ledger_path() -> Result<PathBuf> {
    Ok(paths::app_data_dir()?.join("crashes.json"))
}

fn save_ledger(path: &Path, l: &Ledger) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(l)?)?;
    std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))
}

/// The crash folders, oldest first.
pub fn folders(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(data_dir.join("crashes")) else { return vec![] };
    let mut v: Vec<PathBuf> = rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).filter(|p| when(&name_of(p)).is_some()).collect();
    v.sort();
    v
}

fn name_of(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
}

/// `stellaris_20261228_204705` → `2026-12-28 20:47:05`
pub fn when(folder: &str) -> Option<String> {
    let mut parts = folder.rsplitn(3, '_');
    let (time, date) = (parts.next()?, parts.next()?);
    parts.next()?;
    if date.len() != 8 || time.len() != 6 || !date.bytes().chain(time.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(format!("{}-{}-{} {}:{}:{}", &date[..4], &date[4..6], &date[6..], &time[..2], &time[2..4], &time[4..]))
}

/// What looking for a new crash found.
#[derive(Debug, PartialEq)]
pub enum New {
    None,
    /// there is one, still being written: look again in a moment
    Writing,
    Crash(PathBuf),
}

fn settled(dir: &Path, now: SystemTime) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let newest = rd.flatten().filter_map(|e| e.metadata().ok()?.modified().ok()).max();
    // an empty folder: about to be filled
    newest.is_some_and(|t| now.duration_since(t).unwrap_or_default() >= SETTLED)
}

/// The newest crash the user has not been asked about, noted as asked. The first time ever, what is there already counts as old. With
/// `ask` false every new one is passed over, so that switching the question on later does not bring up old ones.
pub fn take_new(data_dir: &Path, ask: bool) -> Result<New> {
    take_new_in(&ledger_path()?, data_dir, ask, SystemTime::now())
}

fn take_new_in(ledger: &Path, data_dir: &Path, ask: bool, now: SystemTime) -> Result<New> {
    let text = std::fs::read_to_string(ledger).ok();
    let first = text.is_none();
    let mut l: Ledger = text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let all = folders(data_dir);
    if first {
        l.folders = all.iter().map(|p| (name_of(p), "old".to_string())).collect();
        save_ledger(ledger, &l)?;
        return Ok(New::None);
    }
    let new: Vec<&PathBuf> = all.iter().filter(|p| !l.folders.contains_key(&name_of(p))).collect();
    let Some(newest) = new.last() else { return Ok(New::None) };
    if ask && !settled(newest, now) {
        return Ok(New::Writing);
    }
    for p in &new {
        l.folders.insert(name_of(p), "passed".to_string());
    }
    if ask {
        l.folders.insert(name_of(newest), "asked".to_string());
    }
    // folders the user has deleted since are forgotten
    let there: std::collections::HashSet<String> = all.iter().map(|p| name_of(p)).collect();
    l.folders.retain(|k, _| there.contains(k));
    save_ledger(ledger, &l)?;
    Ok(if ask { New::Crash(newest.to_path_buf()) } else { New::None })
}

/// Notes what the user did about a crash (`declined`, `sent`).
pub fn note(folder: &Path, outcome: &str) -> Result<()> {
    let path = ledger_path()?;
    let mut l: Ledger = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    l.folders.insert(name_of(folder), outcome.to_string());
    save_ledger(&path, &l)
}

// ---------------------------------------------------------------------------------------------------------------------------------
// what happened
// ---------------------------------------------------------------------------------------------------------------------------------

/// A DLL plugin of the launcher, as it was at the crash.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PluginSeen {
    pub id: String,
    pub name: String,
    pub version: String,
    /// its DLL was in the game's process
    pub loaded: bool,
}

/// A mod of the load order, with what is needed to get the same one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModSeen {
    /// `mod/ugc_727000451.mod`; empty when it is not known
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub supported_version: Option<String>,
    /// its number on the Workshop; None for a mod that is only on this computer
    pub workshop: Option<String>,
}

/// Where the crash was, as far as the dump tells.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// in a plugin's own code (its name)
    InPlugin(String),
    /// in this module, with a plugin's code further up the stack (module, plugin's name): it may or may not have a part in it
    NearPlugin(String, String),
    /// in the game's code, no plugin on the stack
    InGame,
    /// in another DLL: a driver, an overlay, Windows
    InModule(String),
    /// the dump is missing, unreadable, or its address is in no module
    Unknown,
}

pub struct Crash {
    pub folder: PathBuf,
    /// `2026-12-28 20:47:05`
    pub when: String,
    pub game_version: String,
    /// the mods the game had loaded, by name, as it wrote them itself (not in their order)
    pub mods: Vec<String>,
    /// the same, looked up by name among the mods here now; one that is gone has only its name
    pub mods_seen: Vec<ModSeen>,
    /// the load order (`dlc_load.json`), read now: `same_mods` tells whether it is still the one of the crash
    pub load_order: Vec<ModSeen>,
    pub same_mods: bool,
    pub disabled_dlcs: Vec<String>,
    pub plugins: Vec<PluginSeen>,
    /// the settings and logs of the plugins that were loaded
    plugin_files: Vec<(String, Vec<u8>)>,
    pub verdict: Verdict,
    /// the exception's code; 0 without a dump
    pub code: u32,
    /// where it happened
    pub place: Option<Place>,
    pub stack: Vec<Place>,
    /// the link timestamp of the `stellaris.exe` that crashed
    pub exe_timestamp: Option<u32>,
    /// the cut-down dump, not yet blanked
    dump: Option<Vec<u8>>,
}

/// The common exception codes by name.
pub fn code_name(code: u32) -> &'static str {
    match code {
        0xC0000005 => "access violation",
        0xC00000FD => "stack overflow",
        0xC0000409 => "stack buffer overrun / fail fast",
        0xC0000374 => "heap corruption",
        0xC000001D => "illegal instruction",
        0xC0000094 => "integer division by zero",
        0xC0000006 => "in-page error",
        0xE06D7363 => "C++ exception",
        0x80000003 => "breakpoint",
        0x40000015 => "abort",
        _ => "",
    }
}

/// `AppVersion: 4.6.2 ` and `Mod_3: "A: B"` of `meta.yml`.
fn meta_values(text: &str, wanted: impl Fn(&str) -> bool) -> Vec<String> {
    text.lines().filter_map(|l| l.split_once(':')).filter(|(k, _)| wanted(k.trim())).map(|(_, v)| v.trim().trim_matches('"').to_string()).collect()
}

/// Windows' own DLLs an exception passes through on its way (a C++ exception is always "in" KERNELBASE): who called them counts.
const PASSED_THROUGH: &[&str] = &["kernelbase.dll", "kernel32.dll", "ntdll.dll", "ucrtbase.dll", "vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"];

fn passed_through(p: &Place) -> bool {
    PASSED_THROUGH.iter().any(|n| p.name.eq_ignore_ascii_case(n))
}

impl ModSeen {
    fn of(m: &mods::Mod) -> ModSeen {
        ModSeen { id: m.id.clone(), name: m.name.clone(), version: m.version.clone(), supported_version: m.supported_version.clone(), workshop: m.remote_file_id.clone() }
    }
}

/// The load order, and what it switches off, in the game's data folder.
fn load_order(data_dir: &Path, known: &[mods::Mod]) -> (Vec<ModSeen>, Vec<String>) {
    let Ok((ids, doc)) = dlcload::read(&data_dir.join("dlc_load.json")) else { return (vec![], vec![]) };
    let seen = ids
        .into_iter()
        .map(|id| match known.iter().find(|m| m.id == id) {
            Some(m) => ModSeen::of(m),
            None => ModSeen { name: String::new(), version: None, supported_version: None, workshop: None, id },
        })
        .collect();
    (seen, dlcload::disabled_dlcs_of(&doc))
}

/// A loaded plugin's settings, and the ends of its logs when they are of the session that crashed (a later start writes them anew).
fn plugin_files(p: &plugins::Plugin, crashed: Option<SystemTime>) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut add = |path: &Path, below: &str, max: u64| {
        if let Ok(b) = tail(path, max) {
            out.push((format!("plugins/{}/{below}{}", p.manifest.id, name_of(path)), b));
        }
    };
    let ends = |path: &Path, of: &[&str]| path.extension().is_some_and(|x| of.iter().any(|o| x.eq_ignore_ascii_case(o)));
    for f in p.config_files().iter().filter(|f| ends(f, &["ini", "cfg", "conf", "json", "toml"])).take(8) {
        add(f, "config/", MAX_TEXT);
    }
    let of_then = |path: &Path| {
        let (Some(c), Ok(t)) = (crashed, std::fs::metadata(path).and_then(|m| m.modified())) else { return false };
        t <= c + Duration::from_secs(120) && c.duration_since(t).unwrap_or_default() < Duration::from_secs(24 * 3600)
    };
    let mut logs: Vec<PathBuf> = std::fs::read_dir(p.dir.join("logs")).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| ends(f, &["log"]) && of_then(f)).collect();
    logs.sort();
    for f in logs.iter().take(8) {
        add(f, "logs/", MAX_TEXT);
    }
    out
}

/// `Windows 11 Pro 25H2 (build 26200)`, as far as the registry says.
fn windows_version() -> String {
    let v = |name: &str| paths::registry_string(true, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", name).unwrap_or_default();
    let build = v("CurrentBuildNumber");
    let mut product = v("ProductName");
    // Windows 11 still calls itself 10 there
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
        product = product.replace("Windows 10", "Windows 11");
    }
    format!("{product} {} (build {build})", v("DisplayVersion"))
}

/// Reads a crash folder. `installed` are the launcher's plugins. Slow for a large dump: not for the window's own thread.
pub fn read(folder: &Path, installed: &[plugins::Plugin]) -> Crash {
    let meta = std::fs::read(folder.join("meta.yml")).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let mut c = Crash {
        folder: folder.to_path_buf(),
        when: when(&name_of(folder)).unwrap_or_default(),
        game_version: meta_values(&meta, |k| k == "AppVersion").pop().unwrap_or_default(),
        mods: meta_values(&meta, |k| k.strip_prefix("Mod_").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))),
        mods_seen: vec![],
        load_order: vec![],
        same_mods: false,
        disabled_dlcs: vec![],
        plugin_files: vec![],
        plugins: installed.iter().map(|p| PluginSeen { id: p.manifest.id.clone(), name: p.manifest.name.clone(), version: p.manifest.version.clone(), loaded: false }).collect(),
        verdict: Verdict::Unknown,
        code: 0,
        place: None,
        stack: vec![],
        exe_timestamp: None,
        dump: None,
    };
    if let Some(data) = folder.parent().and_then(|p| p.parent()) {
        let known = mods::scan(data);
        (c.load_order, c.disabled_dlcs) = load_order(data, &known);
        // two mods of one name: the one in the load order
        let find = |n: &String| c.load_order.iter().find(|m| &m.name == n).cloned().or_else(|| known.iter().find(|m| &m.name == n).map(ModSeen::of));
        c.mods_seen = c.mods.iter().map(|n| find(n).unwrap_or_else(|| ModSeen { id: String::new(), name: n.clone(), version: None, supported_version: None, workshop: None })).collect();
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        c.same_mods = sorted(c.mods.clone()) == sorted(c.load_order.iter().map(|m| m.name.clone()).collect());
    }
    let path = folder.join("minidump.dmp");
    if std::fs::metadata(&path).map_or(true, |m| m.len() > MAX_DUMP) {
        return c;
    }
    let Ok(bytes) = std::fs::read(&path) else { return c };
    let Some(d) = Dump::parse(&bytes) else { return c };
    // which plugin a module is, by its file name: a build under development may be loaded from another folder than the installed one
    let is = |name: &str, p: &plugins::Plugin| p.dll_path().file_name().is_some_and(|f| name.eq_ignore_ascii_case(&f.to_string_lossy()));
    let plugin_of = |place: &Place| installed.iter().position(|p| is(&place.name, p));
    for (seen, p) in c.plugins.iter_mut().zip(installed) {
        seen.loaded = d.modules.iter().any(|m| is(m.name(), p));
        if seen.loaded {
            c.plugin_files.extend(plugin_files(p, std::fs::metadata(&path).and_then(|m| m.modified()).ok()));
        }
    }
    let game = d.modules.iter().position(|m| m.name().eq_ignore_ascii_case("stellaris.exe"));
    c.exe_timestamp = game.map(|i| d.modules[i].timestamp);
    c.code = d.code;
    c.place = d.place(d.address);
    c.stack = d.stack(STACK);
    // a call into nowhere (a null or freed function pointer) has no module: the caller, on top of the stack, says more
    let caller = || c.stack.iter().find(|p| !passed_through(p)).cloned();
    let at = match &c.place {
        Some(p) if !passed_through(p) => Some(p.clone()),
        other => caller().or_else(|| other.clone()),
    };
    let near = c.stack.iter().find_map(&plugin_of).map(|i| c.plugins[i].name.clone());
    c.verdict = match at {
        None => Verdict::Unknown,
        Some(p) => match (plugin_of(&p), near) {
            (Some(i), _) => Verdict::InPlugin(c.plugins[i].name.clone()),
            (None, Some(plugin)) => Verdict::NearPlugin(p.name, plugin),
            (None, None) if p.module.is_some() && p.module == game => Verdict::InGame,
            (None, None) => Verdict::InModule(p.name),
        },
    };
    c.dump = d.slim();
    c
}

// ---------------------------------------------------------------------------------------------------------------------------------
// the report
// ---------------------------------------------------------------------------------------------------------------------------------

/// Blanks private strings in place, leaving every length as it was (a dump stays readable).
pub struct Scrubber {
    /// what to blank, as bytes: each string in UTF-8, UTF-16 and the system's code page
    needles: Vec<Vec<u8>>,
}

impl Scrubber {
    /// For this computer: the names of the user, the profile folder and the computer, and what secret-looking variables hold.
    pub fn for_this_computer() -> Scrubber {
        let mut strings: Vec<String> = ["USERNAME", "COMPUTERNAME"].iter().filter_map(|v| std::env::var(v).ok()).collect();
        if let Some(p) = std::env::var_os("USERPROFILE") {
            strings.push(name_of(Path::new(&p)));
        }
        for (k, v) in std::env::vars_os() {
            let k = k.to_string_lossy().to_uppercase();
            let v = v.to_string_lossy().to_string();
            if ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "API_KEY", "APIKEY", "ACCESS_KEY", "PRIVATE_KEY"].iter().any(|w| k.contains(w)) && v.len() >= 8 {
                strings.push(v);
            }
        }
        Scrubber::new(&strings)
    }

    fn new(strings: &[String]) -> Scrubber {
        let mut needles: Vec<Vec<u8>> = Vec::new();
        for s in strings {
            let s = s.trim();
            // so short that it would hit everywhere, in the dump's numbers too: still blanked where it is a folder below `Users`
            let least = if s.is_ascii() { 4 } else { 3 };
            if s.len() < least {
                continue;
            }
            needles.push(s.as_bytes().to_vec());
            let wide: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
            if wide.len() >= 6 {
                needles.push(wide);
            }
            if let Ok(a) = crate::textenc::encode_raw(s, crate::textenc::Encoding::Ansi) {
                if a.len() >= 4 {
                    needles.push(a);
                }
            }
        }
        needles.sort();
        needles.dedup();
        // the longest first: a name that contains another goes whole
        needles.sort_by_key(|n| std::cmp::Reverse(n.len()));
        Scrubber { needles }
    }

    pub fn scrub(&self, b: &mut [u8]) {
        for n in &self.needles {
            // in UTF-16 the blanks are "x\0"; every other encoding "x"
            let wide = n.len() % 2 == 0 && n.iter().skip(1).step_by(2).any(|&c| c == 0);
            // non-ASCII UTF-16 has no zeros: blanking it with 'x' bytes is as good
            let (lo, up) = (n[0].to_ascii_lowercase(), n[0].to_ascii_uppercase());
            let mut i = 0;
            while i + n.len() <= b.len() {
                if (b[i] == lo || b[i] == up) && b[i..i + n.len()].eq_ignore_ascii_case(n) {
                    for (k, c) in b[i..i + n.len()].iter_mut().enumerate() {
                        *c = if wide && k % 2 == 1 { 0 } else { b'x' };
                    }
                    i += n.len();
                } else {
                    i += 1;
                }
            }
        }
        // the folder below `Users`, whoever's it is
        for step in [1usize, 2] {
            for sep in [b'\\', b'/'] {
                scrub_users(b, step, sep);
            }
        }
    }
}

/// `\Users\<name>\` → `\Users\xxxx\`, in one-byte (`step` 1) or UTF-16 (`step` 2) text.
fn scrub_users(b: &mut [u8], step: usize, sep: u8) {
    let is = |b: &[u8], at: usize, c: u8| b.get(at).is_some_and(|x| x.eq_ignore_ascii_case(&c)) && (step == 1 || b.get(at + 1) == Some(&0));
    let word = [sep, b'u', b's', b'e', b'r', b's', sep];
    let mut i = 0;
    while i + word.len() * step <= b.len() {
        if !b[i].eq_ignore_ascii_case(&sep) || !word.iter().enumerate().all(|(k, &c)| is(b, i + k * step, c)) {
            i += 1;
            continue;
        }
        let mut at = i + word.len() * step;
        // JSON and logs may have the separators doubled
        while is(b, at, sep) {
            at += step;
        }
        let from = at;
        while at + step <= b.len() && at - from < 64 * step {
            let c = b[at];
            let end = if step == 1 { c < 0x20 || b"\\/\"<>|:*?".contains(&c) } else { b[at + 1] == 0 && (c < 0x20 || b"\\/\"<>|:*?".contains(&c)) };
            if end {
                break;
            }
            at += step;
        }
        let public = at - from == 6 * step && b"public".iter().enumerate().all(|(k, &c)| is(b, from + k * step, c));
        if !public {
            for k in (from..at).step_by(step) {
                b[k] = b'x';
                if step == 2 {
                    b[k + 1] = 0;
                }
            }
        }
        i = at.max(i + 1);
    }
}

/// What would be sent: the files, by name.
pub struct Report {
    pub files: Vec<(String, Vec<u8>)>,
    about: serde_json::Value,
}

/// The end of a file, from a line's start.
fn tail(path: &Path, max: u64) -> Result<Vec<u8>> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max)))?;
    let mut out = Vec::new();
    f.take(max).read_to_end(&mut out)?;
    if len > max {
        if let Some(i) = out.iter().position(|&b| b == b'\n') {
            out.drain(..=i);
        }
    }
    Ok(out)
}

/// The report of a crash, with what the user wrote about it. Slow for a large dump.
pub fn report(c: &Crash, words: &str, launcher_version: &str, scrubber: &Scrubber) -> Result<Report> {
    let exe = c.exe_timestamp.map(|t| format!("0x{t:08X}"));
    let (verdict, module, plugin) = match &c.verdict {
        Verdict::InPlugin(p) => ("in_plugin", None, Some(p)),
        Verdict::NearPlugin(m, p) => ("near_plugin", Some(m), Some(p)),
        Verdict::InGame => ("in_game", None, None),
        Verdict::InModule(m) => ("in_module", Some(m), None),
        Verdict::Unknown => ("unknown", None, None),
    };
    let summary = json!({
        "schema": 1,
        "launcher_version": launcher_version,
        "crashed_at": c.when,
        "game_version": c.game_version,
        "exe_timestamp": exe,
        "exception": { "code": format!("0x{:08X}", c.code), "name": code_name(c.code), "at": c.place.as_ref().map(|p| p.to_string()) },
        "verdict": { "kind": verdict, "module": module, "plugin": plugin },
        // a scan of the stack, not an unwinding: some entries are left over from earlier calls
        "stack": c.stack.iter().map(|p| p.to_string()).collect::<Vec<_>>(),
        "plugins": c.plugins,
        "mods": c.mods_seen,
        "load_order": c.load_order,
        // false: the mods were changed between the crash and this report, and the load order is not the one that crashed
        "load_order_is_of_the_crash": c.same_mods,
        "disabled_dlcs": c.disabled_dlcs,
        "windows": windows_version(),
        "note": words.trim(),
    });
    let mut files = vec![("report.json".to_string(), serde_json::to_vec_pretty(&summary)?)];
    for name in ["exception.txt", "meta.yml", "settings.txt", "system.log"] {
        // a stack overflow makes a trace of megabytes
        let mut b = Vec::new();
        if std::fs::File::open(c.folder.join(name)).and_then(|f| f.take(MAX_TEXT).read_to_end(&mut b)).is_ok() {
            files.push((name.to_string(), b));
        }
    }
    if let Ok(b) = tail(&c.folder.join("error.log"), LOG_TAIL) {
        files.push(("error-end.log".to_string(), b));
    }
    files.extend(c.plugin_files.iter().cloned());
    if let Some(d) = &c.dump {
        files.push(("minidump-small.dmp".to_string(), d.clone()));
    }
    for (_, b) in files.iter_mut() {
        scrubber.scrub(b);
    }
    Ok(Report { files, about: json!({ "exe_timestamp": exe, "game_version": c.game_version, "launcher_version": launcher_version }) })
}

impl Report {
    /// Writes the files into a folder, for the user to look at; an earlier copy of them is replaced.
    pub fn write_to(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        for (name, b) in &self.files {
            if let Some(parent) = dir.join(name).parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(dir.join(name), b).with_context(|| format!("cannot write {}", dir.join(name).display()))?;
        }
        Ok(())
    }

    pub fn zip(&self) -> Result<Vec<u8>> {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, b) in &self.files {
            z.start_file(name.as_str(), o)?;
            z.write_all(b)?;
        }
        Ok(z.finish()?.into_inner())
    }

    /// Keeps the packed report on this computer.
    pub fn save_zip(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.zip()?).with_context(|| format!("cannot write {}", path.display()))
    }

    /// Sends it to the site's private bucket. An error that is a `bucket::Stop` means the site takes no crash reports now.
    pub fn send(&self) -> Result<()> {
        let zip = self.zip()?;
        if zip.len() > MAX_REPORT {
            crate::bail!("the report is too large ({} MB)", zip.len() / 1024 / 1024);
        }
        match bucket::send(ENDPOINT, self.about.clone(), &zip, "application/zip")? {
            Handed::Uploaded | Handed::Stored => Ok(()),
            Handed::Refused(why) => crate::bail!("{why}"),
        }
    }
}

/// Where the launcher puts a report the user wants to look at.
pub fn preview_dir(folder: &Path) -> Result<PathBuf> {
    Ok(paths::app_data_dir()?.join("crash-reports").join(name_of(folder)))
}

#[cfg(test)]
#[path = "crashes_tests.rs"]
mod tests;
