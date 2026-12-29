"""Offline checks of importing Exportify files.

.venv\\Scripts\\python.exe engine\\tests\\test_imports.py
All songs are made up, and nothing is asked of anyone.
"""

import asyncio
import contextlib
import csv
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

ENGINE = Path(os.environ.get("UISPOT_ENGINE") or Path(__file__).resolve().parents[1])
HOME = Path(tempfile.mkdtemp(prefix="uispot-test-"))
for name in ("USERPROFILE", "HOME", "LOCALAPPDATA", "APPDATA", "TEMP", "TMP"):
    os.environ[name] = str(HOME)
tempfile.tempdir = None
sys.path.insert(0, str(ENGINE))

import engine  # noqa: E402
import imports  # noqa: E402
import playlists  # noqa: E402
import requests  # noqa: E402
import spotdl.download.downloader as downloader_module  # noqa: E402
from curl_cffi.requests import Session as CurlSession  # noqa: E402
from SpotipyFree.Formatter import SpotifyFormatter  # noqa: E402
from spotdl.providers.audio import YouTubeMusic  # noqa: E402
from spotdl.providers.audio.base import AudioProvider, AudioProviderError  # noqa: E402
from spotdl.types.album import Album  # noqa: E402
from spotdl.types.playlist import Playlist  # noqa: E402
from spotdl.types.song import Song  # noqa: E402

PICTURE = "https://i.scdn.co/image/ab67616d0000b273"
ID = "0123456789abcdef"
LINK = imports.PREFIX + ID
PLAYLIST = "https://open.spotify.com/playlist/abc"
# exportify.app's header, here in German: it is never read.
APP_HEADER = [
    "Titel-URI", "Titelname", "Interpret-URI(s)", "Interpretenname(n)", "Album-URI",
    "Albumname", "Albuminterpret-URI(s)", "Albuminterpretenname(n)", "Veröffentlicht",
    "Bild-URL", "CD", "Nummer", "Dauer (ms)", "Vorschau", "Explizit", "Popularität",
    "ISRC", "Hinzugefügt von", "Hinzugefügt am",
]  # fmt: skip
NET_HEADER = [
    "Track URI", "ISRC", "Track Name", "Album Name", "Artist Name(s)", "Release Date",
    "Duration (ms)", "Popularity", "Explicit", "Added By", "Added At", "Genres", "Record Label",
]  # fmt: skip


def tearDownModule():
    os.chdir(ENGINE)
    shutil.rmtree(HOME, ignore_errors=True)


def uri(number) -> str:
    return f"spotify:track:t{number}"


def link(number) -> str:
    return f"https://open.spotify.com/track/t{number}"


def table(header, rows, **how) -> bytes:
    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\n", **how)
    writer.writerow(header)
    writer.writerows(rows)
    return out.getvalue().encode("utf-8")


def app_row(number, name=None, artists="Some Body", **more) -> list:
    row = [
        uri(number), name or f"Song {number}", "spotify:artist:a1", artists,
        f"spotify:album:al{number}", f"Album {number}", "spotify:artist:a1", "Album Person",
        "2020-03-04", f"{PICTURE}{number}", "1", str(number), "201999", "", "false", "10",
        "QZES62100001", "someone", "2024-01-01T00:00:00Z",
    ]  # fmt: skip
    for column, value in more.items():
        row[int(column.lstrip("c"))] = value
    return row


def app_file(rows) -> bytes:
    return table(APP_HEADER, rows, quoting=csv.QUOTE_ALL)


def net_row(number, name=None, artists="Some Body", isrc="QZES62100001") -> list:
    return [
        uri(number), isrc, name or f"Song {number}", f"Album {number}", artists, "2020-03-04",
        "201999", "10", "true", "someone", "2024-01-01T00:00:00Z", "", "A Label",
    ]  # fmt: skip


def net_file(rows) -> bytes:
    return table(NET_HEADER, rows)


def zipped(files: dict, how=zipfile.ZIP_DEFLATED) -> bytes:
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", how) as archive:
        for name, contents in files.items():
            archive.writestr(name, contents)
    return out.getvalue()


