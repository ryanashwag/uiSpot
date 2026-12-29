"""uiSpot engine: runs spotDL and reports to the app as JSON lines on stdout.

Each event line starts with "@@" so stray library output can be ignored.
"""

import argparse
import asyncio
import contextvars
import copy
import hashlib
import json
import os
import queue
import re
import sys
import tempfile
import threading
import time
from pathlib import Path

from spotify_speed import speed_up_lookups

_out = sys.stdout
_lock = threading.Lock()

REFUSED = "The YouTube download failed. It may be refusing this connection for now; try Retry."
# YouTube's refusals come and go, so a failed download is worth repeating.
ATTEMPTS = 3

# File name presets: (folder fields, file name template). Keys match src/main.rs.
NAMES = {
    "artist-title": ((), "{artists} - {title}"),
    "title-artist": ((), "{title} - {artists}"),
    "title": ((), "{title}"),
    "artist-folder": (("artist",), "{title}"),
    "artist-album-folder": (("album-artist", "album"), "{title}"),
}
# Only what is known to answer: Genius, AZLyrics and MusixMatch refuse requests.
LYRICS_PROVIDERS = ["synced"]
# Windows keeps these for devices, with any extension.
RESERVED = re.compile(r"(CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(COM|LPT)[0-9¹²³]) *(\..*)?", re.I)

# The errors spotDL records while working on the current song.
_song_errors = contextvars.ContextVar("song_errors", default=None)


def emit(**event):
    with _lock:
        _out.write("@@" + json.dumps(event) + "\n")
        _out.flush()


def app_dir() -> Path:
    if getattr(sys, "frozen", False):
        # <app>/engine/engine.exe
        return Path(sys.executable).resolve().parent.parent
    return Path(__file__).resolve().parent.parent / "dist" / "uiSpot"


class ErrorLog(list):
    """spotDL's shared error list, also filed under the song being processed."""

    def append(self, item):
        super().append(item)
        mine = _song_errors.get()
        if mine is not None:
            mine.append(str(item))


def friendly_error(raw: str) -> str:
    if "YT-DLP download error" in raw:
        return REFUSED
    if "LookupError" in raw or "No results found" in raw:
        return "No matching audio was found."
    if "FFmpegError" in raw:
        return "The audio could not be converted."
    if "MetadataError" in raw:
        return "The song details could not be written to the file."
    # spotDL writes "<url> - <ErrorClass>: <message>".
    if raw.startswith("http") and " - " in raw:
        raw = raw.split(" - ", 1)[1]
    lines = raw.strip().splitlines()
    return lines[0][:200] if lines else "The download failed."


class Covers:
    """Saves cover art in the background so downloads are not held up."""

    def __init__(self):
        self.folder = Path(tempfile.gettempdir()) / "uiSpot-covers"
        self.jobs = queue.Queue()
        self.closed = False
        self.lock = threading.Lock()

    def start(self, songs):
        """songs: iterable of (id, cover url)."""
        wanted = {}
        for song_id, url in songs:
            if url:
                wanted.setdefault(url, []).append(song_id)
        for job in wanted.items():
            self.jobs.put(job)
        for _ in range(min(4, len(wanted))):
            threading.Thread(target=self._work, daemon=True).start()

    def _fetch(self, url: str) -> Path:
        stem = hashlib.sha1(url.encode("utf-8")).hexdigest()
        for extension in ("jpg", "png"):
            path = self.folder / f"{stem}.{extension}"
            if path.exists():
                return path

        import requests

        response = requests.get(url, timeout=10)
        response.raise_for_status()
        data = response.content
        if data.startswith(b"\xff\xd8\xff"):
            path = self.folder / f"{stem}.jpg"
        elif data.startswith(b"\x89PNG"):
            path = self.folder / f"{stem}.png"
        else:
            raise ValueError("unsupported image type")

        self.folder.mkdir(parents=True, exist_ok=True)
        # Write aside and rename, so a cancelled job leaves no half image.
        part = path.with_name(f"{path.name}.{os.getpid()}.{threading.get_ident()}.part")
        part.write_bytes(data)
        os.replace(part, path)
        return path

    def _work(self):
        while not self.closed:
            try:
                url, ids = self.jobs.get_nowait()
            except queue.Empty:
                return
            try:
                path = str(self._fetch(url).resolve())
                with self.lock:
                    if not self.closed:
                        for song_id in ids:
                            emit(type="cover", id=song_id, path=path)
            except Exception as exc:  # a missing picture is not worth reporting
                print(f"Cover art failed: {exc}", file=sys.stderr)
            finally:
                self.jobs.task_done()

    def finish(self, timeout: float = 10):
        """Wait a little for stragglers, then stop reporting."""
        deadline = time.monotonic() + timeout
        while self.jobs.unfinished_tasks and time.monotonic() < deadline:
            time.sleep(0.05)
        with self.lock:
            self.closed = True


