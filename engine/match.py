"""Picks the Spotify track that is the song Windows says is playing.

Windows gives a title, an artist, an album and a length, but no link.
"""

import unicodedata

# Spotify's own numbers for one track differ by less than this.
SLACK_SECONDS = 3


def plain(text: str) -> str:
    """For comparing names: case, punctuation and spacing do not matter."""
    text = unicodedata.normalize("NFKC", text or "").casefold()
    letters = "".join(char for char in text if char.isalnum())
    # A title can be nothing but symbols.
    return letters or "".join(text.split())


def best(tracks: list, title: str, artist: str, album: str, seconds: int):
    """The search result that is this song, or None if none surely is."""
    found = []
    for position, track in enumerate(tracks):
        names = [a.get("name") or "" for a in track.get("artists") or []]
        length = round((track.get("duration_ms") or 0) / 1000)
        if plain(track.get("name")) != plain(title):
            continue
        # Windows may give the first artist, another one, or all of them.
        if plain(artist) not in {plain(name) for name in [*names, ", ".join(names)]}:
            continue
        gap = abs(length - seconds) if length and seconds else 0
        if gap > SLACK_SECONDS:
            continue
        other_album = plain((track.get("album") or {}).get("name")) != plain(album)
        found.append(((other_album, gap, position), track))
    return min(found, key=lambda item: item[0])[1] if found else None


def find(search, title: str, artist: str, album: str, seconds: int):
    """`search` takes a text and returns Spotify tracks."""
    # The album narrows it down when a common title buries the right song.
    terms = [f"{artist} {title}", f"{title} {artist} {album}"]
    for term in dict.fromkeys(term.strip() for term in terms):
        track = best(search(term), title, artist, album, seconds)
        if track:
            return track
    return None
