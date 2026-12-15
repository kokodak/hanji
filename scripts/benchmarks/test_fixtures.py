import tempfile
import unittest
from pathlib import Path

import fixtures


class FixtureTests(unittest.TestCase):
    def test_book_has_stable_size_and_structure(self):
        book = fixtures.book()
        self.assertEqual(len(book), 4_502_442)
        self.assertEqual(book.count(b"\n"), 51_511)
        self.assertEqual(sum(line.startswith(b"# ") for line in book.splitlines()), 1_223)

    def test_only_external_line_breaks_change(self):
        short = fixtures.prose(32)
        long = fixtures.prose(1024)
        self.assertEqual(len(short), 5 * 1024**2)
        self.assertEqual(short.replace(b"\n", b" "), long.replace(b"\n", b" "))
        self.assertEqual(short.count(b"\n"), 162_944)
        self.assertEqual(long.count(b"\n"), 5_216)
        middle = len(short) // 2
        span = slice(middle - 16384, middle + 16384)
        self.assertEqual(short[span], long[span])

    def test_generate_requires_a_fresh_directory(self):
        with tempfile.TemporaryDirectory() as parent:
            folder = Path(parent) / "fixtures"
            fixtures.generate(folder)
            self.assertEqual((folder / "small.md").stat().st_size, 2048)
            self.assertEqual(len(list(folder.glob("*.md"))), 4)
            with self.assertRaises(FileExistsError):
                fixtures.generate(folder)