def safe_name(name: str) -> str:
    """One path component that Windows will store exactly as written."""
    name = "".join(char for char in name if ord(char) >= 32).strip().rstrip(". ")
    return f"_{name}" if RESERVED.fullmatch(name) else name


def folder_name(song, field: str) -> str:
    """One folder of a preset, sanitized the way spotDL sanitizes file names."""
    from spotdl.utils.formatter import create_file_name

    song = copy.copy(song)
    # Keeps folders short, and the whole path inside Windows' limits.
    song.artists = [(song.artists[0] or "")[:80]]
    song.album_artist = (song.album_artist or song.artists[0])[:80]
    song.album_name = (song.album_name or "")[:80]
    # The "_x" keeps spotDL from trimming the value as if it ended the name.
    name = create_file_name(song=song, template=f"{{{field}}}_x.{{output-ext}}", file_extension="tmp").name
    unknown = "Unknown album" if field == "album" else "Unknown artist"
    return safe_name(name.removesuffix("_x.tmp")) or unknown


def target_path(song, preset: str, out: Path, fmt: str, settings) -> Path:
    """Where a finished song belongs, always inside `out`."""
    from spotdl.utils.formatter import create_file_name, sanitize_string

    fields, template = NAMES[preset]
    try:
        name = create_file_name(
            song=song,
            template=template + ".{output-ext}",
            file_extension=fmt,
            restrict=settings["restrict"],
            file_name_length=settings["max_filename_length"],
        ).name
    except ValueError:  # spotDL gives up on extremely long names
        name = f"{sanitize_string(song.name[:100])}.{fmt}"
    name = safe_name(name)
    # A title of only dots or symbols can leave nothing, not even the extension.
    if not name.lower().endswith(f".{fmt}") or name.lower() == f".{fmt}":
        name = f"Unknown title.{fmt}"
    path = out.joinpath(*(folder_name(song, field) for field in fields), name)
    if not Path(os.path.abspath(path)).is_relative_to(out):
        raise ValueError(f"Unsafe file name: {path}")
    return path


def belongs_to_other_song(path: Path, song) -> bool:
    """True if the file there is tagged as a different recording."""
    from spotdl.utils.metadata import get_file_metadata

    if not path.exists():
        return False
    try:
        tags = get_file_metadata(path) or {}
    except Exception as exc:  # unreadable or untagged: treat as this song
        print(f"Could not read tags of {path}: {exc}", file=sys.stderr)
        return False
    url, isrc = tags.get("url"), tags.get("isrc")
    if not url or url == song.url:
        return False
    return not (isrc and isrc == song.isrc)


def is_this_song(path: Path, song) -> bool:
    """True only if the file's tags name this recording."""
    from spotdl.utils.metadata import get_file_metadata

    try:
        tags = get_file_metadata(path) or {}
    except Exception as exc:
        print(f"Could not read tags of {path}: {exc}", file=sys.stderr)
        return False
    return tags.get("url") == song.url or bool(song.isrc and tags.get("isrc") == song.isrc)


def same_file(a: Path, b: Path) -> bool:
    return os.path.normcase(os.path.abspath(a)) == os.path.normcase(os.path.abspath(b))


