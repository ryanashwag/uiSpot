//! What was typed or pasted: Spotify links, links that cannot be used, or the
//! name of a song. Only the plain links made here are ever downloaded.

use std::collections::HashSet;

/// One paste gives at most this many links.
pub const LIMIT: usize = 200;

const SPOTIFY: &str = "https://open.spotify.com/";
const SHORT: &str = "https://spotify.link/";
const KINDS: [&str; 4] = ["track", "album", "playlist", "artist"];
/// Addresses that count as links even without "https://".
const HOSTS: [&str; 11] = [
    "open.spotify.com",
    "spotify.link",
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
    "soundcloud.com",
    "www.soundcloud.com",
    "music.apple.com",
    "www.deezer.com",
];

/// Why a link is not used.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Refusal {
    YouTube,
    Liked,
    Podcast,
    Profile,
    OtherPage,
    OtherSite,
}

impl Refusal {
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::YouTube => "YouTube links can't be used here, only Spotify ones.",
            Refusal::Liked => {
                "Liked Songs are private. Copy them into a public playlist and paste its link."
            }
            Refusal::Podcast => "Podcasts can't be downloaded.",
            Refusal::Profile => "Profile links can't be used. Paste a playlist's own link.",
            Refusal::OtherPage => "That Spotify page is not a song, album, playlist or artist.",
            Refusal::OtherSite => "Only Spotify links work here.",
        }
    }
}

#[derive(PartialEq, Debug)]
pub enum Parsed {
    /// A song to search for.
    Name(String),
    Links(Links),
    Nothing,
}

#[derive(Default, PartialEq, Debug)]
pub struct Links {
    /// Plain links, without repeats.
    pub links: Vec<String>,
    /// One for each link that cannot be used.
    pub refused: Vec<Refusal>,
    pub repeats: usize,
    /// There were more than `LIMIT`.
    pub too_many: bool,
}

/// Words, also cut where a link begins inside one: a one-line box drops the
/// line breaks of a pasted list.
fn words(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for word in text.split_whitespace() {
        // Byte positions stay the same: only ASCII letters change case.
        let lower = word.to_ascii_lowercase();
        let mut cuts: Vec<usize> = ["http://", "https://", "spotify:"]
            .iter()
            .flat_map(|mark| lower.match_indices(mark).map(|(at, _)| at))
            .filter(|&at| at > 0)
            .collect();
        cuts.sort_unstable();
        let mut start = 0;
        for at in cuts {
            out.push(&word[start..at]);
            start = at;
        }
        out.push(&word[start..]);
    }
    out.iter()
        .map(|w| w.trim_matches(|c| "<>()[]{}\"',;.!".contains(c)))
        .filter(|w| !w.is_empty())
        .collect()
}

fn is_link(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    if let Some((scheme, _)) = lower.split_once("://") {
        return !scheme.is_empty() && scheme.bytes().all(|b| b.is_ascii_alphabetic());
    }
    if let Some(rest) = lower.strip_prefix("spotify:") {
        return rest.starts_with(|c: char| c.is_ascii_alphanumeric());
    }
    let host = lower.split(['/', '?', '#']).next().unwrap_or_default();
    // Also a lookalike such as open.spotify.com.example/track/1, to be refused.
    HOSTS.contains(&host) || (host.len() < lower.len() && HOSTS.iter().any(|h| host.contains(h)))
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A Spotify address in pieces: `["track", id]` and the like.
fn spotify_page(parts: &[&str]) -> Result<String, Refusal> {
    match parts {
        [kind, id] if KINDS.contains(kind) && plain_id(id) => Ok(format!("{SPOTIFY}{kind}/{id}")),
        // How playlist links used to look.
        ["user", _, "playlist", id] if plain_id(id) => Ok(format!("{SPOTIFY}playlist/{id}")),
        ["collection", ..] | ["user", _, "collection", ..] => Err(Refusal::Liked),
        ["episode" | "show", ..] => Err(Refusal::Podcast),
        ["user", ..] => Err(Refusal::Profile),
        _ => Err(Refusal::OtherPage),
    }
}

/// The plain form of one link.
pub fn canonical(link: &str) -> Result<String, Refusal> {
    let link = link.trim().split(['?', '#']).next().unwrap_or_default();
    if link.len() > 500 || !link.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Refusal::OtherSite);
    }
    if link.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("spotify:")) {
        let parts: Vec<&str> = link[8..].split(':').collect();
        return spotify_page(&parts);
    }
    let address = match link.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest,
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => rest,
        Some(_) => return Err(Refusal::OtherSite),
        None => link,
    };
    let (host, path) = address.split_once('/').unwrap_or((address, ""));
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    // Compared whole, so a lookalike, a user name or a port gets nowhere.
    match host.to_ascii_lowercase().as_str() {
        "open.spotify.com" => {
            if parts.first().is_some_and(|p| p.starts_with("intl-")) {
                parts.remove(0);
            }
            spotify_page(&parts)
        }
        "spotify.link" => match parts.as_slice() {
            [id] if plain_id(id) => Ok(format!("{SHORT}{id}")),
            _ => Err(Refusal::OtherPage),
        },
        "youtu.be" | "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" => {
            Err(Refusal::YouTube)
        }
        _ => Err(Refusal::OtherSite),
    }
}

