"""Offline checks of the search, the queue's names, short links and no internet.

.venv\\Scripts\\python.exe engine\\tests\\test_lookups.py
No network at all: Spotify and the short links are stand-ins.
"""

import contextlib
import io
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

ENGINE = Path(os.environ.get("UISPOT_ENGINE") or Path(__file__).resolve().parents[1])
HOME = Path(tempfile.mkdtemp(prefix="uispot-test-"))
for name in ("USERPROFILE", "HOME", "LOCALAPPDATA", "APPDATA", "TEMP", "TMP"):
    os.environ[name] = str(HOME)
tempfile.tempdir = None
sys.path.insert(0, str(ENGINE))

import engine  # noqa: E402
import lookups  # noqa: E402
import requests  # noqa: E402
import shortlinks  # noqa: E402
import spotapi  # noqa: E402
import spotdl.utils.spotify  # noqa: E402

TRACK = "https://open.spotify.com/track/abc123"
SHORT = "https://spotify.link/AbC"


def tearDownModule():
    os.chdir(ENGINE)
    shutil.rmtree(HOME, ignore_errors=True)


class FakeCovers:
    def __init__(self):
        self.started = []

    def start(self, songs):
        for song_id, url in songs:
            if url:
                engine.emit(type="cover", id=song_id, path=url)

    def use_for_tags(self):
        pass

    def finish(self):
        pass

    def _fetch(self, url):
        return Path(HOME / url.rsplit("/", 1)[-1])


@contextlib.contextmanager
def events():
    seen = []
    with mock.patch.object(engine, "emit", lambda **event: seen.append(event)):
        with mock.patch.object(engine, "Covers", FakeCovers), contextlib.redirect_stderr(io.StringIO()):
            yield seen


def redirects(*steps):
    """requests.head answering each address with the next step: a Location, or
    None for a page that goes nowhere."""
    left = list(steps)
    asked = []

    def head(url, **options):
        asked.append(url)
        assert options["allow_redirects"] is False and options["timeout"]
        step = left.pop(0) if left else steps[-1]
        return SimpleNamespace(
            status_code=302 if step else 200, headers={"Location": step} if step else {}
        )

    return mock.patch.object(requests, "head", head), asked


class ShortLinks(unittest.TestCase):
    def resolve(self, *steps):
        patched, asked = redirects(*steps)
        with patched:
            return shortlinks.resolve(SHORT), asked

    def test_follows_to_a_plain_link(self):
        link, asked = self.resolve("https://spotify.app.link/x", f"{TRACK}?si=1&_branch=2")
        self.assertEqual(link, TRACK)
        self.assertEqual(len(asked), 2)
        self.assertEqual(self.resolve("https://open.spotify.com/intl-de/album/z9")[0],
                         "https://open.spotify.com/album/z9")  # fmt: skip
        # Anything else is left alone, without asking.
        self.assertEqual(shortlinks.resolve(TRACK), TRACK)

    def test_refuses_everything_else(self):
        for steps in (
            ["https://evil.example/track/abc", None],
            ["https://open.spotify.com/episode/abc", None],
            ["https://open.spotify.com/user/someone", None],
            ["https://open.spotify.com.evil.example/track/abc", None],
            ["http://open.spotify.com/track/abc"],
            ["spotify:track:abc"],
            [None],  # unresolved
            ["https://spotify.link/again"],  # loops
        ):
            patched, asked = redirects(*steps)
            with patched, self.assertRaises(shortlinks.BadLink, msg=steps):
                shortlinks.resolve(SHORT)
            self.assertLessEqual(len(asked), shortlinks.STEPS, steps)

    def test_never_reaches_spotdl_unresolved(self):
        patched, _ = redirects("https://open.spotify.com/episode/abc", None)
        with patched, mock.patch("spotdl.utils.search.get_simple_songs") as lookup:
            self.assertEqual(engine.look_up_one(SHORT), ([], shortlinks.BAD))
        lookup.assert_not_called()


class Offline(unittest.TestCase):
    def look_up(self, error):
        with mock.patch("spotdl.utils.search.get_simple_songs", side_effect=error):
            with contextlib.redirect_stderr(io.StringIO()):
                return engine.look_up_one(TRACK)[1]

    def test_only_a_missing_connection_is_offline(self):
        lost = spotapi.exceptions.RequestError("Failed to complete request.")
        self.assertEqual(self.look_up(lost), engine.OFFLINE)
        self.assertEqual(self.look_up(requests.ConnectionError()), engine.OFFLINE)
        # Spotify answered and refused, such as with HTTP 429.
        refused = spotapi.exceptions.SongError("Could not get song info", error="429")
        self.assertNotEqual(self.look_up(refused), engine.OFFLINE)
        patched = mock.patch.object(requests, "head", side_effect=requests.ConnectionError())
        with patched, contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(engine.look_up_one(SHORT), ([], engine.OFFLINE))

    def test_the_technical_cause_goes_with_the_message(self):
        refused = spotapi.exceptions.SongError("Could not get song info", error="429")
        why = self.look_up(refused)
        self.assertEqual(why, "Could not look this up on Spotify.")
        self.assertIn("SongError: Could not get song info", why.cause)
        seen = self.download([(TRACK, engine.Why(engine.OFFLINE, "ConnectionError: refused"))])
        self.assertEqual(seen, [{"type": "offline", "cause": "ConnectionError: refused"}])
        rows = self.download([(TRACK, why)])
        result = next(event for event in rows if event["type"] == "result")
        self.assertEqual((result["error"], result["cause"]), (why, why.cause))

    def download(self, failures):
        """A run in which no song was found."""
        here = os.getcwd()
        stubs = dict(start_spotdl=mock.DEFAULT, warm_up=mock.DEFAULT, Handlers=mock.DEFAULT,
                     tag_wav_files=mock.DEFAULT, keep_work_inside=mock.DEFAULT,
                     search_once=mock.DEFAULT, lyrics_meanwhile=mock.DEFAULT, Pulse=mock.DEFAULT)  # fmt: skip
        try:
            with events() as seen, mock.patch.multiple(engine, **stubs):
                with mock.patch("spotdl.download.downloader.Downloader"):
                    with mock.patch.object(engine, "look_up", return_value=([], failures)):
                        engine.download([q for q, _ in failures], str(HOME), str(HOME / "w"), "mp3", [])
            return seen
        finally:
            os.chdir(here)

    def test_no_rows_are_sent_without_a_connection(self):
        seen = self.download([(TRACK, engine.OFFLINE), (TRACK + "4", engine.OFFLINE)])
        self.assertEqual(seen, [{"type": "offline"}])
        mixed = self.download([(TRACK, engine.OFFLINE), (TRACK + "4", "Nothing found.")])
        self.assertIn("songs", [event["type"] for event in mixed])
        self.assertNotIn("offline", [event["type"] for event in mixed])


