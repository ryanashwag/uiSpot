//! Takes out of a text what its writer may not want to publish: local paths,
//! names, addresses and secrets. Pure: the names to hide are handed in.
//!
//! When in doubt more is removed. A message that loses a few words can still be
//! asked about; a name published on the web cannot be taken back.

use std::net::Ipv6Addr;

use crate::{import, links};

/// The names that tell whose computer this is.
#[derive(Default)]
pub struct Private {
    pub users: Vec<String>,
    pub computers: Vec<String>,
}

pub fn clean(text: &str, private: &Private) -> String {
    // An imported list's own link, wherever it appears.
    let text = import::scrub(text);
    // Links and paths first: they hold most of the rest.
    let text = links_and_paths(&text);
    let text = secrets(&text);
    let text = emails(&text);
    let text = hosts(&text);
    let text = ip_addresses(&text);
    names(&text, private)
}

/// True if `word` is at `at`, in any letter case.
fn starts(c: &[char], at: usize, word: &str) -> bool {
    let mut rest = c.iter().skip(at);
    word.chars().all(|w| rest.next().is_some_and(|c| c.eq_ignore_ascii_case(&w)))
}

// ---- Links and paths

fn links_and_paths(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < c.len() {
        if let Some((end, said)) = link_at(&c, i) {
            out.push_str(&said);
            i = end;
        } else if let Some((end, said)) = bare_at(&c, i) {
            // A name and password before the host go with it.
            if i > 0 && c[i - 1] == '@' {
                let user = |x: char| !x.is_whitespace() && !"\"'(<>".contains(x);
                out.truncate(out.trim_end_matches(user).len());
            }
            out.push_str(&said);
            i = end;
        } else if let Some(sure) = path_begins(&c, i) {
            let end = before_closer(&c, i, path_end(&c, i + sure));
            out.push_str(&said_path(&c[i..end].iter().collect::<String>()));
            i = end;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

/// The link starting at `i`: where it ends and what to say in its place. Only a
/// plain link to a Spotify song, album, playlist or artist is kept: any other
/// address may be signed, or be a proxy or a server of one's own.
fn link_at(c: &[char], i: usize) -> Option<(usize, String)> {
    if !c[i].is_ascii_alphabetic() {
        return None;
    }
    let mut after = i;
    while c.get(after).is_some_and(|x| x.is_ascii_alphanumeric() || "+.-".contains(*x)) {
        after += 1;
    }
    let encoded = starts(c, after, "%3a%2f%2f");
    // A file: address is a path.
    let file = after - i >= 4 && starts(c, after - 4, "file");
    if !encoded && (file || !starts(c, after, "://")) {
        return None;
    }
    let end = link_end(c, after);
    let link: String = c[i..end].iter().collect();
    Some((end, kept_or_hidden(&link)))
}

/// Where the address that runs on at `from` ends.
fn link_end(c: &[char], from: usize) -> usize {
    let mut end = from;
    while let Some(&x) = c.get(end) {
        let quote = x == '\'' && !c.get(end + 1).is_some_and(|n| n.is_alphanumeric());
        if x.is_whitespace() || quote || "\"<>`\\|".contains(x) {
            break;
        }
        end += 1;
    }
    while end > from && ".,;:!)]}".contains(c[end - 1]) {
        end -= 1;
    }
    end
}

fn kept_or_hidden(link: &str) -> String {
    let kept = links::canonical(link).ok().filter(|plain| plain.starts_with(SPOTIFY));
    kept.unwrap_or_else(|| "<link>".into())
}

/// A host with a path but no scheme, as in "rr2.googlevideo.com/videoplayback",
/// the slash also written as %2F.
fn bare_at(c: &[char], i: usize) -> Option<(usize, String)> {
    let joined = i > 0 && ".-_/\\".contains(c[i - 1]);
    if !c[i].is_ascii_alphanumeric() || joined || !breaks_before(c, i) {
        return None;
    }
    let run = |mut at: usize, part: fn(&char) -> bool| {
        while c.get(at).is_some_and(part) {
            at += 1;
        }
        at
    };
    let label = |x: &char| x.is_ascii_alphanumeric() || "-_".contains(*x);
    let mut at = run(i, label);
    let mut labels = vec![&c[i..at]];
    while c.get(at) == Some(&'.') && c.get(at + 1).is_some_and(char::is_ascii_alphanumeric) {
        let end = run(at + 1, label);
        labels.push(&c[at + 1..end]);
        at = end;
    }
    let port = c.get(at) == Some(&':') && c.get(at + 1).is_some_and(char::is_ascii_digit);
    if port {
        at = run(at + 1, char::is_ascii_digit);
    }
    let host = match labels.as_slice() {
        // A name of one part is a host only with a port, as in "nas:5000".
        [only] => port && only.iter().any(char::is_ascii_alphabetic),
        [.., last] => {
            let ending = last.len() >= 2 && last.iter().all(char::is_ascii_alphabetic);
            let number = |part: &&[char]| part.iter().all(char::is_ascii_digit);
            ending || (labels.len() == 4 && labels.iter().all(number))
        }
        [] => false,
    };
    if !host || !(c.get(at) == Some(&'/') || starts(c, at, "%2f")) {
        return None;
    }
    let end = link_end(c, at);
    let link: String = c[i..end].iter().collect();
    Some((end, kept_or_hidden(&link)))
}

const SPOTIFY: &str = "https://open.spotify.com/";

/// True if a word may begin at `i`. After an escape such as the "\n" of a
/// quoted text one does too.
fn breaks_before(c: &[char], i: usize) -> bool {
    let hex = |k: usize| c[k].is_ascii_hexdigit();
    i == 0
        || !c[i - 1].is_alphanumeric()
        || (i >= 2 && c[i - 2] == '\\')
        || (i >= 3 && c[i - 3] == '%' && hex(i - 2) && hex(i - 1))
}

/// If a local path starts at `i`, how many characters of it are certain.
fn path_begins(c: &[char], i: usize) -> Option<usize> {
    let at = |k: usize| c.get(i + k).copied();
    let before = i.checked_sub(1).map(|k| c[k]);
    let opens = before.is_none_or(|b| b.is_whitespace() || "\"'(=:[{,".contains(b));

    // C:\ and C:/, also written as %3A.
    if c[i].is_ascii_alphabetic() && at(1) == Some(':') && at(2) == Some('\\') {
        return Some(2);
    }
    let slashed = at(2) == Some('/') || starts(c, i + 2, "%5c") || starts(c, i + 2, "%2f");
    let drive = (at(1) == Some(':') && slashed) || starts(c, i + 1, "%3a");
    if c[i].is_ascii_alphabetic() && drive && breaks_before(c, i) {
        return Some(2);
    }
    if breaks_before(c, i) {
        // A path cut short, or written without its drive.
        const WORDS: [&str; 9] = [
            "users\\", "users/", "users%5c", "users%2f", "appdata\\", "appdata/", "appdata%5c",
            "appdata%2f", "file%3a",
        ];
        if let Some(word) = WORDS.iter().find(|word| starts(c, i, word)) {
            return Some(word.len());
        }
        // "file:" is a path only if one follows: not in "save the file: ...".
        if starts(c, i, "file:") && at(5).is_some_and(|n| !n.is_whitespace() && !"\"'".contains(n)) {
            return Some(5);
        }
    }
    // %5C%5Cserver, or \Users written the same way.
    if starts(c, i, "%5c%5c") || starts(c, i, "%2f%2f") {
        return Some(6);
    }
    if opens && starts(c, i, "%5c") {
        return Some(3);
    }
    // \\server\share, with each backslash possibly written twice.
    let first = c[i];
    if (first == '\\' || first == '/') && at(1) == Some(first) {
        let slashes = c[i..].iter().take_while(|&&x| x == first).count();
        let next = c.get(i + slashes).copied();
        let named = next.is_some_and(|n| n.is_alphanumeric() || "?._-$".contains(n));
        let here = if first == '\\' {
            breaks_before(c, i) && before != Some('\\')
        } else {
            // Not a comment or the "//" of some link.
            let mut word = c[i + slashes..].iter().take_while(|x| !x.is_whitespace());
            opens && before != Some(':') && word.any(|&x| x == '/')
        };
        if named && here {
            return Some(slashes + usize::from(matches!(next, Some('?' | '.'))));
        }
    }
    if !opens {
        return None;
    }
    // %USERPROFILE%\...
    if first == '%' {
        let name = c[i + 1..].iter().take_while(|x| x.is_ascii_alphanumeric() || **x == '_').count();
        if name > 0 && at(name + 1) == Some('%') && matches!(at(name + 2), Some('\\' | '/')) {
            return Some(name + 3);
        }
    }
    // \Music\..., from the top of the current drive.
    if first == '\\' && at(1).is_some_and(|n| !n.is_whitespace()) {
        let name = c[i + 1..].iter().take_while(|&&x| !"\\/\"'\n\r<>|*?:".contains(x)).count();
        if name >= 2 && c.get(i + 1 + name) == Some(&'\\') {
            return Some(1);
        }
    }
    [".\\", "..\\", "~\\", "~/"].iter().find(|w| starts(c, i, w)).map(|w| w.len())
}

/// A path runs on through spaces, as folder names have them, up to a character
/// no file name can hold or the end of the line.
fn path_end(c: &[char], from: usize) -> usize {
    let mut end = from;
    while let Some(&x) = c.get(end) {
        // "C:\" further on is part of it too; "file.py:12" is where it stops.
        let colon = x == ':' && !matches!(c.get(end + 1), Some('\\' | '/'));
        if colon || "\"<>|*?\n\r\t".contains(x) {
            break;
        }
        end += 1;
    }
    end
}

/// Gives back what follows a quoted or bracketed path on its line.
fn before_closer(c: &[char], start: usize, end: usize) -> usize {
    let closer = match start.checked_sub(1).map(|k| c[k]) {
        Some('\'') => '\'',
        Some('(') => ')',
        Some('[') => ']',
        Some('{') => '}',
        _ => return end,
    };
    let Some(found) = c[start..end].iter().rposition(|&x| x == closer).map(|k| start + k) else {
        return end;
    };
    let rest = &c[found + 1..end];
    // An apostrophe inside a folder's name is not the end of the path.
    let inside = rest.iter().any(|&x| x == '\\' || x == '/')
        || rest.first().is_some_and(|x| x.is_alphanumeric());
    if inside {
        end
    } else {
        found
    }
}

/// Which file of a library it was is the same on every computer, and useful.
fn said_path(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    let file = ["site-packages", "_internal"].iter().find_map(|folder| {
        let rest = &path[lower.rfind(folder)? + folder.len()..];
        let file = rest.trim_start_matches(['\\', '/']);
        let plain = |x: char| x.is_ascii_alphanumeric() || "_.\\/-".contains(x);
        (file.len() < rest.len() && file.ends_with(".py") && file.chars().all(plain)).then_some(file)
    });
    match file {
        Some(file) => format!("<folder>\\{file}"),
        None => "<folder>".into(),
    }
}

// ---- Secrets

/// Goes through the runs of characters that `part` accepts, putting what `say`
/// answers in their place. It is told the characters on either side.
fn replace_runs(
    text: &str,
    part: impl Fn(char) -> bool,
    say: impl Fn(&str, Option<char>, Option<char>) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(&part) {
        out.push_str(&rest[..start]);
        let before = out.chars().next_back();
        rest = &rest[start..];
        let end = rest.find(|c| !part(c)).unwrap_or(rest.len());
        let (run, after) = rest.split_at(end);
        match say(run, before, after.chars().next()) {
            Some(said) => out.push_str(&said),
            None => out.push_str(run),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Names of values that grant access or say who is asking, as in "sig=abc" or
/// "'key': 'abc'". Longer names that end in one of `ENDS` count too.
const NAMED: [&str; 22] = [
    "sig", "signature", "lsig", "token", "auth", "key", "apikey", "password", "passwd", "pwd",
    "secret", "credential", "credentials", "session", "sessionid", "sid", "ip", "sp_dc", "sp_t",
    "visitor_data", "visitordata", "client_id",
];
/// As in "accessToken", "client_secret" or "Set-Cookie".
const ENDS: [&str; 6] = ["token", "session", "signature", "apikey", "credential", "credentials"];
/// The same, where the value may hold spaces, so all of the line goes with it.
const WHOLE: [&str; 6] = ["authorization", "cookie", "cookies", "password", "passwd", "secret"];

/// Whether what `name` is given must go, and if so whether all of it.
fn telling(name: &str) -> Option<bool> {
    let lower = name.to_ascii_lowercase();
    if WHOLE.iter().any(|end| lower.ends_with(end)) {
        return Some(true);
    }
    // "api_key", "x-api-key" or "sessionKey", but not "monkey".
    let key = lower.strip_suffix("key").is_some_and(|rest| {
        rest.ends_with(['_', '-']) || (!rest.is_empty() && name.as_bytes()[rest.len()] == b'K')
    });
    let known = NAMED.contains(&lower.as_str()) || ENDS.iter().any(|end| lower.ends_with(end));
    (known || key).then_some(false)
}

/// Where the value that may follow the name ending at `from` starts and ends.
fn value_after(line: &str, from: usize, whole: bool) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let run = |mut at: usize, what: &[u8]| {
        while bytes.get(at).is_some_and(|b| what.contains(b)) {
            at += 1;
        }
        at
    };
    // Quotes, escaped or not, and spaces may stand before the colon.
    let colon = run(from, b"\"'\\ \t");
    let separator = *bytes.get(colon)?;
    if !matches!(separator, b':' | b'=') || bytes.get(colon + 1) == Some(&b':') {
        return None;
    }
    let mut at = run(colon + 1, b" \t");
    let quoted = |at: usize| matches!(bytes.get(run(at, b"\\")), Some(b'"' | b'\''));
    // b'...' as Python writes bytes.
    if matches!(bytes.get(at), Some(b'b' | b'r' | b'u')) && quoted(at + 1) {
        at += 1;
    }
    if quoted(at) {
        let quote = run(at, b"\\");
        let escapes = quote - at;
        // The closing one is escaped as the opening one is.
        let mut slashes = 0;
        for (end, &b) in bytes.iter().enumerate().skip(quote + 1) {
            let closes = if escapes == 0 { slashes % 2 == 0 } else { slashes == escapes };
            if b == bytes[quote] && closes {
                return Some((quote + 1, end - escapes));
            }
            slashes = if b == b'\\' { slashes + 1 } else { 0 };
        }
        return Some((quote + 1, line.len()));
    }
    // A list or a table of them goes to the end of the line.
    if whole || matches!(bytes.get(at), Some(b'{' | b'[')) {
        return Some((at, line.len()));
    }
    let ends = |c: char| c.is_whitespace() || "\"',;&}<>".contains(c);
    Some((at, line[at..].find(ends).map_or(line.len(), |k| at + k)))
}

/// Replaces the value given to each telling name, and what follows "Bearer".
fn values(line: &str) -> String {
    let name = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let (mut done, mut at) = (0, 0);
    while at < bytes.len() {
        if !name(bytes[at]) {
            at += 1;
            continue;
        }
        let end = at + bytes[at..].iter().position(|&b| !name(b)).unwrap_or(bytes.len() - at);
        // Not within what has been removed already.
        let value = telling(&line[at..end]).and_then(|whole| value_after(line, end, whole));
        if let Some((from, to)) = value.filter(|&(from, to)| from >= done && to > from) {
            out.push_str(&line[done..from]);
            out.push_str("<removed>");
            done = to;
        }
        at = end;
    }
    out.push_str(&line[done..]);
    match out.to_ascii_lowercase().find("bearer ") {
        Some(found) => format!("{} <removed>", out[..found + 6].trim_end()),
        None => out,
    }
}

/// Replaces the value of "host=", as urllib3 puts it.
fn named_host(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let mut out = String::with_capacity(line.len());
    let mut done = 0;
    for (at, found) in lower.match_indices("host=") {
        let mut start = at + found.len();
        start += line[start..].len() - line[start..].trim_start_matches(['\'', '"']).len();
        let ends = |c: char| c.is_whitespace() || "\"',;)(<>".contains(c);
        let end = line[start..].find(ends).map_or(line.len(), |k| start + k);
        if start >= done && end > start && !public(&line[start..end]) {
            out.push_str(&line[done..start]);
            out.push_str("<host>");
            done = end;
        }
    }
    out.push_str(&line[done..]);
    out
}

fn secrets(text: &str) -> String {
    let by_line = |text: &str, change: fn(&str) -> String| {
        text.split('\n').map(change).collect::<Vec<_>>().join("\n")
    };
    let text = by_line(text, named_host);
    let word = |c: char| !c.is_whitespace() && !"\"'<>(),`".contains(c);
    let text = replace_runs(&text, word, |run, before, _| {
        // The part of a link after its host, as in "url: /videoplayback/...".
        let mut letters = run.chars();
        let rooted = letters.next() == Some('/') && letters.next().is_some_and(char::is_alphanumeric);
        let opens = before.is_none_or(|b| b.is_whitespace() || "\"'(:=".contains(b));
        if rooted && opens {
            return Some("<link>".into());
        }
        // A login token in three parts: "eyJ" is how its JSON begins in base64.
        if run.len() >= 20 && run.contains("eyJ") {
            return Some("<code>".into());
        }
        let lower = run.to_ascii_lowercase();
        // A name and password before a host.
        if let Some(at) = run.find('@') {
            if run[..at].contains(':') {
                return Some("<login>".into());
            }
        }
        // A query without its address still says what was asked, and by whom.
        let written = lower.contains("%3f") && lower.contains("%3d");
        if written || (run.contains('&') && run.contains('=')) {
            return Some("<query>".into());
        }
        let run = match run.find('?') {
            Some(at) if run[at..].contains('=') => &run[..at],
            _ => run,
        };
        Some(long_codes(run))
    });
    // Last, so that a whole link goes rather than only the values in it.
    by_line(&text, values)
}

/// Tokens and signatures: long runs of letters and digits mean nothing to a
/// reader.
fn long_codes(text: &str) -> String {
    let part = |c: char| c.is_ascii_alphanumeric() || "_+=%-".contains(c);
    replace_runs(text, part, |run, _, _| {
        let code = run.len() >= 40
            && run.bytes().any(|b| b.is_ascii_digit())
            && run.bytes().any(|b| b.is_ascii_alphabetic());
        code.then(|| "<code>".into())
    })
}

// ---- Addresses

fn emails(text: &str) -> String {
    let part = |c: char| c.is_alphanumeric() || "._%+-@".contains(c);
    replace_runs(text, part, |run, _, _| {
        let core = run.trim_end_matches(['.', '-', '+']);
        // "@property" alone is code, not an address.
        let at = core.find('@').is_some_and(|at| at > 0 && at + 1 < core.len());
        let encoded = core.contains("%40") && core.contains('.');
        (at || encoded).then(|| format!("<e-mail>{}", &run[core.len()..]))
    })
}

/// The well-known services uiSpot asks, whose names say where it went wrong.
const PUBLIC: [&str; 10] = [
    "spotify.com", "spotifycdn.com", "scdn.co", "youtube.com", "youtu.be", "googleapis.com",
    "soundcloud.com", "github.com", "pypi.org", "lrclib.net",
];

fn public(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    PUBLIC.iter().any(|site| host == *site || host.ends_with(&format!(".{site}")))
}

/// Endings that make a dotted word a host rather than a file or a Python name.
const ENDINGS: [&str; 27] = [
    "com", "org", "net", "io", "local", "lan", "home", "internal", "arpa", "info", "biz", "de",
    "uk", "fr", "nl", "es", "pl", "ru", "cn", "jp", "br", "au", "ch", "se", "eu", "dev", "cloud",
];

/// Host names written without a link, such as a proxy's.
fn hosts(text: &str) -> String {
    let part = |c: char| c.is_alphanumeric() || ".-_".contains(c);
    replace_runs(text, part, |run, _, _| {
        let name = run.trim_matches(['.', '-']);
        let (rest, ending) = name.rsplit_once('.')?;
        let host = !rest.is_empty()
            && ENDINGS.contains(&ending.to_ascii_lowercase().as_str())
            && !public(name);
        host.then(|| run.replace(name, "<host>"))
    })
}

fn ip_addresses(text: &str) -> String {
    // IPv6 first, as one may end in an IPv4 address.
    let part = |c: char| c.is_ascii_hexdigit() || ":.%".contains(c);
    let text = replace_runs(text, part, ipv6);
    let dotted = |c: char| c.is_ascii_digit() || c == '.';
    replace_runs(&text, dotted, |run, _, _| {
        let address = run.trim_matches('.');
        let number = |p: &str| (1..=3).contains(&p.len()) && p.parse::<u8>().is_ok();
        let found = address.split('.').count() == 4 && address.split('.').all(number);
        found.then(|| run.replace(address, "<ip address>"))
    })
}

/// An IPv6 or network card address in a run that may have a label before it, as
/// in "addr:fe80::1".
fn ipv6(run: &str, before: Option<char>, after: Option<char>) -> Option<String> {
    let body = run.split('%').next().unwrap_or_default();
    let after = if body.len() < run.len() { Some('%') } else { after };
    let mut start = 0;
    loop {
        if body[start..].starts_with(':') && !body[start..].starts_with("::") {
            start += 1;
        }
        let mut address = body[start..].trim_end_matches('.');
        if address.ends_with(':') && !address.ends_with("::") {
            address = &address[..address.len() - 1];
        }
        let previous = if start == 0 { before } else { body[..start].chars().next_back() };
        // "std::fs" is not one, though "d::f" alone would be.
        let alone = !previous.is_some_and(char::is_alphanumeric)
            && !after.is_some_and(char::is_alphanumeric);
        let digits = address.bytes().filter(u8::is_ascii_hexdigit).count();
        let card = address.split(':').count() == 6
            && address.split(':').all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()));
        // "::1" has but the one digit.
        let enough = digits >= 2 || (digits == 1 && address.starts_with("::"));
        if alone && enough && (address.parse::<Ipv6Addr>().is_ok() || card) {
            let rest = &body[start + address.len()..];
            return Some(format!("{}<ip address>{rest}", &body[..start]));
        }
        start += body[start..].find(':')? + 1;
    }
}

// ---- Names

fn names(text: &str, private: &Private) -> String {
    let mut text = text.to_string();
    for (list, said) in [(&private.users, "<user>"), (&private.computers, "<computer>")] {
        let mut list: Vec<&String> = list.iter().collect();
        // The longer one first, so that a shorter one does not cut it up.
        list.sort_by_key(|name| std::cmp::Reverse(name.len()));
        for name in list {
            text = hide(&text, name, said);
        }
    }
    text
}

/// Replaces `name` where it stands as a word of its own, in any letter case. A
/// name of one letter would take every "a" with it, so it goes only where the
/// text says that a name follows; paths are removed whole anyway. The Spotify
/// links that were kept stay whole.
fn hide(text: &str, name: &str, said: &str) -> String {
    let wanted: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    if wanted.is_empty() {
        return text.into();
    }
    // Windows' short form of a folder: "Johnny Appleseed" is also "JOHNNY~1".
    let short: Vec<char> = wanted.iter().filter(|c| c.is_alphanumeric()).take(6).copied().collect();

    let c: Vec<char> = text.chars().collect();
    let same = |at: usize, word: &[char]| {
        let part = c.get(at..at + word.len());
        part.is_some_and(|p| p.iter().zip(word).all(|(a, b)| a.to_lowercase().eq([*b])))
    };
    let ends = |at: usize| c.get(at).is_none_or(|x| !x.is_alphanumeric());
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < c.len() {
        if starts(&c, i, SPOTIFY) {
            while c.get(i).is_some_and(|x| !x.is_whitespace()) {
                out.push(c[i]);
                i += 1;
            }
            continue;
        }
        let begins = i == 0 || !c[i - 1].is_alphanumeric();
        let tilde = i + short.len();
        let length = if begins
            && !short.is_empty()
            && same(i, &short)
            && c.get(tilde) == Some(&'~')
            && c.get(tilde + 1).is_some_and(char::is_ascii_digit)
        {
            short.len() + 2
        } else if begins
            && same(i, &wanted)
            && ends(i + wanted.len())
            && (wanted.len() > 1 || introduced(&out) || after_domain(&out, &c[i + wanted.len()..]))
        {
            wanted.len()
        } else {
            out.push(c[i]);
            i += 1;
            continue;
        };
        if said == "<user>" {
            hide_domain(&mut out);
        }
        out.push_str(said);
        i += length;
    }
    out
}

/// In "DOMAIN\name" the part before names a computer or an employer.
fn hide_domain(out: &mut String) {
    let domain = out.trim_end_matches('\\');
    if domain.len() == out.len() {
        return;
    }
    let start = domain.trim_end_matches(|c: char| c.is_alphanumeric() || "-_".contains(c)).len();
    if start < domain.len() {
        let slashes = out[domain.len()..].to_string();
        out.truncate(start);
        out.push_str("<computer>");
        out.push_str(&slashes);
    }
}

/// True for "DOMAIN\name" that is not part of a longer path or a file's name.
fn after_domain(before: &str, after: &[char]) -> bool {
    let domain = before.trim_end_matches('\\');
    let named = domain.ends_with(|c: char| c.is_alphanumeric() || "-_".contains(c));
    let goes_on = match after {
        ['\\' | '/', ..] => true,
        ['.', next, ..] => next.is_alphanumeric(),
        _ => false,
    };
    domain.len() < before.len() && named && !goes_on
}

/// True if the text so far ends as in "user=" or "host: ".
fn introduced(before: &str) -> bool {
    let before = before.trim_end_matches(['=', ':', '\'', '"', ' ', '\t']);
    // Only its end is looked at: the text may be long.
    let from = before.char_indices().rev().nth(15).map_or(0, |(at, _)| at);
    let before = before[from..].to_lowercase();
    ["user", "username", "computer", "computername", "host", "hostname"].iter().any(|word| {
        let rest = before.strip_suffix(word);
        rest.is_some_and(|rest| !rest.ends_with(|c: char| c.is_alphanumeric()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private() -> Private {
        Private {
            users: vec!["Alice Smith".into(), "alice".into()],
            computers: vec!["HOME-PC".into()],
        }
    }

    fn cleaned(text: &str) -> String {
        clean(text, &private())
    }

    #[test]
    fn folders_by_variable_and_login_tokens() {
        assert_eq!(cleaned(r"in %USERPROFILE%\Private\a.mp3"), "in <folder>");
        assert_eq!(cleaned("got eyJhbGciOiJI.eyJzdWIiOiJT.c2VjcmV0 back"), "got <code> back");
        assert_eq!(cleaned("100% done, 50%/s"), "100% done, 50%/s");
    }

    /// None of the words that give someone away may be left.
    fn gone(text: &str) -> String {
        let out = cleaned(text);
        let lower = out.to_lowercase();
        for word in ["alice", "smith", "home-pc", "secret", "c:\\", "private share", "music folder"] {
            assert!(!lower.contains(word), "{word:?} left of {text:?}: {out:?}");
        }
        assert_eq!(cleaned(&out), out, "cleaning twice changes nothing");
        out
    }

    /// The cases asked for in review.
    #[test]
    fn what_a_review_asked_for() {
        for (text, expected) in [
            (
                "YT-DLP download error - https://rr2---sn-x.googlevideo.com/videoplayback/expire/123/signature/SECRET",
                "YT-DLP download error - <link>",
            ),
            (
                "[https @ 0001] Opening 'https://cdn.example.org/audio/SECRET/file.m4a' for reading",
                "[https @ 0001] Opening '<link>' for reading",
            ),
            (
                "HTTPSConnectionPool(host='proxy.example.org', port=443): /api?access_token=SECRET",
                "HTTPSConnectionPool(host='<host>', port=443): <link>",
            ),
            ("ProxyError: http://alice:SECRET@192.0.2.7:8080", "ProxyError: <link>"),
            (
                "{'Authorization': 'Bearer SECRET', 'Cookie': 'SID=SECRET'}",
                "{'Authorization': '<removed>', 'Cookie': '<removed>'}",
            ),
            (r"FFmpegError: file:C:\Users\Alice Smith\Music Folder\song.mp3", "FFmpegError: <folder>"),
            (
                r#"File "C:\\Users\\ALICES~1\\AppData\\Local\\Temp\\_MEI123\\lib.py", line 42"#,
                r#"File "<folder>", line 42"#,
            ),
            (r"PermissionError: '\\?\UNC\HOME-PC\Private Share\song.mp3'", "PermissionError: '<folder>'"),
            ("file:///C:/Users/Alice%20Smith/My%20Music/song.wav", "<folder>"),
            (
                "Connection to [fe80::1234%12]:443 failed, ::ffff:192.0.2.7",
                "Connection to [<ip address>]:443 failed, <ip address>",
            ),
            ("https%3A%2F%2Fcdn.example.org%2Fa%3Fsig%3DSECRET", "<link>"),
            (r"DOMAIN\Alice <alice+music@example.org>", r"<computer>\<user> <<e-mail>>"),
        ] {
            assert_eq!(gone(text), expected, "{text}");
            gone(&format!("before {text} after\nnext line"));
        }
    }

    #[test]
    fn drive_paths() {
        for path in [
            r"C:\Users\Alice Smith\Music\secret.mp3",
            r"c:\users\ALICE SMITH\music\secret.mp3",
            "C:/Users/Alice Smith/Music/secret.mp3",
            r"C:\\Users\\Alice Smith\\Music\\secret.mp3",
            r"D:\My Secret Stuff (2024), more\a b.mp3",
            r"C:\Users\ALICES~1\AppData\Local\Temp\secret",
            r"\\?\C:\Users\Alice Smith\secret",
            r"\\nas\secret share\Alice Smith\a.mp3",
            r"\\\\nas\\secret\\a.mp3",
            "//nas/secret/a.mp3",
            "file:///C:/Users/Alice%20Smith/secret.mp3",
            "file://nas/secret/a.mp3",
            "FILE:///c:/Users/Alice Smith/My secret.mp3",
            "C%3A%5CUsers%5CAlice%20Smith%5Csecret",
            r"\Users\Alice Smith\secret",
            r"\My Secret Folder\a.mp3",
            r"..\secret\a.mp3",
            r"Users\Alice Smith\secret.txt",
            "/c/Users/Alice Smith/secret.txt",
        ] {
            let out = gone(path);
            assert!(out.contains("<folder>") && !out.to_lowercase().contains("stuff"), "{out}");
            gone(&format!("Could not open {path}"));
            gone(&format!("Could not open '{path}': denied"));
            gone(&format!("Could not open \"{path}\" for {path}"));
            gone(&format!("first line\n{path}\nlast line"));
        }
    }

    #[test]
    fn what_follows_a_path_is_kept_where_it_is_safe() {
        assert_eq!(
            cleaned(r"[WinError 5] Access is denied: 'C:\\Users\\a\\b' -> 'D:\\c' (again)"),
            "[WinError 5] Access is denied: '<folder>' -> '<folder>' (again)"
        );
        assert_eq!(cleaned(r#"open "C:\a b\c" failed"#), r#"open "<folder>" failed"#);
        assert_eq!(cleaned(r"C:\x\y.py:123: Warning"), "<folder>:123: Warning");
        assert_eq!(cleaned("next\nline"), "next\nline");
        // An apostrophe in a name does not end the path.
        assert_eq!(cleaned(r"saved to 'C:\Kids' Songs\Sean O'Neil\a.mp3' now"), "saved to '<folder>' now");
        // Two paths, one after the other.
        assert_eq!(cleaned(r"C:\one.txt and D:\secret\two"), "<folder>");
    }

    #[test]
    fn library_files_stay_readable() {
        assert_eq!(
            cleaned(r"in f, line 4 of C:\Users\Alice Smith\v\Lib\site-packages\yt_dlp\YoutubeDL.py"),
            r"in f, line 4 of <folder>\yt_dlp\YoutubeDL.py"
        );
        assert_eq!(cleaned(r"D:\app\engine\_internal\spotdl\x.py"), r"<folder>\spotdl\x.py");
        // Anything else under such a folder does not.
        assert_eq!(cleaned(r"D:\_internal\My Secret.mp3"), "<folder>");
        // The engine's own tracebacks name files relative to itself.
        let line = r"in _download, line 7 of spotdl\providers\audio\base.py";
        assert_eq!(cleaned(line), line);
    }

    #[test]
    fn only_plain_spotify_links_stay() {
        for link in [
            "https://open.spotify.com/track/4pDVTrGQcpUiJ9QFhkat4n",
            "https://open.spotify.com/album/0B0M52eYuwR8kR0TZiYraN",
            "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
            "https://open.spotify.com/artist/2FSm9H4T8cVUWxYPEFrvs9",
        ] {
            assert_eq!(cleaned(link), link);
            assert_eq!(cleaned(&format!("{link}: no.")), format!("{link}: no."));
            assert_eq!(cleaned(&format!("'{link}'")), format!("'{link}'"));
        }
        for (link, plain) in [
            ("(https://open.spotify.com/track/abc?si=0123456789&utm=secret)", "(https://open.spotify.com/track/abc)"),
            ("https://open.spotify.com/intl-de/album/abc", "https://open.spotify.com/album/abc"),
            ("https://open.spotify.com/user/alice/playlist/abc", "https://open.spotify.com/playlist/abc"),
        ] {
            assert_eq!(cleaned(link), plain);
        }
        for link in [
            "https://open.spotify.com/user/someone",
            "https://open.spotify.com.example.org/track/abc",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://soundcloud.com/kevin-9/sneaky",
            "https://api-partner.spotify.com/pathfinder/v1/query",
            "rtmp://10.0.0.5/live",
            "socks5h://nas:1080",
            "https://example.org/it's/secret",
        ] {
            assert_eq!(cleaned(link), "<link>", "{link}");
        }
        // A name that is also in a kept link leaves the link whole.
        let who = Private { users: vec!["track".into(), "open".into()], ..Default::default() };
        assert_eq!(clean("open https://open.spotify.com/track/open", &who), "<user> https://open.spotify.com/track/open");
    }

    #[test]
    fn media_addresses_queries_and_secrets_go() {
        for text in [
            "ERROR https://rr3---sn-abc.googlevideo.com/videoplayback?expire=1&ip=1.2.3.4&sig=SECRET",
            "https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/17/ei/SECRET/ip/1.2.3.4",
            "HTTPSConnectionPool(host='rr3---sn-abc.googlevideo.com', port=443): url: /videoplayback?sig=SECRET",
            "with url: /videoplayback/expire/17/signature/SECRET (Caused by",
            "could not resolve rr3---sn-abc.googlevideo.com",
            "url: /api/token?client_id=SECRET&x=1",
            "retrying ?key=SECRET",
            "a=1&b=SECRET",
            "access_token=SECRET and sp_dc=SECRET",
            "\"access_token\": \"SECRET\", \"client_token\": \"SECRET\"",
            "{'signature': 'SECRET', 'po_token': 'SECRET'}",
            "password: SECRET",
            "Authorization: Basic SECRET",
            "Set-Cookie: SID=SECRET; Path=/",
            "login alice:SECRET@proxy.example.org refused",
            "failed to reach proxy.example.org",
            "socks5://10.0.0.5:1080",
        ] {
            let out = gone(text);
            for part in ["1.2.3.4", "10.0.0.5", "proxy.example.org", "googlevideo"] {
                assert!(!out.contains(part), "{out}");
            }
        }
        let token = "BQDj3xk9".repeat(8);
        assert_eq!(cleaned(&format!("token {token} expired")), "token <code> expired");
        assert_eq!(cleaned("host='api-partner.spotify.com'"), "host='api-partner.spotify.com'");
        // What YouTube's usual refusal says is what one wants to read.
        let refusal = "ERROR: [youtube] dQw4w9WgXcQ: Sign in to confirm you're not a bot. \
                       Use --cookies-from-browser or --cookies for the authentication.";
        assert_eq!(cleaned(refusal), refusal);
        let names = "KeyError: 'name' in spotdl.utils.search, yt_dlp.utils.DownloadError: song.mp3";
        assert_eq!(cleaned(names), names);
    }

    #[test]
    fn mail_and_ip_addresses() {
        for address in ["jane.doe+x@example.co.uk", "jane@localhost", "jané@exämple.de", "jane%40example.com"] {
            assert_eq!(cleaned(&format!("for {address}.")), "for <e-mail>.");
        }
        for address in [
            "192.168.1.23",
            "8.8.8.8",
            "::1:2:3",
            "2001:db8::1",
            "2001:0db8:0000:0000:0000:ff00:0042:8329",
            "fe80::1ff:fe23:4567:890a%12",
            "fe80::abcd%eth0",
            "::ffff:192.168.1.1",
            "00:1a:2b:3c:4d:5e",
        ] {
            for text in [address.to_string(), format!("from [{address}]:443."), format!("addr:{address}")] {
                let out = cleaned(&text);
                assert!(out.contains("<ip address>"), "{text}: {out}");
                for part in ["168", "db8", "8329", "4567", "abcd", "2b:3c"] {
                    assert!(!out.contains(part), "{text}: {out}");
                }
            }
        }
        for text in [
            "12:34:56", "base.py:412:9", "std::fs::read", "version 2026.12.12", "Windows 10.0.26300.1234",
            "4.6.0", "@property", "[youtube] abc: error",
        ] {
            assert_eq!(cleaned(text), text);
        }
    }

    #[test]
    fn user_and_computer_names() {
        assert_eq!(cleaned("ALICE SMITH on home-pc"), "<user> on <computer>");
        assert_eq!(cleaned("alice's files, Alice_old"), "<user>'s files, <user>_old");
        assert_eq!(cleaned("in ALICES~1 and alice~2"), "in <user> and <user>");
        // Part of another word is not the name.
        assert_eq!(cleaned("alicent and malice"), "alicent and malice");
    }

    #[test]
    fn a_short_or_ordinary_name_does_not_wreck_the_text() {
        // Whole words only: the text around it stays.
        let who = Private { users: vec!["al".into()], ..Default::default() };
        assert_eq!(clean("Al: a total failure, also normal", &who), "<user>: a total failure, also normal");
        // One letter goes only where it is said to be a name.
        let who = Private { users: vec!["a".into()], ..Default::default() };
        let text = "A test of a song. No audio for this user.";
        assert_eq!(clean(text, &who), text);
        assert_eq!(clean("USERNAME=a;", &who), "USERNAME=<user>;");
        assert_eq!(clean(r"'C:\Users\a\x'", &who), "'<folder>'");
        assert_eq!(clean("nothing", &Private::default()), "nothing");
    }

    #[test]
    fn a_whole_value_goes_however_it_is_written() {
        for (text, expected) in [
            (r#"{"Authorization" : "Basic SECRET"}"#, r#"{"Authorization" : "<removed>"}"#),
            (r#"{"accessToken":"SECRET"}"#, r#"{"accessToken":"<removed>"}"#),
            (r#"{"Cookie" : "PREF=one; OTHER=SECRET"}"#, r#"{"Cookie" : "<removed>"}"#),
            (r#"{\"Cookie\" : \"PREF=one; OTHER=SECRET\", \"a\": 1}"#, r#"{\"Cookie\" : \"<removed>\", \"a\": 1}"#),
            (r#"{"token": "a \"SECRET\" b", "n": 2}"#, r#"{"token": "<removed>", "n": 2}"#),
            (r#""appToken" :  "SECRET two""#, r#""appToken" :  "<removed>""#),
            ("'x-api-key': b'one SECRET'", "'x-api-key': b'<removed>'"),
            ("sessionKey='a SECRET b' then", "sessionKey='<removed>' then"),
            ("refresh_token=SECRET, again", "refresh_token=<removed>, again"),
            ("user_password: two SECRET words", "user_password: <removed>"),
            (r#"{"cookie": {"SID": "SECRET"}}"#, r#"{"cookie": <removed>"#),
            (r#"headers={"Authorization": "SECRET"#, r#"headers={"Authorization": "<removed>"#),
        ] {
            assert_eq!(gone(text), expected, "{text}");
        }
        for text in ["KeyError: 'name'", "monkey: banana", "in refresh_token, line 4", "std::key::of"] {
            assert_eq!(cleaned(text), text);
        }
    }

    #[test]
    fn encoded_paths_and_addresses_without_a_scheme() {
        for (text, expected) in [
            ("D:%5CPrivate%5Csecret.mp3", "<folder>"),
            ("%5C%5Cnas%5CPrivate%5Csecret.mp3", "<folder>"),
            ("%2F%2Fnas%2Fsecret", "<folder>"),
            ("%5CUsers%5CAlice%5Csecret", "<folder>"),
            ("rr2.googlevideo.com/videoplayback/signature/SECRET", "<link>"),
            ("rr2.googlevideo.com%2Fvideoplayback%2Fsignature%2FSECRET", "<link>"),
            ("at www.youtube.com/watch?v=SECRET.", "at <link>."),
            ("10.0.0.5:8080/secret and nas:5000/secret", "<link> and <link>"),
            ("alice:SECRET@proxy.example.org/x refused", "<link> refused"),
            ("open.spotify.com/track/abc?si=SECRET", "https://open.spotify.com/track/abc"),
        ] {
            assert_eq!(gone(text), expected, "{text}");
        }
        let out = gone("file%3A%2F%2F%2FC%3A%2FUsers%2FAlice%20Smith%2Fsecret.mp3");
        assert!(!out.contains("Users"), "{out}");
        for text in [
            "HTTP/1.1 500", "yt-dlp/2026.12.12", "Mozilla/5.0", "application/json", "and/or",
            r"spotdl\providers\audio\base.py",
        ] {
            assert_eq!(cleaned(text), text);
        }
    }

    #[test]
    fn loopback_and_a_one_letter_name_behind_a_domain() {
        assert_eq!(cleaned("[::1]:443 and ::1"), "[<ip address>]:443 and <ip address>");
        let who = Private { users: vec!["a".into()], ..Default::default() };
        assert_eq!(clean(r"logged in as CORP\a.", &who), r"logged in as <computer>\<user>.");
        assert_eq!(clean(r"DOMAIN\\a failed", &who), r"<computer>\\<user> failed");
        assert_eq!(clean(r"in spotdl\a.py", &who), r"in spotdl\a.py");
    }

    /// Every message uiSpot itself words, as it stands in the message bar.
    #[test]
    fn our_own_messages_are_never_changed() {
        let engine_stopped = "The download engine stopped unexpectedly.";
        let messages = [
            crate::job::OFFLINE,
            "Could not reach Spotify, so the queue is paused. Check your internet connection, then press Start.",
            "The YouTube download failed. It may be refusing this connection for now; try Retry.",
            "YouTube Music is refusing this connection for now; try Retry later.",
            "No matching audio was found.",
            "The audio could not be converted.",
            "The song details could not be written to the file.",
            "The download failed.",
            "The download from that link failed.",
            "Could not look this up on Spotify.",
            "Nothing found for that link or name.",
            "Could not create the folder: Access is denied",
            "Could not save the file: Access is denied",
            "Could not save the file: The process cannot access the file because it is being used by another process",
            "The engine reported no result",
            engine_stopped,
            "Could not start the download engine: The system cannot find the file specified. (os error 2)",
            "Could not search Spotify. Check your connection and try again.",
            "Could not find this exact song on Spotify.",
            "Could not read this playlist. Is it public?",
            "Could not read this playlist. Try again later.",
            crate::import::PRIVATE,
            crate::import::GONE,
            crate::links::Refusal::Liked.reason(),
            "That file has no Spotify songs in it. Choose the .csv or .zip that Exportify saved.",
            "This file is from an older Exportify and has no Spotify links in it. Export it again, then choose the new file.",
            "That file is too big for uiSpot to read.",
            "That file could not be read.",
            "Reading the file took too long.",
            "Choose the file again.",
            "Imported playlist",
            "That link is an artist, not a playlist or album.",
            "The disk is full. Make some room, then press Retry.",
            "The disk is full, so the queue is paused. Make some room, then press Start.",
            "Your music folder can't be reached. Is the drive plugged in?",
            "Windows doesn't let uiSpot save in this folder. Choose another one in Settings.",
            "Already waiting in the queue.",
            "Road trip: 3 songs were left out. They are files from a computer, podcasts or no longer on Spotify.",
            "Road trip: 1 song was left out. It is a file from a computer.",
            "Daft Punk: 2 albums couldn't be looked up.",
            "That short link does not lead to a song, album, playlist or artist on Spotify.",
            "YouTube was refusing downloads at that moment, so it was not asked.",
        ];
        let who = Private {
            users: vec!["alice".into(), "a".into()],
            computers: vec!["HOME-PC".into()],
        };
        for message in messages {
            for text in [message.to_string(), format!("Sneaky Snitch: {message}"), format!("Message: {message}")] {
                assert_eq!(clean(&text, &who), text);
            }
        }
    }

    #[test]
    fn odd_input_does_not_break_it() {
        for text in [
            "", ":", "\\", "\\\\", "C:", "C:\\", "http://", "file:", "@", "::", "%", "?=", "'", "é:\\",
            "host=", "host='", "key=", "key: é", "sig:'", "://", "%3a%2f%2f", "token:\\", "key: \\\"é",
            "%5c", "a.bc/", "é@a.bc/x", "cookie=b",
        ] {
            cleaned(text);
            cleaned(&format!("x {text} y é"));
            cleaned(&format!("{text}{text}"));
        }
    }
}
