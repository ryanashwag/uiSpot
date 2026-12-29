"""Checks of match.py, without a network. Run: python engine\\tests\\test_match.py"""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from match import best, find  # noqa: E402


def track(id, name, artists, album, seconds):
    return {
        "id": id,
        "name": name,
        "artists": [{"name": artist} for artist in artists],
        "album": {"name": album},
        "duration_ms": seconds * 1000,
    }


SONG = track("right", "One More Hour", ["Tame Impala"], "The Slow Rush", 432)


class Match(unittest.TestCase):
    def pick(self, tracks, title="One More Hour", artist="Tame Impala", seconds=432):
        found = best(tracks, title, artist, "The Slow Rush", seconds)
        return found and found["id"]

    def test_only_the_same_song(self):
        self.assertEqual(self.pick([SONG]), "right")
        self.assertEqual(self.pick([SONG], title="one more hour "), "right")
        self.assertIsNone(self.pick([SONG], title="One More Hour (Live)"))
        self.assertIsNone(self.pick([SONG], artist="Someone Else"))
        self.assertIsNone(self.pick([SONG], seconds=400))
        self.assertIsNone(self.pick([]))

    def test_the_same_album_comes_first(self):
        single = track("single", "One More Hour", ["Tame Impala"], "One More Hour", 432)
        self.assertEqual(self.pick([single, SONG]), "right")
        self.assertEqual(self.pick([single]), "single")

    def test_any_or_all_of_the_artists(self):
        duet = track("duet", "Song", ["A", "B"], "", 100)
        for artist in ("A", "B", "A, B"):
            self.assertEqual(self.pick([duet], "Song", artist, 100), "duet")

    def test_missing_details(self):
        self.assertIsNone(self.pick([{"id": "x", "name": None}]))

    def test_searches_again_with_the_album(self):
        asked = []

        def search(term):
            asked.append(term)
            return [SONG] if "Slow Rush" in term else []

        self.assertEqual(find(search, "One More Hour", "Tame Impala", "The Slow Rush", 432), SONG)
        self.assertEqual(len(asked), 2)


if __name__ == "__main__":
    unittest.main()
