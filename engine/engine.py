"""uiSpot engine: runs spotDL and reports to the app as JSON lines on stdout.

Each event line starts with "@@" so stray library output can be ignored.
"""

import argparse
import asyncio
import contextvars
import copy
import ctypes
import errno
import hashlib
import json
import msvcrt
import os
import queue
import re
import sys
import tempfile
import threading
import time
import traceback
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from types import SimpleNamespace

import artists
import disk
import imports
import left_out
import light_imports  # noqa: F401  before anything from spotDL
from shortlinks import BadLink, resolve
from spotify_speed import Prefetch, data_file, share_lookups, speed_up_lookups
from youtube_speed import NOT_ASKED, Handlers, speed_up_search, warm_up

_out = sys.stdout
_lock = threading.Lock()

OFFLINE = "Could not reach Spotify. Check your internet connection."
REFUSED = "The YouTube download failed. It may be refusing this connection for now; try Retry."
# The next ones are said by src/job.rs too.
STOPPED = {
    "full": "The disk is full. Make some room, then press Retry.",
    "unreachable": "Your music folder can't be reached. Is the drive plugged in?",
}
PRIVATE = (  # src/import.rs has it too, to offer the import
    "This playlist can't be opened. If it is private, make it public in Spotify, "
    "or import it from a file."
)
AN_ARTIST = "That link is an artist, not a playlist or album."
# Every way spotDL reads a query as an artist, whose every song it would fetch.
ARTIST = re.compile(r"open\.spotify\.com/(?:intl-[\w-]+/)?artist/|spotify:artist:|artist:", re.I)
# YouTube's refusals come and go, so a failed download is worth repeating.
ATTEMPTS = 3
# Songs worked on at once. Fewer of them use YouTube at the same time, see
# Handlers; the others are being looked up, converted or tagged.
SONGS_AT_ONCE = 8
# About how much of a technical cause is sent, from its end, for Copy details. It
# is cut between lines only: the app has yet to take names and secrets out of it,
# and could not tell half of one for what it is.
CAUSE_LIMIT = 8000
LINE_LIMIT = 100_000  # a longer line is left out altogether
PICTURE_LIMIT = 5 * 1024 * 1024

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


class Pulse:
    """Shows that a long step is still running, by counting its seconds."""

    def __init__(self, quiet: float = 5):
        self.quiet = quiet
        self.steps = {}  # key -> (start, event)
        self.lock = threading.Lock()
        threading.Thread(target=self._run, daemon=True).start()

    def show(self, key, **event):
        """Send an event whose `text` or `status` names what `key` is now doing."""
        with self.lock:
            name = "text" if "text" in event else "status"
            old = self.steps.get(key)
            same = old and old[1][name] == event[name]
            self.steps[key] = (old[0] if same else time.monotonic(), event)
            emit(**event)

    def stop(self, key):
        with self.lock:
            self.steps.pop(key, None)

    def _run(self):
        while True:
            time.sleep(1)
            with self.lock:
                for start, event in self.steps.values():
                    seconds = int(time.monotonic() - start)
                    if seconds >= self.quiet:
                        name = "text" if "text" in event else "status"
                        emit(**{**event, name: f"{event[name].rstrip('…')} ({seconds} s)"})


class Why(str):
    """A message that also remembers the technical cause behind it."""

    def __new__(cls, message: str, cause: str = "", full: bool = False):
        self = super().__new__(cls, message)
        self.cause = cause
        self.full = full  # the disk has no room left
        self.artist = ""  # the link, if this query turned out to be an artist
        return self


def named(exc: BaseException) -> str:
    """The error's class and words. One that cannot give its words still has a class."""
    try:
        said = str(exc) or (type(exc).__doc__ or "").strip().split("\n")[0]
        return f"{type(exc).__name__}: {said}"
    except Exception:
        return type(exc).__name__


def describe_error(exc: BaseException) -> str:
    """The error and each one behind it, the first cause last, since it is the
    end that is kept."""
    try:
        steps = []
        while exc is not None and len(steps) < 6:
            frames = traceback.extract_tb(exc.__traceback__)[-3:]
            # The file comes last: the app removes a path up to the end of its line.
            lines = [f"  in {f.name}, line {f.lineno} of {f.filename}" for f in frames]
            steps.append("\n".join([named(exc), *lines]))
            exc = exc.__cause__ or (None if exc.__suppress_context__ else exc.__context__)
        return "\ncaused by\n".join(steps)
    except Exception:
        # Telling why must never lose the report that something failed.
        return type(exc).__name__


