"""uiSpot engine: runs spotDL and reports to the app as JSON lines on stdout.

Each event line starts with "@@" so stray library output can be ignored.
"""

import argparse
import asyncio
import contextvars
import hashlib
import json
import os
import queue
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


def look_up(queries: list[str]):
    """Returns (songs without repeats, [(query, message)] for failed lookups)."""
    from spotdl.utils.search import get_simple_songs, reinit_song

    songs = {}
    failures = []
    for query in dict.fromkeys(queries):
        try:
            found = get_simple_songs([query])
        except Exception as exc:
            import traceback

            traceback.print_exc()
            failures.append((query, "Could not look this up on Spotify."))
            continue
        if not found:
            failures.append((query, "Nothing found for that link or name."))
        for song in found:
            # The file name needs these; some list lookups may leave them out.
            if not (song.name and song.artists and song.url):
                try:
                    song = reinit_song(song)
                except Exception as exc:
                    print(f"Could not complete song details: {exc}", file=sys.stderr)
            if not (song.name and song.artists and song.url):
                continue
            songs.setdefault(song.url, song)
    return list(songs.values()), failures


def download(queries: list[str], out_dir: str, staging: str, fmt: str, audio: list[str]) -> int:
    # The bundled ffmpeg and deno must win over anything installed on the PC.
    os.environ["PATH"] = str(app_dir() / "tools") + os.pathsep + os.environ.get("PATH", "")

    emit(type="status", text="Starting…")

    from spotdl.download.downloader import Downloader
    from spotdl.utils.config import SPOTIFY_OPTIONS
    from spotdl.utils.formatter import create_file_name
    from spotdl.utils.spotify import SpotifyClient

    SpotifyClient.init(**SPOTIFY_OPTIONS)
    try:
        speed_up_lookups()
    except Exception as exc:  # lookups still work, only slowly
        print(f"Could not speed up lookups: {exc}", file=sys.stderr)

    downloader = Downloader(
        {
            # Songs are built here and moved out only once complete.
            "output": str(Path(staging).resolve() / "{track-id}.{output-ext}"),
            "format": fmt,
            "audio_providers": audio,
            "lyrics_providers": [],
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

    out = Path(out_dir).resolve()
    files = {}  # id -> final file
    taken = set()
    listing = []
    for song in songs:
        # Only the name is used, so it can never land outside the chosen folder.
        name = create_file_name(
            song=song,
            template="{artists} - {title}.{output-ext}",
            file_extension=fmt,
            restrict=downloader.settings["restrict"],
            file_name_length=downloader.settings["max_filename_length"],
        ).name
        path = out / name
        number = 1
        while os.path.normcase(path) in taken:  # two tracks with the same name
            number += 1
            path = out / f"{Path(name).stem} ({number}){Path(name).suffix}"
        taken.add(os.path.normcase(path))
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
        emit(type="result", id=song_id, ok=ok, skipped=skipped, error=error)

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
        if final.exists():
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

        if result is None or not Path(result).exists():
            report(song_id, False, error=friendly_error(mine[-1] if mine else ""))
            return done_song, None
        try:
            # rename never replaces an existing file on Windows.
            os.rename(result, final)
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
    parser.add_argument("--out", required=True)
    parser.add_argument("--staging", required=True)
    parser.add_argument(
        "--format", default="mp3", choices=["mp3", "m4a", "flac", "opus", "ogg", "wav"]
    )
    parser.add_argument("--audio", nargs="+", default=["youtube-music", "youtube"])
    args = parser.parse_args()

    # Keep library chatter off the event stream, and never let an odd character
    # in a song title crash it.
    if sys.stderr is not None:
        sys.stderr.reconfigure(errors="replace")
    sys.stdout = sys.stderr
    try:
        return download(args.query, args.out, args.staging, args.format, args.audio)
    except BaseException as exc:  # report everything to the window
        import traceback

        traceback.print_exc()
        emit(type="error", text=f"{type(exc).__name__}: {exc}")
        return 1


if __name__ == "__main__":
    sys.exit(main())
