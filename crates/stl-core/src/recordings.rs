//! Sending the stellaris-ai recorder's recordings to stellarismod.com (the site's `docs/RECORDINGS.md`).
//!
//! The recorder plugin (id `stellaris-ai`, github.com/Yidhar/stellaris-ai-recorder) writes the player's own commands and event choices
//! to `recordings\<date>_<time>.jsonl` in its folder, one file a game session. Once a session's file is finished, the launcher gzips it,
//! asks the site for an upload URL bound to that file's size and SHA-256, `PUT`s it straight to the site's private bucket and has the
//! site check it. No account, token or machine id is sent; the site holds the bucket's keys. What was sent is remembered by file
//! (`recordings-sent.json` in the launcher's folder), so nothing is sent twice, and the site answers `stored` for a file it has.
//!
//! Only recordings of Stellaris 4.6.0 and later are sent (a header's build at least `FIRST_SHARED_BUILD`; a build's PE timestamp only
//! grows): recorders before 0.5.0 (Stellaris 4.5.3 and older) promised to keep recordings on the computer, so what they recorded stays
//! there. A recording of an older 4.6 build is still sent after the recorder has moved on to a newer one.
//!
//! On unless switched off: the store's `share_recordings` (None = yes), never with `STL_NO_RECORDINGS`, and in a development build only
//! with `STL_RECORDINGS=1` (tests must not upload).

use crate::{net, paths, plugins, process, site};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The recorder's plugin id.
pub const PLUGIN_ID: &str = "stellaris-ai";
/// The folder in the plugin's that holds the recordings.
pub const FOLDER: &str = "recordings";
/// While the game runs, a file written to this recently may still be growing.
const QUIET: Duration = Duration::from_secs(10 * 60);
/// The largest compressed file the site takes (its `RECORDINGS_MAX_MB` default).
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const TIMEOUT: i32 = 15_000;
const PUT_TIMEOUT: i32 = 120_000;

/// Whether recordings are sent (see the module's notes).
pub fn sharing() -> bool {
    if std::env::var_os("STL_NO_RECORDINGS").is_some() {
        return false;
    }
    if cfg!(debug_assertions) && std::env::var("STL_RECORDINGS").as_deref() != Ok("1") {
        return false;
    }
    crate::store::Store::default_path().and_then(|p| crate::store::Store::load_from(&p)).map(|s| s.share_recordings != Some(false)).unwrap_or(true)
}

/// A file already dealt with, as it was then: a file that changed since is looked at again.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Sent {
    size: u64,
    modified: u64,
    /// `stored` (on the site), `empty` (no records, nothing sent), `kept` (an older recorder's, never sent), `refused` (not a
    /// recording the site takes)
    outcome: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Ledger {
    #[serde(default)]
    files: BTreeMap<String, Sent>,
}

fn ledger_path() -> Result<PathBuf> {
    Ok(paths::app_data_dir()?.join("recordings-sent.json"))
}

fn load_ledger(path: &Path) -> Ledger {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_ledger(path: &Path, l: &Ledger) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(l)?)?;
    std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))
}

fn modified_secs(m: &std::fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

/// The finished recordings in `dir`, oldest first. While the game runs, its session's file (the newest) and any written in the last
/// minutes are left for later.
pub fn finished(dir: &Path, game_running: bool, now: SystemTime) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut files: Vec<(PathBuf, SystemTime)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jsonl")))
        .filter_map(|p| std::fs::metadata(&p).and_then(|m| m.modified()).ok().map(|t| (p, t)))
        .collect();
    // the recorder names a file by the time its session started
    files.sort_by(|a, b| a.0.file_name().cmp(&b.0.file_name()));
    if game_running {
        files.pop();
        files.retain(|(_, t)| now.duration_since(*t).unwrap_or_default() >= QUIET);
    }
    files.into_iter().map(|(p, _)| p).collect()
}

