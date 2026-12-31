//! Handing a file to stellarismod.com's private bucket: the site gives an upload URL bound to the file's size and SHA-256, the file goes
//! straight to the bucket with a `PUT`, and the site then checks it. The bucket's keys stay on the site; no account or machine id is sent.
//! Used for recordings (`recordings`) and crash reports (`crashes`).

use crate::{net, site};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const TIMEOUT: i32 = 15_000;
const PUT_TIMEOUT: i32 = 120_000;

/// What the site made of the file.
#[derive(Debug, Clone, PartialEq)]
pub enum Handed {
    /// sent now
    Uploaded,
    /// the site has it already
    Stored,
    /// not something the site takes, and why
    Refused(String),
}

/// The site said to stop for now (it does not take such files, or has had enough for today): later files are not tried either.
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

/// Sends `bytes` through `/api/v1<endpoint>`; `about` is an object of what the site wants to know besides the size and checksum.
pub fn send(endpoint: &str, mut about: Value, bytes: &[u8], default_type: &str) -> Result<Handed> {
    about["size"] = json!(bytes.len());
    about["sha256"] = json!(Sha256::digest(bytes).iter().map(|x| format!("{x:02x}")).collect::<String>());
    let a = post(endpoint, &about)?;
    let ticket: Value = serde_json::from_slice(&a.body).unwrap_or(Value::Null);
    match (a.status, ticket["status"].as_str()) {
        (200, Some("stored")) => return Ok(Handed::Stored),
        (201, Some("upload")) => {}
        (400, _) => return Ok(Handed::Refused(site::api_error(&a).to_string())),
        // a site from before it took such files
        (404, _) => return Err(anyhow!(Stop(site::api_error(&a).to_string()))),
        _ => return Err(site::api_error(&a)),
    }
    let (id, url) = (ticket["id"].as_str().unwrap_or_default(), ticket["put_url"].as_str().unwrap_or_default());
    // a development build also takes a local stand-in for the bucket
    let local = cfg!(debug_assertions) && url.starts_with("http://127.0.0.1:");
    if !site::safe_segment(id, 64) || !(url.starts_with("https://") || local) {
        bail!("the site's upload ticket is not usable");
    }
    // the content type goes with the body; the rest as the site gave them (the checksum R2 checks the body against)
    let mut content_type = default_type.to_string();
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
    let put = net::send("PUT", url, &refs, Some((&content_type, bytes)), PUT_TIMEOUT, 64 * 1024)?;
    if !(200..300).contains(&put.status) {
        bail!("the bucket refused the upload ({})", put.status);
    }
    let done = post(&format!("{endpoint}/{id}/complete"), &json!({}))?;
    if done.status != 200 {
        return Err(site::api_error(&done));
    }
    Ok(Handed::Uploaded)
}