def caused(cause: str) -> dict:
    """The extra field of an event that reports a failure."""
    if not cause:
        return {}
    # An odd character in a name must not make the app drop the whole event.
    cause = cause.encode("utf-8", "replace").decode("utf-8")
    kept, size = [], 0
    for line in reversed(cause.split("\n")):
        kept.append(line if len(line) <= LINE_LIMIT else "(a line too long to keep)")
        size += len(kept[-1]) + 1
        if size > CAUSE_LIMIT:
            break
    return {"cause": "\n".join(reversed(kept))}


class ErrorLog(list):
    """spotDL's shared error list, also filed under the song being processed."""

    def append(self, item):
        super().append(item)
        mine = _song_errors.get()
        if mine is not None:
            # spotDL adds to the list while it handles the error, so this is it.
            error = sys.exc_info()[1]
            cause = describe_error(error) if error else str(item)
            mine.append(Why(str(item), cause, disk.is_full(error)))


def last_answer(errors: list) -> str:
    """Why one song failed. If its last try was not even sent, what the song was
    told before is added, at the end where it is kept."""
    answered = [error for error in errors if NOT_ASKED not in error.cause]
    if not answered or answered[-1] is errors[-1]:
        return errors[-1].cause
    return f"{errors[-1].cause}\nbefore that, for this song:\n{answered[-1].cause}"


def friendly_error(raw: str) -> str:
    # spotDL fetches what a list did not say about a song, as it downloads it.
    if "while reinitializing song" in raw:
        lost = re.search(
            r"^(RequestError|ConnectionError|ProxyError|ConnectTimeout)\b",
            getattr(raw, "cause", ""),
            re.M,
        )
        return OFFLINE if lost else "Could not look this up on Spotify."
    if "YT-DLP download error" in raw:
        return REFUSED
    if "YouTube Music is refusing" in raw:
        return "YouTube Music is refusing this connection for now; try Retry later."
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

        response = requests.get(url, timeout=10, allow_redirects=False, stream=True)
        response.raise_for_status()
        data = b""
        for chunk in response.iter_content(1 << 16):
            data += chunk
            if len(data) > PICTURE_LIMIT:
                raise ValueError("the picture is too big")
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

    def use_for_tags(self):
        """Let spotDL tag songs with these pictures, not download them again."""
        import requests
        import spotdl.utils.metadata as metadata_module

        def get(url, **kwargs):
            # If this fails, spotDL leaves the picture out.
            try:
                path = self._fetch(url)
            except requests.RequestException:
                path = self._fetch(url)
            return SimpleNamespace(content=path.read_bytes())

        metadata_module.requests = SimpleNamespace(get=get)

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


def file_ids(path: Path, file=None) -> tuple[str, str]:
    """The Spotify link and ISRC a file is tagged with, empty if it has none.
    `file`: read this open one instead."""
    from mutagen import File

    try:
        tags = getattr(File(file or path), "tags", None)
        if tags is None:
            return "", ""
        if path.suffix.lower() in (".mp3", ".wav"):
            url, isrc = tags.get("WOAS"), tags.get("TSRC")
            return (url.url if url else ""), (str(isrc.text[0]) if isrc and isrc.text else "")
        prefix = "----:spotdl:" if path.suffix.lower() == ".m4a" else ""
        found = []
        for name in ("WOAS", "ISRC"):
            value = (tags.get(prefix + name) or [""])[0]
            found.append(value.decode("utf-8") if isinstance(value, bytes) else str(value))
        return found[0], found[1]
    except Exception as exc:
        print(f"Could not read tags of {path}: {exc}", file=sys.stderr)
        return "", ""


def is_this_song(path: Path, song, file=None) -> bool:
    """True only if the file's tags name this recording.

    WAV files of uiSpot 0.1.0 name neither link nor ISRC. Title, artists and
    album are no proof, so those files are left alone like any unknown file.
    """
    url, isrc = file_ids(path, file)
    return bool(url and url == song.url) or bool(isrc and isrc == song.isrc)


def is_other_file(path: Path, song) -> bool:
    """True if something is there that is not known to be this song."""
    return path.exists() and not is_this_song(path, song)


