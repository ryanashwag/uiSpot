"""Offline checks for downloads, searches and saved files.

.venv\\Scripts\\python.exe engine\\tests\\test_safety.py
No internet, no real songs: YouTube is a small web server on this PC, or a
function. Set UISPOT_ENGINE to test another copy of the engine folder.
"""

import asyncio
import contextlib
import http.server
import io
import os
import random
import re
import shutil
import sys
import tempfile
import threading
import time
import unittest
import wave
from pathlib import Path
from unittest import mock

ENGINE = Path(os.environ.get("UISPOT_ENGINE") or Path(__file__).resolve().parents[1])
HOME = Path(tempfile.mkdtemp(prefix="uispot-test-"))
for name in ("USERPROFILE", "HOME", "LOCALAPPDATA", "APPDATA", "TEMP", "TMP"):
    os.environ[name] = str(HOME)
tempfile.tempdir = None
sys.path.insert(0, str(ENGINE))

import engine  # noqa: E402
import youtube_speed  # noqa: E402
from spotdl.providers.audio import YouTubeMusic  # noqa: E402
from spotdl.providers.audio import base as provider_module  # noqa: E402
from spotdl.providers.audio.base import AudioProvider, AudioProviderError  # noqa: E402
from spotdl.types.result import Result  # noqa: E402
from spotdl.types.song import Song  # noqa: E402
from ytmusicapi import YTMusic  # noqa: E402
from ytmusicapi.exceptions import YTMusicServerError  # noqa: E402

original_search = YouTubeMusic.search
original_best = AudioProvider.get_best_result
youtube_music = mock.Mock()  # what a request to YouTube Music does, set by tests
YTMusic._send_request = lambda self, endpoint, body, extra="": youtube_music(endpoint, body)
YouTubeMusic._create_client = staticmethod(lambda: YTMusic(language="de"))
youtube_speed.speed_up_search()


def tearDownModule():
    os.chdir(ENGINE)
    shutil.rmtree(HOME, ignore_errors=True)


def song(name="A Song", number=1, **more):
    details = dict(
        name=name, artists=["Somebody"], artist="Somebody", genres=[], disc_number=1,
        disc_count=1, album_name="An Album", album_artist="Somebody", duration=200, year=2020,
        date="2020-01-01", track_number=number, tracks_count=9, song_id=f"id{number}",
        explicit=False, publisher="", url=f"https://open.spotify.com/track/id{number}",
        isrc=None, cover_url=None, copyright_text=None, album_id="a", artist_id="b",
    )  # fmt: skip
    return Song(**{**details, **more})


