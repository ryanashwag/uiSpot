//! "Copy details": what a failure in the message bar was, as text to paste into
//! a GitHub issue. Nothing is sent anywhere.

use std::path::Path;
use std::sync::Arc;

use crate::job::{Ran, Song, State};
use crate::privacy::{clean, Private};

/// How much of a technical cause is kept, from its end where the error is.
const CAUSE_LIMIT: usize = 2000;

/// A failure shown in the message bar, with what is behind it.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Failure {
    /// Just as the bar shows it.
    pub message: String,
    /// Empty when it is not about one song.
    pub title: String,
    pub artists: String,
    pub link: String,
    pub format: String,
    /// The settings it was really downloaded with.
    pub ran: Ran,
    pub cause: Arc<str>,
}

impl Failure {
    /// Why this song failed, if it did.
    pub fn of(song: &Song) -> Option<Failure> {
        let State::Failed(why) = &song.state else { return None };
        Some(Failure {
            message: format!("{}: {why}", song.label()),
            title: song.label(),
            artists: song.artists.clone(),
            link: spotify_link(&song.id),
            format: song.format.clone(),
            ran: song.ran.clone(),
            cause: song.cause.clone(),
        })
    }

    /// A failure of a whole download, of `link` if it was about one.
    pub fn job(message: &str, link: &str, format: &str, ran: Ran, cause: &str) -> Failure {
        Failure {
            message: message.into(),
            link: spotify_link(link),
            format: format.into(),
            ran,
            cause: cause.into(),
            ..Default::default()
        }
    }
}

/// Empty for what is not a Spotify link, such as a name that was typed.
fn spotify_link(id: &str) -> String {
    let link = id.starts_with("https://open.spotify.com/");
    if link { id.into() } else { String::new() }
}

/// What holds for this copy of uiSpot.
pub struct Facts {
    pub build: u64,
    pub windows: String,
    pub spotdl: String,
    pub ytdlp: String,
}

/// The version of a package bundled with the engine, from the name of the folder
/// that holds its details. Readable even when the engine will not start.
pub fn package_version(internal: &Path, package: &str) -> String {
    let prefix = format!("{package}-");
    let found = std::fs::read_dir(internal).into_iter().flatten().flatten().find_map(|entry| {
        let name = entry.file_name();
        let version = name.to_str()?.strip_prefix(&prefix)?.strip_suffix(".dist-info")?;
        Some(version.to_string())
    });
    found.unwrap_or_else(|| "unknown".into())
}

/// The names that must not be in the text, as this computer knows them.
pub fn private() -> Private {
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    // The profile folder is not always named like the user.
    let folder = var("USERPROFILE").and_then(|p| Some(Path::new(&p).file_name()?.to_str()?.into()));
    Private {
        users: [var("USERNAME"), folder].into_iter().flatten().collect(),
        computers: [var("COMPUTERNAME"), var("USERDOMAIN")].into_iter().flatten().collect(),
    }
}

/// The last `limit` characters, from the start of a line where there is one.
fn last_lines(text: &str, limit: usize) -> &str {
    let Some((at, _)) = text.char_indices().rev().nth(limit - 1) else { return text };
    let tail = &text[at..];
    if at == 0 || text[..at].ends_with('\n') {
        return tail;
    }
    tail.split_once('\n').map_or(tail, |(_, rest)| rest)
}

