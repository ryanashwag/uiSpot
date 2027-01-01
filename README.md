# uiSpot

Download songs, albums and playlists from Spotify links. uiSpot is a small Windows app for [spotDL](https://github.com/spotdl/spotify-downloader) with everything it needs built in. No Spotify account needed.

![Pasting six Spotify links into uiSpot and pressing Download: each song appears with its cover and is saved](docs/download.gif)

- **Spotify downloader for Windows** 10 and 11, free and open source
- **Spotify to MP3**, M4A, FLAC, OPUS, OGG or WAV, with audio from YouTube
- **Spotify playlist downloader** for public and private playlists
- **Spotify album and artist downloader:** get one album, or everything by an artist
- **Download Spotify Liked Songs** by importing an Exportify CSV or ZIP file
- **Batch downloads:** paste many Spotify links at once and let the queue work through them
- **Download the song playing now** in the Spotify app on your PC
- **Music search:** find a song by name, with no link needed
- **spotDL GUI:** a desktop app for spotDL, with no command line, Python or FFmpeg to set up
- **Cover art, tags and lyrics** saved with your music
- **No Spotify Premium, account or login** needed in uiSpot
- **Offline music:** songs are normal audio files that play in any music player

## Install

Download **uiSpot-Setup.exe** from the [latest release](https://github.com/ryanashwag/uiSpot/releases/latest) and run it. You need 64-bit Windows 10 or 11.

The installer isn't code-signed, so Windows may warn you:

- **Edge:** choose **...**, then **Keep**, then **Keep anyway**.
- **SmartScreen:** choose **More info**, then **Run anyway**.

To update, install the new version over the old one. Your settings and playlists are kept.

## Features

**Finding music**

- **Links:** paste one or several links to songs, albums, playlists or artists.
- **Search:** type a song's name and pick the right one.
- **From Spotify:** get the song playing in the Spotify app on your PC, without a link or login.
- **Import:** bring in private playlists and Liked Songs [from a file](#private-playlists-and-liked-songs).

**Downloading**

- **Queue:** keep adding songs while others download.
- **Formats:** keep YouTube's original quality, or convert to mp3, m4a, opus, flac, ogg or wav.
- **Tags:** songs are saved with their details and cover art, and lyrics if you want them.
- **Fix match:** pick different audio when a song came out wrong.
- **Retry:** see which songs failed and why, and try them again.
- **Notifications:** know when your downloads are done.

**Your library**

- **Playlists:** save playlists and albums, see what you're missing, and download all of it or only some songs.
- **Play:** open a saved song, or show it in its folder.
- **Your way:** choose the folder, file names, light or dark mode, and text size.

![Typing a name, choosing a song from the ones found, and downloading it](docs/search.gif)

![Opening an imported playlist and pressing Download next to three songs, which are saved one after another](docs/playlist.gif)

## Private playlists and Liked Songs

uiSpot can't open these by link, but [Exportify](https://exportify.app/), a separate free website, can save them as a file:

1. Sign in to Spotify on Exportify and export your playlists.
2. In uiSpot, open **Playlists**, press **Import** and choose the `.csv` or `.zip` file.

To update an imported playlist, export and import it again.

![Dropping an Exportify file on uiSpot, choosing which playlists to add, and seeing them with the others](docs/import.gif)

## Good to know

- **Sound:** song details come from Spotify, but the audio comes from YouTube. A match can sometimes be wrong, and a higher quality setting can't sound better than YouTube's audio.
- **Failed downloads:** YouTube sometimes refuses downloads for a while. Try again later.
- **Privacy:** uiSpot asks GitHub for the newest version when it opens. You can turn this off in Settings.
- **Problems:** press **Copy details** on the error and paste it into a [GitHub issue](https://github.com/ryanashwag/uiSpot/issues). It includes song names, so read it before you post.

Only download music you have the right to download.

## Build it yourself

You need 64-bit Windows, [Rust](https://rustup.rs) (MSVC), [Python](https://www.python.org) 3.13 on your `PATH` and [Inno Setup 6](https://jrsoftware.org/isinfo.php). Then run:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

This downloads the other tools and writes `dist\uiSpot-Setup.exe`. After the first build, `try.cmd` rebuilds and opens only the app. If you change `engine/`, run the full build again.

The app is in `src/` (Rust), its screens in `ui/` (HTML, CSS and JavaScript), and the download engine in `engine/` (Python).

## Credits and license

uiSpot is built on [spotDL](https://github.com/spotdl/spotify-downloader), [yt-dlp](https://github.com/yt-dlp/yt-dlp), [FFmpeg](https://ffmpeg.org), [Deno](https://deno.com) and [Tauri](https://tauri.app). [THIRD_PARTY.md](THIRD_PARTY.md) lists every project used, with its license and source.

uiSpot's own code is under the [MIT License](LICENSE). The installer also contains software under other licenses, including the download engine and FFmpeg under the GPL, version 3. Follow those too if you share a build.

Waiting for downloads is sped up in the clips above. They show music by [Scott Buckley](https://www.scottbuckley.com.au), released under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

uiSpot is not affiliated with Spotify, YouTube or spotDL.
