"""Songs a playlist or album lists that cannot be downloaded, which spotDL and
the library under it leave out without a word. Also tells a playlist that is not
there from one that could not be read.

They are counted in Spotify's own pages: the library's formatter swallows what it
cannot read and calls every entry with sound a track, podcast episodes too.
"""

import contextlib
import contextvars
import sys

# What is noted about the list being looked up, if one is.
_noted = contextvars.ContextVar("noted", default=None)
_watching = False
KINDS = ("files", "podcasts", "gone", "other")


class NoPlaylist(Exception):
    """Spotify says there is no such playlist: it is private, or gone."""


@contextlib.contextmanager
def noting():
    """Collects what is left out of the one list looked up meanwhile."""
    found = {"name": "", "read": False, "files": 0, "podcasts": 0, "gone": 0, "other": 0, "albums": 0}
    token = _noted.set(found)
    try:
        yield found
    finally:
        _noted.reset(token)


def noted() -> dict | None:
    return _noted.get()


def note(kind: str, number: int = 1):
    noted = _noted.get()
    if noted is not None:
        noted[kind] += number


def name_list(name: str):
    """Notes that the list itself could be read, whatever is in it."""
    noted = _noted.get()
    if noted is not None:
        noted.update(name=name, read=True)


def anything(noted: dict) -> bool:
    return any(noted[kind] for kind in (*KINDS, "albums"))


def _start_over():
    """The counts are of the latest read of the pages, never of two added up."""
    noted = _noted.get()
    if noted is not None:
        noted.update(dict.fromkeys(KINDS, 0))


def _by_address(uri: str, types: str) -> str | None:
    """What the address and type of an entry alone say about why it cannot be had."""
    if uri.startswith("spotify:local:") or "Local" in types:
        return "files"
    if uri.startswith("spotify:episode:") or "Episode" in types:
        return "podcasts"
    if "NotFound" in types or "Restricted" in types:
        return "gone"
    return None


def in_playlist(item: dict, formatter) -> str | None:
    """Why one entry of a playlist page cannot be downloaded, or None if it can."""
    try:
        wrapper = item.get("itemV2") or {}
        data = wrapper.get("data") or {}
        uri = data.get("uri") or ((item.get("itemV3") or {}).get("data") or {}).get("uri") or ""
        if kind := _by_address(uri, f"{wrapper.get('__typename')} {data.get('__typename')}"):
            return kind
        if not uri.startswith("spotify:track:"):
            return "other"
        track = formatter.formatPlaylistTrack(item)["track"]
        if not (track["name"] and track["duration_ms"]):
            return "gone"
        # What spotDL itself asks of a song, and would crash without.
        names = [artist["name"] for artist in track["artists"]]
        if track["type"] != "track" or not names or not all(names):
            return "other"
        return None
    except Exception:
        return "other"


def in_album(item: dict, formatter) -> str | None:
    """The same for an entry of an album page."""
    try:
        track = item.get("track") or {}
        uri = track.get("uri") or ""
        if kind := _by_address(uri, str(track.get("__typename"))):
            return kind
        if not uri.startswith("spotify:track:"):
            return "other"
        if not (track.get("name") and (track.get("duration") or {}).get("totalMilliseconds")):
            return "gone"
        artists = formatter.formatArtists(track["artists"]["items"])
        if not artists:
            return "other"
        formatter.formatTrack(dict(track), artists)
        return None
    except Exception:
        return "other"


def _keep(items: list, why, formatter) -> list:
    kept = []
    for item in items:
        if kind := why(item, formatter):
            note(kind)
        else:
            kept.append(item)
    return kept


def check_playlist(answer):
    """Raises NoPlaylist if Spotify answered that there is no such playlist."""
    found = ((answer.get("data") or {}).get("playlistV2") or {}).get("__typename")
    if found == "NotFound":
        raise NoPlaylist("Spotify has no such playlist")
    return answer


def watch():
    """Patches the libraries. Call once spotDL is there, before the first lookup."""
    global _watching
    if _watching:
        return
    _watching = True

    import spotapi
    from SpotipyFree.Formatter import SpotifyFormatter
    from spotdl.types.album import Album
    from spotdl.types.playlist import Playlist

    info = spotapi.PublicPlaylist.get_playlist_info
    playlist_pages = spotapi.PublicPlaylist.paginate_playlist
    album_pages = spotapi.PublicAlbum.paginate_album
    format_tracks = SpotifyFormatter.formatTracks

    def get_playlist_info(self, *args, **kwargs):
        return check_playlist(info(self, *args, **kwargs))

    def paginate_playlist(self):
        _start_over()
        for chunk in playlist_pages(self):
            yield {**chunk, "items": _keep(chunk["items"], in_playlist, SpotifyFormatter)}

    def paginate_album(self):
        _start_over()
        for items in album_pages(self):
            yield _keep(items, in_album, SpotifyFormatter)

    def formatTracks(tracks):
        # One odd track must not lose the whole album.
        found = []
        for track in tracks:
            try:
                found += format_tracks([track])
            except Exception as exc:
                print(f"Left out an album track: {exc!r}", file=sys.stderr)
        return found

    def remember_name(cls):
        original = cls.get_metadata

        def get_metadata(url):
            metadata, songs = original(url)
            name_list(metadata.get("name") or "")
            return metadata, songs

        cls.get_metadata = staticmethod(get_metadata)

    spotapi.PublicPlaylist.get_playlist_info = get_playlist_info
    spotapi.PublicPlaylist.paginate_playlist = paginate_playlist
    spotapi.PublicAlbum.paginate_album = paginate_album
    SpotifyFormatter.formatTracks = staticmethod(formatTracks)
    remember_name(Playlist)
    remember_name(Album)
