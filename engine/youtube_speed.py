"""Makes spotDL's search and download on YouTube much faster.

spotDL breaks ties between matches by their view counts, and opens every video to
read them: minutes for a song with many near-identical matches. The search
results already carry the counts of videos, and those of official songs take one
small request each.

Downloads reuse a few yt-dlp sessions, ask for one YouTube client at a time
rather than all of them, and never fetch a full HD video for its sound.
"""

import contextlib
import contextvars
import copy
import dataclasses
import functools
import json
import os
import re
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import disk

# YouTube clients to try in turn. The first two offer the sound on its own, and
# visionos needs no deno run; the embedded player can still work when the others
# answer "Sign in to confirm you're not a bot", but it only has video with sound.
AUDIO_ONLY = {"skip": ["hls", "dash"]}
CLIENTS = {
    "visionos": {"player_client": ["visionos"], **AUDIO_ONLY},
    "default": {"player_client": ["default"], **AUDIO_ONLY},
    # Its own page has all it needs; the video's page is large.
    "embedded": {"player_client": ["web_embedded"], "player_skip": ["webpage", "initial_data"]},
}
# More downloads at the same time would make a refusal likelier.
AT_ONCE = 4
# How long to start with the embedded player after the others were refused.
REFUSED_FOR = 3600

# Requests to YouTube Music at the same time, for all songs together.
SEARCHES_AT_ONCE = 6
# Seconds to leave a service alone after it refused, once and again. The last
# one means giving up for now.
SEARCH_RESTS = (5, 20, 600)
DOWNLOAD_RESTS = (15, 30, 600)
REFUSAL = re.compile(r"not a bot|rate-limited|HTTP Error 429|returned HTTP 4(03|29)", re.I)

# The highest match score. Views add nothing to it and the first result that has
# it wins, so no later result can change the choice.
PERFECT = 100

UNITS = {"tsd": 1e3, "mio": 1e6, "mrd": 1e9}
VIEWS = re.compile(r"(\d[\d.,]*)\s*(tsd|mio|mrd)?\b", re.I)


def view_count(text) -> int:
    """Reads "1,3 Mio." or "148.843 Wiedergaben": spotDL searches in German."""
    match = VIEWS.match(" ".join(str(text or "").split()))
    if not match:
        return 0
    number, unit = match.groups()
    if unit:
        return int(float(number.replace(".", "").replace(",", ".")) * UNITS[unit.lower()])
    return int(re.sub(r"\D", "", number))


class Refused(Exception):
    """Not asked, because the service refused shortly before."""


# What a song that was not asked about is told, and nothing of another song's.
NOT_ASKED = "YouTube was refusing downloads at that moment, so it was not asked."


class Gate:
    """What all songs together may ask of a service at the same time.

    After a refusal it closes for a while, longer each time. Then one request
    has to work before the others may follow.
    """

    def __init__(self, slots: threading.BoundedSemaphore, rests: tuple):
        self.slots = slots  # may be shared with another gate
        self.probe = threading.Lock()
        self.lock = threading.Lock()
        self.rests = rests
        self.strikes = 0
        self.refused_at = self.opens_at = 0.0

    def rest(self) -> float:
        """Seconds until it opens."""
        return max(0.0, self.opens_at - time.monotonic())

    def gave_up(self) -> bool:
        return self.rest() > 0 and self.strikes >= len(self.rests)

    @contextlib.contextmanager
    def turn(self):
        """Wait for a turn, then yield its start time. Raises Refused if closed."""
        alone = False
        try:
            while True:
                # Wait for the probe without a slot, so that others can use it.
                while self.strikes and not alone:
                    if self.rest():
                        raise Refused
                    alone = self.probe.acquire(timeout=0.2)
                with self.slots:
                    if self.rest():
                        raise Refused
                    if self.strikes and not alone:
                        continue  # refused while this one waited for a slot
                    yield time.monotonic()
                    return
        finally:
            if alone:
                self.probe.release()

    def refused(self, started: float):
        with self.lock:
            # Requests that were already under way are part of the same refusal.
            if started >= self.refused_at:
                self.strikes += 1
                self.refused_at = time.monotonic()
                self.opens_at = self.refused_at + self.rests[min(self.strikes, len(self.rests)) - 1]

    def worked(self, started: float):
        with self.lock:
            if started >= self.refused_at:
                self.strikes = 0


