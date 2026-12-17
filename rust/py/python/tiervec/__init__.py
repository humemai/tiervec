"""Tiered vector index in Rust: a flat index, an IVF index, and the tiered index (tail, graph segments, seal, merge, checkpoint).

The directories and files are those of the Java build of tiervec: a directory that one writes, the other opens.
"""

from importlib.metadata import version

from tiervec._tiervec import (
    ClosedError,
    CorruptError,
    FlatIndex,
    IvfIndex,
    LockedError,
    TieredIndex,
    TiervecError,
)

# the one source of the version is the wheel metadata (pyproject.toml)
__version__ = version("tiervec")

__all__ = [
    "ClosedError",
    "CorruptError",
    "FlatIndex",
    "IvfIndex",
    "LockedError",
    "TieredIndex",
    "TiervecError",
    "__version__",
]