def fix_target(song, computed: Path, old: Path | None) -> Path:
    """Where replacement audio goes: the song's own file, never another song's."""
    if old is not None:
        numbered = re.escape(os.path.normcase(computed.stem)) + r"( \(\d+\))?"
        if (
            same_file(old.parent, computed.parent)
            and os.path.normcase(old.suffix) == os.path.normcase(computed.suffix)
            and re.fullmatch(numbered, os.path.normcase(old.stem))
        ):
            return old
    path, number = computed, 1
    while path.exists() and not is_this_song(path, song):
        number += 1
        path = computed.with_name(f"{computed.stem} ({number}){computed.suffix}")
    return path


def keep_work_inside(staging: Path):
    """Put spotDL's raw downloads in the job folder, so Cancel removes them too."""
    import spotdl.download.downloader as downloader_module
    import spotdl.providers.audio.base as provider_module

    def temp_path():
        raw = staging / "raw"
        raw.mkdir(parents=True, exist_ok=True)
        return raw

    provider_module.get_temp_path = temp_path
    downloader_module.get_temp_path = temp_path


def limit_lyrics(downloader, seconds: float = 15):
    """A lyrics site that keeps refusing must not hold up the download."""
    original = downloader.search_lyrics

    def search_lyrics(song):
        found = []
        worker = threading.Thread(target=lambda: found.append(original(song)), daemon=True)
        worker.start()
        worker.join(seconds)
        return found[0] if found else None

    downloader.search_lyrics = search_lyrics


def look_up(queries: list[str]):
    """Returns (songs without repeats, [(query, message)] for failed lookups)."""
    from spotdl.utils.search import get_simple_songs, reinit_song

    songs = {}
    failures = []
    for query in dict.fromkeys(queries):
        # "audio link|Spotify link" picks the audio; the song is the second part.
        wanted = query.rpartition("|")[2] if "|http" in query else query
        try:
            found = get_simple_songs([query])
        except Exception as exc:
            import traceback

            traceback.print_exc()
            failures.append((wanted, "Could not look this up on Spotify."))
            continue
        if not found:
            failures.append((wanted, "Nothing found for that link or name."))
        for song in found:
            # The file name needs these; some list lookups may leave them out.
            if not (song.name and song.artists and song.url):
                try:
                    song = reinit_song(song)
                except Exception as exc:
                    print(f"Could not complete song details: {exc}", file=sys.stderr)
            if not (song.name and song.artists and song.url):
                # A chosen link names one song, so losing it must be reported.
                if "|http" in query:
                    failures.append((wanted, "Could not look this up on Spotify."))
                continue
            songs.setdefault(song.url, song)
    return list(songs.values()), failures


def start_spotdl():
    # The bundled ffmpeg and deno must win over anything installed on the PC.
    os.environ["PATH"] = str(app_dir() / "tools") + os.pathsep + os.environ.get("PATH", "")

    emit(type="status", text="Starting…")

    from spotdl.utils.config import SPOTIFY_OPTIONS
    from spotdl.utils.spotify import SpotifyClient

    SpotifyClient.init(**SPOTIFY_OPTIONS)
    try:
        speed_up_lookups()
    except Exception as exc:  # lookups still work, only slowly
        print(f"Could not speed up lookups: {exc}", file=sys.stderr)


