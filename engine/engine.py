"""uiSpot engine: runs spotDL and reports to the app as JSON lines on stdout.

Each event line starts with "@@" so stray library output can be ignored.
"""

import argparse
import json
import os
import sys
import threading
from pathlib import Path

_out = sys.stdout
_lock = threading.Lock()


def emit(**event):
    with _lock:
        _out.write("@@" + json.dumps(event) + "\n")
        _out.flush()


def app_dir() -> Path:
    if getattr(sys, "frozen", False):
        # <app>/engine/engine.exe
        return Path(sys.executable).resolve().parent.parent
    return Path(__file__).resolve().parent.parent / "dist" / "uiSpot"


def download(query: str, out_dir: str, fmt: str, audio: list[str]) -> int:
    # The bundled ffmpeg and deno must win over anything installed on the PC.
    os.environ["PATH"] = str(app_dir() / "tools") + os.pathsep + os.environ.get("PATH", "")

    emit(type="status", text="Starting…")

    from spotdl.download.downloader import Downloader
    from spotdl.utils.config import SPOTIFY_OPTIONS
    from spotdl.utils.search import get_simple_songs
    from spotdl.utils.spotify import SpotifyClient

    SpotifyClient.init(**SPOTIFY_OPTIONS)

    downloader = Downloader(
        {
            "output": str(Path(out_dir) / "{artists} - {title}.{output-ext}"),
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

    last = {}

    def on_progress(tracker, message):
        # spotDL reports every chunk; only pass on changes.
        state = (int(tracker.progress), message)
        if last.get(tracker.song_name) == state:
            return
        last[tracker.song_name] = state
        emit(type="progress", name=tracker.song_name, percent=int(tracker.progress), status=message)

    downloader.progress_handler.update_callback = on_progress

    emit(type="status", text="Looking up songs…")
    songs = get_simple_songs([query])
    if not songs:
        emit(type="error", text="Nothing found for that link or name.")
        return 1

    emit(type="status", text=f"Downloading {len(songs)} song(s)…")
    results = downloader.download_multiple_songs(songs)

    ok = sum(1 for _, path in results if path)
    errors = downloader.errors[:5]
    if any("YT-DLP download error" in e for e in errors):
        errors.insert(0, "YouTube refused the download. It may be asking this internet connection to sign in.")
    emit(type="done", ok=ok, failed=len(results) - ok, errors=errors)
    return 0 if ok == len(results) else 1


def main() -> int:
    parser = argparse.ArgumentParser(prog="engine")
    parser.add_argument("--query", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--format", default="mp3")
    parser.add_argument("--audio", nargs="+", default=["youtube-music", "youtube"])
    args = parser.parse_args()

    # Keep library chatter off the event stream.
    sys.stdout = sys.stderr
    try:
        return download(args.query, args.out, args.format, args.audio)
    except BaseException as exc:  # report everything to the window
        import traceback

        traceback.print_exc()
        emit(type="error", text=f"{type(exc).__name__}: {exc}")
        return 1


if __name__ == "__main__":
    sys.exit(main())
