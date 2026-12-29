# uiSpot

A small Windows app for [spotDL](https://github.com/spotdl/spotify-downloader). Paste Spotify links or type a song name, press **Download**, and the songs are saved to your music folder with their tags and cover art. Or let uiSpot find the song Spotify is playing.

![Pasting six Spotify links into uiSpot and pressing Download: each song appears with its cover and is saved](docs/download.gif)

The installer carries everything the app needs (spotDL, Python, FFmpeg and Deno), so there is nothing else to set up.

## Download

Get **uiSpot-Setup.exe** from the [latest release](https://github.com/ryanashwag/uiSpot/releases/latest) and run it. It needs 64-bit Windows 10 or 11, and installs for your user only, without an administrator prompt.

The installer is not code-signed, so your browser or Windows may warn you:

- **Edge** may say "uiSpot-Setup.exe isn't commonly downloaded". Point at the download, choose **...**, then **Keep**. In the box that follows, open the arrow beside **Delete** and choose **Keep anyway**.
- **Windows SmartScreen** may stop the installer when you run it. Choose **More info**, then **Run anyway**.

Each release lists the installer's SHA-256 if you want to check the file.

To move to a newer version, download its installer and run it; your settings and playlists are kept. **Get updates** in the app opens the download page.

Each time it opens, uiSpot asks GitHub what the newest version is, and shows a note if yours is older. **Get it** opens the download page; nothing is downloaded or installed by itself. The question carries nothing about you: only that uiSpot is asking. To stop it, turn off **Tell me about new versions** in Settings. A build with its own [update folder](#updating-your-own-build) never asks.

## A quick look

**Search by name** and pick the right song:

![Typing a name, choosing a song from the ones found, and downloading it](docs/search.gif)

**Open a playlist** and download only the songs you want:

![Opening an imported playlist and pressing Download next to three songs, which are saved one after another](docs/playlist.gif)

Waiting for downloads is sped up in these clips. The music shown is by Scott Buckley, released under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). [www.scottbuckley.com.au](https://www.scottbuckley.com.au)

## Features

- Download a single song, an album, a playlist or an artist, with progress for each song
- An artist link means every song of theirs, so uiSpot first asks, and says how many there are. That covers their albums, singles and compilations; a recording that appears twice is downloaded once
- Says why when something can't be done: the disk is full, the save folder can't be reached, a playlist is private, or a list has songs that can't be downloaded (files from someone's computer, podcasts, or songs no longer on Spotify). When the disk or the folder is the problem, the queue pauses instead of failing song after song
- **Search by name:** type a song's name, press **Download**, and pick the right one from the list
- **Queue:** keep adding while songs download, or paste several links at once. **Up next** shows what is waiting; it is kept if you close uiSpot, and waits for **Start** when you open it again
- Links that can't be used, such as YouTube links, are named instead of finding a random song
- Cancel a download, show only the songs that failed, or retry them
- A Windows notification when downloads finish while you're using another window (you can turn it off in Settings), and progress on the taskbar button
- Windows won't put the PC to sleep by itself while it downloads, when plugged in
- **Copy details** on a failure, to paste into a bug report ([more below](#copy-details))
- **Fix match:** pick different audio when a song came out wrong
- **From Spotify:** download the song the Spotify app on your PC is playing, without copying a link ([more below](#from-spotify))
- **Playlists:** save playlists and albums, see which songs you already have, check for new ones, and download all of them or only the ones you pick
- **Import** private playlists and Liked Songs from a file ([more below](#private-playlists-and-liked-songs))
- Songs stay listed until you close uiSpot or press **Clear list**, which keeps the files
- Play a saved song, or show it in its folder
- **Original quality:** keep YouTube's sound exactly as it is, in an m4a file, instead of converting it
- Or convert to mp3, m4a, opus, flac, ogg or wav
- Choose the save folder, quality and file name style, and add lyrics
- Light and dark mode, or match Windows
- Interface size from 100% to 200%

WAV files saved by 0.1.0 can't be identified reliably. Downloading or fixing one of those songs again saves a second file, such as `Song (2).wav`, and keeps the old one.

## From Spotify

Hear something you like? Get it without copying a link:

1. Play the song in the Spotify app on your PC.
2. In uiSpot, open **From Spotify** in the side menu. It shows the song and looks it up.
3. Check that it is the right one, then press **Download it**. Nothing is downloaded until you do.

If you change songs, press **Check again**. A paused song works too. If Spotify is closed, uiSpot shows the last song it saw there while uiSpot was open.

There is no login: Windows tells uiSpot which song the app is playing. uiSpot only sees the Spotify app for Windows, so songs playing in a browser or on your phone don't show up.

## Private playlists and Liked Songs

uiSpot can't open a private playlist or your Liked Songs by link. [Exportify](https://exportify.app/), a free website that isn't part of uiSpot, can save them as a file for uiSpot to read:

1. In uiSpot, open **Playlists**, press **Import**, then **Open Exportify**.
2. On Exportify, sign in to Spotify and export one playlist, or all of them. You sign in there, never in uiSpot.
3. Back in uiSpot, press **Choose file…** and pick the `.csv` or `.zip` it saved, or drop the file on the window. For a `.zip`, tick the playlists you want.

![Dropping an Exportify file on uiSpot, choosing which playlists to add, and seeing them with the others](docs/import.gif)

The list then sits with your other playlists, and nothing is downloaded until you ask. It does not change when the playlist changes in Spotify: export it and import it again, and the same list is updated. Removing it keeps the songs you downloaded.

## Copy details

When something fails, the message at the bottom has a **Copy details** button. It copies a short report that you can paste into a [GitHub issue](https://github.com/ryanashwag/uiSpot/issues). Nothing is sent anywhere: the text only goes to your clipboard when you press the button.

- **In it:** the uiSpot, Windows, spotDL and yt-dlp versions; your format, quality and file name settings; the song's title, artists and Spotify link; the message you saw and the technical error behind it.
- **Left out:** your Windows user name and computer name, folders and file paths, e-mail and IP addresses, passwords, keys and cookies, and web addresses other than Spotify links.

Song and artist names are part of it, so read it through before you post it.

## How it gets the music

Song details come from Spotify, but the audio comes from YouTube, as it does in spotDL. That means:

- A match can occasionally be the wrong version of a song.
- A higher quality setting cannot sound better than the YouTube source.
- YouTube sometimes refuses downloads for a while. Trying again later usually helps.

No Spotify account is needed. A link only works for a public playlist; for private ones, [import a file](#private-playlists-and-liked-songs).

Only download music you have the right to download. You are responsible for following the law where you live and the terms of the services involved.

## Building

To build the installer yourself, you need:

- Windows 10 or 11, 64-bit
- [Rust](https://rustup.rs) with the MSVC toolchain
- [Python](https://www.python.org) on your `PATH` (built with 3.13)
- [Inno Setup 6](https://jrsoftware.org/isinfo.php)

Windows 11 already has [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/), which draws the window; the installer adds it where it is missing.

Then run:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

The script creates a Python environment, downloads FFmpeg and Deno and checks their checksums or signatures, packages the download engine, builds the app and writes `dist\uiSpot-Setup.exe`. The first run takes a while.

## Trying a change

Run the full build once. After that, double-click `try.cmd`: it rebuilds only the app and opens it from `dist\uiSpot`, without installing anything. That copy uses the same settings and playlists as an installed uiSpot.

If you changed something in `engine/`, run the full build instead.

## Updating your own build

A build you made yourself can install newer builds from a folder on your computer. Close the app, then add the folder to `%APPDATA%\uiSpot\settings.json` (start the app once if the file does not exist yet, and change any setting):

```json
{
  "update_from": "C:\\path\\to\\uiSpot\\dist"
}
```

Keep the other entries already in the file, and write each backslash twice. Use a full path on this computer; network folders are refused. The **Get updates** button now reads **Update**: run the build script, click it, then click **Install update**. The app runs the installer only if it matches the checksum in `latest.json`, and offers it again if the build has changed in between. Anyone who can write to that folder can still replace both files, so keep it one that only you can change.

## Layout

| Folder | Contents |
| --- | --- |
| `src/` | The app, in Rust |
| `ui/` | The screens, in HTML, CSS and JavaScript |
| `engine/` | The Python program that drives spotDL |
| `installer/` | The Inno Setup script |
| `scripts/` | The build script |

## Credits

uiSpot exists thanks to:

| Project | What it does here |
| --- | --- |
| [spotDL](https://github.com/spotdl/spotify-downloader) | Finds and downloads the songs |
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) and [yt-dlp-ejs](https://github.com/yt-dlp/ejs) | Fetch the audio from YouTube |
| [FFmpeg](https://ffmpeg.org), built by [gyan.dev](https://www.gyan.dev/ffmpeg/builds/) | Converts the audio |
| [Deno](https://deno.com) | Runs the JavaScript that YouTube downloads need |
| [SpotAPI](https://pypi.org/project/spotapi/), [SpotipyFree](https://pypi.org/project/spotipyFree/) and [Spotipy](https://github.com/spotipy-dev/spotipy) | Read song details from Spotify |
| [ytmusicapi](https://github.com/sigma67/ytmusicapi) and [soundcloud.py](https://pypi.org/project/soundcloud-v2/) | Search for audio |
| [syncedlyrics](https://github.com/moehmeni/syncedlyrics) | Lyrics |
| [Mutagen](https://github.com/quodlibet/mutagen) | Song tags |
| [Python](https://www.python.org) and [PyInstaller](https://pyinstaller.org) | Run and package the download engine |
| [Rust](https://www.rust-lang.org) | The app's language |
| [Tauri](https://tauri.app) and [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/) | The window and the screens |
| [rfd](https://github.com/PolyMeilex/rfd), [Serde](https://serde.rs) and [dirs](https://github.com/dirs-dev/dirs-rs) | App libraries |
| [Inno Setup](https://jrsoftware.org/isinfo.php) | The installer |

Every package and library, with its version, license and source, is listed in [THIRD_PARTY.md](THIRD_PARTY.md).

## License

uiSpot's own code is under the [MIT License](LICENSE).

A built installer also contains other people's software under their own licenses. The download engine and FFmpeg are distributed under the GPL, version 3. The license texts are installed in the `licenses` folder, and [THIRD_PARTY.md](THIRD_PARTY.md) links to each project's source. If you share a build, follow those licenses too.

uiSpot is not affiliated with Spotify, YouTube or the spotDL project.