def candidates(query: str, limit: int = 12) -> int:
    """Lists other audio that could be the given song, best matches first."""
    start_spotdl()

    from spotdl.providers.audio import YouTube, YouTubeMusic
    from spotdl.types.song import Song
    from spotdl.utils.formatter import create_song_title
    from spotdl.utils.matching import order_results

    emit(type="status", text="Looking up the song…")
    try:
        song = Song.from_url(query)
    except Exception:
        import traceback

        traceback.print_exc()
        emit(type="error", text="Could not look this song up on Spotify.")
        return 1
    emit(type="song", title=song.name, artists=", ".join(song.artists), seconds=round(song.duration or 0))

    emit(type="status", text="Searching for matches…")
    term = create_song_title(song.name, song.artists).lower()
    found = []
    errors = []

    def search(make, *terms):
        try:
            provider = make()
            # Titles and lengths only: opening every video is slow and is what
            # gets a connection refused.
            provider.audio_handler.params["extract_flat"] = "in_playlist"
            for text, options, keep in terms:
                try:
                    found.extend(provider.get_results(text, **options)[:keep])
                except Exception as exc:
                    errors.append(exc)
                    print(f"Search failed: {exc}", file=sys.stderr)
        except Exception as exc:
            errors.append(exc)
            print(f"Search failed: {exc}", file=sys.stderr)

    songs_only, videos = YouTubeMusic.GET_RESULTS_OPTS
    isrc = [(song.isrc, songs_only, 3)] if song.isrc else []
    search(YouTubeMusic, *isrc, (term, songs_only, 6), (term, videos, 5))
    search(YouTube, (term, {}, 5))

    unique = {}
    for result in found:
        unique.setdefault(result.result_id, result)
    if not unique and errors:
        emit(type="error", text="The search failed. Check your connection and try again.")
        return 1
    results = list(unique.values())
    try:
        scores = order_results(results, song)
    except Exception as exc:  # keep the search order
        print(f"Could not rank the matches: {exc}", file=sys.stderr)
        scores = {}
    results.sort(key=lambda result: scores.get(result, -1), reverse=True)

    emit(
        type="candidates",
        items=[
            {
                "url": result.url,
                "title": result.name,
                "by": ", ".join(result.artists) if result.artists else result.author,
                "seconds": round(result.duration or 0),
                "official": result.verified,
            }
            for result in results[:limit]
        ],
    )
    return 0


def now_playing(title: str, artist: str, album: str, seconds: int) -> int:
    """Reports the Spotify link of a song known only by name."""
    start_spotdl()

    from match import find
    from spotdl.utils.spotify import SpotifyClient

    def search(term):
        return SpotifyClient().search(term, type="track")["tracks"]["items"]

    try:
        track = find(search, title, artist, album, seconds)
    except Exception:
        import traceback

        traceback.print_exc()
        emit(type="error", text="Could not search Spotify. Check your connection and try again.")
        return 1
    if track is None:
        emit(type="error", text="Could not find this exact song on Spotify.")
        return 1
    emit(type="found", url=f"https://open.spotify.com/track/{track['id']}")
    return 0


def place_songs(songs: list, preset: str, out: Path, fmt: str, settings) -> list[Path]:
    """The file each song belongs in. May complete entries of `songs` in place."""
    from spotdl.utils.search import reinit_song

    paths = []
    taken = set()
    for index, song in enumerate(songs):
        # Album folders must be known now, and be the same on a retry.
        if "album" in NAMES[preset][0] and not (song.album_name and song.album_artist):
            try:
                songs[index] = song = reinit_song(song)
            except Exception as exc:
                print(f"Could not complete album details: {exc}", file=sys.stderr)
        path = target_path(song, preset, out, fmt, settings)
        name = path.name
        number = 1
        # Two tracks can share a name: in this list, or with one saved earlier.
        while os.path.normcase(path) in taken or belongs_to_other_song(path, song):
            number += 1
            path = path.with_name(f"{Path(name).stem} ({number}){Path(name).suffix}")
        taken.add(os.path.normcase(path))
        paths.append(path)
    return paths


