"""Tiered vector index in Rust: a flat index, an IVF index, and the tiered index (tail, graph segments, seal, merge, checkpoint).

The directories and files are those of the Java build of tiervec: a directory that one writes, the other opens.
"""

from tiervec._tiervec import (
    ClosedError,
    CorruptError,
    FlatIndex,
    IvfIndex,
    LockedError,
    TieredIndex,
    TiervecError,
    __version__,
)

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
