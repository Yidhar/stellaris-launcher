use super::*;
use crate::minidump::Dump;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("stl-crashes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// A small dump: two modules, two threads, and a range with an environment block that must not get out.
fn dump(address: u64, on_stack: &[u64], plugin: &str) -> Vec<u8> {
    let mut b = vec![0u8; 0x8000];
    let put32 = |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let put64 = |b: &mut Vec<u8>, at: usize, v: u64| b[at..at + 8].copy_from_slice(&v.to_le_bytes());
    let text = |b: &mut Vec<u8>, at: usize, s: &str| {
        let w = wide(s);
        b[at..at + 4].copy_from_slice(&(w.len() as u32).to_le_bytes());
        b[at + 4..at + 4 + w.len()].copy_from_slice(&w);
    };
    b[..4].copy_from_slice(b"MDMP");
    put32(&mut b, 4, 0xA793);
    put32(&mut b, 8, 5);
    put32(&mut b, 12, 0x20);
    for (i, (k, size, at)) in [(7u32, 56u32, 0x100u32), (4, 4 + 216, 0x200), (3, 4 + 96, 0x400), (6, 168, 0x500), (5, 4 + 48, 0x600)].into_iter().enumerate() {
        put32(&mut b, 0x20 + 12 * i, k);
        put32(&mut b, 0x24 + 12 * i, size);
        put32(&mut b, 0x28 + 12 * i, at);
    }
    put32(&mut b, 0x100 + 24, 0x180);
    text(&mut b, 0x180, "");
    // modules
    put32(&mut b, 0x200, 2);
    for (i, (base, ts, name_at)) in [(0x1_4000_0000u64, 0x6AF6BDECu32, 0x700u32), (0x7FF0_0000_0000, 5, 0x800)].into_iter().enumerate() {
        let m = 0x204 + 108 * i;
        put64(&mut b, m, base);
        put32(&mut b, m + 8, 0x10_0000);
        put32(&mut b, m + 16, ts);
        put32(&mut b, m + 20, name_at);
    }
    text(&mut b, 0x700, r"E:\Games\Stellaris\stellaris.exe");
    text(&mut b, 0x800, plugin);
    // threads 7 (crashed) and 8
    put32(&mut b, 0x400, 2);
    for (i, (id, start, at, ctx)) in [(7u32, 0x5000u64, 0x1000u32, 0x2000u32), (8, 0x9000, 0x1800, 0x2800)].into_iter().enumerate() {
        let t = 0x404 + 48 * i;
        put32(&mut b, t, id);
        put64(&mut b, t + 24, start);
        // the crashed thread's stack is only in the memory list, as in the game's dumps
        if id != 7 {
            put32(&mut b, t + 32, 0x400);
            put32(&mut b, t + 36, at);
        }
        put32(&mut b, t + 40, 0x4D0);
        put32(&mut b, t + 44, ctx);
    }
    // the exception
    put32(&mut b, 0x500, 7);
    put32(&mut b, 0x508, 0xC0000005);
    put64(&mut b, 0x500 + 24, address);
    put32(&mut b, 0x500 + 160, 0x4D0);
    put32(&mut b, 0x500 + 164, 0x2000);
    put64(&mut b, 0x2000 + 0x98, 0x5100);
    put64(&mut b, 0x2000 + 0xF8, address);
    // Rbx points into the heap
    put64(&mut b, 0x2000 + 0x90, 0x2_0000);
    for (i, v) in on_stack.iter().enumerate() {
        put64(&mut b, 0x1100 + 8 * i, *v);
    }
    // memory: both stacks and the heap
    put32(&mut b, 0x600, 3);
    for (i, (start, size, at)) in [(0x5000u64, 0x400u32, 0x1000u32), (0x9000, 0x400, 0x1800), (0x1_F000, 0x4000, 0x3000)].into_iter().enumerate() {
        put64(&mut b, 0x604 + 16 * i, start);
        put32(&mut b, 0x604 + 16 * i + 8, size);
        put32(&mut b, 0x604 + 16 * i + 12, at);
    }
    // the heap object at 0x20000, and an environment further on
    b[0x4000..0x4006].copy_from_slice(b"object");
    let env = wide("PATH=C:\\secret;APPDATA=C:\\x");
    b[0x5000..0x5000 + env.len()].copy_from_slice(&env);
    b
}

fn has(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn plugin(dir: &Path) -> plugins::Plugin {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("demo.dll"), b"x").unwrap();
    std::fs::write(dir.join(plugins::MANIFEST), r#"{"schema":1,"id":"demo","name":"Demo","version":"1.2","dll":"demo.dll"}"#).unwrap();
    plugins::Plugin { manifest: plugins::parse_manifest(&std::fs::read_to_string(dir.join(plugins::MANIFEST)).unwrap()).unwrap(), dir: dir.to_path_buf(), linked: false }
}

#[test]
fn asks_once_about_the_newest_new_crash() {
    let d = temp("new");
    let ledger = d.join("crashes.json");
    let add = |n: &str| {
        let f = d.join("crashes").join(n);
        std::fs::create_dir_all(&f).unwrap();
        std::fs::write(f.join("meta.yml"), "").unwrap();
        f
    };
    add("stellaris_20261201_100000");
    add("not_a_crash");
    let later = SystemTime::now() + Duration::from_secs(60);
    // the first look: what is there is old
    assert_eq!(take_new_in(&ledger, &d, true, later).unwrap(), New::None);
    add("stellaris_20261202_100000");
    let c = add("stellaris_20261203_100000");
    // just written
    assert_eq!(take_new_in(&ledger, &d, true, SystemTime::now()).unwrap(), New::Writing);
    assert_eq!(take_new_in(&ledger, &d, true, later).unwrap(), New::Crash(c));
    assert_eq!(take_new_in(&ledger, &d, true, later).unwrap(), New::None);
    // asking is off: passed over, and not brought up later
    add("stellaris_20261204_100000");
    assert_eq!(take_new_in(&ledger, &d, false, later).unwrap(), New::None);
    assert_eq!(take_new_in(&ledger, &d, true, later).unwrap(), New::None);
    assert_eq!(when("stellaris_20261228_204705").as_deref(), Some("2026-12-28 20:47:05"));
    assert_eq!(when("stellaris_2026_204705"), None);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn tells_the_plugin_from_the_game() {
    let d = temp("verdict");
    let p = plugin(&d.join("demo"));
    let dll = p.dll_path().to_string_lossy().to_string();
    let folder = d.join("stellaris_20261203_100000");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("meta.yml"), "AppVersion: 4.6.2 \nMod_1: \"A: B\" \nMod_2: Plain \nModel_1: no\n").unwrap();
    let (game, demo) = (0x1_4000_1234u64, 0x7FF0_0000_0042u64);
    let of = |address: u64, stack: &[u64]| {
        std::fs::write(folder.join("minidump.dmp"), dump(address, stack, &dll)).unwrap();
        read(&folder, std::slice::from_ref(&p))
    };
    let c = of(demo, &[game]);
    assert_eq!(c.verdict, Verdict::InPlugin("Demo".into()));
    assert_eq!(c.place.as_ref().unwrap().to_string(), "demo.dll+0x42");
    assert_eq!((c.game_version.as_str(), c.mods.clone(), c.exe_timestamp), ("4.6.2", vec!["A: B".to_string(), "Plain".into()], Some(0x6AF6BDEC)));
    assert!(c.plugins[0].loaded);
    assert_eq!(of(game, &[game + 8, 3, demo]).verdict, Verdict::NearPlugin("stellaris.exe".into(), "Demo".into()));
    assert_eq!(of(game, &[game + 8]).verdict, Verdict::InGame);
    // a call to address 0: its caller counts
    assert_eq!(of(0, &[demo, game]).verdict, Verdict::InPlugin("Demo".into()));
    assert_eq!(of(0, &[]).verdict, Verdict::Unknown);
    std::fs::write(folder.join("minidump.dmp"), b"MDMP").unwrap();
    assert_eq!(read(&folder, std::slice::from_ref(&p)).verdict, Verdict::Unknown);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_cut_off_dump_never_panics() {
    let full = dump(0x1_4000_1234, &[0x7FF0_0000_0042], r"C:\p\demo.dll");
    for n in (0..full.len()).step_by(37) {
        if let Some(d) = Dump::parse(&full[..n]) {
            let _ = (d.stack(10), d.slim());
        }
    }
    // and with any one byte of the tables spoiled
    for i in 0..0x700 {
        let mut b = full.clone();
        b[i] = 0xFF;
        if let Some(d) = Dump::parse(&b) {
            let _ = (d.stack(10), d.slim());
        }
    }
}

#[test]
fn the_small_dump_says_the_same_and_leaves_the_memory_out() {
    let full = dump(0x1_4000_1234, &[0x1_4000_0010, 0x7FF0_0000_0042], r"C:\Users\someone\p\demo.dll");
    let a = Dump::parse(&full).unwrap();
    let small = a.slim().unwrap();
    let b = Dump::parse(&small).unwrap();
    assert_eq!((a.code, a.address, a.thread), (b.code, b.address, b.thread));
    assert_eq!(a.modules, b.modules);
    assert_eq!(a.stack(10), b.stack(10));
    assert_eq!(b.stack(10).len(), 2);
    assert!(has(&small, b"object"));
    assert!(has(&full, &wide("PATH=")) && !has(&small, &wide("PATH=")));
}

#[test]
fn blanks_names_in_every_encoding_and_keeps_lengths() {
    let s = Scrubber::new(&["Someone".into(), "ab".into(), "GEHEIM-PC".into()]);
    let mut t = b"C:\\Users\\ab\\x C:\\Users\\Public\\y C:/users/Zoe K/z C:\\\\Users\\\\Bob\\\\q hi SOMEONE on geheim-pc, about".to_vec();
    s.scrub(&mut t);
    assert_eq!(String::from_utf8(t).unwrap(), "C:\\Users\\xx\\x C:\\Users\\Public\\y C:/users/xxxxx/z C:\\\\Users\\\\xxx\\\\q hi xxxxxxx on xxxxxxxxx, about".to_string());
    let mut t = [&[1u8][..], &wide("D:\\Users\\Anna\\x someone")].concat();
    s.scrub(&mut t);
    assert_eq!(t[1..], wide("D:\\Users\\xxxx\\x xxxxxxx"));
    let s = Scrubber::new(&["芸芸芸".into()]);
    let mut t = "a芸芸芸b".as_bytes().to_vec();
    s.scrub(&mut t);
    assert_eq!(t, b"axxxxxxxxxb");
    let mut t = wide("芸芸芸");
    s.scrub(&mut t);
    assert!(!has(&t, &wide("芸")));
}

#[test]
fn the_report_has_its_files_and_no_names() {
    let d = temp("report");
    let p = plugin(&d.join("demo"));
    let folder = d.join("crashes").join("stellaris_20261203_100000");
    std::fs::create_dir_all(&folder).unwrap();
    // what it takes to set the same game up: the mods in order with their Workshop numbers, the plugin's settings and log
    std::fs::create_dir_all(d.join("mod/local")).unwrap();
    std::fs::write(d.join("mod/ugc_7.mod"), "name=\"Big Mod\"\nversion=\"3\"\nsupported_version=\"v4.6.*\"\nremote_file_id=\"7\"\npath=\"mod/local\"\n").unwrap();
    std::fs::write(d.join("mod/local.mod"), "name=\"A Local One\"\npath=\"mod/local\"\n").unwrap();
    std::fs::write(d.join("dlc_load.json"), r#"{"enabled_mods":["mod/ugc_7.mod","mod/local.mod"],"disabled_dlcs":["dlc/x.dlc"]}"#).unwrap();
    for f in ["config", "logs"] {
        std::fs::create_dir_all(p.dir.join(f)).unwrap();
    }
    std::fs::write(p.dir.join("config/demo.ini"), "fast=1\n").unwrap();
    std::fs::write(p.dir.join("logs/now.log"), "started\n").unwrap();
    std::fs::write(p.dir.join("logs/old.log"), "long ago\n").unwrap();
    std::fs::File::options().write(true).open(p.dir.join("logs/old.log")).unwrap().set_modified(SystemTime::now() - Duration::from_secs(3 * 24 * 3600)).unwrap();
    std::fs::write(folder.join("minidump.dmp"), dump(0x7FF0_0000_0042, &[], &p.dll_path().to_string_lossy())).unwrap();
    std::fs::write(folder.join("meta.yml"), "AppVersion: 4.6.2\nMod_1: A Local One\nMod_2: Big Mod\nMod_3: Gone\nLaunchArguments: C:\\Users\\Someone\\a.sav\n").unwrap();
    std::fs::write(folder.join("error.log"), "a line that is long enough\n".repeat(20_000)).unwrap();
    std::fs::write(folder.join("settings.txt"), "vsync=no").unwrap();
    let r = report(&read(&folder, std::slice::from_ref(&p)), " it happened when… ", "9.9", &Scrubber::new(&["Someone".into()])).unwrap();
    let names: Vec<&str> = r.files.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(names, ["report.json", "meta.yml", "settings.txt", "error-end.log", "plugins/demo/config/demo.ini", "plugins/demo/logs/now.log", "minidump-small.dmp"]);
    let v: serde_json::Value = serde_json::from_slice(&r.files[0].1).unwrap();
    assert_eq!((v["verdict"]["kind"].as_str(), v["note"].as_str(), v["plugins"][0]["version"].as_str()), (Some("in_plugin"), Some("it happened when…"), Some("1.2")));
    assert_eq!((v["load_order"][0]["workshop"].as_str(), v["load_order"][0]["version"].as_str(), v["load_order"][1]["name"].as_str()), (Some("7"), Some("3"), Some("A Local One")));
    assert_eq!((v["load_order_is_of_the_crash"].as_bool(), v["disabled_dlcs"][0].as_str()), (Some(false), Some("dlc/x.dlc")));
    assert_eq!((v["mods"][1]["workshop"].as_str(), v["mods"][2]["name"].as_str(), v["mods"][2]["workshop"].as_str()), (Some("7"), Some("Gone"), None));
    assert!(v["windows"].as_str().unwrap().contains("build "));
    assert!(!has(&r.files[1].1, b"Someone"));
    assert!(r.files[3].1.len() as u64 <= LOG_TAIL && r.files[3].1.starts_with(b"a line"));
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(r.zip().unwrap())).unwrap();
    assert_eq!(z.len(), 7);
    assert_eq!(z.by_index(0).unwrap().name(), "report.json");
    let _ = std::fs::remove_dir_all(&d);
}

/// Over real crash folders (read only): `STL_REAL_CRASHES=<the game's data folder> cargo test … -- --ignored --nocapture`
#[test]
#[ignore]
fn real_crashes() {
    let data = PathBuf::from(std::env::var("STL_REAL_CRASHES").expect("STL_REAL_CRASHES"));
    let installed = plugins::list().map(|p| p.0).unwrap_or_default();
    let s = Scrubber::for_this_computer();
    let all = folders(&data);
    let mut words: Vec<String> = ["path=", "appdata=", "userprofile="].map(String::from).to_vec();
    words.push(name_of(Path::new(&std::env::var("USERPROFILE").unwrap())).to_lowercase());
    words.extend(["USERNAME", "COMPUTERNAME"].iter().map(|v| std::env::var(v).unwrap().to_lowercase()));
    // as short as this, chance puts it into a dump
    words.retain(|w| w.len() >= 4);
    for f in all.iter().rev().take(12) {
        let t = std::time::Instant::now();
        let c = read(f, &installed);
        let r = report(&c, "", "test", &s).unwrap();
        let zip = r.zip().unwrap();
        let dump = r.files.iter().find(|x| x.0.ends_with(".dmp")).map(|x| &x.1);
        println!("{} {:08X} {:?} {:?} zip {} KB, {} ms", name_of(f), c.code, c.verdict, c.place.as_ref().map(|p| p.to_string()), zip.len() / 1024, t.elapsed().as_millis());
        for (name, b) in &r.files {
            let low = b.to_ascii_lowercase();
            for w in &words {
                assert!(!has(&low, w.as_bytes()) && !has(&low, &wide(w)), "{} has {w}", name);
            }
        }
        if let Some(d) = dump {
            if let Ok(out) = std::env::var("STL_SMALL_DUMPS") {
                std::fs::write(Path::new(&out).join(format!("{}.dmp", name_of(f))), d).unwrap();
            }
            let small = Dump::parse(d).unwrap();
            assert_eq!(small.stack(STACK).len(), c.stack.len());
            println!("    {} stack places; {:?}", c.stack.len(), r.files.iter().map(|x| (x.0.as_str(), x.1.len() / 1024)).collect::<Vec<_>>());
        }
    }
}