def download(
    queries: list[str],
    out_dir: str,
    staging: str,
    fmt: str,
    audio: list[str],
    bitrate: str = "128k",
    preset: str = "artist-title",
    lyrics: bool = False,
    overwrite: bool = False,
    fix: bool = False,
    replace: str | None = None,
) -> int:
    start_spotdl()

    from spotdl.download.downloader import Downloader

    # Fixing a song means replacing its file.
    overwrite = overwrite or fix
    old = Path(replace).resolve() if fix and replace else None
    out = Path(out_dir).resolve()
    work = Path(staging).resolve()
    work.mkdir(parents=True, exist_ok=True)
    # spotDL rewrites folder names in its output template (a leading dot is
    # dropped), so give it a bare file name and work inside the job folder.
    os.chdir(work)
    keep_work_inside(work)

    downloader = Downloader(
        {
            # Songs are built here and moved out only once complete.
            "output": "{track-id}.{output-ext}",
            "format": fmt,
            "audio_providers": audio,
            "lyrics_providers": LYRICS_PROVIDERS if lyrics else [],
            "bitrate": bitrate,
            # Also try YouTube's embedded player: it can still work when the
            # usual clients answer "Sign in to confirm you're not a bot".
            "yt_dlp_args": "--extractor-args youtube:player_client=default,web_embedded",
            "simple_tui": True,
            "threads": 4,
        }
    )

    emit(type="status", text="Looking up songs…")
    songs, failures = look_up(queries)
    if not songs and not failures:
        emit(type="error", text="Nothing found for that link or name.")
        return 1

    limit_lyrics(downloader)

    files = {}  # id -> final file
    listing = []
    bases = place_songs(songs, preset, out, fmt, downloader.settings)
    for song, path in zip(songs, bases):
        if fix:
            # The old file is only ours to touch if nothing else took its place.
            if old is not None and not (old.is_file() and is_this_song(old, song)):
                old = None
            name = target_path(song, preset, out, fmt, downloader.settings).name
            path = fix_target(song, path.with_name(name), old)
        files[song.url] = path
        listing.append(
            {"id": song.url, "title": song.name, "artists": ", ".join(song.artists)}
        )
    # A retried query that cannot be looked up still gets a (failed) row.
    failures = [(q, message) for q, message in failures if q not in files]
    for query, _ in failures:
        listing.append({"id": query, "title": query, "artists": ""})
    emit(type="songs", songs=listing)

    outcome = {}  # id -> ok

    def report(song_id: str, ok: bool, skipped: bool = False, error: str = ""):
        if song_id in outcome:
            return
        outcome[song_id] = ok
        path = str(files[song_id]) if ok else ""
        emit(type="result", id=song_id, ok=ok, skipped=skipped, error=error, path=path)

    for query, message in failures:
        report(query, False, error=message)

    covers = Covers()
    covers.start((song.url, song.cover_url) for song in songs)

    last = {}
    skipped = set()

    def on_progress(tracker, message):
        song_id = tracker.song.url
        if message == "Skipped":
            skipped.add(song_id)
        # spotDL reports every chunk; only pass on changes.
        percent = max(0, min(100, int(tracker.progress)))
        # yt-dlp revises its size estimate, so never let the bar move backwards.
        state = (max(percent, last.get(song_id, (0,))[0]), message)
        if song_id not in files or last.get(song_id) == state:
            return
        last[song_id] = state
        emit(type="progress", id=song_id, percent=state[0], status=message)

    downloader.progress_handler.update_callback = on_progress
    # Makes spotDL report real percentages instead of a fixed 70 while working.
    downloader.progress_handler.web_ui = True
    downloader.errors = ErrorLog()

    original = downloader.pool_download

    async def pool_download(song):
        song_id = song.url
        final = files[song_id]
        if final.exists() and not overwrite:
            report(song_id, True, skipped=True)
            return song, final
        mine = []
        _song_errors.set(mine)  # each download runs in its own task context
        done_song, result = song, None
        for attempt in range(1, ATTEMPTS + 1):
            mine.clear()
            try:
                done_song, result = await original(song)
            except Exception as exc:
                done_song, result = song, None
                mine.append(f"{type(exc).__name__}: {exc}")
            if result is not None or not any("YT-DLP download error" in e for e in mine):
                break
            if attempt < ATTEMPTS:
                await asyncio.sleep(3 * attempt)

        if result is not None:
            result = Path(result).resolve()
        # Only ever move a file this job made.
        if result is None or result.parent != work or not result.exists():
            message = friendly_error(mine[-1] if mine else "")
            if fix and message == REFUSED and "youtu" not in queries[0].split("|")[0]:
                message = "The download from that link failed."
            report(song_id, False, error=message)
            return done_song, None
        try:
            final.parent.mkdir(parents=True, exist_ok=True)
        except OSError as exc:
            report(song_id, False, error=f"Could not create the folder: {exc.strerror}")
            return done_song, None
        try:
            # replace swaps in one step, so the old file survives any earlier
            # failure. rename never replaces an existing file on Windows.
            if fix:
                # A file may have appeared here during the download: replace
                # only this song's own, otherwise take a free name.
                while True:
                    if final.exists() and is_this_song(final, song):
                        os.replace(result, final)
                        break
                    try:
                        os.rename(result, final)
                        break
                    except FileExistsError:
                        final = fix_target(song, files[song_id], None)
            else:
                (os.replace if overwrite else os.rename)(result, final)
            # Saved under another name or format now: drop the wrong audio.
            if (
                old is not None
                and old.exists()
                and not os.path.samefile(old, final)
                and is_this_song(old, song)
            ):
                try:
                    old.unlink()
                except OSError as exc:
                    print(f"Could not remove {old}: {exc}", file=sys.stderr)
            report(song_id, True, skipped=song_id in skipped)
        except FileExistsError:
            report(song_id, True, skipped=True)
        except OSError as exc:
            report(song_id, False, error=f"Could not save the file: {exc.strerror}")
        return done_song, final

    downloader.pool_download = pool_download

    emit(type="status", text=f"Downloading {len(songs)} song(s)…")
    try:
        downloader.download_multiple_songs(songs)
        for song in songs:
            report(song.url, False, error="The download failed.")
    finally:
        covers.finish()

    ok = sum(outcome.values())
    emit(type="done", ok=ok, failed=len(outcome) - ok)
    return 0 if ok == len(outcome) else 1


