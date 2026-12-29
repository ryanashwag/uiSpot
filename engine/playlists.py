"""List-only mode for saved playlists: what is in a list, and which songs are saved.

Nothing is downloaded. Lookup, naming and cover saving are the download's own,
so "have" means exactly "a download would skip this song".
"""

import sys
from pathlib import Path


def list_playlist(engine, url: str, out_dir: str, fmt: str, preset: str) -> int:
    """`engine` is the running engine.py module."""
    from spotdl.types.album import Album
    from spotdl.types.playlist import Playlist
    from spotdl.utils.config import DOWNLOADER_OPTIONS, SPOTIFY_OPTIONS
    from spotdl.utils.spotify import SpotifyClient

    SpotifyClient.init(**SPOTIFY_OPTIONS)
    try:
        engine.speed_up_lookups()
    except Exception as exc:  # lookups still work, only slowly
        print(f"Could not speed up lookups: {exc}", file=sys.stderr)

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

    songs, _ = engine.look_up([url])
    if not found or not songs:
        engine.emit(type="error", text="Could not read this playlist. Is it public?")
        return 1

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
    address = found.get("cover_url") or songs[0].cover_url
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
    )
    return 0