def read(data: bytes, shown="list.csv") -> list:
    path = HOME / "asked"
    path.write_bytes(data)
    return imports.read_file(str(path), shown)


def why_not(data: bytes, shown="list.csv") -> str:
    try:
        read(data, shown)
    except imports.Unreadable as why:
        return str(why)
    raise AssertionError("the file was taken")


class Reading(unittest.TestCase):
    def test_exportify_app_with_a_translated_header(self):
        rows = [
            app_row(1, 'Say "hello",\nagain', r"Tyler\, The Creator, Some Body"),
            app_row(2, c7=r"Earth\, Wind & Fire, Other", c4="", c9="", c14="true"),
        ]
        found = read(app_file(rows), "my_road_trip.csv")[0]
        self.assertEqual(found["name"], "My road trip")
        first, second = found["songs"]
        self.assertEqual(
            first,
            {
                "url": link(1),
                "name": 'Say "hello",\nagain',
                "artists": ["Tyler, The Creator", "Some Body"],
                "album_name": "Album 1",
                "album_artist": "Album Person",
                "album_id": "al1",
                "disc_number": 1,
                "track_number": 1,
                "duration": 201,
                "date": "2020-03-04",
                "isrc": "QZES62100001",
                "cover_url": f"{PICTURE}1",
                "explicit": False,
            },
        )
        self.assertEqual(second["album_artist"], "Earth, Wind & Fire")
        self.assertEqual((second["album_id"], second["cover_url"], second["explicit"]), (None, None, True))

    def test_exportify_app_with_the_columns_of_2024(self):
        # "is_playable" came after the ISRC, then the usual columns.
        row = app_row(1)
        row[17:17] = ["true"]
        header = APP_HEADER[:17] + ["Spielbar"] + APP_HEADER[17:]
        song = read(table(header, [row], quoting=csv.QUOTE_ALL))[0]["songs"][0]
        self.assertEqual((song["name"], song["duration"], song["isrc"]), ("Song 1", 201, "QZES62100001"))

    def test_exportify_net_with_a_bom_and_missing_values(self):
        rows = [
            net_row(1, 'A "quoted" name', "First;Second, with a comma"),
            net_row(2, isrc="undefined"),
            net_row(3, name="undefined"),
        ]
        rows[1][3] = rows[1][5] = "undefined"
        data = b"\xef\xbb\xbf" + net_file(rows)
        found = read(data, "Road_trip (1).csv")[0]
        self.assertEqual((found["name"], found["gone"]), ("Road trip", 1))
        first, second = found["songs"]
        self.assertEqual(first["artists"], ["First", "Second, with a comma"])
        self.assertEqual((first["album_name"], first["duration"], first["explicit"]), ("Album 1", 201, True))
        self.assertEqual((first["track_number"], first["cover_url"], first["album_artist"]), (None, None, None))
        self.assertEqual((second["isrc"], second["album_name"], second["date"]), ("", None, None))

    def test_older_layouts(self):
        # exportify.net before it had the ISRC.
        header = [NET_HEADER[0], *NET_HEADER[2:]]
        row = net_row(1, artists="A;B")
        del row[1]
        song = read(table(header, [row]))[0]["songs"][0]
        self.assertEqual(
            (song["name"], song["artists"], song["album_name"], song["duration"], song["isrc"]),
            ("Song 1", ["A", "B"], "Album 1", 201, ""),
        )
        # exportify.app's first files.
        header = [
            "Spotify URI", "Track Name", "Artist Name", "Album Name", "Disc Number",
            "Track Number", "Track Duration (ms)", "Added By", "Added At",
        ]  # fmt: skip
        row = [uri(2), "Old", "A,B", "Then", "1", "5", "180000", "x", "2016-01-01T00:00:00Z"]
        song = read(table(header, [row], quoting=csv.QUOTE_ALL))[0]["songs"][0]
        self.assertEqual(
            (song["name"], song["artists"], song["track_number"], song["duration"]),
            ("Old", ["A", "B"], 5, 180),
        )

    def test_a_file_without_links_says_why(self):
        header = ["Spotify ID", "Artist IDs", "Track Name", "Album Name", "Artist Name(s)"]
        older = table(header, [["t1", "a1", "Song", "Album", "Some Body"]])
        self.assertEqual(why_not(older), imports.OLDER)
        self.assertEqual(why_not(zipped({"a.csv": older})), imports.OLDER)
        # Not if another file in the zip has songs.
        lists = read(zipped({"a.csv": older, "b.csv": app_file([app_row(1)])}), "x.zip")
        self.assertEqual([each["name"] for each in lists], ["B"])

    def test_what_cannot_be_downloaded_is_counted_once(self):
        local = app_row(5, c0="spotify:local:Me:Demo:Home:120", c2="")
        episode = app_row(6, c0="spotify:episode:e1", c2="")
        gone = app_row(7, c1="", c2="", c3="", c12="0")
        album = app_row(8, c0="spotify:album:x")
        rows = [app_row(1), local, local, episode, gone, album, app_row(1), app_row(2), [""] * 19]
        found = read(app_file(rows))[0]
        self.assertEqual([song["url"] for song in found["songs"]], [link(1), link(2)])
        counts = [found[kind] for kind in ("files", "podcasts", "gone", "other", "capped")]
        self.assertEqual(counts, [1, 1, 1, 1, False])

    def test_only_plain_track_links_are_taken(self):
        good = ["https://open.spotify.com/track/abc", "https://open.spotify.com/intl-de/track/abc?si=1"]
        for cell in ["spotify:track:abc", *good]:
            self.assertEqual(imports.track_link(cell), "https://open.spotify.com/track/abc", cell)
        for cell in (
            "https://open.spotify.com.evil.example/track/abc",
            "https://evil.example/open.spotify.com/track/abc",
            "https://user@open.spotify.com/track/abc",
            "https://open.spotify.com:8080/track/abc",
            "spotify:track:../../x",
            "spotify:track:" + "a" * 65,
            "file:///C:/x",
        ):
            self.assertIsNone(imports.track_link(cell), cell)

    def test_only_spotifys_own_pictures(self):
        ours = ("https://mosaic.scdn.co/300/a", "https://image-cdn-ak.spotifycdn.com/image/a")
        for address in (f"{PICTURE}1", *ours):
            self.assertEqual(imports.picture(address), address)
        for address in (
            "http://i.scdn.co/image/a",
            "https://i.scdn.co.evil.example/a",
            "https://evil.example/i.scdn.co",
            "https://evilscdn.co/a",
            "https://user@i.scdn.co/a",
            "https://i.scdn.co:444/a",
            "https://127.0.0.1/a",
            "https://evil.example\\.scdn.co/a",
            "https://evil.example#.scdn.co/a",
            "https://evil.example?.scdn.co/a",
            "https://evil.example\n.scdn.co/a",
            "https://\u0435vil.scdn.co/a",
            "https://i.scdn.co/a b",
            "file:///C:/x.jpg",
            "",
            None,
        ):
            self.assertIsNone(imports.picture(address), address)

    def test_a_table_with_only_links_is_not_taken(self):
        for data in (
            table(["link"], [[uri(1)], [link(2)]]),
            table(["a", "b"], [["x", uri(1)]]),
            b"just some text\nwith two lines\n",
            b"",
            b"\x00\x01\x02\xff\xd8" * 100,
            app_file([]),
        ):
            self.assertEqual(why_not(data), imports.NO_SONGS, data[:40])

    def test_a_zip_of_several_lists(self):
        albums = table(["Album URI", "Album Name"], [["spotify:album:a", "An album"]])
        data = zipped(
            {
                "liked.csv": app_file([app_row(1), app_row(2)]),
                "road_trip.csv": app_file([app_row(3)]),
                "road_trip_.csv": app_file([app_row(4)]),
                "saved_albums.csv": albums,
                "empty.csv": app_file([]),
                "notes.txt": b"not a list",
                "__MACOSX/._x.csv": b"\x00",
                "../../evil.csv": app_file([app_row(5)]),
            }
        )
        found = read(data, "spotify_playlists.zip")
        self.assertEqual(
            [(each["name"], len(each["songs"])) for each in found],
            [("Liked Songs", 2), ("Road trip", 1), ("Road trip (2)", 1), ("Evil", 1)],
        )
        self.assertFalse(list(HOME.parent.glob("evil.csv")))
        # exportify.net lists the songs of saved albums: an ordinary list.
        found = read(zipped({"Saved_Albums.csv": net_file([net_row(1)])}), "a.zip")
        self.assertEqual([each["name"] for each in found], ["Saved albums"])
        self.assertEqual(why_not(zipped({"saved_albums.csv": albums})), imports.NO_SONGS)

    def test_names_from_file_names(self):
        for file, single, name in (
            ("liked.csv", True, "Liked Songs"),
            ("Liked_Songs (1).csv", True, "Liked Songs"),
            ("chill_mix.CSV", True, "Chill mix"),
            ("Mix (2).csv", False, "Mix (2)"),
            ("___.csv", True, "Playlist"),
            ("a\u202eb\x07.csv", True, "Ab"),
            ("C:\\x\\y.csv", True, "Y"),
        ):
            self.assertEqual(imports.list_name(file, single), name, file)

    def test_damaged_and_encrypted_zips(self):
        whole = zipped({"a.csv": app_file([app_row(n) for n in range(50)])})
        for data in (whole[:100], whole[:40] + b"\xff" * 40 + whole[80:], b"PK\x03\x04rubbish"):
            self.assertEqual(why_not(data, "a.zip"), imports.NO_SONGS)
        # Marked as encrypted, in the entry's own header and in the directory.
        locked = bytearray(whole)
        locked[6] |= 1
        locked[whole.index(b"PK\x01\x02") + 8] |= 1
        self.assertEqual(why_not(bytes(locked), "a.zip"), imports.NO_SONGS)
        # A packing method nobody knows.
        odd = bytearray(whole)
        odd[8] = odd[whole.index(b"PK\x01\x02") + 10] = 99
        self.assertEqual(why_not(bytes(odd), "a.zip"), imports.NO_SONGS)

    def test_limits_are_counted_while_reading(self):
        out = io.BytesIO()
        with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as archive:
            for name in ("a.csv", "b.csv"):
                with archive.open(name, "w") as entry:
                    for _ in range(101):
                        entry.write(b" " * (1 << 20))
        self.assertLess(len(out.getvalue()), 1 << 20)
        self.assertEqual(why_not(out.getvalue(), "a.zip"), imports.TOO_BIG)
        many = zipped({f"{n}.csv": b"" for n in range(imports.ENTRY_LIMIT + 1)}, zipfile.ZIP_STORED)
        self.assertEqual(why_not(many, "a.zip"), imports.TOO_BIG)
        with mock.patch.object(imports, "FILE_LIMIT", 1000):
            self.assertEqual(why_not(app_file([app_row(n) for n in range(20)])), imports.TOO_BIG)
        with mock.patch.object(imports, "ALL_SONGS_LIMIT", 3):
            two = app_file([app_row(1), app_row(2)])
            self.assertEqual(why_not(zipped({"a.csv": two, "b.csv": two})), imports.TOO_BIG)
        with mock.patch.object(imports, "ROW_LIMIT", 3):
            self.assertEqual(len(read(app_file([app_row(1), app_row(2)]))[0]["songs"]), 2)
            self.assertEqual(why_not(app_file(app_row(n) for n in range(3))), imports.TOO_BIG)
        with mock.patch.object(imports, "SONG_LIMIT", 3):
            found = read(app_file([app_row(n) for n in range(5)]))[0]
            self.assertEqual((len(found["songs"]), found["capped"]), (3, True))
        # Longer than the csv module takes by itself.
        long = read(app_file([app_row(1, "x" * 200_000)]))[0]
        self.assertEqual(len(long["songs"][0]["name"]), 200_000)


