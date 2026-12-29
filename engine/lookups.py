"""Quick questions to Spotify that download nothing: a search by name, and the
names of the links waiting in the queue.
"""

import sys
import traceback

from shortlinks import BadLink, resolve
from spotify_speed import speed_up_lookups

RESULTS = 5


def picture(sources) -> str:
    """The address of a picture big enough for a small tile."""
    sources = [s for s in sources or [] if s.get("url")]
    if not sources:
        return ""
    big = [s for s in sources if (s.get("width") or 0) >= 200]
    pick = min if big else max
    return pick(big or sources, key=lambda s: s.get("width") or 0)["url"]


# ---- Search by name


def search(engine, query: str) -> int:
    """Reports the best songs for a typed name, then their covers."""
    engine.start_spotdl([query])

    from spotdl.utils.spotify import SpotifyClient

    try:
        tracks = SpotifyClient().search(query, type="track")["tracks"]["items"]
    except UnboundLocalError:  # SpotipyFree's way of finding nothing at all
        tracks = []
    except Exception as exc:
        traceback.print_exc()
        offline = engine.lookup_error(exc) == engine.OFFLINE
        engine.emit(type="error", text=engine.OFFLINE if offline else "The search failed. Try again.")
        return 1

    items, covers = [], []
    seen = set()
    for track in tracks:
        if len(items) == RESULTS:
            break
        if not (track.get("id") and track.get("name")):
            continue
        url = f"https://open.spotify.com/track/{track['id']}"
        album = track.get("album") or {}
        shown = {
            "title": track["name"],
            "artists": ", ".join(a.get("name") or "" for a in track.get("artists") or []),
            "album": album.get("name") or "",
            "seconds": round((track.get("duration_ms") or 0) / 1000),
        }
        # Spotify often has the same release twice, which nobody could tell apart.
        if tuple(shown.values()) in seen:
            continue
        seen.add(tuple(shown.values()))
        items.append({"url": url, **shown})
        covers.append((url, picture(album.get("images"))))
    engine.emit(type="results", items=items)

    found = engine.Covers()
    found.start(covers)
    found.finish()
    return 0


# ---- Names for the queue


def artists_of(track: dict) -> str:
    items = [*track["firstArtist"]["items"], *(track.get("otherArtists") or {}).get("items", [])]
    return ", ".join(a["profile"]["name"] for a in items)


def songs(count: int) -> str:
    return f"{count} song{'' if count == 1 else 's'}"


# Each asks Spotify once; an artist's catalogue is never walked.


def track(api, key):
    found = api.Song().get_track_info(key)["data"]["trackUnion"]
    cover = found["albumOfTrack"]["coverArt"]["sources"]
    return found["name"], artists_of(found), cover


def album(api, key):
    found = api.PublicAlbum(key).get_album_info(limit=1)["data"]["albumUnion"]
    count = songs(found["tracksV2"]["totalCount"])
    return found["name"], f"Album · {count}", found["coverArt"]["sources"]


def playlist(api, key):
    found = api.PublicPlaylist(key).get_playlist_info(limit=1)["data"]["playlistV2"]
    count = songs(found["content"]["totalCount"])
    images = (found.get("images") or {}).get("items") or [{}]
    return found["name"], f"Playlist · {count}", images[0].get("sources")


def artist(api, key):
    found = api.Artist().get_artist(key)["data"]["artistUnion"]
    avatar = ((found.get("visuals") or {}).get("avatarImage") or {}).get("sources")
    return found["profile"]["name"], "Artist", avatar


KINDS = {"track": track, "album": album, "playlist": playlist, "artist": artist}


def describe(engine, links: list[str]) -> int:
    """One `described` event for each link that could be looked up."""
    try:
        speed_up_lookups()
    except Exception as exc:  # lookups still work, only slowly
        print(f"Could not speed up lookups: {exc}", file=sys.stderr)
    import spotapi

    covers = engine.Covers()
    for link in links:
        try:
            kind, key = resolve(link).split("/")[-2:]
            name, detail, sources = KINDS[kind](spotapi, key)
        except BadLink as exc:
            print(f"{link}: {exc}", file=sys.stderr)
            continue
        except Exception as exc:
            traceback.print_exc()
            if engine.lookup_error(exc) == engine.OFFLINE:
                return 1  # the rest would fail the same way
            continue
        cover = ""
        if address := picture(sources):
            try:
                cover = str(covers._fetch(address).resolve())
            except Exception as exc:  # a missing picture is not worth failing for
                print(f"Cover art failed: {exc}", file=sys.stderr)
        # The kind and address tell the app that a short link leads to an artist.
        more = {"name": name, "detail": detail, "cover": cover, "kind": kind}
        more["address"] = f"https://open.spotify.com/{kind}/{key}"
        engine.emit(type="described", url=link, **more)
    return 0
