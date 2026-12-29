//! Asks GitHub, once each time uiSpot opens, whether a newer version is out.
//! Nothing about the user is sent, nothing is installed, and any odd answer
//! means saying nothing.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde::Deserialize;

use crate::system;

/// For the whole question and its answer.
const LIMIT: Duration = Duration::from_secs(10);
const MOST_BYTES: usize = 256 * 1024;

/// Where GitHub says what the latest release is, for the download page `releases`.
fn api_url(releases: &str) -> Option<String> {
    let project = releases.strip_prefix("https://github.com/")?.strip_suffix("/releases/latest")?;
    Some(format!("https://api.github.com/repos/{project}/releases/latest"))
}

/// The address to ask. A debug build can be given another one for tests.
pub fn address(releases: &str) -> Option<String> {
    if cfg!(debug_assertions) {
        if let Ok(url) = std::env::var("UISPOT_RELEASE") {
            return Some(url);
        }
    }
    api_url(releases)
}

/// Three plain numbers, with or without a "v" before them.
fn version(text: &str) -> Option<[u64; 3]> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
    let mut number = || {
        let part = parts.next()?;
        // `parse` alone would take a sign.
        part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse().ok())?
    };
    let found = [number()?, number()?, number()?];
    parts.next().is_none().then_some(found)
}

/// The version GitHub's answer offers, if it is a release newer than `current`.
fn newer(answer: &[u8], current: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        draft: bool,
        prerelease: bool,
    }
    let release: Release = serde_json::from_slice(answer).ok()?;
    let found = version(&release.tag_name)?;
    if release.draft || release.prerelease || found <= version(current)? {
        return None;
    }
    let [major, minor, patch] = found;
    Some(format!("{major}.{minor}.{patch}"))
}

/// Asks `url` and returns the newer version, if there is one. Takes LIMIT at most.
pub fn ask(url: String, current: &str) -> Option<String> {
    let (send, answer) = mpsc::channel();
    // Windows' own time limits are for each step, not for all of them together.
    thread::spawn(move || send.send(system::get(&url, MOST_BYTES, LIMIT)));
    newer(&answer.recv_timeout(LIMIT).ok()??, current)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    fn answer(tag: &str) -> Vec<u8> {
        format!(r#"{{"tag_name":"{tag}","draft":false,"prerelease":false}}"#).into_bytes()
    }

    #[test]
    fn only_a_newer_release_of_plain_numbers() {
        assert_eq!(newer(&answer("v0.3.0"), "0.2.0").as_deref(), Some("0.3.0"));
        assert_eq!(newer(&answer("0.10.0"), "0.9.0").as_deref(), Some("0.10.0"));
        assert_eq!(newer(&answer("1.0.0"), "0.99.99").as_deref(), Some("1.0.0"));
        for tag in ["v0.2.0", "0.1.9", "0.3", "0.3.0.1", "0.3.0-beta", "vv0.3.0", "0.+3.0", "0..0",
            "99999999999999999999999.0.0", "latest", ""]
        {
            assert_eq!(newer(&answer(tag), "0.2.0"), None, "{tag}");
        }
        for odd in [
            r#"{"tag_name":"9.0.0","draft":true,"prerelease":false}"#,
            r#"{"tag_name":"9.0.0","draft":false,"prerelease":true}"#,
            r#"{"tag_name":"9.0.0"}"#,
            r#"{"message":"API rate limit exceeded"}"#,
            "<html>",
        ] {
            assert_eq!(newer(odd.as_bytes(), "0.2.0"), None, "{odd}");
        }
    }

    #[test]
    fn asks_about_the_project_of_the_download_page() {
        let repos = crate::RELEASES.replace("//github.com/", "//api.github.com/repos/");
        assert_eq!(api_url(crate::RELEASES), Some(repos));
        assert_eq!(api_url("https://example.com/releases/latest"), None);
    }

    /// A web server for one request. Returns its address and, later, what it was asked.
    fn server(response: Vec<u8>) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/latest", listener.local_addr().unwrap());
        let asked = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut part = [0; 512];
            while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                let read = stream.read(&mut part).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&part[..read]);
            }
            let _ = stream.write_all(&response);
            String::from_utf8_lossy(&request).into_owned()
        });
        (url, asked)
    }

    fn response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let head = format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        [head.as_bytes(), body].concat()
    }

    #[test]
    fn sends_nothing_about_anyone() {
        let ok = response("200 OK", "Set-Cookie: id=1\r\n", &answer("v0.3.0"));
        let (url, asked) = server(ok);
        assert_eq!(ask(url, "0.2.0").as_deref(), Some("0.3.0"));
        let request = asked.join().unwrap();
        let lines: Vec<&str> = request.trim_end().lines().collect();
        assert_eq!(lines[0], "GET /latest HTTP/1.1");
        assert!(lines.contains(&"User-Agent: uiSpot"), "{request}");
        // Nothing more than what any request needs.
        for line in &lines[1..] {
            let name = line.split(':').next().unwrap();
            assert!(["User-Agent", "Host", "Connection", "Accept"].contains(&name), "{request}");
        }
        assert!(!request.contains(env!("CARGO_PKG_VERSION")), "{request}");
    }

    #[test]
    fn any_other_answer_is_silence() {
        for status in ["403 Forbidden", "404 Not Found", "500 Oops"] {
            let (url, _) = server(response(status, "", &answer("v9.0.0")));
            assert_eq!(ask(url, "0.2.0"), None, "{status}");
        }
        // A redirect is not followed, even to a good answer.
        let (there, _) = server(response("200 OK", "", &answer("v9.0.0")));
        let location = format!("Location: {there}\r\n");
        let (url, _) = server(response("302 Found", &location, b""));
        assert_eq!(ask(url, "0.2.0"), None);
        // Too long to be what was asked for.
        let mut long = answer("v9.0.0");
        long.resize(MOST_BYTES + 1, b' ');
        let (url, _) = server(response("200 OK", "", &long));
        assert_eq!(ask(url, "0.2.0"), None);
        // Nobody there.
        assert_eq!(ask("http://127.0.0.1:1/latest".into(), "0.2.0"), None);
        assert_eq!(ask("ftp://example.com".into(), "0.2.0"), None);
    }
}