def stored(songs, name="Road trip", imported=1000):
    """Writes an imported list as the app does."""
    folder = HOME / "imports"
    folder.mkdir(exist_ok=True)
    data = {"name": name, "imported": imported, "songs": songs}
    (folder / f"{ID}.json").write_text(json.dumps(data), encoding="utf-8")
    imports.folder = folder


def item(number) -> dict:
    """One entry of a playlist page, as Spotify sends it."""
    album = {
        "uri": f"spotify:album:al{number}",
        "name": "An Album?",
        "artists": {"items": [{"profile": {"name": "Album Person"}}]},
        "date": {"isoString": "2020-03-04T00:00:00Z", "precision": "DAY"},
        "coverArt": {"sources": [{"url": f"{PICTURE}{number}", "width": 640, "height": 640}]},
    }
    data = {
        "uri": uri(number),
        "mediaType": "AUDIO",
        "trackDuration": {"totalMilliseconds": 201999},
        "albumOfTrack": album,
        "discNumber": 1,
        "trackNumber": number,
        "contentRating": {"label": "EXPLICIT"},
    }
    who = {"items": [{"name": "Some/Body"}, {"name": "Second: One"}]}
    identity = {"name": f"Song <{number}>", "description": "", "contributors": who}
    return {"itemV2": {"data": data}, "itemV3": {"data": {"uri": uri(number), "identityTrait": identity}}}


