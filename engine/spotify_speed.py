"""Makes Spotify lookups through spotapi much faster.

spotapi builds a new client for every call (a single song takes three), and each
one signs in again and downloads every script of the Spotify web player, one at a
time, to find the hash that names the query. Here the sign-in is shared and kept
for the next run, and the hashes are known from the start.
"""

import copy
import json
import os
import re
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

API = "https://api-partner.spotify.com/pathfinder/v1/query"
# The full lists of an artist's releases are asked for here.
API_2 = "https://api-partner.spotify.com/pathfinder/v2/query"
CHUNKS = "https://open.spotifycdn.com/cdn/build/web-player/"
# What Spotify's web player used in December 2026, so a first run need not
# download all its scripts. Refused hashes are replaced at once.
KNOWN = {
    "searchDesktop": "dd4baf2c2759133c5422531bda654eadd8363589991778e0496abb8b9d9a40bc",
    "getTrack": "e7b1bf4e95cb3d733d48b442f93006e9712fd504e8b88d7a82e6e3bac9306a6b",
    "getAlbum": "0b6ce3511e1b02e4a40fa95440f992acbe85080eb308af9194322d708fc1914f",
    "queryArtistOverview": "eafb1620d783ece118e72fbfede2b0064483e029d3c1aafafa1c2de0e25a89e7",
    "fetchPlaylist": "5c94045b048151be305a86df3e5c339309cbe07082e2f7975dbf14b055b06e6b",
    "queryArtistDiscographyAlbums": "5e07d323febb57b4a56a42abbf781490e58764aa45feb6e3dc0591564fc56599",
    "queryArtistDiscographySingles": "5e07d323febb57b4a56a42abbf781490e58764aa45feb6e3dc0591564fc56599",
    "queryArtistDiscographyCompilations": "5e07d323febb57b4a56a42abbf781490e58764aa45feb6e3dc0591564fc56599",
}
HASH = re.compile(r'"(\w+)","(?:query|mutation)","([0-9a-f]{64})"')
HASHES = "spotify-hashes.json"
SESSION_FILE = "spotify-session.json"
SESSION = (
    "js_pack",
    "client_version",
    "device_id",
    "client_id",
    "access_token",
    "access_token_expires_at_ms",
    "client_token",
)


def data_file(name: str) -> Path:
    base = os.environ.get("LOCALAPPDATA") or tempfile.gettempdir()
    return Path(base) / "uiSpot" / name


def read_json(name: str) -> dict:
    """Empty if the file is missing or damaged."""
    try:
        data = json.loads(data_file(name).read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError):
        return {}


def write_json(name: str, data: dict):
    path = data_file(name)
    part = path.with_name(f"{path.name}.{os.getpid()}.part")
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        part.write_text(json.dumps(data), encoding="utf-8")
        os.replace(part, path)
    except (OSError, TypeError) as exc:  # the next run will just fetch it again
        print(f"Could not save {name}: {exc}", file=sys.stderr)