/// The plain link of a playlist or album, or of a short link that may be one.
pub fn list_link(text: &str) -> Option<String> {
    let link = canonical(text).ok()?;
    matches!(kind(&link), "Playlist" | "Album" | "Spotify link").then_some(link)
}

/// What a plain link is, to show before its name is known.
pub fn kind(link: &str) -> &'static str {
    let path = link.strip_prefix(SPOTIFY).unwrap_or_default();
    match path.split('/').next() {
        Some("track") => "Song",
        Some("album") => "Album",
        Some("playlist") => "Playlist",
        Some("artist") => "Artist",
        _ => "Spotify link",
    }
}

pub fn parse(text: &str) -> Parsed {
    let words = words(text);
    if !words.iter().any(|w| is_link(w)) {
        let name = text.trim();
        return if name.is_empty() { Parsed::Nothing } else { Parsed::Name(name.into()) };
    }
    let mut out = Links::default();
    let mut seen = HashSet::new();
    for word in words.into_iter().filter(|w| is_link(w)) {
        match canonical(word) {
            Ok(link) if !seen.insert(link.clone()) => out.repeats += 1,
            Ok(_) if out.links.len() >= LIMIT => out.too_many = true,
            Ok(link) => out.links.push(link),
            Err(why) => out.refused.push(why),
        }
    }
    Parsed::Links(out)
}

