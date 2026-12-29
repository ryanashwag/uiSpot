"""Follows a spotify.link ourselves, before anything is looked up.

spotDL follows it too, but reads whatever it lands on as best it can, down to
searching for it as text, which finds an unrelated song.
"""

import re
from urllib.parse import urljoin

SHORT = "https://spotify.link/"
PAGE = re.compile(
    r"https://open\.spotify\.com/(?:intl-[\w-]+/)?(track|album|playlist|artist)/([A-Za-z0-9]+)/?(?:[?#].*)?"
)
# Spotify's own takes one or two steps.
STEPS = 5
TIMEOUT = 10
BAD = "That short link does not lead to a song, album, playlist or artist on Spotify."


class BadLink(Exception):
    pass


def resolve(url: str) -> str:
    """The plain Spotify link behind a short one. Raises BadLink if there is none,
    and what requests raises if it cannot be asked."""
    if not url.startswith(SHORT):
        return url
    import requests

    for _ in range(STEPS):
        response = requests.head(url, allow_redirects=False, timeout=TIMEOUT)
        where = response.headers.get("Location")
        if not (300 <= response.status_code < 400 and where):
            break
        url = urljoin(url, where)
        if page := PAGE.fullmatch(url):
            return f"https://open.spotify.com/{page[1]}/{page[2]}"
        if not url.startswith("https://"):
            break
    raise BadLink(BAD)
