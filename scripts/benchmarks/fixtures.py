"""Generate stable, local Markdown input for Hanji performance tests."""

import argparse
from pathlib import Path

BOOK_BYTES = 4_502_442
BOOK_PARAGRAPHS = 25_756


def prose(width: int) -> bytes:
    """Only the line breaks outside a fixed 128-line center depend on width."""
    unit = b"A note with **bold** and words. "

    def rows(size, length):
        line = (unit * (length // len(unit)))[:-1] + b"\n"
        return line * (size // length)

    side = rows((5 * 1024**2 - 128 * 256) // 2, width)
    return side + rows(128 * 256, 256) + side


def book() -> bytes:
    """Use whole sentences to vary paragraph length by one byte."""
    headings = 1_223
    breaks = BOOK_PARAGRAPHS * 2 - 1
    # The heading is 15 bytes. Paragraphs are 180 or 181 bytes.
    longer = BOOK_BYTES - breaks - headings * 15 - (BOOK_PARAGRAPHS - headings) * 180
    parts = []
    for i in range(BOOK_PARAGRAPHS):
        if i * headings // BOOK_PARAGRAPHS != (i - 1) * headings // BOOK_PARAGRAPHS:
            parts.append(f"# Section {i:05d}")
        else:
            steps = "Four" if longer > 0 else "Two"
            longer -= 1
            parts.append(
                f"Day {i:05d}. Along the **north** trail, a small stream crosses the path. "
                "We stopped to check the map and fill our bottles. "
                f"{steps} steps beyond the bridge, the trees opened onto a field."
            )
    return ("\n\n".join(parts) + "\n").encode("ascii")


def generate(folder: Path):
    folder.mkdir(parents=True, exist_ok=False)
    note = b"# Walk\n\n" + b"One **quiet** evening.\n\n" * 85
    for name, data in [
        ("small", note),
        ("book", book()),
        ("short-lines", prose(32)),
        ("long-lines", prose(1024)),
    ]:
        (folder / f"{name}.md").write_bytes(data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    generate(parser.parse_args().folder)
