"""Reviewed exceptions for crates that omit complete terms from the archive."""

from pathlib import Path


DIRECTORY = Path(__file__).resolve().parents[2] / "packaging" / "licenses"

# These releases offer Apache-2.0. siphasher's COPYING and the Pathfinder
# headers carry attribution but do not contain the full terms.
APACHE = {
    "dtor-0.0.6", "dtor-proc-macro-0.0.5", "leak-0.1.2", "leaky-cow-0.1.1",
    "lyon-1.0.19", "lyon_algorithms-1.0.20", "lyon_geom-1.0.19",
    "lyon_path-1.0.19", "lyon_tessellation-1.0.20", "naga-25.0.1",
    "objc2-app-kit-0.3.2", "objc2-core-foundation-0.3.2", "objc2-metal-0.3.2",
    "objc2-quartz-core-0.3.2", "pathfinder_geometry-0.5.1", "pathfinder_simd-0.5.6",
    "profiling-1.0.18", "profiling-procmacros-1.0.18", "siphasher-1.0.3",
    "stacksafe-0.1.4", "stacksafe-macro-0.1.4", "svg_fmt-0.4.5", "zune-inflate-0.2.54",
}

# Preserve published notices where available. For releases without a
# copyright line, credit the authors without inventing a copyright year.
MIT = {
    # kvark/blade, LICENSE at each crate's .cargo_vcs_info.json revision
    "blade-graphics-0.7.1": "Copyright (c) 2022 Dzmitry Malyshau",
    "blade-macros-0.3.0": "Copyright (c) 2022 Dzmitry Malyshau",
    "blade-util-0.3.0": "Copyright (c) 2022 Dzmitry Malyshau",
    "block-0.1.6": "Author: Steven Sheldon",
    # madsmtm/objc2, LICENSE.md
    "block2-0.6.2": "Mads Marquart and the objc2 contributors",
    "objc2-0.6.4": "Mads Marquart and the objc2 contributors",
    "objc2-encode-4.1.0": "Mads Marquart and the objc2 contributors",
    "objc2-foundation-0.3.2": "The objc2 contributors",
    # rutrum/convert-case, LICENSE (blob c0ce8f0a3b7351d84a1420d11a8c045d333870a3)
    "convert_case-0.4.0": "Copyright (c) 2025 rutrum",
    # SSHeldon/malloc_buf, LICENSE (commit d9a3e539642bd90e07df458d226b19cdfa606863)
    "malloc_buf-0.0.6": "Copyright (c) 2020 Steven Sheldon",
    "seahash-4.1.0": "Authors: ticki and Tom Almeida",
    # lu-zero/simd_helpers, LICENSE (blob a4c0934b7200c6e25b3061dfcb80d51a4d7db47b)
    "simd_helpers-0.1.0": "Copyright (c) 2019 Luca Barbato",
}


def supplement(key):
    if key in APACHE:
        filename = "Apache-2.0.txt"
    elif key in MIT:
        filename = "MIT.txt"
    elif key == "hexf-parse-0.2.1":
        filename = "CC0-1.0.txt"
    elif key == "taffy-0.9.0":
        # DioxusLabs/taffy, LICENSE.md at 599b1b7d7410d97e13bafc4c01fbe6d7a9cf060a
        filename = "taffy.txt"
    else:
        return {}

    text = (DIRECTORY / filename).read_text(encoding="utf-8")
    if key in MIT:
        text = MIT[key] + "\n\n" + text
    if key.startswith("pathfinder_"):
        text = "Copyright © 2019 The Pathfinder Project Developers.\n\n" + text
    if key == "zune-inflate-0.2.54":
        text = "Copyright (c) 2023.\n\n" + text
    return {filename: text.strip()}
