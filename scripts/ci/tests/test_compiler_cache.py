#!/usr/bin/env python3
"""Bound the stored compiler seed without traversing or caching build targets."""
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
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
            self.assertFalse(cache.fits(root / "missing", "package"))
            self.assertFalse(cache.fits(root, "package"))
            obj = root / "object"
            # Sparse files make the byte boundary observable without I/O load.
            with obj.open("wb") as stream:
                stream.truncate(536_870_912)
            self.assertTrue(cache.fits(root, "package"))
            (root / "another-object").write_bytes(b"x")
            self.assertFalse(cache.fits(root, "package"))
            (root / "another-object").unlink()
            with obj.open("wb") as stream:
                stream.truncate(536_870_913)
            self.assertFalse(cache.fits(root, "package"))

    def test_restored_seed_is_read_only_and_a_new_seed_is_written(self):
        """Catch a restored seed that evicts its own objects, and a seed build that saves nothing."""
        base = {"SCCACHE_CACHE_SIZE": "900M", "SCCACHE_DIRECT": "false"}
        self.assertEqual(cache.settings("ci-tests", hit=False), base)
        self.assertEqual(cache.settings("ci-tests", hit=True), {**base, "SCCACHE_LOCAL_RW_MODE": "READ_ONLY"})

    def test_partial_compile_does_not_save_a_seed(self):
        """Catch a job that fails part way and stores its partial seed under the immutable key."""
        for complete, fits, warnings in (("true", "true", 0), ("false", "false", 1), ("", "false", 1)):
            with self.subTest(complete=complete), tempfile.TemporaryDirectory() as tmp:
                store = Path(tmp) / "store"
                store.mkdir()
                (store / "object").write_bytes(b"x")
                output = Path(tmp) / "output"
                run = subprocess.run([sys.executable, cache.__file__, "budget", "--slot", "ci-tests",
                                      "--complete", complete], check=True, capture_output=True, text=True,
                                     env={**os.environ, "SCCACHE_DIR": str(store), "GITHUB_OUTPUT": str(output)})
                self.assertEqual(output.read_text(), f"fits={fits}\n")
                self.assertEqual(run.stdout.count("::warning::compiler seed not saved"), warnings)


if __name__ == "__main__":
    unittest.main()