def share_requests(searches: Gate, counts: Gate):
    """Send everything for YouTube Music through these gates.

    View counts have their own, so that a refusal of those does not hold up the
    searches, which can work without them.
    """
    from ytmusicapi import YTMusic

    send = YTMusic._send_request

    def send_in_turn(self, endpoint, *args, **kwargs):
        # View counts only refine a choice, so they never wait for a refusal to end.
        optional = endpoint == "player"
        gate = counts if optional else searches
        error = None
        for _ in SEARCH_RESTS:
            if gate.rest():
                if optional or gate.gave_up():
                    break
                time.sleep(gate.rest())
            try:
                with gate.turn() as started:
                    try:
                        answer = send(self, endpoint, *args, **kwargs)
                    except Exception as exc:
                        # A refusal can also be a web page instead of an answer.
                        if not isinstance(exc, ValueError) and not REFUSAL.search(str(exc)):
                            raise
                        gate.refused(started)
                        error = exc
                        continue
                    gate.worked(started)
                    return answer
            except Refused:
                continue
        raise Refused("YouTube Music is refusing requests") from error

    YTMusic._send_request = send_in_turn


def best_result(results: dict, exact_views):
    """spotDL's choice: the match score, plus up to 15 for views."""
    from spotdl.utils.matching import get_best_matches

    best = get_best_matches(results, 8)
    top, score = best[0]
    if len(best) == 1 or score >= PERFECT or (score > 80 and top.isrc_search):
        return top, score
    views = exact_views([result for result, _ in best])
    if views is None or min(views) == max(views):
        return top, score
    low, high = min(views), max(views)
    weighted = [
        (result, min(points + (count - low) / (high - low) * 15, 100))
        for (result, points), count in zip(best, views)
    ]
    return max(weighted, key=lambda pair: pair[1])


def speed_up_search():
    """Patch spotDL's providers. Call once, before the first search."""
    from spotdl.providers.audio import YouTube, YouTubeMusic
    from spotdl.providers.audio.base import AudioProvider
    from spotdl.utils.formatter import create_song_title
    from spotdl.utils.matching import order_results

    seen = {}  # video id -> views
    exact = {}  # the same for official songs, see exact_views
    create = YouTubeMusic._create_client
    get_results = YouTubeMusic.get_results
    search_music = YouTubeMusic.search
    make_youtube = YouTube.__init__
    slots = threading.BoundedSemaphore(SEARCHES_AT_ONCE)
    share_requests(Gate(slots, SEARCH_RESTS), Gate(slots, SEARCH_RESTS))
    # One for all songs, so that many songs do not mean many more requests.
    counting = ThreadPoolExecutor(SEARCHES_AT_ONCE)

    def create_client():
        client = create()
        search = client.search

        def remember_views(*args, **kwargs):
            found = search(*args, **kwargs)
            for item in found:
                if item and item.get("videoId"):
                    seen[item["videoId"]] = view_count(item.get("views"))
            return found

        client.search = remember_views
        return client

    def results_with_views(self, *args, **kwargs):
        return [
            dataclasses.replace(result, views=seen.get(result.result_id, 0))
            for result in get_results(self, *args, **kwargs)
        ]

    def search_quickly(self, song, only_verified=False):
        """spotDL's own search, but with the first page of songs alone if that has
        a perfect match, and else with songs and videos fetched side by side."""
        term = create_song_title(song.name, song.artists).lower()
        coming = {}
        same_isrc = []

        def results(text, **options):
            if text != term:  # the ISRC, which spotDL asks for first
                found = self.get_results(text, **options)
                same_isrc.extend(found)
                return found
            # spotDL prefers a result with the right ISRC to any other, and that
            # may be on a later page.
            if options["filter"] == "songs" and not same_isrc:
                page = self.get_results(term, **{**options, "limit": 20})
                scores = order_results(page, song)
                top = max(scores, key=scores.get, default=None)
                if top and scores[top] >= PERFECT and top.verified:
                    return page
            if not coming:
                pool = ThreadPoolExecutor(2)
                for each in self.GET_RESULTS_OPTS:
                    coming[each["filter"]] = pool.submit(self.get_results, term, **each)
                pool.shutdown(wait=False)
            return coming[options["filter"]].result()

        ahead = copy.copy(self)
        ahead.get_results = results
        return search_music(ahead, song, only_verified)

    def make_flat(self, *args, **kwargs):
        make_youtube(self, *args, **kwargs)
        # Titles, lengths and views only, not every video in full.
        self.audio_handler.params["extract_flat"] = "in_playlist"

    def exact_views(self, results):
        """For an official song the search shows the total of all its versions, so
        they would all look alike and lose to some copy of the song. None if a
        count is missing: comparing the two kinds would favour the wrong one."""

        def ask(result):
            if not result.verified or not hasattr(self, "client"):
                return result.views or 0
            if result.result_id not in exact:
                details = self.client.get_song(result.result_id)["videoDetails"]
                exact[result.result_id] = int(details.get("viewCount") or 0)
            return exact[result.result_id]

        try:
            return list(counting.map(ask, results))
        except Exception as exc:
            print(f"Chose without view counts: {exc}", file=sys.stderr)
            return None

    YouTube.__init__ = make_flat
    YouTubeMusic.search = search_quickly
    YouTubeMusic._create_client = staticmethod(create_client)
    YouTubeMusic.get_results = results_with_views
    AudioProvider.get_best_result = lambda self, results: best_result(
        results, functools.partial(exact_views, self)
    )


