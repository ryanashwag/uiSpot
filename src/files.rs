//! The app's own lists on disk: playlists and the queue.

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

/// A missing file is an empty list. One that cannot be read is set aside, not
/// overwritten; if even that fails, the second value is false: leave it alone.
pub fn load<T: DeserializeOwned + Default>(file: &Path) -> (T, bool) {
    let why = match std::fs::read_to_string(file) {
        Ok(text) => match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
            Ok(value) => return (value, true),
            Err(e) => e.to_string(),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (T::default(), true),
        Err(e) => e.to_string(),
    };
    eprintln!("Damaged {}: {why}", file.display());
    (T::default(), set_aside(file).is_ok())
}

/// Renames a damaged file, keeping any that were set aside before.
pub fn set_aside(file: &Path) -> std::io::Result<PathBuf> {
    let mut aside = file.with_extension("damaged.json");
    let mut number = 1;
    while aside.exists() {
        number += 1;
        aside = file.with_extension(format!("damaged-{number}.json"));
    }
    std::fs::rename(file, &aside).map(|()| aside)
}

pub fn store<T: Serialize>(file: &Path, value: &T) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Write aside and rename, so a crash leaves no half list.
    let part = file.with_extension("json.part");
    std::fs::write(&part, serde_json::to_string_pretty(value)?)?;
    std::fs::rename(part, file)
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("uispot-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("list.json");
        assert_eq!(load::<Vec<u8>>(&file), (Vec::new(), true));

        // Not text at all: set aside, with its contents.
        std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(load::<Vec<u8>>(&file), (Vec::new(), true));
        assert_eq!(std::fs::read(dir.join("list.damaged.json")).unwrap(), [0xff, 0xfe, 0x00]);
        assert!(!file.exists());
        // A second time: the first one is kept.
        std::fs::write(&file, "{").unwrap();
        load::<Vec<u8>>(&file);
        assert_eq!(std::fs::read(dir.join("list.damaged.json")).unwrap(), [0xff, 0xfe, 0x00]);
        assert_eq!(std::fs::read(dir.join("list.damaged-2.json")).unwrap(), b"{");

        // Held by another program: it can be neither read nor moved.
        std::fs::write(&file, "[1]").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        assert_eq!(load::<Vec<u8>>(&file), (Vec::new(), false));
        drop(held);
        assert_eq!(load::<Vec<u8>>(&file), (vec![1], true));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
