"""Offline checks of the full disk, the lost folder, artists and left-out songs.

.venv\\Scripts\\python.exe engine\\tests\\test_messages.py
No network and nothing filled up: the calls are made to fail instead.
"""

import asyncio
import contextlib
import errno
import io
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ENGINE = Path(os.environ.get("UISPOT_ENGINE") or Path(__file__).resolve().parents[1])
HOME = Path(tempfile.mkdtemp(prefix="uispot-test-"))
for name in ("USERPROFILE", "HOME", "LOCALAPPDATA", "APPDATA", "TEMP", "TMP"):
    os.environ[name] = str(HOME)
tempfile.tempdir = None
sys.path.insert(0, str(ENGINE))

import engine  # noqa: E402
import artists  # noqa: E402
import disk  # noqa: E402
import left_out  # noqa: E402
import lookups  # noqa: E402
import playlists  # noqa: E402
import spotapi  # noqa: E402
import spotdl.download.downloader as downloader_module  # noqa: E402
import spotdl.utils.spotify  # noqa: E402
from SpotipyFree import Spotify  # noqa: E402
from spotdl.providers.audio import YouTubeMusic  # noqa: E402
from spotdl.providers.audio.base import AudioProvider, AudioProviderError  # noqa: E402
from spotdl.types.album import Album  # noqa: E402
from spotdl.types.playlist import Playlist  # noqa: E402
from spotdl.types.song import Song  # noqa: E402

ARTIST = "https://open.spotify.com/artist/abc"
PLAYLIST = "https://open.spotify.com/playlist/abc"
NO_ROOM = OSError(errno.ENOSPC, "No space left on device")


def tearDownModule():
    os.chdir(ENGINE)
    shutil.rmtree(HOME, ignore_errors=True)


def song(number=1, name=None, artist="Somebody", duration=200):
    return Song.from_missing_data(
        name=name or f"Song {number}", artists=[artist], artist=artist, genres=[], disc_number=1,
        disc_count=1, album_name="An Album", album_artist=artist, duration=duration, year=2020,
        date="2020-01-01", track_number=number, tracks_count=99, song_id=f"id{number}",
        explicit=False, publisher="", album_id="al1", url=f"https://open.spotify.com/track/id{number}",
        isrc=None, cover_url=None, copyright_text="", lyrics=None, popularity=None,
    )


class Telling(unittest.TestCase):
    def test_a_full_disk_however_it_shows_up(self):
        windows = OSError(22, "full", None, 112)
        self.assertEqual(windows.winerror, 112)
        for error in (NO_ROOM, windows, OSError(22, "full", None, 39)):
            self.assertTrue(disk.is_full(error), error)
        # mutagen wraps the error, spotDL wraps that.
        wrapped = RuntimeError("Failed to embed metadata to the song")
        wrapped.__cause__ = Exception(NO_ROOM)
        self.assertTrue(disk.is_full(wrapped))
        for said in (
            "ERROR: unable to write data: [Errno 28] No space left on device",
            "unable to create directory [Errno 28] No space left on device: 'x'",
            "ERROR: unable to open for writing: [Errno 112] There is not enough space on the disk: 'x'",
            "[out#0/mp3 @ 0000] Error writing trailer: No space left on device",
            "size=1kB\nav_interleaved_write_frame(): There is not enough space on the disk",
            "Error submitting a packet to the muxer: No space left on device",
        ):
            self.assertTrue(disk.said_full(said), said)

    def test_titles_and_numbers_are_no_proof(self):
        for said in (
            "No space left on device",  # a song's title, say
            "Song 112 could not be converted",
            "D:\\Music\\No space left on device\\x.mp3: Permission denied",
            "title           : Error: There is not enough space on the disk",
            "Error opening input: D:\\There is not enough space on the disk.mp3: Invalid data",
            "[Errno 28]",
            "ERROR: unable to open for writing: [Errno 13] Permission denied: 'C:\\No space left on device\\x'",
        ):
            self.assertFalse(disk.said_full(said), said)
        self.assertFalse(disk.is_full(PermissionError(13, "Access is denied")))
        self.assertFalse(disk.is_full(None))

    def test_ffmpeg_words_become_an_error(self):
        async def convert(source, target, **options):
            return False, {"error": "Error writing trailer of x.mp3: No space left on device"}

        with self.assertRaises(OSError) as raised:
            asyncio.run(engine.disk_checked(convert)("a", "b"))
        self.assertEqual(raised.exception.errno, errno.ENOSPC)