class Log:
    """yt-dlp's logger. Like spotDL's, it turns errors into exceptions.

    Except this one: a video's last fragment is often empty. yt-dlp reports that
    as an error and rightly goes on. But it also goes on if a fragment could not
    be downloaded, which would cut the song short or leave a gap. So that is only
    fine for the last one, and if YouTube's complete answer was empty. An empty
    answer to a second request, for all or the rest of it, proves nothing.
    """

    EMPTY = "Did not get any data blocks"

    def __init__(self, strict):
        self.strict = strict
        self.reset()

    def reset(self):
        """Before each download."""
        self.fragments = None  # how many there are
        self.asked = set()  # links
        self.answer = None  # the headers of the latest one, if it was a first one
        self.empty = False  # was it complete, with nothing in it?

    def watch(self, session):
        """Take note of the answers a yt-dlp session gets."""
        urlopen = session.urlopen

        def open_and_note(request):
            self.answer, self.empty = None, False
            url = getattr(request, "url", request)
            # A range also asks for the rest of what an earlier attempt left.
            first = url not in self.asked and "Range" not in getattr(request, "headers", {})
            self.asked.add(url)
            response = urlopen(request)
            if first:
                self.answer = response.headers
            return response

        session.urlopen = open_and_note

    def _ended_properly(self) -> bool:
        """Without a length or chunks, a lost connection looks like the end."""
        if self.answer is None:
            return False
        length = self.answer.get("Content-Length")
        if length is not None:
            return length.strip() == "0"
        return "chunked" in (self.answer.get("Transfer-Encoding") or "").lower()

    def debug(self, message):
        if total := re.search(r"Total fragments: (\d+)", message):
            self.fragments = total[1]
        elif skipped := re.search(r"Skipping fragment (\d+)", message):
            if not self.empty or skipped[1] != self.fragments:
                self.strict.error("A part of the song is missing")
            self.empty = False

    def warning(self, message):
        pass

    def error(self, message):
        if self.EMPTY in message and self.fragments and self._ended_properly():
            self.empty = True  # and debug() is told which fragment it was
        elif message.strip():
            self.strict.error(message)