/// The one line said about a paste, empty if every link was taken. `waiting` is
/// how many were left out because they are in the queue already.
pub fn report(found: &Links, added: usize, waiting: usize) -> String {
    let mut parts = Vec::new();
    let mut reasons: Vec<&str> = Vec::new();
    for refusal in &found.refused {
        if !reasons.contains(&refusal.reason()) {
            reasons.push(refusal.reason());
        }
    }
    let repeats = found.repeats + waiting;
    let skipped = found.refused.len();
    if skipped == 0 && repeats == 0 && !found.too_many {
        return String::new();
    }
    if added > 0 {
        parts.push(format!("Added {}.", count(added, "link")));
        if skipped > 0 {
            parts.push(format!("Skipped {skipped}: {}", reasons.join(" ")));
        }
    } else {
        parts.extend(reasons.iter().map(|r| r.to_string()));
    }
    if waiting > 0 && added == 0 {
        parts.push("Already waiting in the queue.".into());
    } else if repeats > 0 {
        parts.push(format!("Left out {}.", count(repeats, "repeat")));
    }
    if found.too_many {
        parts.push(format!("Only the first {LIMIT} links were taken."));
    }
    parts.join(" ")
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK: &str = "https://open.spotify.com/track/0JOk";

    fn links(text: &str) -> Links {
        match parse(text) {
            Parsed::Links(found) => found,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn links_are_made_plain() {
        for link in [
            TRACK,
            "http://open.spotify.com/track/0JOk?si=abc#x",
            "open.spotify.com/track/0JOk/",
            "HTTPS://OPEN.SPOTIFY.COM/intl-de/track/0JOk",
            "https://open.spotify.com/intl-pt-BR/track/0JOk",
            "spotify:track:0JOk",
            "<https://open.spotify.com/track/0JOk>,",
        ] {
            assert_eq!(links(link).links, [TRACK], "{link}");
        }
        for (link, plain) in [
            ("spotify:album:1a", "https://open.spotify.com/album/1a"),
            ("open.spotify.com/playlist/2b", "https://open.spotify.com/playlist/2b"),
            ("https://open.spotify.com/artist/3c", "https://open.spotify.com/artist/3c"),
            ("https://open.spotify.com/user/me/playlist/4d", "https://open.spotify.com/playlist/4d"),
            ("spotify:user:me:playlist:4d", "https://open.spotify.com/playlist/4d"),
            ("https://spotify.link/AbC1?x=1", "https://spotify.link/AbC1"),
        ] {
            assert_eq!(links(link).links, [plain], "{link}");
        }
    }

    #[test]
    fn links_that_cannot_be_used_say_why() {
        for (link, why) in [
            ("https://www.youtube.com/watch?v=dQw4w9WgXcQ", Refusal::YouTube),
            ("youtu.be/dQw4w9WgXcQ", Refusal::YouTube),
            ("https://music.youtube.com/playlist?list=PL1", Refusal::YouTube),
            ("https://open.spotify.com/collection/tracks", Refusal::Liked),
            ("spotify:user:me:collection", Refusal::Liked),
            ("https://open.spotify.com/episode/1", Refusal::Podcast),
            ("spotify:show:1", Refusal::Podcast),
            ("https://open.spotify.com/user/someone", Refusal::Profile),
            ("https://open.spotify.com/search/halo", Refusal::OtherPage),
            ("https://open.spotify.com/track/a-b", Refusal::OtherPage),
            ("https://open.spotify.com/track/1/2", Refusal::OtherPage),
            ("https://music.apple.com/us/album/x/1", Refusal::OtherSite),
            ("music.apple.com/us/album/x/1", Refusal::OtherSite),
            ("ftp://open.spotify.com/track/1", Refusal::OtherSite),
            ("https://open.spotify.com.evil.example/track/1", Refusal::OtherSite),
            ("https://evilopen.spotify.com/track/1", Refusal::OtherSite),
            ("https://open.spotify.com@evil.example/track/1", Refusal::OtherSite),
            ("https://evil.example@open.spotify.com/track/1", Refusal::OtherSite),
            ("https://open.spotify.com:8080/track/1", Refusal::OtherSite),
            ("https://evil.example/https%3A//open.spotify.com/track/1", Refusal::OtherSite),
        ] {
            let found = links(link);
            assert!(found.links.is_empty(), "{link}");
            assert_eq!(found.refused, [why], "{link}");
        }
    }

    #[test]
    fn glued_and_mixed_links_are_all_found() {
        let other = "https://open.spotify.com/album/9z";
        for text in [
            format!("{TRACK}{other}"),
            format!("{TRACK}?si=1{other}"),
            format!("{TRACK}spotify:album:9z"),
            format!("listen: {TRACK} and {other} please"),
            format!("{TRACK}\r\n{other}\n"),
        ] {
            assert_eq!(links(&text).links, [TRACK, other], "{text}");
        }
    }

    #[test]
    fn lookalikes_are_refused_not_searched_for() {
        for text in [
            "open.spotify.com.evil.example/track/1",
            "open.spotify.com@evil.example/track/1",
            "open.spotify.com:443/track/1",
        ] {
            assert_eq!(links(text).refused, [Refusal::OtherSite], "{text}");
        }
        assert!(matches!(parse("AC/DC Thunderstruck"), Parsed::Name(_)));
    }

    #[test]
    fn repeats_and_the_limit() {
        let found = links(&format!("{TRACK} {TRACK}?si=2 spotify:track:0JOk"));
        assert_eq!((found.links.len(), found.repeats), (1, 2));
        let many: String = (0..205).map(|i| format!("spotify:track:{i} ")).collect();
        let found = links(&many);
        assert_eq!((found.links.len(), found.too_many), (LIMIT, true));
        assert!(!links("spotify:track:1").too_many);
    }

    #[test]
    fn other_text_is_a_name() {
        for text in ["sneaky snitch", " Spotify: the song ", "will.i.am", "AC/DC", "spotify:"] {
            assert_eq!(parse(text), Parsed::Name(text.trim().into()), "{text}");
        }
        assert_eq!(parse("  "), Parsed::Nothing);
    }

    #[test]
    fn the_report_names_what_was_left_out() {
        let found = links("spotify:track:1 spotify:track:2 https://youtu.be/x");
        assert_eq!(
            report(&found, 2, 0),
            "Added 2 links. Skipped 1: YouTube links can't be used here, only Spotify ones."
        );
        assert_eq!(report(&links("spotify:track:1"), 1, 0), "");
        assert_eq!(report(&links("spotify:track:1"), 0, 1), "Already waiting in the queue.");
        assert_eq!(report(&links("youtu.be/x"), 0, 0), Refusal::YouTube.reason());
    }

    #[test]
    fn lists_are_told_from_songs() {
        assert!(list_link("spotify:playlist:1").is_some());
        assert!(list_link("https://spotify.link/AbC").is_some());
        assert!(list_link(TRACK).is_none() && list_link("Kevin MacLeod").is_none());
        assert_eq!(kind(TRACK), "Song");
    }
}