def tag_wav_files():
    """spotDL writes the Spotify link into WAV files as an empty tag. Repair it."""
    import spotdl.utils.metadata as metadata_module
    from mutagen.id3 import WOAS
    from mutagen.wave import WAVE

    original = metadata_module.embed_wav_file

    def embed_wav_file(output_file, song):
        original(output_file, song)
        audio = WAVE(output_file)
        audio.tags.setall("WOAS", [WOAS(url=song.url)])
        audio.save()

    metadata_module.embed_wav_file = embed_wav_file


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
    while is_other_file(path, song):
        number += 1
        path = computed.with_name(f"{computed.stem} ({number}){computed.suffix}")
    return path


def rename_to_free(path: Path, wanted: Path, style: str) -> Path:
    """Renames without ever replacing a file, which Windows sees to."""
    number = 1
    target = wanted
    while True:
        try:
            os.rename(path, target)
            return target
        except FileExistsError:
            number += 1
            target = wanted.with_name(wanted.stem + style.format(number) + wanted.suffix)


def open_own(path: Path, song):
    """Opens the song's own file, or returns None if it is not this song's.

    While it is open nobody can write to it, and delete_open deletes this very
    file, even if another one has its name by then.
    """
    if not is_this_song(path, song):
        return None
    create = ctypes.WinDLL("kernel32", use_last_error=True).CreateFileW
    create.restype = ctypes.c_void_p
    create.argtypes = [ctypes.c_wchar_p, *[ctypes.c_uint32] * 2, ctypes.c_void_p] + [
        *[ctypes.c_uint32] * 2,
        ctypes.c_void_p,
    ]
    # To read and delete; others may read, rename and delete. Only if it exists.
    handle = create(str(path), 0x80000000 | 0x00010000, 1 | 4, None, 3, 0, None)
    if handle == ctypes.c_void_p(-1).value:
        error = ctypes.WinError(ctypes.get_last_error())
        if isinstance(error, FileNotFoundError):
            return None
        raise error
    file = os.fdopen(msvcrt.open_osfhandle(handle, os.O_RDONLY), "rb")
    if is_this_song(path, song, file):
        return file
    file.close()  # another file took the place between the two checks
    return None


def is_open_file(file, path: Path) -> bool:
    try:
        return os.path.samestat(os.fstat(file.fileno()), os.stat(path))
    except OSError:
        return False


def delete_open(file):
    change = ctypes.WinDLL("kernel32", use_last_error=True).SetFileInformationByHandle
    change.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_uint32]
    yes = ctypes.c_ubyte(1)
    # 4 is FileDispositionInfo: delete it once it is closed.
    if not change(msvcrt.get_osfhandle(file.fileno()), 4, ctypes.byref(yes), 1):
        raise ctypes.WinError(ctypes.get_last_error())
    file.close()


def discard(path: Path, song):
    """Deletes the song's own file, and nothing else."""
    file = open_own(path, song)
    if file is not None:
        with file:
            delete_open(file)


def set_aside(file, path: Path) -> Path | None:
    """Renames the open file. Returns its new name, or None if another file has
    taken its place."""
    try:
        aside = rename_to_free(path, path.with_name(f"{path.stem} (replaced){path.suffix}"), " {}")
        if is_open_file(file, aside):
            return aside
        rename_to_free(aside, path, " ({})")
    except FileNotFoundError:
        pass
    return None


def save(result: Path, song, planned: Path, replace: bool) -> tuple[Path, bool]:
    """Moves a finished song to its place. Returns (where it is, was it moved).

    Files can appear or change during the download, so what matters is the file
    that turns out to be in the way. Only this song's own file is ever replaced,
    and it is kept until the new one is in place.
    """
    path, number = planned, 1
    old = aside = place = None
    try:
        while True:
            try:
                os.rename(result, path)
                break
            except FileExistsError:
                pass
            if not replace and is_this_song(path, song):
                return path, False
            if replace and old is None:
                old, place = open_own(path, song), path
                if old is not None:
                    aside = set_aside(old, path)
                    if aside is None:
                        old.close()
                        old = None
                if aside is not None or not os.path.lexists(path):
                    continue
            number += 1
            path = planned.with_name(f"{planned.stem} ({number}){planned.suffix}")
        if old is not None:
            try:
                delete_open(old)
            except OSError as exc:
                print(f"Could not remove {aside}: {exc}", file=sys.stderr)
        return path, True
    except BaseException:
        if aside is not None and is_open_file(old, aside):
            rename_to_free(aside, place, " ({})")
        raise
    finally:
        if old is not None:
            old.close()


