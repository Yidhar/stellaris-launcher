use super::*;
use crate::plugins::{install_copy, parse_manifest};
use std::os::windows::fs::OpenOptionsExt;

/// A plugins folder, a state folder and a package to install from, all in one temporary folder.
struct Lab {
    root: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Lab {
    fn new(name: &str) -> Lab {
        let root = std::env::temp_dir().join(format!("stl-test-sync-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("plugins")).unwrap();
        Lab { root }
    }

    fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    /// The package of a version: its default and its manifest's extra fields for the config entry.
    fn package(&self, default: &[u8], extra: &str) -> Plugin {
        let dir = self.root.join("package");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("defaults")).unwrap();
        std::fs::write(dir.join("defaults/p.ini"), default).unwrap();
        std::fs::write(dir.join("p.dll"), b"x").unwrap();
        let text = format!(r#"{{"schema":2,"id":"p","name":"P","dll":"p.dll","config":[{{"file":"p.ini","default":"defaults/p.ini"{extra}}}]}}"#);
        std::fs::write(dir.join("stl-plugin.json"), &text).unwrap();
        Plugin { manifest: parse_manifest(&text).unwrap(), dir, linked: false }
    }

    fn install(&self, default: &[u8], extra: &str) -> Plugin {
        let p = self.package(default, extra);
        install_copy(&p.dir.clone(), &p, &self.root.join("plugins"), &self.state()).unwrap()
    }

    /// What launchers up to 0.1.19 did: the installed settings kept as they are, nothing remembered.
    fn install_like_0_1_19(&self, default: &[u8], extra: &str) -> Plugin {
        let mut p = self.package(default, extra);
        let dst = self.root.join("plugins/p");
        let kept = std::fs::read(self.ini()).ok();
        let _ = std::fs::remove_dir_all(&dst);
        std::fs::create_dir_all(dst.join("config")).unwrap();
        std::fs::create_dir_all(dst.join("defaults")).unwrap();
        for f in ["defaults/p.ini", "p.dll", "stl-plugin.json"] {
            std::fs::copy(p.dir.join(f), dst.join(f)).unwrap();
        }
        std::fs::write(self.ini(), kept.unwrap_or(default.to_vec())).unwrap();
        p.dir = dst;
        p
    }

    fn ini(&self) -> PathBuf {
        self.root.join("plugins/p/config/p.ini")
    }

    fn read(&self) -> Vec<u8> {
        std::fs::read(self.ini()).unwrap()
    }

    fn write(&self, b: impl AsRef<[u8]>) {
        std::fs::write(self.ini(), b).unwrap()
    }

    fn sync(&self, p: &Plugin, who: Teller) -> Vec<What> {
        sync_in_place(p, &self.state(), who).into_iter().map(|c| c.what).collect()
    }

    fn backups(&self) -> Vec<Vec<u8>> {
        let mut names: Vec<_> = std::fs::read_dir(self.root.join("plugins/p/config/backup")).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        names.sort();
        names.iter().map(|p| std::fs::read(p).unwrap()).collect()
    }
}

const REV1: &str = r#","revision":1"#;
const OLD: &[u8] = b"; head\r\n[perf]\r\n; frames\r\nfps=10\r\ncap=1\r\n";
const NEW: &[u8] = b"; head\r\n[perf]\r\n; frames\r\nfps=0\r\n; more\r\nextra=5\r\ncap=0\r\n";

fn merged(user: &str, new: &str, base: &str) -> (String, usize, usize) {
    let m = merge(user, new, &[base.to_string()], Encoding::Utf8);
    let again = merge(&m.text, new, &[new.to_string()], Encoding::Utf8);
    assert_eq!((again.text.as_str(), again.added, again.followed), (m.text.as_str(), 0, 0), "a second run changes nothing");
    (m.text, m.added, m.followed)
}

#[test]
fn a_higher_revision_replaces_once_and_keeps_a_backup() {
    let lab = Lab::new("once");
    lab.install_like_0_1_19(OLD, "");
    lab.write(b"[perf]\r\nfps=33\r\n");
    let p = lab.install(NEW, REV1);
    assert_eq!(lab.read(), NEW);
    assert_eq!(lab.backups(), vec![b"[perf]\r\nfps=33\r\n".to_vec()]);
    // both are told once of what the update did
    for who in [Teller::Settings, Teller::Launch] {
        assert!(matches!(&lab.sync(&p, who)[..], [What::Replaced(_)]));
        assert!(lab.sync(&p, who).is_empty());
    }
    assert_eq!(p.config_files(), vec![lab.ini()], "backups are not offered for editing");
    // the user's later changes stay, whatever happens
    let mine = String::from_utf8(NEW.to_vec()).unwrap().replace("fps=0", "fps=60");
    lab.write(&mine);
    let p = lab.install(NEW, REV1);
    assert!(lab.sync(&p, Teller::Settings).is_empty() && lab.sync(&p, Teller::Launch).is_empty());
    assert_eq!(lab.read(), mine.as_bytes());
    assert_eq!(lab.backups().len(), 1);
    // and the next revision replaces again
    lab.install(NEW, r#","revision":2"#);
    assert_eq!(lab.read(), NEW);
    assert_eq!(lab.backups().len(), 2);
}

#[test]
fn a_plugin_updated_by_an_old_launcher_is_replaced_in_its_place() {
    for who in [Teller::Settings, Teller::Launch] {
        let lab = Lab::new(&format!("late-{who:?}"));
        lab.install_like_0_1_19(OLD, "");
        let p = lab.install_like_0_1_19(NEW, REV1);
        assert_eq!(lab.read(), OLD);
        assert!(matches!(&lab.sync(&p, who)[..], [What::Replaced(_)]));
        assert_eq!((lab.read(), lab.backups()), (NEW.to_vec(), vec![OLD.to_vec()]));
        assert!(lab.sync(&p, who).is_empty());
    }
}

#[test]
fn a_new_or_equal_file_is_not_a_replacement() {
    let lab = Lab::new("fresh");
    let p = lab.install(NEW, REV1);
    assert_eq!(lab.read(), NEW);
    assert!(lab.sync(&p, Teller::Settings).is_empty());
    lab.write("[perf]\nfps=1\nextra=5\ncap=0\n");
    assert!(lab.sync(&p, Teller::Launch).is_empty(), "made for revision 1 already");
    // removed and installed again
    std::fs::remove_dir_all(lab.root.join("plugins/p")).unwrap();
    forget(&lab.state(), "p", false);
    let p = lab.install(NEW, REV1);
    assert!(lab.sync(&p, Teller::Settings).is_empty() && lab.backups().is_empty());
    // the same content, never recorded
    let lab = Lab::new("equal");
    let p = lab.install_like_0_1_19(NEW, REV1);
    assert!(lab.sync(&p, Teller::Settings).is_empty() && lab.backups().is_empty());
    lab.write("[perf]\nfps=1\nextra=5\ncap=0\n");
    assert!(lab.sync(&p, Teller::Settings).is_empty());
}

#[test]
fn without_a_revision_values_stay_and_new_options_come() {
    let lab = Lab::new("merge");
    lab.install_like_0_1_19(OLD, "");
    lab.write(b"[perf]\r\n; mine\r\nFPS = 10\r\ncap=7\r\nown=1\r\n");
    // no record: the installed version's default is what was synced last
    let p = lab.install(NEW, "");
    assert_eq!(String::from_utf8(lab.read()).unwrap(), "[perf]\r\n; mine\r\nFPS = 0\r\n; more\r\nextra=5\r\ncap=7\r\nown=1\r\n");
    assert!(lab.backups().is_empty());
    assert_eq!(lab.sync(&p, Teller::Settings), vec![What::Merged(1, 1)]);
    assert_eq!(lab.sync(&p, Teller::Launch), vec![What::Merged(1, 1)]);
    assert!(lab.sync(&p, Teller::Launch).is_empty());
    // the next default, by the record
    let next = String::from_utf8(NEW.to_vec()).unwrap().replace("extra=5", "extra=6").replace("cap=0", "cap=9");
    lab.install(next.as_bytes(), "");
    assert_eq!(String::from_utf8(lab.read()).unwrap(), "[perf]\r\n; mine\r\nFPS = 0\r\n; more\r\nextra=6\r\ncap=7\r\nown=1\r\n");
}

#[test]
fn a_failed_swap_changes_neither_settings_nor_record() {
    let lab = Lab::new("swap");
    lab.install(OLD, "");
    let state = std::fs::read(lab.state().join("p.json")).unwrap();
    let p = lab.package(NEW, REV1);
    {
        let _held = std::fs::OpenOptions::new().read(true).share_mode(1).open(lab.root.join("plugins/p/p.dll")).unwrap();
        assert!(install_copy(&p.dir.clone(), &p, &lab.root.join("plugins"), &lab.state()).is_err());
    }
    assert_eq!((lab.read(), lab.backups().len()), (OLD.to_vec(), 0));
    assert_eq!(std::fs::read(lab.state().join("p.json")).unwrap(), state);
    assert_eq!(std::fs::read_dir(lab.state()).unwrap().count(), 1, "no half-written record is left");
    lab.install(NEW, REV1);
    assert_eq!((lab.read(), lab.backups().len()), (NEW.to_vec(), 1));
}

#[test]
fn a_file_that_cannot_be_written_stays_and_is_tried_again() {
    let lab = Lab::new("held");
    let p = lab.install_like_0_1_19(OLD, "");
    let p2 = Plugin { manifest: lab.package(NEW, REV1).manifest, ..p };
    std::fs::write(p2.dir.join("defaults/p.ini"), NEW).unwrap();
    let read_only = |on: bool| {
        let mut m = std::fs::metadata(lab.ini()).unwrap().permissions();
        m.set_readonly(on);
        std::fs::set_permissions(lab.ini(), m).unwrap();
    };
    read_only(true);
    assert!(matches!(&lab.sync(&p2, Teller::Launch)[..], [What::Failed(_)]));
    // an update goes through all the same
    lab.install(NEW, REV1);
    assert_eq!((lab.read(), lab.backups().len()), (OLD.to_vec(), 0));
    read_only(false);
    {
        let _held = std::fs::OpenOptions::new().read(true).share_mode(1).open(lab.ini()).unwrap();
        assert!(matches!(&lab.sync(&p2, Teller::Launch)[..], [What::Failed(_)]));
        assert_eq!((lab.read(), lab.backups().len()), (OLD.to_vec(), 0), "no backup of a file that was not replaced");
    }
    assert!(matches!(&lab.sync(&p2, Teller::Launch)[..], [What::Replaced(_)]));
    assert_eq!(std::fs::read_dir(p2.config_dir()).unwrap().count(), 2, "no temporary file is left");
}

#[test]
fn without_a_usable_record_nothing_is_replaced() {
    let lab = Lab::new("record");
    let p = lab.install_like_0_1_19(OLD, REV1);
    lab.write("mine");
    std::fs::create_dir_all(lab.state()).unwrap();
    std::fs::write(lab.state().join("p.json"), b"{ broken").unwrap();
    assert!(matches!(&lab.sync(&p, Teller::Launch)[..], [What::Failed(_)]));
    assert_eq!(lab.read(), b"mine");
    std::fs::remove_file(lab.ini()).unwrap();
    lab.sync(&p, Teller::Launch);
    assert_eq!(lab.read(), OLD, "a missing file is made even so");
}

#[test]
fn backups_never_overwrite_each_other() {
    let lab = Lab::new("names");
    lab.install(OLD, "");
    let names: HashSet<String> = (0..5u8).map(|i| back_up(&lab.ini(), &[i]).unwrap()).collect();
    assert_eq!(names.len(), 5);
    let mut all = lab.backups();
    all.sort();
    assert_eq!(all, (0..5u8).map(|i| vec![i]).collect::<Vec<_>>());
}

#[test]
fn a_linked_folder_is_not_replaced() {
    let lab = Lab::new("link");
    let mut p = lab.install_like_0_1_19(NEW, REV1);
    p.linked = true;
    lab.write("[perf]\nfps=1\n");
    assert_eq!(lab.sync(&p, Teller::Settings), vec![What::Merged(2, 0)]);
    assert!(String::from_utf8(lab.read()).unwrap().contains("fps=1"));
    assert!(lab.backups().is_empty() && !lab.state().join("p.json").exists());
}

#[test]
fn placeholders_are_filled_with_the_folder_the_plugin_ends_up_in() {
    let lab = Lab::new("fill");
    let sub = r#","substitute":true"#;
    let dir = lab.root.join("plugins").join("p").to_string_lossy().to_string();
    let p = lab.install(b"[a]\npath={plugin_dir}\\data\n", sub);
    assert_eq!(String::from_utf8(lab.read()).unwrap(), format!("[a]\npath={dir}\\data\n"));
    assert!(lab.sync(&p, Teller::Launch).is_empty());
    // what an install up to 0.1.19 wrote: the folder it was preparing
    lab.write(format!("[a]\npath={}\\data\n", lab.root.join("plugins").join(".p.new").display()));
    assert_eq!(lab.sync(&p, Teller::Launch), vec![What::Merged(0, 1)]);
    assert_eq!(String::from_utf8(lab.read()).unwrap(), format!("[a]\npath={dir}\\data\n"));
    // a new default is compared after filling in
    lab.install(b"[a]\npath={plugin_dir}\\other\n", sub);
    assert_eq!(String::from_utf8(lab.read()).unwrap(), format!("[a]\npath={dir}\\other\n"));
}

#[test]
fn keys_go_where_the_default_has_them() {
    let new = "; file\n[a]\n; first\none=1\n\n; second\ntwo=2\nthree=3\n[b]\nx=1\n; tail\n";
    assert_eq!(merged("[a]\nthree=9\n[b]\nx=1\n", new, ""), ("[a]\n; first\none=1\n\n; second\ntwo=2\nthree=9\n[b]\nx=1\n".into(), 2, 0));
    // no line end at the end; a section that is not there
    assert_eq!(merged("[a]\none=1\ntwo=2\nthree=3", new, ""), ("[a]\none=1\ntwo=2\nthree=3\n[b]\nx=1\n".into(), 1, 0));
    // the comment is there, its key was deleted
    assert_eq!(merged("[a]\n; first\none=1\n\n; second\nthree=3\n[b]\nx=1\n", new, ""), ("[a]\n; first\none=1\n\n; second\ntwo=2\nthree=3\n[b]\nx=1\n".into(), 1, 0));
    assert_eq!(merged("", new, "").0, new.replace("; tail\n", ""));
}

#[test]
fn odd_files_keep_every_other_byte() {
    // sections and keys in any case; a key that is there twice is left alone, as is one of another section
    assert_eq!(merged("[ A ]\nOne = 1 \nk=1\nk=1\n[z]\none=1\n", "[a]\none=2\nk=2\n", "[a]\none=1\nk=1\n"), ("[ A ]\nOne = 2 \nk=1\nk=1\n[z]\none=1\n".into(), 0, 1));
    // no section at all
    assert_eq!(merged("one=5\n", "[a]\none=2\ntwo=2\n", "[a]\none=1\n"), ("one=5\n[a]\ntwo=2\n".into(), 1, 0));
    // empty values
    assert_eq!(merged("[a]\r\nk=\r\n", "[a]\r\nk=v\r\n", "[a]\r\nk=\r\n"), ("[a]\r\nk=v\r\n".into(), 0, 1));
    // mixed line ends stay mixed
    assert_eq!(merged("[a]\r\nx=1\ny=1\r\n", "[a]\nx=1\ny=2\n", "[a]\nx=1\ny=1\n"), ("[a]\r\nx=1\ny=2\r\n".into(), 0, 1));
}

#[test]
fn encodings_are_kept() {
    let lab = Lab::new("enc");
    lab.install(b"[a]\nx=1\n", "");
    // UTF-8 with a BOM, UTF-16, and bytes that are not UTF-8 (GBK for "zhongwen")
    let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("[a]\r\nx=1\r\n".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
    let after16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("[a]\r\nx=1\r\ny=2\r\n".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
    let bom = b"\xEF\xBB\xBF[a]\r\nx=1\r\n".to_vec();
    let gbk = b"; \xD6\xD0\xCE\xC4\r\n[a]\r\nx=1\r\n".to_vec();
    let with = |b: &[u8]| [b, b"y=2\r\n"].concat();
    for (before, after) in [(bom.clone(), with(&bom)), (gbk.clone(), with(&gbk)), (utf16, after16)] {
        lab.write(&before);
        lab.install(b"[a]\nx=1\ny=2\n", "");
        assert_eq!(lab.read(), after);
    }
    // a comment the code page cannot hold is left out, the key is not
    lab.write(&gbk);
    lab.install("[a]\nx=1\n; \u{1F680}\ny=2\n".as_bytes(), "");
    assert_eq!(lab.read(), with(&gbk));
}

#[test]
fn json_is_only_made() {
    let lab = Lab::new("json");
    let mut p = lab.install(OLD, "");
    p.manifest.config[0].file = "p.json".into();
    std::fs::write(p.config_dir().join("p.json"), "{}").unwrap();
    assert!(lab.sync(&p, Teller::Launch).is_empty());
    assert_eq!(std::fs::read(p.config_dir().join("p.json")).unwrap(), b"{}");
}

#[test]
fn says_it_in_the_users_language() {
    let c = |what| Change { file: PathBuf::from("p.ini"), what };
    assert_eq!(c(What::Replaced("a.ini".into())).text("zh-Hans"), "设置已换成最新默认，旧设置备份在 config\\backup\\a.ini，改过的选项请重新设置。");
    assert_eq!(c(What::Merged(3, 2)).text("l_simp_chinese"), "新增 3 项，2 项跟进了新默认。");
    assert_eq!(c(What::Merged(3, 2)).text("l_polish"), "3 option(s) added, 2 followed a new default.");
    for code in ["en", "zh-Hans", "zh-Hant", "ja", "ko", "de", "fr", "es", "ru"] {
        assert!(c(What::Replaced("NAME".into())).text(code).contains("NAME"));
        let m = c(What::Merged(31, 42)).text(code);
        assert!(m.contains("31") && m.contains("42") && !m.contains('{'));
        assert!(c(What::Failed("WHY".into())).text(code).contains("WHY"));
    }
}

/// Every shipped version of a real settings file, brought to the newest one. `STL_REAL_INIS` is a folder of `<nn>.ini`, oldest first; the
/// last is the newest default.
#[test]
#[ignore = "needs STL_REAL_INIS"]
fn real_settings_files() {
    let mut files: Vec<_> = std::fs::read_dir(std::env::var_os("STL_REAL_INIS").unwrap()).unwrap().flatten().map(|e| e.path()).collect();
    files.sort();
    let all: Vec<String> = files.iter().map(|f| String::from_utf8(std::fs::read(f).unwrap()).unwrap()).collect();
    let newest = all.last().unwrap();
    let mut seed = 0x9E37_79B9u32;
    let mut rnd = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    // some keys set to a value no default has
    let mut touch = |t: &str| {
        let mut lines: Vec<String> = t.split_inclusive('\n').map(String::from).collect();
        let keys: Vec<usize> = (0..lines.len()).filter(|i| matches!(line_kind(&lines[*i]), Line::Key(..))).collect();
        let mut set = HashMap::new();
        for _ in 0..5 {
            let i = keys[rnd(keys.len())];
            let k = lines[i].split_once('=').unwrap().0.to_string();
            let end = if lines[i].ends_with("\r\n") { "\r\n" } else { "\n" };
            lines[i] = format!("{k}=777{end}");
            set.insert((String::from("perf"), k.to_lowercase()), Some("777".to_string()));
        }
        (lines.concat(), set)
    };
    for (i, old) in all.iter().enumerate() {
        for edited in [false, true] {
            for old_launcher in [false, true] {
                let lab = Lab::new(&format!("real-{i}"));
                lab.install_like_0_1_19(old.as_bytes(), "");
                let user = if edited { touch(old).0 } else { old.clone() };
                lab.write(&user);
                let p = if old_launcher { lab.install_like_0_1_19(newest.as_bytes(), REV1) } else { lab.install(newest.as_bytes(), REV1) };
                lab.sync(&p, Teller::Settings);
                assert_eq!(lab.read(), newest.as_bytes());
                assert_eq!(lab.backups(), if user == *newest { vec![] } else { vec![user.into_bytes()] });
                // the user's changes after that stay through an update, the settings window and a start
                let (mine, _) = touch(newest);
                lab.write(&mine);
                let p = lab.install(newest.as_bytes(), REV1);
                lab.sync(&p, Teller::Settings);
                lab.sync(&p, Teller::Launch);
                assert_eq!(lab.read(), mine.as_bytes());
            }
            // the same way without a revision: every key there, the user's values kept, the others at the new default
            let lab = Lab::new(&format!("real-merge-{i}"));
            lab.install(old.as_bytes(), "");
            let (user, set) = if edited { touch(old) } else { (old.clone(), HashMap::new()) };
            lab.write(&user);
            let p = lab.install(newest.as_bytes(), "");
            let now = values(&String::from_utf8(lab.read()).unwrap());
            for (k, v) in values(newest) {
                assert_eq!(now[&k], set.get(&k).cloned().unwrap_or(v), "{k:?} from version {i}");
            }
            let once = lab.read();
            lab.sync(&p, Teller::Settings);
            lab.sync(&p, Teller::Launch);
            assert_eq!(lab.read(), once);
        }
    }
    println!("{} versions checked", all.len());
}