def main() -> int:
    parser = argparse.ArgumentParser(prog="engine")
    parser.add_argument("--query", action="append", required=True)
    parser.add_argument("--out")
    parser.add_argument("--staging")
    parser.add_argument(
        "--format", default="mp3", choices=["mp3", "m4a", "flac", "opus", "ogg", "wav"]
    )
    parser.add_argument("--audio", nargs="+", default=["youtube-music", "youtube"])
    parser.add_argument("--bitrate", default="128k", choices=["128k", "96k", "auto"])
    parser.add_argument("--name", default="artist-title", choices=list(NAMES))
    parser.add_argument("--lyrics", action="store_true")
    parser.add_argument("--overwrite", action="store_true")
    # Matches for one Spotify track link, instead of downloading.
    parser.add_argument("--candidates", action="store_true")
    # The query is "audio link|Spotify link" and replaces that song's file.
    parser.add_argument("--fix", action="store_true")
    parser.add_argument("--replace", help="the file the song was saved as before")
    parser.add_argument("--list-only", action="store_true")  # see playlists.py
    # The query is a song title; reports its Spotify link instead of downloading.
    parser.add_argument("--match", action="store_true")
    parser.add_argument("--artist", default="")
    parser.add_argument("--album", default="")
    parser.add_argument("--seconds", type=int, default=0)
    args = parser.parse_args()
    if not (args.candidates or args.match) and not (args.out and args.staging):
        parser.error("--out and --staging are required")

    # Keep library chatter off the event stream, and never let an odd character
    # in a song title crash it.
    if sys.stderr is not None:
        sys.stderr.reconfigure(errors="replace")
    sys.stdout = sys.stderr
    try:
        if args.candidates:
            return candidates(args.query[0])
        if args.match:
            return now_playing(args.query[0], args.artist, args.album, args.seconds)
        if args.list_only:
            from playlists import list_playlist

            engine = sys.modules[__name__]
            return list_playlist(engine, args.query[0], args.out, args.format, args.name)
        return download(
            args.query,
            args.out,
            args.staging,
            args.format,
            args.audio,
            args.bitrate,
            args.name,
            args.lyrics,
            args.overwrite,
            args.fix,
            args.replace,
        )
    except BaseException as exc:  # report everything to the window
        import traceback

        traceback.print_exc()
        emit(type="error", text=f"{type(exc).__name__}: {exc}")
        return 1


if __name__ == "__main__":
    sys.exit(main())
