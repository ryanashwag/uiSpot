"""Playlists saved to a file by Exportify (exportify.app and exportify.net):
reading the file, and giving the songs kept from it to spotDL.

Nothing here asks Spotify anything. spotDL fills in what a file lacks when a
song is downloaded, as it does for a playlist's songs.
"""

import csv
import functools
import io
import json
import re
import struct
import traceback
import zipfile
import zlib
from pathlib import Path

# The "link" of an imported list. src/import.rs makes the same ones.
PREFIX = "uispot:import:"
# Said by src/import.rs too.
GONE = "The imported file is gone. Import it again."
NO_SONGS = "That file has no Spotify songs in it. Choose the .csv or .zip that Exportify saved."
TOO_BIG = "That file is too big for uiSpot to read."
OLDER = (
    "This file is from an older Exportify and has no Spotify links in it. "
    "Export it again, then choose the new file."
)
# What is read at most, counted while reading: a zip can claim anything.
FILE_LIMIT = 50 * 1024 * 1024
UNPACKED_LIMIT = 200 * 1024 * 1024
ENTRY_LIMIT = 2000
SONG_LIMIT = 50_000  # in one list
ALL_SONGS_LIMIT = 200_000
ROW_LIMIT = 200_000

TRACK = re.compile(
    r"(?:spotify:track:|https?://open\.spotify\.com/(?:intl-[\w-]+/)?track/)"
    r"([A-Za-z0-9]{1,64})/?(?:[?#]\S*)?"
)
ALBUM = re.compile(r"spotify:album:([A-Za-z0-9]{1,64})")
DATE = re.compile(r"\d{4}(-\d\d){0,2}")
ISRC = re.compile(r"[A-Z]{2}[A-Z0-9]{3}\d{7}", re.I)
PICTURE = re.compile(
    r"https://(?:i\.scdn\.co|mosaic\.scdn\.co|[a-z0-9.-]+\.(?:scdn\.co|spotifycdn\.com))/[\w./%=&?~+-]*",
    re.A,
)

# Where the app keeps what was imported; set by engine.py.
folder: Path | None = None


class Unreadable(Exception):
    """What to tell the user about a file that cannot be used."""


# ---- Reading the file


def track_link(cell: str) -> str | None:
    """The plain link of a track, by the rules of src/links.rs."""
    found = TRACK.fullmatch(cell.strip())
    return f"https://open.spotify.com/track/{found[1]}" if found else None


def picture(address) -> str | None:
    """The address, if it is one of Spotify's own pictures."""
    # Matched whole, by plain characters only: programs differ in how they read
    # an odd address, such as one with a user name or a backslash.
    return address if isinstance(address, str) and PICTURE.fullmatch(address) else None


def number(text: str) -> int | None:
    return int(text) if text.isascii() and text.isdigit() and len(text) < 12 else None


def yes_or_no(text: str) -> bool | None:
    return {"true": True, "false": False}.get(text.lower())


def layout_of(row: list) -> str | None:
    """Which site and age of file a row is from, told by its values: the header
    is translated by one site, and columns were added over the years."""

    def has(column, test):
        return len(row) > column and bool(test(row[column].strip()))

    date = lambda text: text in ("", "undefined") or DATE.fullmatch(text)  # noqa: E731
    linked = has(2, lambda text: text.startswith("spotify:artist:")) or has(
        4, lambda text: text.startswith("spotify:album:")
    )
    if linked and has(12, number):
        return "app"
    isrc = lambda text: text in ("", "undefined") or ISRC.fullmatch(text)  # noqa: E731
    if has(1, isrc) and has(5, date) and has(6, str.isdigit):
        return "net"
    if has(4, date) and has(5, str.isdigit):
        return "net before ISRC"
    # exportify.app's first files: disc, track and length side by side.
    if all(has(column, str.isdigit) for column in (4, 5, 6)):
        return "app at first"
    return None


def read_row(layout: str, row: list) -> dict:
    """The values of one row by name, as text."""
    value = lambda column: row[column].strip() if len(row) > column else ""  # noqa: E731
    if layout == "app":
        # Names are joined with ", ", and a comma inside one is written "\,".
        names = lambda text: [n.replace("\\,", ",") for n in re.split(r"(?<!\\), ", text)]  # noqa: E731
        album = ALBUM.fullmatch(value(4))
        return dict(
            name=value(1), artists=names(value(3)), album_id=album and album[1],
            album_name=value(5), album_artist=names(value(7))[0], date=value(8),
            cover_url=value(9), disc_number=value(10), track_number=value(11), ms=value(12),
            explicit=value(14), isrc=value(16),
        )  # fmt: skip
    if layout == "app at first":
        return dict(
            name=value(1), artists=value(2).split(","), album_name=value(3),
            disc_number=value(4), track_number=value(5), ms=value(6),
        )  # fmt: skip
    value_or_none = lambda column: "" if value(column) == "undefined" else value(column)  # noqa: E731
    start = 2 if layout == "net" else 1  # older files have no ISRC column
    return dict(
        isrc=value_or_none(1) if layout == "net" else "",
        name=value_or_none(start), album_name=value_or_none(start + 1),
        artists=value_or_none(start + 2).split(";"), date=value_or_none(start + 3),
        ms=value_or_none(start + 4), explicit=value_or_none(start + 6),
    )  # fmt: skip


