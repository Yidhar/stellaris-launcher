//! A crash report on its way to the site and the bucket, both played by a listener in this process (a debug build takes a local bucket).

use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use stl_core::bucket::Stop;
use stl_core::crashes::{self, Scrubber};

/// Serves `n` requests with `answer(method and path, body) -> (status, body)`; returns what was asked.
fn serve(l: TcpListener, n: usize, answer: impl Fn(&str, &[u8]) -> (u16, String) + Send + 'static) -> std::thread::JoinHandle<Vec<(String, Vec<u8>, String)>> {
    std::thread::spawn(move || {
        let mut seen = vec![];
        for _ in 0..n {
            let (mut s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut first, mut head, mut len) = (String::new(), String::new(), 0usize);
            r.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                head += &line;
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let what = first.rsplit_once(' ').unwrap().0.to_string();
            let (status, text) = answer(&what, &body);
            if status == 0 {
                // the connection breaks before the answer
                seen.push((what, body, head));
                continue;
            }
            write!(s, "HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).unwrap();
            seen.push((what, body, head));
        }
        seen
    })
}

#[test]
fn sends_a_report_and_knows_a_closed_site() {
    let dir = std::env::temp_dir().join(format!("stl-crash-send-{}", std::process::id()));
    let folder = dir.join("stellaris_20261203_100000");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("meta.yml"), "AppVersion: 4.6.2\n").unwrap();
    std::fs::write(folder.join("error.log"), "[10:00:00] something\n").unwrap();
    let report = crashes::report(&crashes::read(&folder, &[]), "words", "9.9", &Scrubber::for_this_computer()).unwrap();
    let zip = report.zip().unwrap();
    let sha = Sha256::digest(&zip).iter().map(|b| format!("{b:02x}")).collect::<String>();

    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::env::set_var("STL_SITE", format!("http://127.0.0.1:{port}"));
    let again = l.try_clone().unwrap();
    let h = serve(l, 3, move |what, _| match what {
        "POST /api/v1/crashes" => (201, format!(r#"{{"status":"upload","id":"abc","put_url":"http://127.0.0.1:{port}/bucket/abc","headers":[["Content-Type","application/zip"],["x-amz-checksum-sha256","q"]]}}"#)),
        "PUT /bucket/abc" => (200, String::new()),
        "POST /api/v1/crashes/abc/complete" => (200, "{}".into()),
        other => panic!("{other}"),
    });
    report.send().unwrap();
    let seen = h.join().unwrap();
    let asked: serde_json::Value = serde_json::from_slice(&seen[0].1).unwrap();
    assert_eq!((asked["size"].as_u64(), asked["sha256"].as_str(), asked["game_version"].as_str()), (Some(zip.len() as u64), Some(sha.as_str()), Some("4.6.2")));
    assert_eq!(seen[1].1, zip);
    assert!(seen[1].2.contains("application/zip") && seen[1].2.contains("x-amz-checksum-sha256: q"));
    // no account goes along
    assert!(seen.iter().all(|s| !s.2.to_lowercase().contains("authorization") && !s.2.to_lowercase().contains("cookie")));

    // trouble on the way: the bucket fails once, and the answer to "complete" is lost although the site has noted it
    let (puts, completes) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let h = serve(again.try_clone().unwrap(), 6, move |what, _| match what {
        "POST /api/v1/crashes" if completes.load(SeqCst) > 0 => (200, r#"{"status":"stored"}"#.into()),
        "POST /api/v1/crashes" => (201, format!(r#"{{"status":"upload","id":"abc","put_url":"http://127.0.0.1:{port}/bucket/abc","headers":[]}}"#)),
        "PUT /bucket/abc" if puts.fetch_add(1, SeqCst) == 0 => (502, String::new()),
        "PUT /bucket/abc" => (200, String::new()),
        "POST /api/v1/crashes/abc/complete" if completes.fetch_add(1, SeqCst) == 0 => (0, String::new()),
        "POST /api/v1/crashes/abc/complete" => (409, r#"{"error":"done already"}"#.into()),
        other => panic!("{other}"),
    });
    report.send().unwrap();
    let seen = h.join().unwrap();
    assert_eq!(seen.iter().filter(|s| s.0.starts_with("PUT")).map(|s| s.1 == zip).collect::<Vec<_>>(), [true, true]);

    // a refusal of the bucket is not tried again
    let h = serve(again.try_clone().unwrap(), 2, move |what, _| match what {
        "POST /api/v1/crashes" => (201, format!(r#"{{"status":"upload","id":"abc","put_url":"http://127.0.0.1:{port}/bucket/abc","headers":[]}}"#)),
        _ => (403, String::new()),
    });
    assert!(report.send().unwrap_err().to_string().contains("403"));
    h.join().unwrap();

    // a site without the endpoint, and one that has had enough
    for status in [404u16, 503, 429] {
        let h = serve(again.try_clone().unwrap(), 1, move |_, _| (status, r#"{"error":"no"}"#.into()));
        assert!(report.send().unwrap_err().downcast_ref::<Stop>().is_some(), "{status}");
        h.join().unwrap();
    }
    let h = serve(again, 1, |_, _| (400, r#"{"error":"too large"}"#.into()));
    let e = report.send().unwrap_err();
    assert!(e.downcast_ref::<Stop>().is_none() && e.to_string() == "too large");
    h.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// To the real site: `STL_REAL_CRASH=<crash folder> STL_REPORT_OUT=<zip to keep> cargo test --test crash_send real -- --ignored`. The report
/// says `e2e-test` as the launcher's version, so that it can be found and deleted (from the bucket and the site's table).
#[test]
#[ignore]
fn sends_a_real_report_to_the_real_site() {
    let folder = std::path::PathBuf::from(std::env::var("STL_REAL_CRASH").expect("STL_REAL_CRASH"));
    let installed = stl_core::plugins::list().map(|p| p.0).unwrap_or_default();
    let report = crashes::report(&crashes::read(&folder, &installed), "端到端测试，可删除", "e2e-test", &Scrubber::for_this_computer()).unwrap();
    std::fs::write(std::env::var("STL_REPORT_OUT").expect("STL_REPORT_OUT"), report.zip().unwrap()).unwrap();
    report.send().unwrap();
    // the same file again: the site has it
    report.send().unwrap();
}
