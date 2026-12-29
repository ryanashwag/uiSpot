"""Tells a full disk from every other failure, so that nothing more is tried on it."""

import errno
import re

# ERROR_HANDLE_DISK_FULL and ERROR_DISK_FULL.
WINDOWS = (39, 112)
_WHY = r"(?:No space left on device|There is not enough space on the disk)"
# ffmpeg and yt-dlp can pass on only words. Their whole phrasing is asked for, as
# a title or a path could hold the last part alone.
SAID = re.compile(
    # yt-dlp: the reason comes right after the error number, before any path.
    rf"unable to (?:write|open|rename|create)[\w ]*(?:: (?:\[[^\]\n]*\] )?| \[[^\]\n]*\] ){_WHY}"
    rf"|^[ \t]*(?:\[[^\]\n]*\][ \t]*)*(?:Error\b|av_interleaved_write_frame)[^\n]*: {_WHY}\.?[ \t\r]*$",  # ffmpeg
    re.MULTILINE,
)


def said_full(text) -> bool:
    """True if ffmpeg's or yt-dlp's words say that the disk is full."""
    return bool(SAID.search(str(text or "")))


def is_full(exc: BaseException | None) -> bool:
    """True if this error, or one behind it, is a full disk."""
    seen = set()
    waiting = [exc]
    while waiting:
        error = waiting.pop()
        if not isinstance(error, BaseException) or id(error) in seen:
            continue
        seen.add(id(error))
        if isinstance(error, OSError) and (
            error.errno == errno.ENOSPC or getattr(error, "winerror", None) in WINDOWS
        ):
            return True
        try:
            if said_full(error):
                return True
        except Exception:  # an error that cannot be put in words
            pass
        # mutagen wraps the OSError as an argument, yt-dlp keeps it in exc_info.
        waiting += [error.__cause__, error.__context__, *error.args]
        info = getattr(error, "exc_info", None)
        if isinstance(info, tuple) and len(info) == 3:
            waiting.append(info[1])
    return False