def warm_up(downloader):
    """Do the once-per-run waits of the first song while its lookup is running."""
    from yt_dlp.postprocessor.ffmpeg import FFmpegPostProcessor
    from yt_dlp.utils._jsruntime import DenoJsRuntime

    # Every yt-dlp session asks deno for its version. The answer does not change.
    ask = DenoJsRuntime._info
    answers = {}
    lock = threading.Lock()

    def info(self):
        with lock:
            if self._path not in answers:
                answers[self._path] = ask(self)
            return answers[self._path]

    DenoJsRuntime._info = info
    keep_player()

    def connect():
        for provider in downloader.audio_providers:
            client = getattr(provider, "client", None)
            if client is not None:
                client.base_headers  # fetches the visitor id

    def start(step):
        def run():
            try:
                step()
            except Exception as exc:  # it is done again when needed
                print(f"Could not prepare {step}: {exc}", file=sys.stderr)

        threading.Thread(target=run, daemon=True).start()

    start(connect)
    start(lambda: DenoJsRuntime().info)
    start(FFmpegPostProcessor.get_versions)


def keep_player(limit: int = 3):
    """Let yt-dlp reuse the player script it prepared, 5 MB for each version.

    It leaves this off only because it never deletes old ones, so do that here.
    """
    from yt_dlp.cache import Cache
    from yt_dlp.extractor.youtube.jsc._builtin.ejs import EJSBaseJCP

    EJSBaseJCP._ENABLE_PREPROCESSED_PLAYER_CACHE = True
    store = Cache.store

    def store_and_tidy(self, section, key, *args, **kwargs):
        store(self, section, key, *args, **kwargs)
        if section == EJSBaseJCP._CACHE_SECTION and str(key).startswith("player:"):
            try:
                folder = Path(self._get_cache_fn(section, key, "json")).parent
                files = sorted(folder.glob("player*.json"), key=lambda f: f.stat().st_mtime)
                for old in files[:-limit]:
                    old.unlink()
            except OSError as exc:
                print(f"Could not tidy the player cache: {exc}", file=sys.stderr)

    Cache.store = store_and_tidy