def speed_up_lookups():
    """Patch spotapi in this process. Call once, before the first lookup."""
    import requests
    from spotapi import client as client_module
    from spotapi.client import BaseClient, _Undefined
    from spotapi.http.request import TLSClient
    from spotapi.utils.strings import combine_chunks, extract_mappings

    lock = threading.RLock()
    hashes = {**KNOWN, **(read_json(HASHES).get("hashes") or {})}
    refetched = set()  # queries already refetched after a refusal

    # The anonymous sign-in, shared by every client and run until it expires.
    session = read_json(SESSION_FILE)
    expires = session.get("access_token_expires_at_ms")
    if set(session) != set(SESSION) or not (
        isinstance(expires, float) and expires > (time.time() + 60) * 1000
    ):
        session = {}

    original_auth = BaseClient._auth_rule
    original_auth_failure = BaseClient._handle_auth_failure

    def share(client):
        """Pass a client's sign-in on to the others."""
        now = {name: getattr(client, name) for name in SESSION}
        if now != session:
            session.update(now)
            write_json(SESSION_FILE, session)

    def auth_rule(self, kwargs):
        with lock:
            if self.client_token is _Undefined:
                for name, value in session.items():
                    setattr(self, name, value)
            kwargs = original_auth(self, kwargs)
            share(self)
        return kwargs

    def handle_auth_failure(self, response):
        with lock:
            session.clear()
        return original_auth_failure(self, response)

    def fetch_hashes(wanted: str):
        """Read hashes from the web player until the wanted one turns up."""
        base = BaseClient(TLSClient("chrome120", "", auto_retries=3))
        base.get_session()
        main = base.client.get(str(base.js_pack))
        if main.fail:
            raise ValueError("Could not get Spotify's web player")
        found = dict(HASH.findall(main.response))

        # Most queries are in the main script; search is in one of the others.
        if wanted not in found:
            names, marks = extract_mappings(main.response)
            with requests.Session() as http:
                http.mount("https://", requests.adapters.HTTPAdapter(pool_maxsize=16))

                def read(chunk):
                    try:
                        response = http.get(CHUNKS + chunk, timeout=15)
                        response.raise_for_status()
                        return HASH.findall(response.text)
                    except requests.RequestException as exc:
                        print(f"Skipped {chunk}: {exc}", file=sys.stderr)
                        return []

                with ThreadPoolExecutor(16) as pool:
                    for pairs in pool.map(read, combine_chunks(marks, names)):
                        found.update(pairs)

        hashes.update(found)
        write_json(HASHES, {"hashes": hashes})

    def part_hash(self, name: str) -> str:
        with lock:
            if name not in hashes:
                fetch_hashes(name)
            if name not in hashes:
                raise ValueError(f"Could not get the Spotify hash for {name}")
            return hashes[name]

    # spotapi first asks a site that no longer has the sign-in secret, and then
    # uses the one it came with. Turn that round.
    find_secret = client_module.get_latest_totp_secret
    get_auth = BaseClient._get_auth_vars

    def get_auth_vars(self):
        client_module.get_latest_totp_secret = lambda: client_module._FALLBACK_SECRET
        try:
            return get_auth(self)
        except Exception as exc:
            print(f"Spotify sign-in failed, looking for a newer secret: {exc}", file=sys.stderr)
            client_module.get_latest_totp_secret = find_secret
            return get_auth(self)

    original_post = TLSClient.post

    def post(self, url, **kwargs):
        response = original_post(self, url, **kwargs)
        # A hash Spotify no longer knows gets an empty 401.
        if url not in (API, API_2) or not (
            response.fail or "PersistedQueryNotFound" in str(response.response)
        ):
            return response

        # The query is in the address, or in the body as JSON.
        if url == API:
            params = dict(kwargs["params"])
            operation = params["operationName"]
            extensions = json.loads(params["extensions"])
        else:
            params = copy.deepcopy(kwargs["json"])
            operation = params["operationName"]
            extensions = params["extensions"]
        used = extensions["persistedQuery"]["sha256Hash"]
        with lock:
            if hashes.get(operation) == used:
                if operation in refetched:
                    return response
                refetched.add(operation)
                del hashes[operation]
            try:
                fresh = part_hash(None, operation)
            except Exception as exc:  # it may have been refused for another reason
                print(f"Could not renew the Spotify hashes: {exc}", file=sys.stderr)
                hashes[operation] = used
                return response
        if fresh == used:
            return response
        extensions["persistedQuery"]["sha256Hash"] = fresh
        if url == API:
            params["extensions"] = json.dumps(extensions)
            return original_post(self, url, **{**kwargs, "params": params})
        return original_post(self, url, **{**kwargs, "json": params})

    BaseClient._get_auth_vars = get_auth_vars
    BaseClient._auth_rule = auth_rule
    BaseClient._handle_auth_failure = handle_auth_failure
    BaseClient.part_hash = part_hash
    TLSClient.post = post


class Prefetch:
    """Starts a typed search or a song link's lookup before spotDL has loaded."""

    TRACK = re.compile(r"https?://open\.spotify\.com/(?:intl-\w+/)?track/(\w+)")

    def __init__(self, queries):
        self.found = {}  # ("search", text) or ("track", id) -> future
        # Several songs are looked up side by side anyway.
        if len(queries) != 1:
            return
        query = queries[0].rpartition("|")[2]
        if track := self.TRACK.match(query):
            wanted = "track", track[1]
        elif "://" not in query and ":" not in query:
            wanted = "search", query
        else:
            return
        self.found[wanted] = ThreadPoolExecutor(1).submit(self._ask, *wanted)

    @staticmethod
    def _ask(kind, value):
        from SpotipyFree import Spotify

        return getattr(Spotify(), kind)(value)

    def take(self, kind, value):
        """The answer, or None if it was not asked for or failed."""
        future = self.found.pop((kind, value), None)
        if future is None:
            return None
        try:
            return future.result()
        except Exception as exc:
            print(f"Early lookup failed: {exc}", file=sys.stderr)
            return None


def share_lookups(client, prefetch: Prefetch):
    """Skip and share requests for one song. `client` is spotDL's Spotify client."""
    from spotdl.types.song import Song

    album, artist, search, track = client.album, client.artist, client.search, client.track
    from_url = Song.from_url.__func__
    albums = {}  # id -> its one request; the songs of an album all ask for it
    lock = threading.Lock()
    pool = ThreadPoolExecutor(4)
    working = threading.local()

    def request_album(album_id):
        with lock:
            found = albums.get(album_id)
            if found is None or (found.done() and found.exception()):
                found = albums[album_id] = pool.submit(album, album_id)
            return found

    def shared_album(album_id, *args, **kwargs):
        return request_album(client.urlToId(album_id)).result()

    def early_track(address, *args, **kwargs):
        track_id = client.urlToId(address)
        return prefetch.take("track", track_id) or track(track_id, *args, **kwargs)

    def shared_search(query, *args, **kwargs):
        results = prefetch.take("search", query) or search(query, *args, **kwargs)
        # spotDL takes the first song and then asks for its album.
        items = results["tracks"]["items"]
        album_id = items and items[0]["album"] and items[0]["album"].get("id")
        if album_id:
            request_album(album_id)
        return results

    def shared_artist(*args, **kwargs):
        # A song needs its artist only for the genres, which this client never has.
        if getattr(working, "on_song", False):
            return {"genres": []}
        return artist(*args, **kwargs)

    def song_from_url(cls, url):
        working.on_song = True
        try:
            return from_url(cls, url)
        finally:
            working.on_song = False

    client.album = shared_album
    client.search = shared_search
    client.track = early_track
    client.artist = shared_artist
    Song.from_url = classmethod(song_from_url)