def keep_work_inside(staging: Path):
    """Put spotDL's raw downloads in the job folder, so Cancel removes them too."""
    import spotdl.download.downloader as downloader_module
    import spotdl.providers.audio.base as provider_module

    def temp_path():
        raw = staging / "raw"
        # Not its parents: a job folder that is gone must not be made anew, or
        # nobody would notice that the drive or the folder went away.
        raw.mkdir(exist_ok=True)
        return raw

    provider_module.get_temp_path = temp_path
    downloader_module.get_temp_path = temp_path


def lyrics_meanwhile(downloader, seconds: float = 15):
    """Search for lyrics during the download, which never waits long for them."""
    import spotdl.download.downloader as downloader_module

    original = downloader.search_lyrics
    embed = downloader_module.embed_metadata
    searches = {}  # song link -> (worker, found, deadline)

    def search_lyrics(song):
        if downloader.lyrics_providers and song.url not in searches:
            found = []
            worker = threading.Thread(target=lambda: found.append(original(song)), daemon=True)
            worker.start()
            searches[song.url] = worker, found, time.monotonic() + seconds

    def embed_metadata(output_file, song, *args, **kwargs):
        if song.url in searches:
            worker, found, deadline = searches[song.url]
            worker.join(max(0, deadline - time.monotonic()))
            if found and found[0]:
                song.lyrics = found[0]
        return embed(output_file, song, *args, **kwargs)

    downloader.search_lyrics = search_lyrics
    downloader_module.embed_metadata = embed_metadata


def search_once(downloader):
    """A repeated download needs no second search."""
    original = downloader.search
    found = {}

    def search(song):
        if song.url not in found:
            found[song.url] = original(song)
        return found[song.url]

    downloader.search = search


def lookup_error(exc: BaseException) -> str:
    """Tells a missing connection, or a playlist that is not there, from a lookup
    that Spotify could not answer."""
    while exc is not None:
        if isinstance(exc, left_out.NoPlaylist):
            return PRIVATE
        # The names requests and spotapi use when nothing could be reached.
        if type(exc).__name__ in ("RequestError", "ConnectionError", "ProxyError", "ConnectTimeout"):
            return OFFLINE
        exc = exc.__cause__ or exc.__context__
    return "Could not look this up on Spotify."


def look_up_one(query: str, agreed: bool = False):
    """Returns (songs, message if the lookup failed). `agreed`: the user said yes
    to every song of an artist; without that an artist is not looked up at all."""
    from spotdl.utils.search import get_simple_songs, reinit_song

    # An imported list is read from our own file: nobody is asked about it.
    if imports.is_import(query) and "|" in query:
        if song := imports.again(query):
            return [song], ""
        query = query.partition("|")[2]
    if imports.is_import(query):
        try:
            name, found = imports.songs(query)
        except (OSError, ValueError, KeyError, TypeError, AttributeError) as exc:
            return [], Why(imports.GONE, describe_error(exc))
        left_out.name_list(name)
        return found, ""

    try:
        link = resolve(query)
        if not agreed and ARTIST.search(link):
            why = Why(AN_ARTIST)
            why.artist = link
            return [], why
        found = get_simple_songs([link])
    except BadLink as exc:
        return [], str(exc)
    except Exception as exc:
        traceback.print_exc()
        return [], Why(lookup_error(exc), describe_error(exc))
    if not found:
        if (left_out.noted() or {}).get("read"):
            return [], ""  # an empty list, or one of nothing but songs left out
        return [], "Nothing found for that link or name."
    songs, message, cause = [], "", ""
    for song in found:
        # The file name needs these; some list lookups may leave them out.
        if not (song.name and song.artists and song.url):
            try:
                song = reinit_song(song)
            except Exception as exc:
                print(f"Could not complete song details: {exc}", file=sys.stderr)
                cause = describe_error(exc)
        if song.name and song.artists and song.url:
            songs.append(song)
        elif "|http" in query:
            # A chosen link names one song, so losing it must be reported.
            message = Why("Could not look this up on Spotify.", cause)
    return songs, message