def found(number, album="An Album"):
    images = [{"url": f"https://img/{number}-{width}", "width": width} for width in (640, 64, 300)]
    return {
        "id": f"id{number}",
        "name": f"Halo {number}",
        "artists": [{"name": "A"}, {"name": "B"}],
        "album": {"name": album, "images": images},
        "duration_ms": 261_400,
    }


class Search(unittest.TestCase):
    def search(self, **spotify):
        client = SimpleNamespace(search=mock.Mock(**spotify))
        with events() as seen, mock.patch.object(engine, "start_spotdl"):
            with mock.patch.object(spotdl.utils.spotify, "SpotifyClient", lambda: client):
                lookups.search(engine, "halo")
        return seen

    def test_five_songs_then_their_covers(self):
        seen = self.search(return_value={"tracks": {"items": [found(n) for n in range(8)]}})
        self.assertEqual(seen[0]["type"], "results")
        self.assertEqual(len(seen[0]["items"]), 5)
        self.assertEqual(
            seen[0]["items"][0],
            dict(url="https://open.spotify.com/track/id0", title="Halo 0", artists="A, B",
                 album="An Album", seconds=261),  # fmt: skip
        )
        self.assertEqual([event["type"] for event in seen[1:]], ["cover"] * 5)
        self.assertEqual(seen[1]["path"], "https://img/0-300")

    def test_songs_that_look_the_same_are_shown_once(self):
        twice = [found(1), {**found(1), "id": "again"}, found(2)]
        seen = self.search(return_value={"tracks": {"items": twice}})
        self.assertEqual([item["title"] for item in seen[0]["items"]], ["Halo 1", "Halo 2"])

    def test_nothing_and_no_connection(self):
        self.assertEqual(self.search(side_effect=UnboundLocalError())[0], {"type": "results", "items": []})
        lost = self.search(side_effect=requests.ConnectionError())
        self.assertEqual(lost, [{"type": "error", "text": engine.OFFLINE}])
        other = self.search(side_effect=ValueError("429"))
        self.assertEqual(other, [{"type": "error", "text": "The search failed. Try again."}])


class Describe(unittest.TestCase):
    """Each kind of link is asked about once, by the smallest request."""

    def api(self):
        sources = [{"url": "https://img/c", "width": 300}]
        album = {"name": "Al", "tracksV2": {"totalCount": 13}, "coverArt": {"sources": sources}}
        playlist = {"name": "Trip", "content": {"totalCount": 1}, "images": {"items": [{"sources": sources}]}}
        person = lambda name: {"profile": {"name": name}}
        track = {
            "name": "Get Lucky",
            "firstArtist": {"items": [person("Daft Punk")]},
            "otherArtists": {"items": [person("Pharrell")]},
            "albumOfTrack": {"coverArt": {"sources": sources}},
        }

        def answer(method, key, value):
            return lambda *_: SimpleNamespace(**{method: lambda *a, **k: {"data": {key: value}}})

        return dict(
            Song=answer("get_track_info", "trackUnion", track),
            PublicAlbum=answer("get_album_info", "albumUnion", album),
            PublicPlaylist=answer("get_playlist_info", "playlistV2", playlist),
            Artist=answer("get_artist", "artistUnion", person("Daft Punk")),
        )

    def describe(self, links, **api):
        with events() as seen, mock.patch.object(lookups, "speed_up_lookups"):
            with mock.patch.multiple(spotapi, **{**self.api(), **api}):
                lookups.describe(engine, links)
        return seen

    def test_each_kind(self):
        links = [f"https://open.spotify.com/{kind}/x1" for kind in ("track", "album", "playlist", "artist")]
        seen = self.describe(links)
        self.assertEqual([event["url"] for event in seen], links)
        self.assertEqual(
            [(event["name"], event["detail"]) for event in seen],
            [("Get Lucky", "Daft Punk, Pharrell"), ("Al", "Album · 13 songs"),
             ("Trip", "Playlist · 1 song"), ("Daft Punk", "Artist")],  # fmt: skip
        )
        self.assertTrue(seen[0]["cover"].endswith("c"))
        self.assertEqual(seen[3]["cover"], "")

    def test_failures_are_skipped_and_no_connection_stops(self):
        links = [TRACK, "https://open.spotify.com/album/x1"]

        def broken(error):
            return mock.Mock(side_effect=error)

        self.assertEqual([e["url"] for e in self.describe(links, Song=broken(KeyError()))], links[1:])
        self.assertEqual(self.describe(links, Song=broken(requests.ConnectionError())), [])


if __name__ == "__main__":
    unittest.main()