class Fragments(unittest.TestCase):
    """1. A missing part of a song is never accepted, whatever was the cause."""

    PART = b"\x47" + b"x" * 3999
    COUNT = 3

    @classmethod
    def setUpClass(cls):
        test = cls

        class Server(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args):
                pass

            def do_GET(self):
                if self.path.startswith("/list"):
                    parts = "".join(f"#EXTINF:5,\n/part{n}\n" for n in range(1, test.COUNT + 1))
                    body = f"#EXTM3U\n#EXT-X-TARGETDURATION:5\n{parts}#EXT-X-ENDLIST\n".encode()
                    return self.answer({"Content-Length": len(body)}, body)
                number = int(re.search(r"\d+", self.path)[0])
                how = test.special.get(number, "whole")
                start = int(re.search(r"\d+", self.headers.get("Range", "0"))[0])
                if isinstance(how, tuple):  # one for each request, then the last again
                    with test.lock:
                        test.served[number] = turn = test.served.get(number, 0) + 1
                    how = how[min(turn, len(how)) - 1]
                if how == "whole":
                    self.answer({"Content-Length": len(test.PART)}, test.PART)
                elif how == "empty, chunked":  # what YouTube sends
                    self.answer({"Transfer-Encoding": "chunked"}, b"0\r\n\r\n")
                elif how == "empty":
                    self.answer({"Content-Length": 0}, b"")
                elif how == "no more":  # the rest of a half one, politely empty
                    where = {"Content-Range": f"bytes {start}-3999/4000"}
                    self.answer({**where, "Transfer-Encoding": "chunked"}, b"0\r\n\r\n", status=206)
                elif how == "the rest":
                    where = {"Content-Range": f"bytes {start}-3999/4000"}
                    rest = test.PART[start:]
                    self.answer({**where, "Content-Length": len(rest)}, rest, status=206)
                elif how == "nothing of 4000 bytes":
                    self.answer({"Content-Length": 4000}, b"", close=True)
                elif how == "half":
                    self.answer({"Content-Length": 4000}, test.PART[:2000], close=True)
                elif how == "half, chunked":
                    self.answer({"Transfer-Encoding": "chunked"}, b"fa0\r\nabc", close=True)
                elif how == "lost, chunked":
                    self.answer({"Transfer-Encoding": "chunked"}, b"", close=True)
                elif how == "lost, no length":
                    self.answer({"Connection": "close"}, b"", close=True)
                else:
                    self.answer({"Content-Length": 0}, b"", status=how)

            def answer(self, headers, body, status=200, close=False):
                self.send_response(status)
                for name, value in headers.items():
                    self.send_header(name, str(value))
                self.end_headers()
                self.wfile.write(body)
                if close:
                    self.close_connection = True

        cls.lock = threading.Lock()
        cls.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()

    def fetch(self, folder=None, **special):
        type(self).special = {int(name[1:]): how for name, how in special.items()}
        type(self).served = {}
        folder = folder or Path(tempfile.mkdtemp())
        with mock.patch.object(provider_module, "get_temp_path", lambda: folder):
            handlers = youtube_speed.Handlers(AudioProvider, "mp3", folder / "state.json")
            provider = handlers.take()
        handlers._use(provider, "embedded")
        session = provider.audio_handler
        session.params["format"] = "best"
        session.format_selector = session.build_format_selector("best")
        address = f"http://127.0.0.1:{self.server.server_address[1]}/list.m3u8"
        kind = dict(format_id="1", url=address, ext="mp4", protocol="m3u8_native")
        session.process_ie_result(dict(id="x", title="x", extractor="t", extractor_key="T", formats=[kind]))
        return (folder / "x.mp4").read_bytes()

    def test_accepted(self):
        self.assertEqual(self.fetch(), self.PART * 3)
        for how in ("empty, chunked", "empty"):
            with self.subTest(how):
                self.assertEqual(self.fetch(_3=how), self.PART * 2)

    def test_last_one_lost(self):
        for how in ("nothing of 4000 bytes", "half", "half, chunked", "lost, chunked",
                    "lost, no length", 404, 503):  # fmt: skip
            with self.subTest(how), self.assertRaises(Exception) as caught:
                self.fetch(_3=how)
            self.assertNotIsInstance(caught.exception, FileNotFoundError)

    def test_last_one_raises(self):
        """The reviewer's case: IncompleteRead from the fragment itself."""
        from yt_dlp.downloader.fragment import FragmentFD
        from yt_dlp.networking.exceptions import IncompleteRead

        fetch = FragmentFD._download_fragment

        def broken(self, ctx, *args, **kwargs):
            if ctx["fragment_index"] == 3:
                raise IncompleteRead(partial=10, expected=100)
            return fetch(self, ctx, *args, **kwargs)

        with mock.patch.object(FragmentFD, "_download_fragment", broken):
            with self.assertRaises(Exception):
                self.fetch()

    def test_half_and_then_nothing(self):
        """The rest of a half fragment is still missing if the server sends nothing."""
        self.assertEqual(self.fetch(_3=("half", "the rest")), self.PART * 3)
        for then in ("no more", "empty", "empty, chunked"):
            with self.subTest(then), self.assertRaises(Exception) as caught:
                self.fetch(_3=("half", then))
            self.assertNotIsInstance(caught.exception, FileNotFoundError)
        # The same, with the first half from an earlier attempt.
        folder = Path(tempfile.mkdtemp())
        for how in ("half", "no more"):
            with self.subTest(how), self.assertRaises(Exception):
                self.fetch(folder, _3=how)

    def test_gap(self):
        for how in ("empty, chunked", "nothing of 4000 bytes", 404):
            with self.subTest(how), self.assertRaises(Exception):
                self.fetch(_2=how)
        # An empty one before it says nothing about the last one.
        with self.assertRaises(Exception):
            self.fetch(_2="empty", _3=404)