/// The game build a recording's header names (`{"header": {"exe_timestamp": …}}`), as `0x` and eight hex digits.
pub fn exe_timestamp(first_line: &str) -> Option<String> {
    let v: Value = serde_json::from_str(first_line).ok()?;
    match &v["header"]["exe_timestamp"] {
        Value::Number(n) => n.as_u64().filter(|n| *n <= u64::from(u32::MAX)).map(|n| format!("0x{n:08X}")),
        Value::String(s) => {
            let hex = s.trim().strip_prefix("0x").or_else(|| s.trim().strip_prefix("0X"))?;
            (hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("0x{}", hex.to_ascii_uppercase()))
        }
        _ => None,
    }
}

/// The first game build whose recordings are sent: Stellaris 4.6.0, recorder 0.5.0.
pub const FIRST_SHARED_BUILD: u32 = 0x6AF6_BDEC;

/// Whether a recording of this build (`0x…`) is sent: 4.6.0 and later.
pub fn shared_build(exe: &str) -> bool {
    let hex = exe.trim().trim_start_matches("0x").trim_start_matches("0X");
    u32::from_str_radix(hex, 16).is_ok_and(|b| b >= FIRST_SHARED_BUILD)
}

/// The build a recording's first line names, without reading the rest.
fn header_build(path: &Path) -> Option<String> {
    use std::io::BufRead;
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(path).ok()?).read_line(&mut line).ok()?;
    exe_timestamp(&line)
}

/// What became of one file.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// sent now
    Uploaded,
    /// the site has it already
    Stored,
    /// a header and no records
    Empty,
    /// recorded before Stellaris 4.6.0 (an older recorder's, which promised to keep it local)
    Kept,
    /// no header naming the game build, or too large
    Refused(String),
}

/// A file read for sending.
#[derive(Debug, PartialEq)]
enum Prepared {
    /// the game build and the file gzipped
    Ready(String, Vec<u8>),
    /// a header and no records
    Empty,
    /// not a recording: no header naming the game build
    NoHeader,
}

fn prepare(path: &Path) -> Result<Prepared> {
    let file = std::fs::File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut reader = std::io::BufReader::new(file);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let Some(exe) = exe_timestamp(first.trim()) else { return Ok(Prepared::NoHeader) };
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(first.as_bytes())?;
    let mut records = 0usize;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if !line.trim().is_empty() {
            records += 1;
        }
        gz.write_all(line.as_bytes())?;
    }
    if records == 0 {
        return Ok(Prepared::Empty);
    }
    Ok(Prepared::Ready(exe, gz.finish()?))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The site said to stop for now (it does not take recordings, or has had enough for today): later files are not tried either.
#[derive(Debug)]
pub struct Stop(pub String);

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Stop {}

fn post(path: &str, body: &Value) -> Result<net::Answer> {
    let body = body.to_string();
    let a = net::send("POST", &site::api(path), &[("Accept", "application/json")], Some(("application/json", body.as_bytes())), TIMEOUT, 64 * 1024)?;
    if a.status == 503 || a.status == 429 {
        return Err(anyhow!(Stop(site::api_error(&a).to_string())));
    }
    Ok(a)
}

