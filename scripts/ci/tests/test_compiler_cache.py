#!/usr/bin/env python3
"""Bound the stored compiler seed without traversing or caching build targets."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("compiler_cache", Path(__file__).parents[1] / "compiler_cache.py")
cache = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(cache)


class CompilerCacheBudget(unittest.TestCase):
    def test_seed_size_boundary(self):
        """Catch empty seeds, an oversized single object and oversized sums."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.assertFalse(cache.fits(root / "missing"))
            self.assertFalse(cache.fits(root))
            obj = root / "object"
            # Sparse files make the byte boundary observable without I/O load.
            with obj.open("wb") as stream:
                stream.truncate(536_870_912)
            self.assertTrue(cache.fits(root))
            (root / "another-object").write_bytes(b"x")
            self.assertFalse(cache.fits(root))
            (root / "another-object").unlink()
            with obj.open("wb") as stream:
                stream.truncate(536_870_913)
            self.assertFalse(cache.fits(root))


if __name__ == "__main__":
    unittest.main()