def look_up(queries: list[str], agreed: bool = False, lists: list | None = None):
    """Returns (songs without repeats, [(query, message)] for failed lookups).
    What a list had that cannot be downloaded is added to `lists`."""
    queries = list(dict.fromkeys(queries))
    songs = {}
    failures = []

    def one(query):
        with left_out.noting() as noted:
            return (*look_up_one(query, agreed), noted)

    with ThreadPoolExecutor(4) as pool:
        for query, (found, message, noted) in zip(queries, pool.map(one, queries)):
            if lists is not None and left_out.anything(noted):
                lists.append(noted)
            if message:
                # "audio link|Spotify link" picks the audio; the song is the second part.
                wanted = query.rpartition("|")[2] if "|http" in query else query
                failures.append((wanted, message))
            for song in found:
                songs.setdefault(song.url, song)
    return list(songs.values()), failures


def start_spotdl(queries: list[str] = ()):
    """`queries`: what will be looked up, to start on it while spotDL loads."""
    # The bundled ffmpeg and deno must win over anything installed on the PC.
    os.environ["PATH"] = str(app_dir() / "tools") + os.pathsep + os.environ.get("PATH", "")

    emit(type="status", text="Starting…")

    try:
        speed_up_lookups()
    except Exception as exc:  # lookups still work, only slowly
        print(f"Could not speed up lookups: {exc}", file=sys.stderr)
    prefetch = Prefetch(queries)

    from spotdl.utils.config import SPOTIFY_OPTIONS
    from spotdl.utils.spotify import SpotifyClient

    SpotifyClient.init(**SPOTIFY_OPTIONS)
    share_lookups(SpotifyClient(), prefetch)
    left_out.watch()
    # spotDL would rather use a deno that it once downloaded itself.
    import spotdl.providers.audio.base as provider_module

    provider_module.get_local_deno_yt_dlp_options = dict
    speed_up_search()


def candidates(query: str, limit: int = 12) -> int:
    """Lists other audio that could be the given song, best matches first."""
    start_spotdl([query])

    from spotdl.providers.audio import YouTube, YouTubeMusic
    from spotdl.types.song import Song
    from spotdl.utils.formatter import create_song_title
    from spotdl.utils.matching import order_results

    pulse = Pulse()
    pulse.show("search", type="status", text="Looking up the song…")
    try:
        song = Song.from_url(query)
    except Exception as exc:
        traceback.print_exc()
        emit(type="error", text=lookup_error(exc))
        return 1
    emit(type="song", title=song.name, artists=", ".join(song.artists), seconds=round(song.duration or 0))

    pulse.show("search", type="status", text="Searching for matches…")
    term = create_song_title(song.name, song.artists).lower()
    errors = []

    def search(make, text, options, keep):
        try:
            return make().get_results(text, **options)[:keep]
        except Exception as exc:
            errors.append(exc)
            print(f"Search failed: {exc}", file=sys.stderr)
            return []

    # Only the first few of each are shown.
    songs_only, videos = ({**options, "limit": 20} for options in YouTubeMusic.GET_RESULTS_OPTS)
    searches = [
        (YouTubeMusic, term, songs_only, 6),
        (YouTubeMusic, term, videos, 5),
        (YouTube, term, {}, 5),
    ]
    if song.isrc:
        searches.insert(0, (YouTubeMusic, song.isrc, songs_only, 3))
    unique = {}
    with ThreadPoolExecutor(len(searches)) as pool:
        for found in pool.map(lambda args: search(*args), searches):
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
    """Reports the Spotify link of a song known only by name, then its cover."""
    start_spotdl()

    from lookups import picture
    from match import find
    from spotdl.utils.spotify import SpotifyClient

    def search(term):
        return SpotifyClient().search(term, type="track")["tracks"]["items"]

    try:
        track = find(search, title, artist, album, seconds)
    except Exception:
        traceback.print_exc()
        emit(type="error", text="Could not search Spotify. Check your connection and try again.")
        return 1
    if track is None:
        emit(type="error", text="Could not find this exact song on Spotify.")
        return 1
    url = f"https://open.spotify.com/track/{track['id']}"
    emit(type="found", url=url)
    covers = Covers()
    covers.start([(url, picture((track.get("album") or {}).get("images")))])
    covers.finish()
    return 0