def details(layout: str, row: list, url: str) -> dict | str:
    """What is kept about one song, or why it cannot be downloaded."""
    found = read_row(layout, row)
    name = found["name"]
    ms = found.get("ms", "")
    # Spotify knows a song it no longer has by neither name nor length.
    if not name or ms == "0":
        return "gone"
    artists = [artist.strip() for artist in found["artists"] if artist.strip()]
    if not artists:
        return "other"
    milliseconds = number(ms)
    date = found.get("date", "")
    isrc = found.get("isrc", "")
    return {
        "url": url,
        "name": name,
        "artists": artists,
        "album_name": found.get("album_name") or None,
        "album_artist": found.get("album_artist") or None,
        "album_id": found.get("album_id") or None,
        "disc_number": number(found.get("disc_number", "")),
        "track_number": number(found.get("track_number", "")),
        "duration": milliseconds // 1000 if milliseconds else None,
        "date": date if DATE.fullmatch(date) else None,
        "isrc": isrc if ISRC.fullmatch(isrc) else "",
        "cover_url": picture(found.get("cover_url", "")),
        "explicit": yes_or_no(found.get("explicit", "")),
    }


def is_older_export(rows) -> bool:
    """A file of songs that names none of them by its link."""
    header = next(rows, [])
    if "Track Name" not in header or not any(c.startswith("Artist") for c in header):
        return False
    first = [row[0] for row in rows if row]
    return bool(first) and not any(c.startswith("spotify:") or track_link(c) for c in first)


def read_table(data: bytes) -> dict:
    """One CSV file: its songs without repeats, and how many of which kind
    cannot be downloaded."""
    found = {"songs": [], "files": 0, "podcasts": 0, "gone": 0, "other": 0}
    found.update(capped=False, older=False)
    text = data.decode("utf-8-sig", "replace")

    def rows():  # one at a time: a hostile file can hold millions
        for number, row in enumerate(csv.reader(io.StringIO(text, newline=""))):
            if number == ROW_LIMIT:
                raise Unreadable(TOO_BIG)
            yield row

    layouts = (layout_of(row) for row in rows() if row and track_link(row[0]))
    layout = next((each for each in layouts if each), None)
    if layout is None:
        found["older"] = is_older_export(rows())
        return found
    seen = set()
    for index, row in enumerate(rows()):
        entry = row[0].strip() if row else ""
        url = track_link(entry)
        key = url or entry or tuple(row)
        # The first row is the header; a list counts each entry once.
        if key in seen or (index == 0 and not url) or not any(cell.strip() for cell in row):
            continue
        seen.add(key)
        if url:
            song = details(layout, row, url)
        elif entry.startswith("spotify:local:"):
            song = "files"
        elif entry.startswith("spotify:episode:") or "open.spotify.com/episode/" in entry:
            song = "podcasts"
        else:
            song = "other"
        if isinstance(song, str):
            found[song] += 1
        elif len(found["songs"]) < SONG_LIMIT:
            found["songs"].append(song)
        else:
            found["capped"] = True
    return found


def list_name(file_name: str, single: bool) -> str:
    """The list's name comes from the file's: the real one is not in the file."""
    name = file_name.replace("\\", "/").rsplit("/", 1)[-1]
    name = re.sub(r"\.csv$", "", name, flags=re.I)
    if single:  # a browser saving the same file twice adds " (1)"
        name = re.sub(r" \(\d+\)$", "", name)
    name = "".join(char for char in name if char.isprintable()).replace("_", " ")
    name = " ".join(name.split())[:255]
    if name.lower() in ("liked", "liked songs"):
        return "Liked Songs"
    if name.lower() == "saved albums":
        return "Saved albums"
    return name[:1].upper() + name[1:] or "Playlist"