pub fn text(failure: &Failure, facts: &Facts, private: &Private) -> String {
    let mut lines = vec![
        format!("uiSpot {} (build {})", env!("CARGO_PKG_VERSION"), facts.build),
        facts.windows.clone(),
        format!("spotDL {}, yt-dlp {}", facts.spotdl, facts.ytdlp),
        format!(
            "Format: {}, quality: {}, file names: {}",
            failure.format, failure.ran.quality, failure.ran.name
        ),
        String::new(),
    ];
    for (label, value) in [
        ("Song", &failure.title),
        ("Artists", &failure.artists),
        ("Link", &failure.link),
        ("Message", &failure.message),
    ] {
        if !value.is_empty() {
            lines.push(format!("{label}: {value}"));
        }
    }
    // Cleaned before it is shortened, so that the cut cannot halve a secret.
    let cause = clean(failure.cause.trim_end(), private);
    if !cause.is_empty() {
        lines.push("Technical cause:".into());
        lines.push(last_lines(&cause, CAUSE_LIMIT).into());
    }
    // A code block, or GitHub would take "<folder>" for a tag and hide it.
    let body = lines.join("\n").replace("````", "'''");
    // And once more over the whole text, so that no line can slip past.
    clean(&format!("````text\n{body}\n````\n"), private)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            build: 7,
            windows: "Windows 11 25H2 (build 26300.1)".into(),
            spotdl: "4.6.0".into(),
            ytdlp: "2026.12.12".into(),
        }
    }

    fn ran() -> Ran {
        Ran { quality: "128k".into(), name: "artist-title".into() }
    }

    #[test]
    fn says_what_is_needed_and_hides_the_rest() {
        let failure = Failure {
            message: "Sneaky Snitch: Could not create the folder: Access is denied".into(),
            title: "Sneaky Snitch".into(),
            artists: "Kevin MacLeod".into(),
            link: "https://open.spotify.com/track/abc".into(),
            format: "mp3".into(),
            ran: ran(),
            cause: r"PermissionError: [WinError 5] Access is denied: 'C:\\Users\\bob\\Music'".into(),
        };
        let who = Private { users: vec!["bob".into()], ..Default::default() };
        let expected = format!(
            "````text\nuiSpot {} (build 7)\nWindows 11 25H2 (build 26300.1)\n\
             spotDL 4.6.0, yt-dlp 2026.12.12\nFormat: mp3, quality: 128k, file names: artist-title\n\n\
             Song: Sneaky Snitch\nArtists: Kevin MacLeod\nLink: https://open.spotify.com/track/abc\n\
             Message: Sneaky Snitch: Could not create the folder: Access is denied\n\
             Technical cause:\nPermissionError: [WinError 5] Access is denied: '<folder>'\n````\n",
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(text(&failure, &facts(), &who), expected);
    }

    #[test]
    fn an_imported_lists_link_is_never_copied() {
        let url = "uispot:import:0123456789abcdef";
        let failure = Failure {
            message: format!("{url}: no"),
            title: url.into(),
            artists: url.into(),
            cause: format!("ValueError: Not an imported list: '{url}'\n{url}").into(),
            ..Default::default()
        };
        let out = text(&failure, &facts(), &Private::default());
        assert!(!out.contains("uispot:") && !out.contains("0123456789abcdef"), "{out}");
        assert!(out.contains("Not an imported list: 'an imported list'"), "{out}");
    }

    #[test]
    fn a_job_failure_has_no_song() {
        let failure = Failure::job("Could not reach Spotify.", "some song name", "opus", ran(), "");
        let out = text(&failure, &facts(), &Private::default());
        assert!(!out.contains("Song:") && !out.contains("Link:") && !out.contains("cause"));
        assert!(out.contains("Format: opus") && out.ends_with("Spotify.\n````\n"));
    }

    #[test]
    fn a_long_cause_keeps_its_end_from_a_line_start() {
        assert_eq!(last_lines("abc", 3), "abc");
        assert_eq!(last_lines("one\ntwo\nsix", 7), "two\nsix");
        assert_eq!(last_lines("one\ntwo\nsix", 6), "six");
        // One line longer than the limit is cut anywhere: it is clean already.
        assert_eq!(last_lines("éabc", 2), "bc");

        // The cut would fall inside the address: cleaning first leaves no half.
        let secret = "https://example.org/a/SECRET".repeat(90);
        let cause = format!("{}\n{secret}\nthe end", "é ".repeat(3000));
        let failure = Failure::job("No.", "", "mp3", ran(), &cause);
        let out = text(&failure, &facts(), &Private::default());
        assert!(out.contains("the end\n````") && !out.contains("SECRET"), "{out}");
        let kept = out.split("Technical cause:\n").nth(1).unwrap();
        assert!(kept.chars().count() <= CAUSE_LIMIT + 6, "{}", kept.len());
    }

    #[test]
    fn versions_come_from_the_engines_folder() {
        let dir = std::env::temp_dir().join(format!("uispot-versions-{}", std::process::id()));
        for name in ["yt_dlp_ejs-0.9.0.dist-info", "yt_dlp-2026.12.12.dist-info", "yt_dlp"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        assert_eq!(package_version(&dir, "yt_dlp"), "2026.12.12");
        assert_eq!(package_version(&dir, "spotdl"), "unknown");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