class Downloads(unittest.TestCase):
    def download(self, songs, fail, queries=("x",), preset="artist-title"):
        """Runs the engine with `fail(url, out)` as the download. Returns the events."""
        events = []
        out = Path(tempfile.mkdtemp())
        self.asked = []
        sleep = asyncio.sleep

        def metadata(provider, url, download=False):
            self.asked.append(url)
            fail(url, out)

        patches = [
            mock.patch.object(engine, "start_spotdl", lambda queries: None),
            mock.patch.object(engine, "warm_up", lambda downloader: None),
            mock.patch.object(engine, "look_up", lambda queries, *more: (songs, [])),
            mock.patch.object(engine, "emit", lambda **event: events.append(event)),
            mock.patch.object(AudioProvider, "get_download_metadata", metadata),
            mock.patch.object(
                YouTubeMusic, "search", lambda self, about, *_: f"https://soundcloud.com/a/{about.song_id}"
            ),
            mock.patch.object(asyncio, "sleep", lambda seconds, *args: sleep(seconds / 100, *args)),
            mock.patch.object(downloader_module, "AudioProvider", AudioProvider),
        ]
        with contextlib.ExitStack() as stack, contextlib.redirect_stderr(io.StringIO()):
            for patch in patches:
                stack.enter_context(patch)
            engine.download(list(queries), str(out), str(out / "job"), "mp3", ["youtube-music"])
        os.chdir(ENGINE)
        return events

    def check_stopped(self, events, kind, count):
        results = [event for event in events if event["type"] == "result"]
        self.assertEqual(len(results), count)
        self.assertEqual(len({event["id"] for event in results}), count)
        self.assertEqual({event["ok"] for event in results}, {False})
        self.assertEqual({event["error"] for event in results}, {engine.STOPPED[kind]})
        # Its own reason ends it, not "done".
        self.assertEqual(events[-1], {"type": kind})
        # Those at work may finish; the others are not tried at all, not even once.
        self.assertLessEqual(len(self.asked), engine.SONGS_AT_ONCE)

    def test_a_full_disk_leaves_the_others_untried(self):
        def fail(url, out):
            raise AudioProviderError(f"YT-DLP download error - {url}") from RuntimeError(
                "ERROR: unable to write data: [Errno 28] No space left on device"
            )

        self.check_stopped(self.download([song(n) for n in range(30)], fail), "full", 30)

    def test_a_drive_taken_away(self):
        def fail(url, out):
            os.chdir(ENGINE)
            shutil.rmtree(out, ignore_errors=True)
            raise AudioProviderError(f"YT-DLP download error - {url}") from RuntimeError("gone")

        events = self.download([song(n) for n in range(20)], fail)
        self.check_stopped(events, "unreachable", 20)

    def test_an_ordinary_failure_stops_nothing(self):
        def fail(url, out):
            raise AudioProviderError("No results")

        events = self.download([song(n) for n in range(12)], fail)
        self.assertEqual(events[-1], {"type": "done", "ok": 0, "failed": 12})
        self.assertEqual(len(self.asked), 12)

    def test_an_artist_is_not_looked_up_without_a_yes(self):
        events = []
        with (
            mock.patch("spotdl.utils.search.get_simple_songs") as looked,
            mock.patch.object(engine, "emit", lambda **event: events.append(event)),
        ):
            for link in (ARTIST, "https://open.spotify.com/intl-de/artist/abc", "spotify:artist:abc"):
                found, message = engine.look_up_one(link)
                self.assertEqual((found, message, message.artist), ([], engine.AN_ARTIST, link))
            with mock.patch.object(engine, "resolve", lambda url: ARTIST):
                self.assertEqual(engine.look_up_one("https://spotify.link/x")[1].artist, ARTIST)
            looked.assert_not_called()
            looked.return_value = [song()]
            self.assertEqual(len(engine.look_up_one(ARTIST, agreed=True)[0]), 1)

    def test_a_short_link_to_an_artist_is_no_failure(self):
        events = []
        with (
            mock.patch.object(engine, "start_spotdl", lambda queries: None),
            mock.patch.object(engine, "warm_up", lambda downloader: None),
            mock.patch.object(engine, "resolve", lambda url: ARTIST),
            mock.patch.object(engine, "emit", lambda **event: events.append(event)),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            out = Path(tempfile.mkdtemp())
            engine.download(["https://spotify.link/x"], str(out), str(out / "job"), "mp3", ["youtube-music"])
            os.chdir(ENGINE)
        kinds = [event["type"] for event in events if event["type"] != "status"]
        self.assertEqual(kinds, ["artist", "done"])
        artist = next(event for event in events if event["type"] == "artist")
        self.assertEqual((artist["query"], artist["url"]), ("https://spotify.link/x", ARTIST))


def discography(sections):
    """A stand-in for spotapi.Artist over {section: [(id, tracks)]}."""

    class Artist:
        calls = []

        def get_artist_discography(self, key, section, offset, limit):
            Artist.calls.append((key, section, offset))
            found = sections.get(section, [])
            items = [
                {"releases": {"items": [{"id": id, "tracks": {"totalCount": n}}, {"id": "other"}]}}
                for id, n in found[offset : offset + limit]
            ]
            page = {"totalCount": len(found), "items": items}
            return {"data": {"artistUnion": {"discography": {section: page}}}}

    return Artist


class OnlyLeftOut(unittest.TestCase):
    def test_a_retry_takes_its_failed_row_away(self):
        events = []

        def look_up(queries, agreed, lists):
            lists.append({"name": "Road trip", "files": 3})
            return [], []

        with (
            mock.patch.object(engine, "start_spotdl", lambda queries: None),
            mock.patch.object(engine, "warm_up", lambda downloader: None),
            mock.patch.object(engine, "look_up", look_up),
            mock.patch.object(engine, "emit", lambda **event: events.append(event)),
        ):
            out = Path(tempfile.mkdtemp())
            engine.download([PLAYLIST], str(out), str(out / "job"), "mp3", ["youtube-music"])
            os.chdir(ENGINE)
        events = [event for event in events if event["type"] != "status"]
        self.assertEqual([event["type"] for event in events], ["leftout", "songs", "done"])
        self.assertEqual(events[1]["songs"], [])


class Releases(unittest.TestCase):
    def test_every_page_of_every_section_first_edition_only(self):
        sections = {
            "albums": [(f"a{n}", 10) for n in range(120)],
            "singles": [("s1", 1), ("a0", 10)],
            "compilations": [("c1", 20)],
        }
        stand_in = discography(sections)
        with mock.patch.object(spotapi, "Artist", stand_in):
            found = artists.releases("abc")
        self.assertEqual(len(found), 122)
        self.assertEqual(sum(n for _, n in found), 1221)
        self.assertEqual(found[-1], ("https://open.spotify.com/album/c1", 20))
        self.assertEqual([offset for _, s, offset in stand_in.calls if s == "albums"], [0, 50, 100])

    def test_repeats_are_the_same_title_artist_and_length(self):
        found = artists.without_repeats(
            [
                song(1, "One More Time", "Daft Punk", 320),
                song(2, "One more time", "Daft Punk", 322),  # the single's copy
                song(3, "One More Time", "Daft Punk", 201),  # an edit
                song(4, "One More Time - Live", "Daft Punk", 320),
                song(5, "One More Time", "Somebody", 320),
            ]
        )
        self.assertEqual([each.song_id for each in found], ["id1", "id3", "id4", "id5"])

    def look_up(self, broken):
        links = [(f"https://open.spotify.com/album/{n}", 1) for n in range(12)]
        tries, seen = [], []

        def from_url(link, fetch_songs):
            number = int(link.rsplit("/", 1)[1])
            tries.append(number)
            if number in broken:
                raise ValueError("no")
            if number == 5:
                left_out.note("gone", 2)
            return mock.Mock(songs=[song(number)])

        client = mock.Mock()
        client.return_value.artist.return_value = {"name": "Daft Punk"}
        with (
            mock.patch.object(artists, "releases", lambda key: links),
            mock.patch.object(Album, "from_url", from_url),
            mock.patch.object(spotdl.utils.spotify, "SpotifyClient", client),
            contextlib.redirect_stderr(io.StringIO()),
            left_out.noting() as noted,
        ):
            details, songs = artists.metadata(ARTIST + "?si=1", lambda *at: seen.append(at))
        return details, songs, tries, seen, noted

    def test_a_failed_album_is_tried_again_then_counted(self):
        details, songs, tries, seen, noted = self.look_up(broken={3, 7})
        self.assertEqual((details["name"], len(songs), len(details["albums"])), ("Daft Punk", 10, 12))
        self.assertEqual((tries.count(3), tries.count(4)), (2, 1))
        self.assertEqual(seen[-1], (12, 12))
        self.assertEqual((noted["albums"], noted["name"]), (2, "Daft Punk"))
        self.assertEqual(noted["gone"], 2)  # from the thread its album was read on

    def test_nothing_looked_up_is_the_error_itself(self):
        with self.assertRaises(ValueError):
            self.look_up(broken=set(range(12)))

    def count(self, releases):
        events = []
        with (
            mock.patch.object(lookups, "describe", lambda *_: 0),
            mock.patch.object(artists, "releases", releases),
            mock.patch.object(engine, "emit", lambda **event: events.append(event)),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            engine.count([ARTIST])
        return events

    def test_counting_for_the_question(self):
        counted = self.count(lambda key: [("a", 10), ("b", 1)])
        self.assertEqual(counted, [{"type": "count", "releases": 2, "songs": 11}])

        def fails(error):
            def releases(key):
                raise error

            return releases

        self.assertEqual(self.count(fails(ValueError("?"))), [{"type": "uncounted"}])
        offline = type("RequestError", (Exception,), {})
        self.assertEqual(self.count(fails(offline())), [{"type": "offline"}])


# The shape of real pages, see the report.
def item(uri, kind="Track", name="A Song", milliseconds=1000, media="AUDIO"):
    artists_ = {"items": [{"uri": "spotify:artist:z", "profile": {"name": "Somebody"}}]}
    data = {
        "__typename": kind, "uri": uri, "name": name, "mediaType": media,
        "trackDuration": {"totalMilliseconds": milliseconds}, "discNumber": 1, "trackNumber": 1,
        "contentRating": {"label": "NONE"}, "artists": artists_, "playability": {"playable": True},
        "albumOfTrack": {
            "uri": "spotify:album:q", "name": "An Album", "artists": artists_,
            "coverArt": {"sources": [{"url": "https://i.scdn.co/a", "width": 300, "height": 300}]},
        },
    }
    by = {"items": [{"name": "Somebody", "uri": "spotify:artist:z"}]}
    entity = {"uri": uri, "identityTrait": {"name": name, "description": "", "contributors": by}}
    return {
        "addedAt": {"isoString": "2020-01-01T00:00:00Z"},
        "itemV2": {"__typename": f"{kind}ResponseWrapper", "data": data},
        "itemV3": {"__typename": "EntityResponseWrapper", "data": entity},
        "uid": "u",
    }


def nameless(uri):
    """One whose second artist has no name, over which spotDL would lose the list."""
    entry = item(uri)
    entry["itemV3"]["data"]["identityTrait"]["contributors"]["items"].append({})
    return entry


class LeftOut(unittest.TestCase):
    """Through the real library code, with stand-in pages."""

    PAGE = [
        item("spotify:track:good1"),
        item("spotify:local:a:b:c:120", "LocalTrack"),
        item("spotify:episode:e1", "Episode"),
        item("spotify:track:gone1", name="", milliseconds=0),
        {"itemV2": {"__typename": "NotFound"}},
        {"itemV2": {"data": {"uri": "spotify:something:x"}}},
        nameless("spotify:track:odd"),
        item("spotify:track:good1"),  # a repeat is not left out
        item("spotify:track:good2"),
    ]

    def setUp(self):
        left_out.watch()

    def test_the_library_loses_them_without_a_word(self):
        # What it does by itself, proved with its own formatter.
        from SpotipyFree.Formatter import SpotifyFormatter

        lost, podcast = 0, None
        for entry in self.PAGE:
            try:
                track = SpotifyFormatter.formatPlaylistTrack(entry)["track"]
                if "episode" in track["id"]:
                    podcast = (track["type"], track["is_local"])
            except Exception:
                lost += 1  # playlist_items passes over these in silence
        self.assertGreaterEqual(lost, 2)
        self.assertEqual(podcast, ("track", False))

    def read(self, *pages):
        """A playlist read by the real library, over made-up answers of Spotify."""
        total = 343 * (len(pages) - 1) + len(pages[-1])

        def answer(self, limit=25, *, offset=0, **_):
            content = {"totalCount": total, "items": list(pages[offset // 343])}
            return {"data": {"playlistV2": {"__typename": "Playlist", "content": content}}}

        with (
            mock.patch.object(spotapi.PublicPlaylist, "get_playlist_info", answer),
            mock.patch.object(spotapi.PublicPlaylist, "__init__", lambda self, *_: None),
            left_out.noting() as noted,
        ):
            found = Spotify().playlist_items(PLAYLIST)
            found = Spotify().playlist_items(PLAYLIST)  # reading again adds nothing
        return found, noted

    def test_counted_by_kind_and_each_page_once(self):
        found, noted = self.read(self.PAGE, [item("spotify:local:d:e:f:9", "LocalTrack")])
        self.assertEqual(len(found["items"]), 3)
        self.assertEqual(
            [noted[kind] for kind in ("files", "podcasts", "gone", "other")], [2, 1, 2, 2]
        )

    def test_one_odd_track_does_not_lose_an_album(self):
        from SpotipyFree.Formatter import SpotifyFormatter

        def track(uri, **more):
            data = item(uri, **more)["itemV2"]["data"]
            data["duration"] = data.pop("trackDuration")
            return {"track": data, "uid": "u"}

        tracks = [track("spotify:track:a"), {"track": {}}, track("spotify:track:b")]
        self.assertIsNotNone(left_out.in_album(tracks[1], SpotifyFormatter))
        self.assertIsNone(left_out.in_album(tracks[0], SpotifyFormatter))
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(len(SpotifyFormatter.formatTracks(tracks)), 2)

    def test_only_spotify_saying_so_means_private(self):
        gone = {"data": {"playlistV2": {"__typename": "NotFound", "message": "not found"}}}
        with self.assertRaises(left_out.NoPlaylist):
            left_out.check_playlist(gone)
        for answer in ({"data": {"playlistV2": {}}}, {"data": {}}, {}):
            self.assertIs(left_out.check_playlist(answer), answer)
        self.assertEqual(engine.lookup_error(left_out.NoPlaylist()), engine.PRIVATE)
        self.assertEqual(
            engine.lookup_error(AttributeError("ownerV2 is missing")), "Could not look this up on Spotify."
        )

    def test_an_empty_playlist_is_no_failure(self):
        def answer(self, limit=25, *, offset=0, **_):
            owner = {"data": {"name": "N", "uri": "spotify:user:n"}}
            found = {"__typename": "Playlist", "content": {"totalCount": 0, "items": []}}
            found.update(ownerV2=owner, name="Empty", uri="spotify:playlist:abc", description="")
            return {"data": {"playlistV2": found}}

        with (
            mock.patch.object(spotapi.PublicPlaylist, "get_playlist_info", answer),
            mock.patch.object(spotapi.PublicPlaylist, "__init__", lambda self, *_: None),
            mock.patch("spotdl.types.playlist.SpotifyClient", Spotify),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            self.assertEqual(engine.look_up([PLAYLIST]), ([], []))

    def test_the_download_says_what_was_left_out(self):
        def one(query, agreed=False):
            left_out.name_list("Road trip")
            left_out.note("files", 3)
            return [], ""

        lists = []
        with mock.patch.object(engine, "look_up_one", one):
            self.assertEqual(engine.look_up([PLAYLIST], lists=lists), ([], []))
        self.assertEqual((lists[0]["name"], lists[0]["files"]), ("Road trip", 3))


class Playlists(unittest.TestCase):
    def list_playlist(self, metadata, failure=""):
        events = []

        def look_up(queries, agreed=False, lists=None):
            with left_out.noting() as noted:
                if metadata:
                    Playlist.get_metadata(queries[0])
                    left_out.note("files", 2)
                lists.append(noted)
            return [], [(queries[0], failure)] if failure else []

        with (
            mock.patch.object(engine, "start_spotdl", lambda *_: None),
            mock.patch.object(engine, "look_up", look_up),
            mock.patch.object(engine, "emit", lambda **event: events.append(event)),
            mock.patch.object(Playlist, "get_metadata", staticmethod(lambda url: (metadata, []))),
            mock.patch.object(Album, "get_metadata", Album.get_metadata),
        ):
            playlists.list_playlist(engine, PLAYLIST, str(HOME), "mp3", "title")
        return events

    def test_a_list_with_nothing_to_download_is_still_read(self):
        events = self.list_playlist({"name": "Road trip", "url": PLAYLIST})
        self.assertEqual([event["type"] for event in events], ["leftout", "playlist"])
        self.assertEqual((events[1]["name"], events[1]["songs"]), ("Road trip", []))

    def test_why_a_list_could_not_be_read(self):
        for failure, said in (
            (engine.PRIVATE, engine.PRIVATE),
            (engine.OFFLINE, engine.OFFLINE),
            ("Could not look this up on Spotify.", "Could not read this playlist. Try again later."),
        ):
            events = self.list_playlist({}, failure)
            self.assertEqual(events, [{"type": "error", "text": said}])


if __name__ == "__main__":
    unittest.main()
