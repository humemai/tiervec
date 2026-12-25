"""Tiered vector index in Rust: a flat index, an IVF index, and the tiered index (tail, graph segments, seal, merge, checkpoint).

The directory format is that of the removed Java build of tiervec (branch `java-final`), and a directory that it wrote opens here.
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
