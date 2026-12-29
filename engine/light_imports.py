"""Leaves out parts of spotDL that the engine never uses but would load each time.

Importing spotDL also starts up its own command line, its web server (FastAPI)
and drivers for database servers: a third of the engine's start-up time.
Import this before anything from spotDL.
"""

import sys
from types import ModuleType


def _leave_out(name: str, **contents):
    module = ModuleType(name)
    module.__dict__.update(contents)
    sys.modules.setdefault(name, module)


_leave_out("spotdl.console", console_entry_point=None)
_leave_out("pymongo")  # for keeping Spotify logins on a server
_leave_out("redis", RedisError=type("RedisError", (Exception,), {}))
