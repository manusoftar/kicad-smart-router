"""Which build of the plugin this is, so a tester can tell they run the one they just installed.

The interface (Python) and the engine (Rust) have their own build numbers, each raised only when
its own code changes. ``_build.py`` is written by the packaging script; a source checkout has none
and reads "dev"."""

from __future__ import annotations

try:
    from ._build import BUILT, COMMIT, ENGINE_BUILD, UI_BUILD, VERSION
except ImportError:  # running from the source tree
    VERSION, UI_BUILD, ENGINE_BUILD, BUILT, COMMIT = "0.1.0", "dev", "dev", "", ""


def engine_build(engine_version: str) -> str:
    """The build number inside the engine's version string ("0.1.0 build 7" -> "7")."""
    return engine_version.rsplit(" build ", 1)[-1] if " build " in engine_version else "?"


def line(engine_version: str) -> str:
    """One line for the window and for reports: both builds, and a warning if they do not match
    what this package was assembled with."""
    found = engine_build(engine_version)
    text = f"Interface build {UI_BUILD} | Engine build {found} | v{VERSION}"
    extra = ", ".join(x for x in (BUILT, COMMIT) if x)
    if extra:
        text += f" ({extra})"
    if found != ENGINE_BUILD:
        text += f"  [WRONG ENGINE: expected build {ENGINE_BUILD}]"
    return text


def without_engine() -> str:
    return f"Interface build {UI_BUILD} | Engine build unknown | v{VERSION}"