class Handlers:
    """yt-dlp sessions for downloading, one per song at a time, kept for the next."""

    def __init__(self, provider_class, fmt: str, state_file: Path):
        self.provider_class = provider_class
        self.state_file = state_file
        self.idle = []
        kind = {"m4a": "[ext=m4a]", "opus": "[ext=webm]"}.get(fmt, "")
        # Sound on its own, as a plain file.
        self.sound = f"bestaudio{kind}[protocol=https]/bestaudio[protocol=https]"
        # Else the smallest video among those with the best sound (AAC-LC, which
        # is the same in all of them), and only then the best video.
        self.any = (
            f"bestaudio{kind}/bestaudio/worst[acodec=mp4a.40.2][protocol^=m3u8]/best"
        )
        self.fmt = fmt
        # Songs use their sessions in their own task, so each task sees its own.
        self.mine = contextvars.ContextVar("handler", default=None)
        self.gate = Gate(threading.BoundedSemaphore(AT_ONCE), DOWNLOAD_RESTS)
        self.refused = {}  # client -> when it was refused in this run
        self.tried = set()  # links
        self.codecs = {}  # video id -> codec of the sound that was downloaded
        self.first = "embedded" if self._refused_lately() else "visionos"

    def _refused_lately(self) -> bool:
        try:
            refused = json.loads(self.state_file.read_text(encoding="utf-8"))["refused"]
            return 0 <= time.time() - refused < REFUSED_FOR
        except (OSError, ValueError, KeyError, TypeError):
            return False

    def _remember(self, client: str, refused: bool):
        """Start with what works. Being refused is remembered for later runs too."""
        self.first = client
        if client == "embedded" and refused:
            try:
                self.state_file.parent.mkdir(parents=True, exist_ok=True)
                self.state_file.write_text(json.dumps({"refused": time.time()}), encoding="utf-8")
            except OSError as exc:
                print(f"Could not save the YouTube state: {exc}", file=sys.stderr)

    def take(self, **settings):
        """Stands in for spotDL's AudioProvider(...)."""
        try:
            provider = self.idle.pop()
        except IndexError:
            provider = self.provider_class(**settings)
            params = provider.audio_handler.params
            params["logger"] = Log(params["logger"])
            params["logger"].watch(provider.audio_handler)
            provider.get_download_metadata = functools.partial(self._download, provider)
            if self.fmt != "m4a":  # that one may be kept as downloaded
                # Three ffmpeg runs that tidy a file which is converted anyway.
                params["fixup"] = "never"
        provider.audio_handler._progress_hooks.clear()
        self.mine.set(provider)
        return provider

    def give_back(self):
        """The current song is done with its session, if it took one."""
        provider = self.mine.get()
        if provider is not None:
            self.mine.set(None)
            self.idle.append(provider)

    def _use(self, provider, client: str | None):
        handler = provider.audio_handler
        handler.params["logger"].reset()
        handler.params["extractor_args"] = {"youtube": CLIENTS[client]} if client else {}
        spec = self.sound if client in ("visionos", "default") else self.any
        handler.format_selector = handler.build_format_selector(spec)

    def _order(self) -> list[str]:
        """The clients to try, without those that were refused lately."""
        names = ["embedded", *CLIENTS] if self.first == "embedded" else [self.first, *CLIENTS]
        now = time.monotonic()
        return [
            name
            for name in dict.fromkeys(names)
            if name not in self.refused or now - self.refused[name] >= REFUSED_FOR
        ]

    def _download(self, provider, url: str, download: bool = False) -> dict:
        from spotdl.providers.audio.base import AudioProviderError

        try:
            with self.gate.turn() as started:
                return self._try_clients(provider, url, download, started)
        except Refused:
            raise AudioProviderError(f"YT-DLP download error - {url}") from Refused(NOT_ASKED)

    def _try_clients(self, provider, url: str, download: bool, started: float) -> dict:
        from spotdl.providers.audio.base import AudioProviderError

        if "youtu" not in url:
            self._use(provider, None)
            return type(provider).get_download_metadata(provider, url, download)

        waiting = self._order()
        if url in self.tried:  # the others already failed for this song
            waiting = waiting[:1]
        self.tried.add(url)
        error = None
        blocked = False
        asked = set()
        while waiting:
            client = waiting.pop(0)
            asked.add(client)
            self._use(provider, client)
            try:
                data = type(provider).get_download_metadata(provider, url, download)
            except AudioProviderError as exc:
                if disk.is_full(exc):  # another client would not find more room
                    raise
                error = exc
                reason = str(exc.__cause__ or exc)
                print(f"YouTube client {client} failed: {reason[:300]}", file=sys.stderr)
                if REFUSAL.search(reason):
                    if client == "embedded":
                        blocked = True
                    else:
                        # The others would get the same answer, except this one.
                        self.refused[client] = time.monotonic()
                        self._remember("embedded", refused=True)
                        if "embedded" not in asked:
                            waiting = ["embedded", *(n for n in waiting if n != "embedded")]
                continue
            if client != self.first:
                self._remember(client, refused=False)
            self.gate.worked(started)
            self.codecs[data["id"]] = data.get("acodec") or ""
            return data
        if blocked:
            self.gate.refused(started)
        raise error

    def keep_sound(self, convert):
        """Wraps spotDL's converter for the "auto" bitrate: sound that is already in
        the wanted format is copied. spotDL converts it again, which is slower and
        loses quality."""
        kind = {"m4a": (".m4a", "mp4a"), "opus": (".webm", "opus")}.get(self.fmt)

        async def converter(input_file, output_file, **options):
            if kind and self.codecs.get(input_file.stem, "").startswith(kind[1]):
                # spotDL's converter copies only files with this ending.
                source = input_file.with_suffix(kind[0])
                os.replace(input_file, source)
                done = await convert(source, output_file, **{**options, "bitrate": None})
                if done[0]:
                    source.unlink()
                    return done
                os.replace(source, input_file)
            return await convert(input_file, output_file, **options)

        return converter