class Files(unittest.TestCase):
    """2 and 4. Only a file that is surely this song's is replaced or deleted."""

    def setUp(self):
        self.out = Path(tempfile.mkdtemp())
        self.result = self.out / "job" / "result.wav"
        self.result.parent.mkdir()
        self.wav(self.result, song(), b"\1\1", link=song().url)
        self.new = self.result.read_bytes()
        self.path = self.out / "A Song.wav"

    def wav(self, path, about, sound=b"\0\0", link=""):
        from mutagen.id3 import TALB, TIT2, TPE1, WOAS
        from mutagen.wave import WAVE

        with wave.open(str(path), "wb") as file:
            file.setparams((1, 2, 8000, 0, "NONE", ""))
            file.writeframes(sound * 800)
        audio = WAVE(path)
        audio.add_tags()
        audio.tags.add(TIT2(text=about.name))
        audio.tags.add(TPE1(text=about.artists))
        audio.tags.add(TALB(text=about.album_name))
        audio.tags.add(WOAS(url=link))
        audio.save()

    def songs_in_folder(self):
        return sorted(path.name for path in self.out.iterdir() if path.is_file())

    def test_old_wav_of_another_track(self):
        """uiSpot 0.1.0's WAV files do not say which track they are."""
        self.wav(self.path, song(number=7))
        before = self.path.read_bytes()
        self.assertFalse(engine.is_this_song(self.path, song()))
        final, moved = engine.save(self.result, song(), self.path, replace=True)
        self.assertEqual((final.name, moved), ("A Song (2).wav", True))
        self.assertEqual(self.path.read_bytes(), before)
        self.assertEqual(final.read_bytes(), self.new)

    def test_own_file(self):
        self.wav(self.path, song(), link=song().url)
        before = self.path.read_bytes()
        self.assertEqual(engine.save(self.result, song(), self.path, False), (self.path, False))
        self.assertEqual(self.path.read_bytes(), before)
        self.assertEqual(engine.save(self.result, song(), self.path, True), (self.path, True))
        self.assertEqual(self.path.read_bytes(), self.new)
        self.assertEqual(self.songs_in_folder(), ["A Song.wav"])

    def test_file_changes_after_the_check(self):
        """Another program replaces the song right after its tags were read."""
        self.wav(self.path, song(), link=song().url)
        check = engine.is_this_song
        other = []

        def then_changes(path, about, *file):
            answer = check(path, about, *file)
            if not other:
                self.path.write_bytes(b"somebody's other file")
                other.append(path)
            return answer

        with mock.patch.object(engine, "is_this_song", then_changes):
            final, moved = engine.save(self.result, song(), self.path, replace=True)
        self.assertEqual(self.path.read_bytes(), b"somebody's other file")
        self.assertEqual((final.name, moved), ("A Song (2).wav", True))
        self.assertEqual(final.read_bytes(), self.new)
        self.assertEqual(self.songs_in_folder(), ["A Song (2).wav", "A Song.wav"])

    def swap(self, path):
        """Another program puts its own file where this one was."""
        path.rename(self.out / "elsewhere.wav")
        path.write_bytes(b"somebody's other file")

    def test_file_changes_after_the_last_check(self):
        """The same, but at the moment the file itself was checked."""
        self.wav(self.path, song(), link=song().url)
        old = self.path.read_bytes()
        open_own = engine.open_own

        def then_changes(path, about):
            file = open_own(path, about)
            if path == self.path:
                self.swap(path)
            return file

        with mock.patch.object(engine, "open_own", then_changes):
            final, _ = engine.save(self.result, song(), self.path, replace=True)
        self.assertEqual(self.path.read_bytes(), b"somebody's other file")
        self.assertEqual(final.read_bytes(), self.new)
        self.assertEqual((self.out / "elsewhere.wav").read_bytes(), old)

    def test_file_changes_before_the_clean_up(self):
        """Another file takes the old song's new name once the new song is saved."""
        rename = os.rename
        aside = self.out / "A Song (replaced).wav"

        def moved_away():
            rename(aside, self.out / "elsewhere.wav")
            aside.write_bytes(b"somebody's other file")

        def replaced():
            other = self.out / "other"
            other.write_bytes(b"somebody's other file")
            try:
                os.replace(other, aside)
            except PermissionError:  # Windows may guard the open song
                pass

        for how in (moved_away, replaced):
            with self.subTest(how.__name__):
                for path in self.out.iterdir():
                    if path.is_file():
                        path.unlink()
                self.wav(self.path, song(), link=song().url)
                self.wav(self.result, song(), b"\1\1", link=song().url)

                def then_changes(source, target):
                    rename(source, target)
                    if Path(source) == self.result:
                        how()

                with mock.patch.object(os, "rename", then_changes):
                    final, _ = engine.save(self.result, song(), self.path, replace=True)
                self.assertEqual(final, self.path)
                self.assertEqual(final.read_bytes(), self.new)
                kept = aside if aside.exists() else self.out / "other"
                self.assertEqual(kept.read_bytes(), b"somebody's other file")

    def test_file_appears_while_replacing(self):
        """Another file takes the name at the moment the old song is out of the way."""
        self.wav(self.path, song(), link=song().url)
        rename = os.rename

        def then_appears(source, target):
            rename(source, target)
            if Path(source) == self.path:
                self.path.write_bytes(b"new here")

        with mock.patch.object(os, "rename", then_appears):
            final, _ = engine.save(self.result, song(), self.path, replace=True)
        self.assertEqual(self.path.read_bytes(), b"new here")
        self.assertEqual(final.read_bytes(), self.new)
        self.assertEqual(self.songs_in_folder(), ["A Song (2).wav", "A Song.wav"])

    def test_failure_keeps_the_old_song(self):
        self.wav(self.path, song(), link=song().url)
        before = self.path.read_bytes()
        rename = os.rename

        def full_disk(source, target):
            if Path(source) == self.result and not self.path.exists():
                raise OSError(28, "No space left on device")
            rename(source, target)

        with mock.patch.object(os, "rename", full_disk), self.assertRaises(OSError):
            engine.save(self.result, song(), self.path, replace=True)
        self.assertEqual(self.path.read_bytes(), before)
        self.assertEqual(self.songs_in_folder(), ["A Song.wav"])

    def test_discard_only_what_was_checked(self):
        self.wav(self.path, song(), link=song().url)
        delete = engine.delete_open

        def then_deletes(file):
            self.swap(self.path)
            delete(file)

        with mock.patch.object(engine, "delete_open", then_deletes):
            engine.discard(self.path, song())
        self.assertEqual(self.path.read_bytes(), b"somebody's other file")
        self.assertEqual(self.songs_in_folder(), ["A Song.wav"])

    def test_discard(self):
        self.wav(self.path, song(number=7))
        engine.discard(self.path, song())
        self.assertTrue(self.path.exists())
        self.wav(self.path, song(), link=song().url)
        engine.discard(self.path, song())
        self.assertEqual(self.songs_in_folder(), [])


