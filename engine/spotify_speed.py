"""Makes Spotify lookups through spotapi much faster.

spotapi builds a new client for every call (a single song takes three), and each
one signs in again and downloads every script of the Spotify web player, one at a
time, to find the hash that names the query. Here the sign-in is shared and the
hashes are remembered on disk.
"""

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
CHUNKS = "https://open.spotifycdn.com/cdn/build/web-player/"
# Refused hashes are replaced at once; this only stops the file living forever.
MAX_AGE = 7 * 24 * 3600
HASH = re.compile(r'"(\w+)","(?:query|mutation)","([0-9a-f]{64})"')
SESSION = (
    "js_pack",
    "client_version",
    "device_id",
    "client_id",
    "access_token",
    "access_token_expires_at_ms",
    "client_token",
)


def cache_file() -> Path:
    base = os.environ.get("LOCALAPPDATA") or tempfile.gettempdir()
    return Path(base) / "uiSpot" / "spotify-hashes.json"


def speed_up_lookups():
    """Patch spotapi in this process. Call once, before the first lookup."""
    import requests
    from spotapi.client import BaseClient, _Undefined
    from spotapi.http.request import TLSClient
    from spotapi.utils.strings import combine_chunks, extract_mappings

    lock = threading.RLock()
    session = {}  # the anonymous sign-in, shared by every client
    saved = {"fetched": 0, "hashes": {}}
    refetched = set()  # queries already refetched after a refusal

    try:
        data = json.loads(cache_file().read_text(encoding="utf-8"))
        if 0 <= time.time() - data["fetched"] < MAX_AGE:
            saved = {"fetched": data["fetched"], "hashes": dict(data["hashes"])}
    except (OSError, ValueError, KeyError, TypeError):
        pass  # missing or damaged: fetch again

    def save():
        path = cache_file()
        part = path.with_name(f"{path.name}.{os.getpid()}.part")
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            part.write_text(json.dumps(saved), encoding="utf-8")
            os.replace(part, path)
        except OSError as exc:  # the next run will just fetch them again
            print(f"Could not save Spotify hashes: {exc}", file=sys.stderr)

    original_auth = BaseClient._auth_rule
    original_auth_failure = BaseClient._handle_auth_failure

    def auth_rule(self, kwargs):
        with lock:
            if self.client_token is _Undefined:
                for name, value in session.items():
                    setattr(self, name, value)
            kwargs = original_auth(self, kwargs)
            session.update({name: getattr(self, name) for name in SESSION})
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
            names, hashes = extract_mappings(main.response)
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
                    for pairs in pool.map(read, combine_chunks(hashes, names)):
                        found.update(pairs)

        saved["hashes"].update(found)
        saved["fetched"] = time.time()
        save()

    def part_hash(self, name: str) -> str:
        with lock:
            if name not in saved["hashes"]:
                fetch_hashes(name)
            if name not in saved["hashes"]:
                raise ValueError(f"Could not get the Spotify hash for {name}")
            return saved["hashes"][name]

    original_post = TLSClient.post

    def post(self, url, **kwargs):
        response = original_post(self, url, **kwargs)
        # A hash Spotify no longer knows gets an empty 401.
        if url != API or not (
            response.fail or "PersistedQueryNotFound" in str(response.response)
        ):
            return response

        params = dict(kwargs["params"])
        operation = params["operationName"]
        extensions = json.loads(params["extensions"])
        used = extensions["persistedQuery"]["sha256Hash"]
        with lock:
            if saved["hashes"].get(operation) == used:
                if operation in refetched:
                    return response
                refetched.add(operation)
                saved["hashes"].clear()
            fresh = part_hash(None, operation)
        if fresh == used:
            return response
        extensions["persistedQuery"]["sha256Hash"] = fresh
        params["extensions"] = json.dumps(extensions)
        return original_post(self, url, **{**kwargs, "params": params})

    BaseClient._auth_rule = auth_rule
    BaseClient._handle_auth_failure = handle_auth_failure
    BaseClient.part_hash = part_hash
    TLSClient.post = post