class FakeSpotify:
    """Answers Playlist.get_metadata with entries formatted by SpotipyFree."""

    def playlist(self, address):
        owner = {"display_name": "N"}
        return {"name": "Road trip", "description": "", "external_urls": {"spotify": ""}, "owner": owner}

    def playlist_items(self, address):
        return {"items": [SpotifyFormatter.formatPlaylistTrack(item(n)) for n in (1, 2)], "next": None}


def the_same_as_a_file():
    """The two songs of `item`, as exportify.app would have written them."""
    rows = [
        app_row(n, f"Song <{n}>", "Some/Body, Second: One", c5="An Album?", c12="201999", c14="true")
        for n in (1, 2)
    ]
    return read(app_file(rows), "road_trip.csv")[0]["songs"]


class Songs(unittest.TestCase):
    def test_built_as_spotdl_builds_a_playlists_songs(self):
        with (
            mock.patch("spotdl.types.playlist.SpotifyClient", FakeSpotify),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            linked, message = engine.look_up_one(PLAYLIST)
        self.assertEqual(message, "")
        stored(the_same_as_a_file())
        from_file, message = engine.look_up_one(LINK)
        self.assertEqual(message, "")
        self.assertEqual(len(linked), len(from_file))
        for asked, kept in zip(linked, from_file):
            asked, kept = asked.json, kept.json
            # The file knows the ISRC, which the playlist page does not.
            self.assertEqual((asked.pop("isrc"), kept.pop("isrc")), ("", "QZES62100001"))
            self.assertEqual((asked.pop("list_url"), kept.pop("list_url")), (PLAYLIST, LINK))
            for field in asked:
                self.assertEqual(kept[field], asked[field], field)
        out = HOME / "music"
        settings = {"restrict": None, "max_filename_length": None}
        for preset in engine.NAMES:
            self.assertEqual(
                engine.place_songs(list(linked), preset, out, "mp3", settings),
                engine.place_songs(list(from_file), preset, out, "mp3", settings),
                preset,
            )

    def test_a_missing_or_damaged_file_is_said(self):
        imports.folder = HOME / "nowhere"
        self.assertEqual(engine.look_up_one(LINK)[0:2], ([], imports.GONE))
        stored([{"url": link(1)}])  # a song without what every song has
        self.assertEqual(engine.look_up_one(LINK)[0:2], ([], imports.GONE))
        stored([])
        for bad in (imports.PREFIX + "../../../x", imports.PREFIX + "0" * 15, imports.PREFIX):
            self.assertEqual(engine.look_up_one(bad)[0:2], ([], imports.GONE), bad)

    def test_what_a_stored_file_says_is_checked_again(self):
        song = dict(the_same_as_a_file()[0], cover_url="https://evil.example/a.jpg")
        other = dict(song, url="https://evil.example/track/1")
        stored([song, other])
        found = engine.look_up_one(LINK)[0]
        self.assertEqual([(each.url, each.cover_url) for each in found], [(link(1), None)])
        # What the file did not say is left for spotDL to fill in as it downloads.
        stored([dict(song, isrc="", album_name=None, cover_url=None)])
        only = engine.look_up_one(LINK)[0][0]
        self.assertEqual((only.isrc, only.album_name, only.genres), (None, None, None))


class Offline:
    """Fails and notes every request."""

    def __init__(self):
        self.asked = []

    def __enter__(self):
        def refuse(*args, **kwargs):
            self.asked.append(args)
            raise requests.ConnectionError("no network in this test")

        self.patches = [
            mock.patch.object(requests.Session, "request", refuse),
            mock.patch.object(CurlSession, "request", refuse),
            mock.patch("socket.create_connection", refuse),
            mock.patch("socket.socket.connect", refuse),
        ]
        for patch in self.patches:
            patch.start()
        return self

    def __exit__(self, *_):
        for patch in self.patches:
            patch.stop()


class FakeCovers:
    fetched = []

    def _fetch(self, address):
        FakeCovers.fetched.append(address)
        return HOME / f"{address.rsplit('/', 1)[1]}.jpg"


def net_songs(count=2):
    """What exportify.net knows: no numbers, no album artist, no picture."""
    rows = [net_row(n, f"Song {n}", "Some Body;Other") for n in range(1, count + 1)]
    return read(net_file(rows))[0]["songs"]


class Listing(unittest.TestCase):
    """List mode: what the Playlists screen is told."""

    def list_playlist(self, preset="artist-title", pictures=False, out=None, start=lambda: None):
        events = []
        with (
            mock.patch.object(engine, "start_spotdl", start),
            mock.patch.object(engine, "emit", lambda **event: events.append(event)),
            mock.patch.object(engine, "Covers", FakeCovers),
            mock.patch.object(Playlist, "get_metadata", Playlist.get_metadata),
            mock.patch.object(Album, "get_metadata", Album.get_metadata),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            playlists.list_playlist(engine, LINK, str(out or HOME / "music"), "mp3", preset, pictures)
        return events

    def test_it_works_without_any_connection(self):
        from spotdl.utils.spotify import SpotifyClient

        stored(net_songs())
        # The real start of spotDL, as in a new engine process.
        with Offline() as net, mock.patch.object(SpotifyClient, "_instance", None):
            events = self.list_playlist("artist-album-folder", start=engine.start_spotdl)
        self.assertEqual(net.asked, [])
        listed = events[-1]
        self.assertEqual((listed["type"], listed["name"], listed["url"]), ("playlist", "Road trip", LINK))
        self.assertEqual((listed["cover"], listed["covers"]), ("", []))
        self.assertEqual([song["id"] for song in listed["songs"]], [link(1), link(2)])
        self.assertEqual({song["have"] for song in listed["songs"]}, {False})
        # The album artist the file lacks is the first artist.
        self.assertTrue(listed["songs"][0]["path"].endswith(r"Some Body\Album 1\Song 1.mp3"))

    def test_the_pictures_of_four_albums_or_one(self):
        songs = [dict(song, cover_url=f"{PICTURE}{n}") for n, song in enumerate(net_songs(6), 1)]
        for n, song in enumerate(songs):
            song["album_name"] = f"Album {min(n, 4) if n else 1}"
        stored(songs)
        FakeCovers.fetched = []
        covers = self.list_playlist(pictures=True)[-1]["covers"]
        # The second song shares the first one's album.
        self.assertEqual([Path(cover).stem for cover in covers], [f"ab67616d0000b273{n}" for n in (1, 3, 4, 5)])
        stored(songs[:3])
        self.assertEqual(len(self.list_playlist(pictures=True)[-1]["covers"]), 1)
        # Not asked for: nothing is fetched.
        FakeCovers.fetched = []
        self.assertEqual(self.list_playlist()[-1]["covers"], [])
        self.assertEqual(FakeCovers.fetched, [])

    def test_why_it_cannot_be_read(self):
        imports.folder = HOME / "nowhere"
        self.assertEqual(self.list_playlist()[-1], {"type": "error", "text": imports.GONE})


class Downloading(unittest.TestCase):
    def download(self, fail, preset="artist-title", reinit=None, queries=None):
        """Runs the engine over the stored list. Returns the events and paths."""
        events, placed = [], []
        out = Path(tempfile.mkdtemp())
        place = engine.place_songs

        def keep_paths(*args):
            paths = place(*args)
            placed.extend(str(path.relative_to(out)) for path in paths)
            return paths

        def metadata(provider, url, download=False):
            raise fail

        def filled(song):
            data = song.json
            data.update(genres=[], disc_count=1, tracks_count=9, track_number=1, publisher="")
            data.update(album_id="al", album_artist="Somebody Else", cover_url=f"{PICTURE}new")
            return Song(**data)

        patches = [
            mock.patch.object(engine, "start_spotdl", lambda queries: None),
            mock.patch.object(engine, "warm_up", lambda downloader: None),
            mock.patch.object(engine, "place_songs", keep_paths),
            mock.patch.object(engine, "emit", lambda **event: events.append(event)),
            mock.patch.object(engine.Covers, "_fetch", lambda self, url: HOME / "c.jpg"),
            mock.patch.object(AudioProvider, "get_download_metadata", metadata),
            mock.patch.object(
                YouTubeMusic, "search", lambda self, about, *_: f"https://soundcloud.com/a/{about.song_id}"
            ),
            mock.patch.object(downloader_module, "AudioProvider", AudioProvider),
            mock.patch.object(downloader_module, "reinit_song", reinit or filled),
        ]
        imports.by_link.cache_clear()
        with contextlib.ExitStack() as stack, contextlib.redirect_stderr(io.StringIO()):
            for patch in patches:
                stack.enter_context(patch)
            engine.download(queries or [LINK], str(out), str(out / "job"), "mp3", ["youtube-music"], preset=preset)
        os.chdir(ENGINE)
        return events, placed

    def test_the_check_and_the_download_agree_in_every_style(self):
        for songs in (net_songs(), the_same_as_a_file()):
            stored(songs)
            for preset in engine.NAMES:
                out = HOME / "checked"
                listed = Listing().list_playlist(preset, out=out)[-1]["songs"]
                checked = [str(Path(song["path"]).relative_to(out)) for song in listed]
                placed = self.download(AudioProviderError("No results"), preset)[1]
                self.assertEqual(placed, checked, preset)

    def test_a_retry_gives_the_same_file(self):
        stored(net_songs())
        for preset in engine.NAMES:
            events, placed = self.download(AudioProviderError("x"), preset)
            listed = next(event for event in events if event["type"] == "songs")["songs"]
            self.assertEqual({song["list"] for song in listed}, {LINK})
            for number, path in zip((1, 2), placed):
                query = f"{LINK}|{link(number)}"
                again = self.download(AudioProviderError("x"), preset, queries=[query])[1]
                self.assertEqual(again, [path], preset)

    def test_one_song_of_a_list_is_found_again(self):
        stored(net_songs())
        imports.by_link.cache_clear()
        song = imports.again(f"{LINK}|https://youtu.be/x|{link(2)}")
        self.assertEqual((song.url, song.download_url), (link(2), "https://youtu.be/x"))
        self.assertIsNone(imports.again(f"{LINK}|{link(2)}").download_url)
        self.assertIsNone(imports.again(f"{LINK}|{link(77)}"))
        # The list was removed since: Spotify is asked instead.
        imports.folder = HOME / "nowhere"
        imports.by_link.cache_clear()
        with mock.patch("spotdl.utils.search.get_simple_songs", return_value=["spotify"]) as asked:
            with contextlib.suppress(AttributeError):
                engine.look_up_one(f"{LINK}|https://youtu.be/x|{link(2)}")
        asked.assert_called_once_with([f"https://youtu.be/x|{link(2)}"])

    def test_a_picture_found_later_is_shown(self):
        stored(net_songs())
        events = self.download(AudioProviderError("No results"))[0]
        covers = {event["id"]: event["path"] for event in events if event["type"] == "cover"}
        self.assertEqual(sorted(covers), [link(1), link(2)])

    def test_spotify_out_of_reach_is_said_plainly(self):
        stored(net_songs())
        for error, said in (
            (requests.ConnectionError("x"), engine.OFFLINE),
            (KeyError("name"), "Could not look this up on Spotify."),
        ):
            def unreachable(song):
                raise error

            events = self.download(AudioProviderError("No results"), reinit=unreachable)[0]
            results = [event for event in events if event["type"] == "result"]
            self.assertEqual({result["error"] for result in results}, {said})

    def test_a_failed_list_is_called_by_its_name(self):
        stored([], name="Road trip")
        (HOME / "imports" / f"{ID}.json").write_text('{"name":"Road trip","songs":[{}]}', "utf-8")
        events = self.download(AudioProviderError("x"))[0]
        listed = next(event for event in events if event["type"] == "songs")["songs"]
        self.assertEqual(listed, [{"id": LINK, "title": "Road trip", "artists": ""}])
        shown = [value for event in events for key, value in event.items() if key != "id"]
        self.assertNotIn("uispot:import:", json.dumps([v for v in shown if not isinstance(v, list)]))
        imports.folder = HOME / "nowhere"
        events = self.download(AudioProviderError("x"))[0]
        listed = next(event for event in events if event["type"] == "songs")["songs"]
        self.assertEqual(listed[0]["title"], "Imported playlist")


class Pictures(unittest.TestCase):
    def fetch(self, chunks, status=200):
        asked = {}

        class Answer:
            def raise_for_status(self):
                if status >= 400:
                    raise requests.HTTPError(status)

            def iter_content(self, size):
                yield from chunks

        def get(url, **kwargs):
            asked.update(kwargs)
            return Answer()

        covers = engine.Covers()
        covers.folder = Path(tempfile.mkdtemp())
        with mock.patch.object(requests, "get", get):
            path = covers._fetch("https://i.scdn.co/image/x")
        return asked, path

    def test_no_redirects_no_huge_files_only_pictures(self):
        asked, path = self.fetch([b"\xff\xd8\xff", b"rest"])
        self.assertEqual((asked["allow_redirects"], path.suffix), (False, ".jpg"))
        self.assertEqual(path.read_bytes(), b"\xff\xd8\xffrest")
        with self.assertRaises(ValueError):
            self.fetch([b"\x89PNG"] + [b"x" * (1 << 20)] * 6)
        # A redirect is not followed, and its own words are no picture.
        with self.assertRaises(ValueError):
            self.fetch([b"<a href='elsewhere'>"], status=302)


    def test_tags_get_no_picture_that_was_turned_down(self):
        import spotdl.utils.metadata as metadata

        asked = []

        def get(url, **kwargs):
            asked.append(url)
            answer = mock.Mock()
            answer.iter_content.return_value = [b"no picture"]
            return answer

        covers = engine.Covers()
        covers.folder = Path(tempfile.mkdtemp())
        with mock.patch.object(metadata, "requests"), mock.patch.object(requests, "get", get):
            covers.use_for_tags()
            with self.assertRaises(ValueError):
                metadata.requests.get(f"{PICTURE}1", timeout=10)
        self.assertEqual(len(asked), 1)


class CommandLine(unittest.TestCase):
    def run_engine(self, *arguments):
        done = subprocess.run(
            [sys.executable, str(ENGINE / "engine.py"), *arguments],
            capture_output=True, encoding="utf-8", timeout=60,
        )  # fmt: skip
        return [json.loads(line[2:]) for line in done.stdout.splitlines() if line.startswith("@@")]

    def test_reading_and_listing(self):
        path = HOME / "dropped"
        path.write_bytes(app_file([app_row(1, "Ünïcode ♥")]))
        events = self.run_engine("--read-import", f"--query={path}", "--import-name=-liked.csv")
        self.assertEqual(events[0]["type"], "imported")
        self.assertEqual(events[0]["lists"][0]["name"], "-liked")
        self.assertEqual(events[0]["lists"][0]["songs"][0]["name"], "Ünïcode ♥")
        path.write_bytes(b"nothing")
        events = self.run_engine("--read-import", f"--query={path}", "--import-name=a.zip")
        self.assertEqual(events, [{"type": "error", "text": imports.NO_SONGS}])

        stored(the_same_as_a_file())
        events = self.run_engine(
            "--list-only", f"--query={LINK}", f"--imports={HOME / 'imports'}",
            f"--out={HOME / 'music'}", f"--staging={HOME / 'w'}",
        )  # fmt: skip
        self.assertEqual((events[-1]["type"], len(events[-1]["songs"])), ("playlist", 2))


if __name__ == "__main__":
    unittest.main()
