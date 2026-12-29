"""List-only mode for saved playlists: what is in a list, and which songs are saved.

Nothing is downloaded. Lookup, naming and cover saving are the download's own,
so "have" means exactly "a download would skip this song".
"""

import sys
from pathlib import Path

import imports
import left_out
from shortlinks import BAD


def pictures(engine, songs: list) -> list[str]:
    """The pictures for an imported list: of the first four songs with different
    albums, or of the first alone if there are not four."""
    albums = {}
    for song in songs:
        if song.cover_url:
            albums.setdefault(song.album_id or song.album_name or song.cover_url, song.cover_url)
        if len(albums) == 4:
            break
    found, covers = [], engine.Covers()
    for address in albums.values():
        try:
            found.append(str(covers._fetch(address).resolve()))
        except Exception as exc:  # a missing picture is not worth failing for
            print(f"Cover art failed: {exc}", file=sys.stderr)
        if len(albums) < 4 and found:
            break
    return found if len(found) == 4 else found[:1]


def list_playlist(
    engine, url: str, out_dir: str, fmt: str, preset: str, with_pictures: bool = False
) -> int:
    """`engine` is the running engine.py module."""
    engine.start_spotdl()

    from spotdl.types.album import Album
    from spotdl.types.playlist import Playlist
    from spotdl.utils.config import DOWNLOADER_OPTIONS

    found = {}  # the list's own name, picture and full address

    def remember(cls):
        original = cls.get_metadata

        def get_metadata(address):
            metadata, songs = original(address)
            found.update(metadata)
            return metadata, songs

        cls.get_metadata = staticmethod(get_metadata)

    remember(Playlist)
    remember(Album)
    imported = imports.is_import(url)
    if imported:  # nothing above is asked for it
        found.update(name=imports.name_of(url), url=url)

    lists = []  # what the list has that cannot be downloaded
    songs, failures = engine.look_up([url], lists=lists)
    # A list of nothing but such songs, or an empty one, is read all the same.
    if not found or failures:
        why = failures[0][1] if failures else ""
        clear = why in (engine.OFFLINE, engine.PRIVATE, engine.AN_ARTIST, BAD, imports.GONE)
        text = why if clear else "Could not read this playlist. Try again later."
        engine.emit(type="error", text=text)
        return 1
    if lists:
        engine.emit(type="leftout", lists=lists)

    out = Path(out_dir).resolve()
    files = engine.place_songs(songs, preset, out, fmt, DOWNLOADER_OPTIONS)
    listing = [
        {
            "id": song.url,
            "title": song.name,
            "artists": ", ".join(song.artists),
            "have": path.exists(),
            "path": str(path),
        }
        for song, path in zip(songs, files)
    ]

    cover = ""
    # Albums have no picture of their own; their songs carry it.
    address = found.get("cover_url") or (songs[0].cover_url if songs else "")
    # An imported list's pictures are fetched once, when asked for.
    more = {}
    if imported:
        address = ""
        more["covers"] = pictures(engine, songs) if with_pictures else []
    if address:
        try:
            cover = str(engine.Covers()._fetch(address).resolve())
        except Exception as exc:  # a missing picture is not worth failing for
            print(f"Cover art failed: {exc}", file=sys.stderr)

    engine.emit(
        type="playlist",
        name=found.get("name") or "Playlist",
        url=found.get("url") or url,
        cover=cover,
        songs=listing,
        **more,
    )
    return 0