def result(name, number, verified=True, views=0, duration=200, isrc=False):
    return Result(
        source="YouTubeMusic", url=f"https://music.youtube.com/watch?v={number}", verified=verified,
        name=name, duration=duration, author="Somebody", result_id=str(number), isrc_search=isrc,
        artists=("Somebody",), album="An Album" if verified else None, views=views,
    )  # fmt: skip


class Choice(unittest.TestCase):
    """3. The faster search chooses what spotDL's own search would."""

    def choose(self, about, songs, videos=(), isrc=(), views=None):
        """Returns (spotDL's choice, ours, how many searches ours made)."""
        views = views or {}
        asked = []

        def get_results(self, text, **options):
            asked.append(options)
            if text == about.isrc:
                return list(isrc)
            found = songs if options["filter"] == "songs" else videos
            return list(found[: options["limit"] + 40 if options["limit"] == 50 else 20])

        def count(provider, results):
            return [views.get(each.result_id, 1) for each in results]

        def spotdl_best(provider, results):
            with mock.patch.object(
                AudioProvider, "get_views", lambda _, url: views.get(url.split("=")[1], 1)
            ):
                return original_best(provider, results)

        provider = YouTubeMusic()
        with mock.patch.object(YouTubeMusic, "get_results", get_results):
            with mock.patch.object(AudioProvider, "get_best_result", spotdl_best):
                expected = original_search(provider, about)
            asked.clear()
            ours = lambda _, results: youtube_speed.best_result(  # noqa: E731
                results, lambda found: count(provider, found)
            )
            with mock.patch.object(AudioProvider, "get_best_result", ours):
                return expected, provider.search(about), len(asked)

    def test_exact_title_after_the_first_page(self):
        about = song("Golden Road to Paradise")
        # Scores 96.94, and used to win because nothing after result 20 was seen.
        songs = [result("Golden Road to Paradise II", 0)]
        songs += [result("Something else", n) for n in range(1, 20)]
        songs += [result("Golden Road to Paradise", 20)]
        expected, ours, _ = self.choose(about, songs, views={"0": 5, "20": 9})
        self.assertEqual(expected, songs[20].url)
        self.assertEqual(ours, expected)

    def test_first_page_without_artists(self):
        """spotDL leaves such results out, which is not the end of the list."""
        about = song()

        def search(client, text, filter=None, limit=20, **_):
            def found(name, number, kind, **more):
                return dict(title=name, videoId=str(number), resultType=kind, duration="3:20", **more)

            if filter == "videos":
                return [found("A Song", 90, "video", artists=[{"name": "Somebody"}])]
            songs = [found("A Song", n, "song", artists=[]) for n in range(20)]
            songs.append(found("A Song", 20, "song", artists=[{"name": "Somebody"}]))
            return songs[:20] if limit == 20 else songs

        with mock.patch.object(YTMusic, "search", search):
            expected = original_search(YouTubeMusic(), about)
            self.assertEqual(expected, "https://music.youtube.com/watch?v=20")
            self.assertEqual(YouTubeMusic().search(about), expected)

    def test_perfect_match_needs_one_search(self):
        songs = [result("A Song", n) for n in range(40)]
        expected, ours, searches = self.choose(song(), songs, views={"30": 9, "3": 5})
        self.assertEqual((expected, ours, searches), (songs[0].url, songs[0].url, 1))

    def test_isrc_comes_first(self):
        about = song(isrc="USABC2000001")
        right = result("Another Name Altogether", 50, isrc=True)
        songs = [result("A Song", n) for n in range(50)] + [right]
        # One official result for the ISRC, one that fits, and one on a later page.
        fits = result("A Song", 60, isrc=True)
        for name, isrc in {
            "single": [right],
            "fits": [fits, right],
            "later page": [right, result("Yet Another", 61, isrc=True)],
        }.items():
            with self.subTest(name):
                expected, ours, _ = self.choose(about, songs, isrc=isrc)
                self.assertIn(expected, (right.url, fits.url))
                self.assertEqual(ours, expected)

    def test_same_as_spotdl(self):
        """Many made-up result lists."""
        chance = random.Random(4)
        names = ["A Song", "A Song II", "A Song (Live)", "The Song", "A Long Song", "Other"]
        quick = 0
        for case in range(100):
            make = lambda n, official: result(  # noqa: E731
                chance.choice(names), n, official, duration=chance.choice([200, 200, 203, 210, 260])
            )
            songs = [make(n, True) for n in range(chance.choice([0, 1, 5, 30, 60]))]
            videos = [make(n, False) for n in range(100, 100 + chance.choice([0, 3, 60]))]
            views = {str(n): 10 + chance.randrange(10**6) for n in range(200)}
            isrc = [make(n, True) for n in chance.sample(range(60), chance.choice([0, 0, 1, 3]))]
            about = song(isrc=chance.choice([None, "USABC2000001"]))
            with self.subTest(case):
                expected, ours, searches = self.choose(about, songs, videos, isrc, views)
                self.assertEqual(ours, expected)
            quick += searches == 1
        self.assertGreater(quick, 8)


