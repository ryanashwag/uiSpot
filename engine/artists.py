"""Every release of an artist.

The library reads only an artist's overview page, which holds at most ten
albums, ten singles and ten compilations, so this reads the full lists instead.
"""

import sys
import traceback
from concurrent.futures import ThreadPoolExecutor

import left_out

SECTIONS = ("albums", "singles", "compilations")
PAGE = 50
# Two lookups of one recording differ by less than this.
SLACK_SECONDS = 3


def releases(artist_id: str) -> list[tuple[str, int]]:
    """(album link, number of tracks) of every release, without opening any."""
    import spotapi

    api = spotapi.Artist()
    found = {}
    for section in SECTIONS:
        offset = 0
        while True:
            answer = api.get_artist_discography(artist_id, section=section, offset=offset, limit=PAGE)
            page = answer["data"]["artistUnion"]["discography"][section]
            for group in page["items"]:
                # One release in its editions: the first stands for all.
                first = group["releases"]["items"][0]
                link = f"https://open.spotify.com/album/{first['id']}"
                found.setdefault(link, (first.get("tracks") or {}).get("totalCount") or 0)
            offset += len(page["items"])
            if not page["items"] or offset >= page["totalCount"]:
                break
    return list(found.items())


def without_repeats(songs: list) -> list:
    """Leaves out a recording listed again: the same title, the same main artist
    and about the same length. Live or extended versions differ in one of these."""
    from spotdl.utils.formatter import slugify

    def plain(text: str) -> str:
        return slugify(text) or text.casefold()

    kept, lengths = [], {}
    for song in songs:
        if not (song.name and song.artists and song.duration):
            kept.append(song)
            continue
        key = plain(song.name), plain(song.artists[0])
        if any(abs(song.duration - other) <= SLACK_SECONDS for other in lengths.get(key, [])):
            continue
        lengths.setdefault(key, []).append(song.duration)
        kept.append(song)
    return kept


def album_songs(link: str):
    """(songs of one release or the error if two tries both failed, what it left
    out). Runs on a thread of its own, so it notes that for itself."""
    from spotdl.types.album import Album

    for _ in range(2):
        try:
            with left_out.noting() as noted:
                return Album.from_url(link, fetch_songs=False).songs, noted
        except Exception as exc:
            traceback.print_exc()
            error = exc
    return error, None


def metadata(url: str, progress) -> tuple[dict, list]:
    """Stands in for spotDL's Artist.get_metadata. `progress` is told which album
    of how many is being looked up."""
    from spotdl.utils.spotify import SpotifyClient

    artist = SpotifyClient().artist(url)
    left_out.name_list(artist["name"])
    links = [link for link, _ in releases(url.split("?")[0].rstrip("/").rsplit("/", 1)[-1])]
    songs, errors = [], []
    with ThreadPoolExecutor(4) as pool:
        found = pool.map(album_songs, links)
        for number in range(1, len(links) + 1):
            progress(number, len(links))
            album, noted = next(found)
            if isinstance(album, Exception):
                errors.append(album)
                continue
            songs += album
            for kind in left_out.KINDS:
                left_out.note(kind, noted[kind])
    if errors and not songs:
        raise errors[0]  # such as no connection at all
    if errors:
        print(f"{len(errors)} albums of {url} could not be looked up", file=sys.stderr)
        left_out.note("albums", len(errors))
    details = {"name": artist["name"], "genres": [], "url": url, "albums": links}
    return details, without_repeats(songs)


def watch(progress):
    """Makes spotDL look up artists this way. Call once spotDL is there."""
    from spotdl.types.artist import Artist

    Artist.get_metadata = staticmethod(lambda url: metadata(url, progress))