def unpack(data: bytes):
    """(name, contents) of every CSV file in a zip. Nothing is written to disk,
    and the names are only shown."""
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            entries = archive.infolist()
            if len(entries) > ENTRY_LIMIT:
                raise Unreadable(TOO_BIG)
            total = 0
            for entry in entries:
                name = entry.filename.rsplit("/", 1)[-1]
                if not name.lower().endswith(".csv") or name.startswith("._"):
                    continue
                if entry.flag_bits & 1:  # encrypted
                    raise Unreadable(NO_SONGS)
                chunks = []
                with archive.open(entry) as packed:
                    while chunk := packed.read(1 << 20):
                        total += len(chunk)
                        if total > UNPACKED_LIMIT:
                            raise Unreadable(TOO_BIG)
                        chunks.append(chunk)
                yield name, b"".join(chunks)
    except (
        zipfile.BadZipFile, zlib.error, NotImplementedError, RuntimeError, OSError, EOFError,
        ValueError, struct.error,
    ) as exc:  # fmt: skip
        raise Unreadable(NO_SONGS) from exc


def read_file(path: str, shown: str) -> list[dict]:
    """The lists in a .csv or .zip file called `shown`."""
    csv.field_size_limit(FILE_LIMIT)
    with open(path, "rb") as file:
        data = file.read(FILE_LIMIT + 1)
    if len(data) > FILE_LIMIT:
        raise Unreadable(TOO_BIG)
    zipped = data.startswith(b"PK")
    files = unpack(data) if zipped else [(shown, data)]
    lists, older, names = [], False, set()
    for file_name, contents in files:
        try:
            found = read_table(contents)
        except csv.Error:
            continue
        older |= found.pop("older")
        # A list of albums, or of nothing that can be had, is left out.
        if not found["songs"]:
            continue
        name = wanted = list_name(file_name, single=not zipped)
        count = 1
        while name.lower() in names:
            count += 1
            name = f"{wanted} ({count})"
        names.add(name.lower())
        lists.append({"name": name, **found})
        if sum(len(each["songs"]) for each in lists) > ALL_SONGS_LIMIT:
            raise Unreadable(TOO_BIG)
    if not lists:
        raise Unreadable(OLDER if older else NO_SONGS)
    return lists


def read(engine, path: str, shown: str) -> int:
    """For the import card: reports the lists in the file."""
    try:
        engine.emit(type="imported", lists=read_file(path, shown))
        return 0
    except Unreadable as why:
        engine.emit(type="error", text=str(why))
    except Exception:  # an odd file is not a reason to show a traceback
        traceback.print_exc()
        engine.emit(type="error", text=NO_SONGS)
    return 1


# ---- The songs kept from it


def is_import(query: str) -> bool:
    return query.startswith(PREFIX)


def load(query: str) -> dict:
    """The stored list behind an imported list's link. Raises if it is not there."""
    key = query.removeprefix(PREFIX)
    # Checked before it becomes part of a path.
    if folder is None or not re.fullmatch(r"[0-9a-f]{16}", key):
        raise ValueError(f"Not an imported list: {key!r}")
    data = json.loads((folder / f"{key}.json").read_text(encoding="utf-8-sig"))
    if not (isinstance(data["name"], str) and isinstance(data["songs"], list)):
        raise ValueError("Not an imported list")
    return data


def name_of(query: str) -> str:
    """What to call the list where its link would otherwise be shown."""
    try:
        return load(query)["name"]
    except (OSError, ValueError, KeyError, TypeError):
        return "Imported playlist"


def songs(query: str) -> tuple[str, list]:
    """(name, songs), built as spotDL's Playlist.get_metadata builds them."""
    from spotdl.types.song import Song

    data = load(query)
    found = []
    for position, song in enumerate(data["songs"], 1):
        url = track_link(song["url"])
        artists = [str(artist) for artist in song["artists"]]
        if not (url and song["name"] and artists):
            continue
        date = song.get("date") or None
        found.append(
            Song.from_missing_data(
                name=song["name"],
                artists=artists,
                artist=artists[0],
                album_id=song.get("album_id"),
                album_name=song.get("album_name"),
                album_artist=song.get("album_artist"),
                disc_number=song.get("disc_number"),
                duration=song.get("duration"),
                year=date[:4] if date else None,
                date=date,
                track_number=song.get("track_number"),
                song_id=url.rsplit("/", 1)[1],
                explicit=song.get("explicit"),
                url=url,
                isrc=song.get("isrc") or None,  # None, so that spotDL fills it in
                cover_url=picture(song.get("cover_url")),
                list_position=position,
                list_name=data["name"],
                list_url=query,
                list_length=len(data["songs"]),
            )
        )
    return data["name"], found


@functools.lru_cache
def by_link(query: str) -> dict:
    try:
        return {song.url: song for song in songs(query)[1]}
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return {}


def again(query: str):
    """The song that a retry or Fix asks for as "list|link" or "list|audio|link",
    as the list has it, so that it gets the file the list's check looks for.
    None if the list no longer has it."""
    origin, _, rest = query.partition("|")
    audio, _, link = rest.rpartition("|")
    song = by_link(origin).get(link)
    if song:
        song.download_url = audio or None
    return song