class Budget(unittest.TestCase):
    """5. Many songs do not mean many requests, least of all after a refusal."""

    def setUp(self):
        self.lock = threading.Lock()
        self.now = self.most = self.total = 0

    @contextlib.contextmanager
    def request(self, seconds=0.02):
        with self.lock:
            self.now += 1
            self.total += 1
            self.most = max(self.most, self.now)
        time.sleep(seconds)
        with self.lock:
            self.now -= 1
        yield

    def count_views(self, name):
        """Eight songs with 15 near-identical matches each."""
        provider = YouTubeMusic()

        def run(number):
            scores = {result("A Song", f"{name}{number}-{n}"): 82.0 for n in range(15)}
            return provider.get_best_result(scores)[0].result_id

        with youtube_speed.ThreadPoolExecutor(8) as pool:
            return list(pool.map(run, range(8)))

    def test_view_counts(self):
        def answer(endpoint, body):
            with self.request():
                return {"videoDetails": {"viewCount": body["video_id"].split("-")[1]}}

        youtube_music.side_effect = answer
        self.assertEqual(self.count_views("a"), [f"a{n}-14" for n in range(8)])
        self.assertEqual(self.total, 8 * 15)
        self.assertLessEqual(self.most, 6)

    def test_view_counts_refused(self):
        def answer(endpoint, body):
            with self.request():
                raise YTMusicServerError("Server returned HTTP 429: Too Many Requests.\n")

        youtube_music.side_effect = answer
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(self.count_views("b"), [f"b{n}-0" for n in range(8)])
        self.assertLessEqual(self.total, 6)

    @staticmethod
    def gates():
        slots = threading.BoundedSemaphore(6)
        return [youtube_speed.Gate(slots, (0.2, 0.4, 600)) for _ in range(2)]

    def test_refused_view_counts_do_not_stop_searches(self):
        searches, counts = self.gates()

        def send(client, endpoint, *args):
            with self.request():
                if endpoint == "player":
                    raise YTMusicServerError("Server returned HTTP 403: Forbidden.\n")
                return "found"

        with mock.patch.object(YTMusic, "_send_request", send):
            youtube_speed.share_requests(searches, counts)
            ask = YTMusic._send_request

        def count(_):
            with self.assertRaises(youtube_speed.Refused):
                ask(None, "player", {})

        for _ in range(3):  # until view counts are given up
            with youtube_speed.ThreadPoolExecutor(12) as pool:
                asked = [pool.submit(count, None) for _ in range(12)]
                started = time.monotonic()
                self.assertEqual(ask(None, "search", {}), "found")
                self.assertLess(time.monotonic() - started, 0.15)
                [each.result() for each in asked]
            time.sleep(min(counts.rest(), 0.5) + 0.01)
        self.assertTrue(counts.gave_up())
        self.assertEqual((searches.strikes, ask(None, "search", {})), (0, "found"))
        self.assertLessEqual(self.most, 6)  # together

    def test_refused_search_waits_then_gives_up(self):
        gate, counts = self.gates()
        answers = []

        class Fake:
            pass

        def send(self, endpoint, *args):
            answers.append(time.monotonic())
            raise YTMusicServerError("Server returned HTTP 429: Too Many Requests.\n")

        with mock.patch.object(YTMusic, "_send_request", send):
            youtube_speed.share_requests(gate, counts)
            asks = YTMusic._send_request

        def ask(_):
            with self.assertRaises(youtube_speed.Refused):
                asks(Fake(), "search", {})

        with youtube_speed.ThreadPoolExecutor(20) as pool:
            list(pool.map(ask, range(20)))
        # At most one for each slot, then one after each rest.
        self.assertLessEqual(len(answers), 6 + 2)
        self.assertGreater(answers[-1] - answers[0], 0.55)
        self.assertTrue(gate.gave_up())

    def test_gate_opens_again(self):
        gate = youtube_speed.Gate(threading.BoundedSemaphore(2), (0.1, 600))
        with gate.turn() as started:
            gate.refused(started)
        with self.assertRaises(youtube_speed.Refused), gate.turn():
            pass
        time.sleep(0.12)
        with gate.turn() as started:
            gate.worked(started)
        self.assertEqual((gate.strikes, gate.rest()), (0, 0))

    def download(self, count, answer):
        """Runs the engine for so many songs. Returns its results."""
        songs = [song(f"Song {n}", n) for n in range(count)]
        found = []

        def metadata(provider, url, download=False):
            args = provider.audio_handler.params["extractor_args"]["youtube"]["player_client"]
            try:
                with self.request():
                    raise RuntimeError(answer(args[0], url))
            except RuntimeError as exc:
                raise AudioProviderError(f"YT-DLP download error - {url}") from exc

        def emit(**event):
            if event["type"] == "result":
                found.append(event)

        out = Path(tempfile.mkdtemp())
        patches = [
            mock.patch.object(engine, "start_spotdl", lambda queries: None),
            mock.patch.object(engine, "warm_up", lambda downloader: None),
            mock.patch.object(engine, "look_up", lambda queries, *more: (songs, [])),
            mock.patch.object(engine, "emit", emit),
            mock.patch.object(AudioProvider, "get_download_metadata", metadata),
            mock.patch.object(
                YouTubeMusic, "search", lambda self, about, *_: f"https://youtube.com/{about.song_id}"
            ),
            mock.patch.object(asyncio, "sleep", self.short_sleep(asyncio.sleep)),
        ]
        if hasattr(youtube_speed, "DOWNLOAD_RESTS"):
            patches.append(mock.patch.object(youtube_speed, "DOWNLOAD_RESTS", (0.3, 0.6, 600)))
        import spotdl.download.downloader as downloader_module

        patches.append(mock.patch.object(downloader_module, "AudioProvider", AudioProvider))
        with contextlib.ExitStack() as stack, contextlib.redirect_stderr(io.StringIO()):
            for patch in patches:
                stack.enter_context(patch)
            engine.download(["x"], str(out), str(out / "job"), "mp3", ["youtube-music"])
        self.assertEqual([each["ok"] for each in found], [False] * count)
        self.assertEqual({each["error"] for each in found}, {engine.REFUSED})

    @staticmethod
    def short_sleep(sleep):
        return lambda seconds, *args: sleep(seconds / 10 if seconds >= 3 else seconds, *args)

    def test_one_song_refused(self):
        self.download(1, lambda client, url: "Sign in to confirm you're not a bot")
        # Each client once, then the best one after each of two rests. It was 9.
        self.assertLessEqual(self.total, 5)

    def test_many_songs_refused(self):
        self.download(25, lambda client, url: "Sign in to confirm you're not a bot")
        # Those already under way at the first refusal, and one after each rest.
        self.assertLessEqual(self.total, 4 * 3 + 2)
        self.assertLessEqual(self.most, 4)

    def test_only_one_client_refused(self):
        asked = []

        def answer(client, url):
            asked.append(client)
            if client == "web_embedded":
                return "Video unavailable"
            return "Sign in to confirm you're not a bot"

        self.download(8, answer)
        # Refused once, they are left alone for the rest of the run.
        self.assertLessEqual(len(asked) - asked.count("web_embedded"), 4 * 2)