/// Sends one recording, when it was recorded in Stellaris 4.6.0 or later (`shared_build`).
pub fn upload(path: &Path, recorder_version: &str) -> Result<Outcome> {
    if header_build(path).is_some_and(|b| !shared_build(&b)) {
        return Ok(Outcome::Kept);
    }
    let (exe, gz) = match prepare(path)? {
        Prepared::Ready(exe, gz) => (exe, gz),
        Prepared::Empty => return Ok(Outcome::Empty),
        Prepared::NoHeader => return Ok(Outcome::Refused("no recorder header naming the game build".into())),
    };
    if gz.len() as u64 > MAX_BYTES {
        return Ok(Outcome::Refused(format!("{} MB compressed, more than the site takes", gz.len() / 1024 / 1024)));
    }
    let sha = hex(&Sha256::digest(&gz));
    let a = post("/recordings", &json!({ "size": gz.len(), "sha256": sha, "exe_timestamp": exe, "recorder_version": recorder_version }))?;
    let ticket: Value = serde_json::from_slice(&a.body).unwrap_or(Value::Null);
    match (a.status, ticket["status"].as_str()) {
        (200, Some("stored")) => return Ok(Outcome::Stored),
        (201, Some("upload")) => {}
        (400, _) => return Ok(Outcome::Refused(site::api_error(&a).to_string())),
        _ => return Err(site::api_error(&a)),
    }
    let (id, url) = (ticket["id"].as_str().unwrap_or_default(), ticket["put_url"].as_str().unwrap_or_default());
    // a development build also takes a local stand-in for the bucket
    let local = cfg!(debug_assertions) && url.starts_with("http://127.0.0.1:");
    if !site::safe_segment(id, 64) || !(url.starts_with("https://") || local) {
        bail!("the site's upload ticket is not usable");
    }
    // the content type goes with the body; the rest as the site gave them (the checksum R2 checks the body against)
    let mut content_type = "application/gzip".to_string();
    let mut headers: Vec<(String, String)> = vec![];
    for h in ticket["headers"].as_array().into_iter().flatten() {
        let (Some(k), Some(v)) = (h[0].as_str(), h[1].as_str()) else { continue };
        if k.eq_ignore_ascii_case("content-type") {
            content_type = v.to_string();
        } else {
            headers.push((k.to_string(), v.to_string()));
        }
    }
    let refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let put = net::send("PUT", url, &refs, Some((&content_type, &gz)), PUT_TIMEOUT, 64 * 1024)?;
    if !(200..300).contains(&put.status) {
        bail!("the bucket refused the upload ({})", put.status);
    }
    let done = post(&format!("/recordings/{id}/complete"), &json!({}))?;
    if done.status != 200 {
        return Err(site::api_error(&done));
    }
    Ok(Outcome::Uploaded)
}

/// What one pass did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Summary {
    pub uploaded: usize,
    pub stored: usize,
    pub empty: usize,
    /// an older recorder's, left on the computer
    pub kept: usize,
    pub refused: usize,
    pub failed: usize,
    /// why the pass stopped early, or the last failure
    pub note: Option<String>,
}

/// One pass over the recorder's folder: every finished file not dealt with yet. `say` gets a line per file.
pub fn upload_finished(say: &mut dyn FnMut(&str)) -> Result<Summary> {
    let mut s = Summary::default();
    let Ok(plugin) = plugins::find(PLUGIN_ID) else { return Ok(s) };
    let dir = plugin.dir.join(FOLDER);
    let running = !process::find_processes("stellaris.exe").is_empty();
    let files = finished(&dir, running, SystemTime::now());
    if files.is_empty() {
        return Ok(s);
    }
    let lpath = ledger_path()?;
    let mut ledger = load_ledger(&lpath);
    for f in files {
        let Ok(meta) = std::fs::metadata(&f) else { continue };
        let key = f.to_string_lossy().to_string();
        let now = Sent { size: meta.len(), modified: modified_secs(&meta), outcome: String::new() };
        // `kept` is looked at again: launcher 0.1.16 kept a build its recorder had moved on from (an older 4.6), which is sent now
        if ledger.files.get(&key).is_some_and(|d| d.size == now.size && d.modified == now.modified && d.outcome != "kept") {
            continue;
        }
        let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let outcome = match upload(&f, &plugin.manifest.version) {
            Ok(o) => o,
            Err(e) if e.downcast_ref::<Stop>().is_some() => {
                say(&format!("{name}: {e}"));
                s.note = Some(e.to_string());
                break;
            }
            Err(e) => {
                say(&format!("{name}: {e:#}"));
                s.failed += 1;
                s.note = Some(format!("{e:#}"));
                continue;
            }
        };
        let word = match &outcome {
            Outcome::Uploaded => {
                s.uploaded += 1;
                "stored"
            }
            Outcome::Stored => {
                s.stored += 1;
                "stored"
            }
            Outcome::Empty => {
                s.empty += 1;
                "empty"
            }
            Outcome::Kept => {
                s.kept += 1;
                "kept"
            }
            Outcome::Refused(why) => {
                s.refused += 1;
                say(&format!("{name}: {why}"));
                "refused"
            }
        };
        if matches!(outcome, Outcome::Uploaded) {
            say(&format!("{name}: sent"));
        }
        ledger.files.insert(key, Sent { outcome: word.to_string(), ..now });
        save_ledger(&lpath, &ledger)?;
    }
    Ok(s)
}