def place_songs(songs: list, preset: str, out: Path, fmt: str, settings) -> list[Path]:
    """The file each song belongs in. May complete entries of `songs` in place."""
    from spotdl.utils.search import reinit_song

    paths = []
    taken = set()
    for index, song in enumerate(songs):
        # Album folders must be known now, and be the same on a retry.
        # An imported song makes do with what its file said, so that the check of
        # its list, which works offline, and the download give the same path.
        imported = imports.is_import(song.list_url or "")
        album = "album" in NAMES[preset][0] and not (song.album_name and song.album_artist)
        if album and not imported:
            try:
                songs[index] = song = reinit_song(song)
            except Exception as exc:
                print(f"Could not complete album details: {exc}", file=sys.stderr)
        path = target_path(song, preset, out, fmt, settings)
        name = path.name
        number = 1
        # Two tracks can share a name: in this list, or with one saved earlier.
        while os.path.normcase(path) in taken or is_other_file(path, song):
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
    agreed: bool = False,
) -> int:
    start_spotdl(queries)

    import spotdl.download.downloader as downloader_module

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

    downloader = downloader_module.Downloader(
        {
            # Songs are built here and moved out only once complete.
            "output": "{track-id}.{output-ext}",
            "format": fmt,
            "audio_providers": audio,
            "lyrics_providers": LYRICS_PROVIDERS if lyrics else [],
            "bitrate": bitrate,
            "simple_tui": True,
            "threads": SONGS_AT_ONCE,
        }
    )
    downloader.loop.set_default_executor(ThreadPoolExecutor(3 * SONGS_AT_ONCE))
    handlers = Handlers(
        downloader_module.AudioProvider, fmt, data_file("youtube.json")
    )
    downloader_module.AudioProvider = handlers.take
    # Before keep_sound, which would convert a second time on a full disk.
    downloader_module.async_convert = disk_checked(downloader_module.async_convert)
    if bitrate == "auto":
        downloader_module.async_convert = handlers.keep_sound(downloader_module.async_convert)
    warm_up(downloader)
    tag_wav_files()

    pulse = Pulse()
    pulse.show("lookup", type="status", text="Looking up songs…")
    artists.watch(
        lambda number, total: pulse.show(
            "lookup", type="status", text=f"Looking up album {number} of {total}…"
        )
    )
    lists = []  # what each list had that cannot be downloaded
    songs, failures = look_up(queries, agreed, lists)
    pulse.stop("lookup")
    # An artist nobody said yes to is asked about by the app, and is no failure.
    for query, message in failures:
        if link := getattr(message, "artist", ""):
            emit(type="artist", query=query, url=link)
    asked = len(failures)
    failures = [(q, message) for q, message in failures if not getattr(message, "artist", "")]
    asked -= len(failures)
    # Nothing at all could be asked: say only that, so that the app can wait
    # for the connection instead of listing failures.
    if not songs and failures and all(message == OFFLINE for _, message in failures):
        emit(type="offline", **caused(getattr(failures[0][1], "cause", "")))
        return 1
    if lists:
        emit(type="leftout", lists=lists)
    if not songs and not failures:
        if not (lists or asked):
            emit(type="error", text="Nothing found for that link or name.")
            return 1
        if lists:
            emit(type="songs", songs=[])  # takes away the row of an earlier failure
        emit(type="done", ok=0, failed=0)
        return 0

    lyrics_meanwhile(downloader)
    search_once(downloader)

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
        row = {"id": song.url, "title": song.name, "artists": ", ".join(song.artists)}
        # A retry asks for it by this list again, see imports.py.
        if imports.is_import(song.list_url or ""):
            row["list"] = song.list_url
        listing.append(row)
    # A retried query that cannot be looked up still gets a (failed) row.
    failures = [(q, message) for q, message in failures if q not in files]
    for query, _ in failures:
        # An imported list's link means nothing to anyone: its name is shown.
        title = imports.name_of(query) if imports.is_import(query) else query
        listing.append({"id": query, "title": title, "artists": ""})
    emit(type="songs", songs=listing)

    outcome = {}  # id -> ok

    def report(song_id: str, ok: bool, skipped: bool = False, error: str = "", cause: str = ""):
        if song_id in outcome:
            return
        pulse.stop(song_id)
        outcome[song_id] = ok
        path = str(files[song_id]) if ok else ""
        more = caused(cause)
        emit(type="result", id=song_id, ok=ok, skipped=skipped, error=error, path=path, **more)

    for query, message in failures:
        report(query, False, error=message, cause=getattr(message, "cause", ""))

    covers = Covers()
    covers.use_for_tags()
    covers.start((song.url, song.cover_url) for song in songs)

    last = {}

    def on_progress(tracker, message):
        song_id = tracker.song.url
        # spotDL reports every chunk; only pass on changes.
        percent = max(0, min(100, int(tracker.progress)))
        # yt-dlp revises its size estimate, so never let the bar move backwards.
        state = (max(percent, last.get(song_id, (0,))[0]), message)
        if song_id not in files or last.get(song_id) == state:
            return
        last[song_id] = state
        if song_id not in outcome:
            pulse.show(song_id, type="progress", id=song_id, percent=state[0], status=message)

    downloader.progress_handler.update_callback = on_progress
    # Makes spotDL report real percentages instead of a fixed 70 while working.
    downloader.progress_handler.web_ui = True
    downloader.errors = ErrorLog()

    stopped = []  # "full" or "unreachable": why nothing more is to be tried

    def stop_if_trouble(full: bool) -> str:
        """Notes whether the disk or the folder is why something just failed."""
        if not stopped:
            if full:
                stopped.append("full")
            elif not work.is_dir():
                stopped.append("unreachable")
        return stopped[0] if stopped else ""

    search_and_download = downloader.async_search_and_download

    async def unless_stopped(song):
        # Here the song has its turn; spotDL schedules all of them at once.
        if stopped:
            return song, None
        done = await search_and_download(song)
        if done[1] is None:
            # Noted before the turn is given up, so that the next one sees it.
            stop_if_trouble(any(error.full for error in _song_errors.get() or []))
        return done

    downloader.async_search_and_download = unless_stopped
    original = downloader.pool_download

    async def pool_download(song):
        song_id = song.url
        final = files[song_id]
        if not overwrite and final.exists() and is_this_song(final, song):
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
                mine.append(Why(named(exc), describe_error(exc), disk.is_full(exc)))
            finally:
                handlers.give_back()
            if result is None and stop_if_trouble(any(e.full for e in mine)):
                break
            if result is not None or not any("YT-DLP download error" in e for e in mine):
                break
            if handlers.gate.gave_up():
                break
            if attempt < ATTEMPTS:
                await asyncio.sleep(max(3 * attempt, handlers.gate.rest()))
                if stopped:  # meanwhile another song found out
                    break

        # exportify.net names no picture: show the one found with the details.
        if not song.cover_url and getattr(done_song, "cover_url", None):
            covers.start([(song_id, done_song.cover_url)])
        if result is not None:
            result = Path(result).resolve()
        # Only ever move a file this job made.
        if result is None or result.parent != work or not result.exists():
            message = friendly_error(mine[-1] if mine else "")
            if fix and message == REFUSED and "youtu" not in queries[0].rpartition("|")[0]:
                message = "The download from that link failed."
            cause = last_answer(mine) if mine else "spotDL made no file and gave no reason."
            if stopped:
                message = STOPPED[stopped[0]]
                cause = cause if mine else ""  # it was not even tried
            report(song_id, False, error=message, cause=cause)
            return done_song, None
        try:
            final.parent.mkdir(parents=True, exist_ok=True)
        except OSError as exc:
            why = stop_if_trouble(disk.is_full(exc))
            message = STOPPED.get(why) or f"Could not create the folder: {exc.strerror}"
            report(song_id, False, error=message, cause=describe_error(exc))
            return done_song, None
        try:
            # Either way the old file survives any earlier failure.
            final, moved = save(result, song, final, replace=overwrite)
            files[song_id] = final
            # Saved under another name or format now: drop the wrong audio. A file
            # in another save folder is not this job's to delete.
            if (
                old is not None
                and old.is_relative_to(out)
                and old.exists()
                and not os.path.samefile(old, final)
            ):
                try:
                    discard(old, song)
                except OSError as exc:
                    print(f"Could not remove {old}: {exc}", file=sys.stderr)
            report(song_id, True, skipped=not moved)
        except OSError as exc:
            why = stop_if_trouble(disk.is_full(exc))
            message = STOPPED.get(why) or f"Could not save the file: {exc.strerror}"
            report(song_id, False, error=message, cause=describe_error(exc))
        return done_song, final

    downloader.pool_download = pool_download

    if songs:
        emit(type="status", text=f"Downloading {len(songs)} song(s)…")
    try:
        downloader.download_multiple_songs(songs)
        for song in songs:
            report(song.url, False, error=STOPPED[stopped[0]] if stopped else "The download failed.")
    finally:
        covers.finish()

    ok = sum(outcome.values())
    if stopped:  # instead of "done", which would give another reason
        emit(type=stopped[0])
        return 1
    emit(type="done", ok=ok, failed=len(outcome) - ok)
    return 0 if ok == len(outcome) else 1