class Causes(unittest.TestCase):
    """What Copy details is given about a failure."""

    def download(self, links, answer):
        """Runs the engine over songs whose audio is `links`. Returns the results."""
        songs = [song(f"Song {n}", n) for n in range(len(links))]
        found = []

        def metadata(provider, url, download=False):
            try:
                raise RuntimeError(answer(url))
            except RuntimeError as exc:
                raise AudioProviderError(f"YT-DLP download error - {url}") from exc

        def emit(**event):
            if event["type"] == "result":
                found.append(event)

        sleep = asyncio.sleep
        out = Path(tempfile.mkdtemp())
        import spotdl.download.downloader as downloader_module

        patches = [
            mock.patch.object(engine, "start_spotdl", lambda queries: None),
            mock.patch.object(engine, "warm_up", lambda downloader: None),
            mock.patch.object(engine, "look_up", lambda queries, *more: (songs, [])),
            mock.patch.object(engine, "emit", emit),
            mock.patch.object(AudioProvider, "get_download_metadata", metadata),
            mock.patch.object(YouTubeMusic, "search", lambda self, about, *_: links[about.track_number]),
            mock.patch.object(asyncio, "sleep", lambda seconds, *args: sleep(seconds / 100, *args)),
            mock.patch.object(youtube_speed, "DOWNLOAD_RESTS", (0.01, 0.02, 600)),
            mock.patch.object(downloader_module, "AudioProvider", AudioProvider),
        ]
        with contextlib.ExitStack() as stack, contextlib.redirect_stderr(io.StringIO()):
            for patch in patches:
                stack.enter_context(patch)
            engine.download(["x"], str(out), str(out / "job"), "mp3", ["youtube-music"])
        return {each["id"]: each for each in found}

    def test_two_songs_failing_at_once_keep_their_own_cause(self):
        together = threading.Barrier(2)

        def answer(url):
            with contextlib.suppress(threading.BrokenBarrierError):
                together.wait(5)
            return f"broken because of {url.rsplit('/', 1)[1]}"

        found = self.download([f"https://soundcloud.com/a/{name}" for name in ("one", "two")], answer)
        for number, mine, other in ((0, "one", "two"), (1, "two", "one")):
            result = found[f"https://open.spotify.com/track/id{number}"]
            # What is shown stays as it was.
            self.assertEqual(result["error"], engine.REFUSED)
            self.assertTrue(result["cause"].startswith("AudioProviderError: YT-DLP download error"))
            # The first cause comes last, where it survives being shortened.
            self.assertIn(f"RuntimeError: broken because of {mine}", result["cause"].split("caused by")[-1])
            self.assertNotIn(f"because of {other}", result["cause"])

    def test_a_refusal_is_told_even_when_youtube_is_left_alone(self):
        found = self.download(
            ["https://youtube.com/watch?v=x"], lambda url: "Sign in to confirm you're not a bot"
        )
        [result] = found.values()
        self.assertIn("RuntimeError: Sign in to confirm", result["cause"])

    def test_a_song_that_was_not_asked_about_borrows_no_other_songs_answer(self):
        folder = Path(tempfile.mkdtemp())
        handlers = youtube_speed.Handlers(AudioProvider, "mp3", folder / "state.json")
        handlers.gate = youtube_speed.Gate(threading.BoundedSemaphore(1), (600,))
        handlers.gate.refused(time.monotonic())
        with self.assertRaises(AudioProviderError) as raised:
            handlers._download(None, "https://youtube.com/watch?v=mine")
        why = engine.describe_error(raised.exception)
        self.assertTrue(why.split("caused by\n")[1].startswith(f"Refused: {youtube_speed.NOT_ASKED}"))

        # What this song itself was told before comes last, where it is kept.
        own = engine.Why("x", "RuntimeError: its own answer")
        later = engine.Why("x", why)
        self.assertTrue(engine.last_answer([own, later]).endswith("RuntimeError: its own answer"))
        self.assertEqual(engine.last_answer([later, own]), own.cause)
        self.assertEqual(engine.last_answer([later]), why)

    def test_an_error_that_cannot_be_put_in_words_is_still_reported(self):
        class Broken(Exception):
            def __str__(self):
                raise RuntimeError("no words")

        try:
            try:
                raise Broken()
            except Broken as exc:
                raise ValueError("outer") from exc
        except ValueError as exc:
            why = engine.describe_error(exc)
        self.assertIn("ValueError: outer", why)
        self.assertEqual(engine.named(Broken()), "Broken")
        self.assertIn("\ncaused by\nBroken\n", why)
        with mock.patch.object(engine.traceback, "extract_tb", side_effect=OSError):
            self.assertEqual(engine.describe_error(Broken()), "Broken")

    def test_the_cause_is_cut_between_lines_only(self):
        self.assertEqual(engine.caused(""), {})
        # A long message keeps both its start and its end: the app has to see it
        # whole to tell what is private in it.
        message = "Error: " + "secret-" * 2000 + "the reason"
        long = "older\n" + message + "\n  in f, line 1 of x.py"
        self.assertEqual(engine.caused(long)["cause"], message + "\n  in f, line 1 of x.py")
        lines = "\n".join(f"line {n}" for n in range(3000))
        kept = engine.caused(lines)["cause"]
        self.assertTrue(lines.endswith("\n" + kept) and len(kept) < engine.CAUSE_LIMIT + 20)
        huge = "a" * (engine.LINE_LIMIT + 1) + "\nthe end"
        self.assertEqual(engine.caused(huge)["cause"], "(a line too long to keep)\nthe end")
        # Half a surrogate pair, from an odd file name, must not spoil the event.
        self.assertEqual(engine.caused("a \udcff b")["cause"], "a ? b")


if __name__ == "__main__":
    unittest.main(warnings="ignore")