/// Runs `upload_finished` on a thread of its own when sharing is on; nothing waits for it and a failure is ignored.
pub fn upload_in_background() -> Option<std::thread::JoinHandle<()>> {
    if !sharing() {
        return None;
    }
    Some(std::thread::spawn(|| {
        let _ = upload_finished(&mut |_| {});
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_build_from_the_header() {
        assert_eq!(exe_timestamp(r#"{"header":{"failed":[],"exe_timestamp":1794555372}}"#).as_deref(), Some("0x6AF6BDEC"));
        assert_eq!(exe_timestamp(r#"{"header":{"exe_timestamp":"0x6af6bdec"}}"#).as_deref(), Some("0x6AF6BDEC"));
        assert_eq!(exe_timestamp(r#"{"header":{}}"#), None);
        assert_eq!(exe_timestamp(r#"{"seq":1}"#), None);
        assert_eq!(exe_timestamp("not json"), None);
        assert_eq!(exe_timestamp(r#"{"header":{"exe_timestamp":99999999999}}"#), None);
        // 4.5.3 (recorder 0.3.0) stays; 4.6.0, 4.6.1 and later go
        assert!(!shared_build("0x6AE49C1B"));
        assert!(shared_build("0x6AF6BDEC") && shared_build("0x6b07cc2b") && shared_build("0xFFFFFFFF"));
        assert!(!shared_build("nonsense"));
    }

    #[test]
    fn leaves_the_running_session_alone() {
        let dir = std::env::temp_dir().join(format!("stl-recordings-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["20261101_100000.jsonl", "20261102_100000.jsonl", "20261103_100000.jsonl", "notes.txt"] {
            std::fs::write(dir.join(n), "{}\n").unwrap();
        }
        let names = |v: Vec<PathBuf>| v.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect::<Vec<_>>();
        let later = SystemTime::now() + Duration::from_secs(3600);
        assert_eq!(names(finished(&dir, false, later)), ["20261101_100000.jsonl", "20261102_100000.jsonl", "20261103_100000.jsonl"]);
        assert_eq!(names(finished(&dir, true, later)), ["20261101_100000.jsonl", "20261102_100000.jsonl"]);
        // just written: still growing while the game runs
        assert!(finished(&dir, true, SystemTime::now()).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compresses_records_and_skips_empty_files() {
        let dir = std::env::temp_dir().join(format!("stl-recordings-prep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let header = r#"{"header":{"failed":[],"exe_timestamp":1794555372}}"#;
        std::fs::write(dir.join("a.jsonl"), format!("{header}\n")).unwrap();
        assert_eq!(prepare(&dir.join("a.jsonl")).unwrap(), Prepared::Empty);
        std::fs::write(dir.join("b.jsonl"), format!("{header}\n{{\"seq\":1,\"human\":true}}\n")).unwrap();
        let Prepared::Ready(exe, gz) = prepare(&dir.join("b.jsonl")).unwrap() else { panic!("not ready") };
        assert_eq!(exe, "0x6AF6BDEC");
        let mut text = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&gz[..]), &mut text).unwrap();
        assert_eq!(text, format!("{header}\n{{\"seq\":1,\"human\":true}}\n"));
        std::fs::write(dir.join("c.jsonl"), "{\"seq\":1}\n").unwrap();
        assert_eq!(prepare(&dir.join("c.jsonl")).unwrap(), Prepared::NoHeader);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