def disk_checked(convert):
    """Wraps spotDL's converter. It only returns ffmpeg's words, and puts them in
    a file that the error then names; a full disk has to be raised as one."""

    async def converter(input_file, output_file, **options):
        done = await convert(input_file, output_file, **options)
        if not done[0] and disk.said_full((done[1] or {}).get("error")):
            raise OSError(errno.ENOSPC, os.strerror(errno.ENOSPC))
        return done

    return converter


def count(queries: list[str]) -> int:
    """For the question about an artist: the name and picture, then how much
    there is. No album is opened."""
    import lookups

    engine = sys.modules[__name__]
    if lookups.describe(engine, queries):
        emit(type="offline")
        return 1
    try:
        kind, key = resolve(queries[0]).split("/")[-2:]
        if kind == "artist":
            found = artists.releases(key)
            emit(type="count", releases=len(found), songs=sum(tracks for _, tracks in found))
    except Exception as exc:
        traceback.print_exc()
        offline = lookup_error(exc) == OFFLINE
        # Without a number the question is still a good one.
        emit(type="offline" if offline else "uncounted")
        return 1
    return 0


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
    # The query is a song name; reports the best matches, see lookups.py.
    parser.add_argument("--search", action="store_true")
    # Names and pictures of the links given, see lookups.py.
    parser.add_argument("--describe", action="store_true")
    # How many releases and songs an artist has, without downloading.
    parser.add_argument("--count", action="store_true")
    # The user said yes to downloading every song of the artist.
    parser.add_argument("--agreed-artist", action="store_true")
    # The query is a song title; reports its Spotify link instead of downloading.
    parser.add_argument("--match", action="store_true")
    parser.add_argument("--artist", default="")
    parser.add_argument("--album", default="")
    parser.add_argument("--seconds", type=int, default=0)
    # Where imported playlists are kept, see imports.py.
    parser.add_argument("--imports")
    # With --list-only: the pictures of an imported list are wanted.
    parser.add_argument("--pictures", action="store_true")
    # The query is an Exportify file; reports the lists in it, see imports.py.
    parser.add_argument("--read-import", action="store_true")
    parser.add_argument("--import-name", default="")
    args = parser.parse_args()
    imports.folder = Path(args.imports) if args.imports else None
    asking = args.candidates or args.match or args.search or args.describe or args.count
    asking = asking or args.read_import
    if not asking and not (args.out and args.staging):
        parser.error("--out and --staging are required")

    # Keep library chatter off the event stream, and never let an odd character
    # in a song title crash it.
    if sys.stderr is not None:
        sys.stderr.reconfigure(errors="replace")
    sys.stdout = sys.stderr
    try:
        if args.read_import:
            return imports.read(sys.modules[__name__], args.query[0], args.import_name)
        if args.candidates:
            return candidates(args.query[0])
        if args.match:
            return now_playing(args.query[0], args.artist, args.album, args.seconds)
        if args.search or args.describe:
            import lookups

            engine = sys.modules[__name__]
            if args.search:
                return lookups.search(engine, args.query[0])
            return lookups.describe(engine, args.query)
        if args.count:
            return count(args.query)
        if args.list_only:
            from playlists import list_playlist

            engine = sys.modules[__name__]
            return list_playlist(
                engine, args.query[0], args.out, args.format, args.name, args.pictures
            )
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
            args.agreed_artist,
        )
    except BaseException as exc:  # report everything to the window
        traceback.print_exc()
        if disk.is_full(exc):
            emit(type="full", **caused(describe_error(exc)))
        elif args.staging and not Path(args.staging).parent.is_dir():
            emit(type="unreachable", **caused(describe_error(exc)))
        else:
            emit(type="error", text=named(exc), **caused(describe_error(exc)))
        return 1


if __name__ == "__main__":
    code = main()
    _out.flush()
    if sys.stderr is not None:
        sys.stderr.flush()
    # Everything is saved and reported. Skip Python's own clean-up, which takes
    # a while and would wait for anything still running in the background.
    os._exit(code)
