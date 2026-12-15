"""Collect the locked macOS app dependencies and their distribution notices."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
from pathlib import Path

from supplements import supplement


ROOT = Path(__file__).resolve().parents[2]
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
NOTICE_NAME = re.compile(
    r"(?:licen[cs]e|unlicense|copying|copyright|notices?|third[-_]party|authors|patents)"
    r"(?:[-_][\w.-]+)?(?:\.(?:txt|md|rst))?",
    re.IGNORECASE,
)


def cargo(*args):
    return subprocess.check_output(["cargo", *args, "--locked"], cwd=ROOT, encoding="utf-8")


def dependencies(target):
    # Metadata alone enables additional features from tests and other members.
    tree = cargo(
        "tree", "-p", "hanji", "--target", target, "--edges", "normal",
        "--prefix", "none", "--format", "{p}",
    )
    metadata = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", target))
    return select_packages(tree, metadata)


def select_packages(tree, metadata):
    packages = {}
    for package in metadata["packages"]:
        key = (package["name"], "v" + package["version"])
        if key in packages:
            raise ValueError(f"ambiguous package sources for {key}")
        packages[key] = package

    result = []
    for key in sorted({tuple(line.split()[:2]) for line in tree.splitlines()}):
        if key not in packages:
            raise ValueError(f"cannot resolve cargo tree entry {key}")
        package = packages[key]
        if package["id"] in metadata["workspace_members"]:
            continue
        if package["source"] != REGISTRY:
            raise ValueError(f"review the source and license of {key}")
        result.append(package)
    if not result:
        raise ValueError("empty third-party dependency list")
    return result


def read_notice(path, key):
    encoding = "cp1252" if (key, path.name) == ("rav1e-0.8.1", "PATENTS") else "utf-8"
    text = path.read_text(encoding=encoding).strip()
    if not text or "\0" in text:
        raise ValueError(f"{key}: invalid notice {path.name}")
    return text


def documents(root, key):
    texts = {}
    for path in sorted(root.rglob("*")):
        relative = path.relative_to(root)
        if relative.parts[0] in {"tests", "scripts"} or not path.is_file():
            continue
        if key == "self_cell-1.2.2" and path.name == "LICENSE-GPLv2":
            continue  # Select the Apache-2.0 alternative.
        if NOTICE_NAME.fullmatch(path.name):
            texts[str(relative)] = read_notice(path, key)
        elif key in {"ring-0.17.14", "rustls-webpki-0.103.13"} and path.suffix in {
            ".rs", ".c", ".h", ".S", ".pl"
        }:
            # These upstreams also put ISC attributions in individual headers.
            header = path.read_text(encoding="utf-8").split("\n\n", 1)[0]
            if "Permission to use, copy" in header:
                texts[f"{relative} (header)"] = header
    for name, text in supplement(key).items():
        texts[f"Supplement: {name}"] = text
    return texts


# Recognize the terms in Hanji's reviewed packages. A filename, SPDX label
# or link alone cannot stand in for the text. Review new combinations here.
MARKERS = {
    "Apache-2.0": ("apache license", "end of terms and conditions"),
    "MIT": ("permission is hereby granted", "the software is provided"),
    "BSD-2-Clause": ("redistribution and use", "this software is provided"),
    "BSD-3-Clause": ("redistribution and use", "this software is provided", "endorse"),
    "ISC": ("permission to use, copy", "the software is provided"),
    "Zlib": ("permission is granted to anyone", "this notice may not be"),
    "CC0-1.0": ("cc0 1.0 universal", "affirmer understands"),
    "Unicode-3.0": ("unicode license v3", "authorization of the copyright holder"),
    "MPL-2.0": ("mozilla public license version 2.0", "distribution of executable form", "exhibit b"),
}

COMPOUND = {
    "Apache-2.0 AND ISC": ("Apache-2.0", "ISC"),
    "(Apache-2.0 OR MIT) AND BSD-3-Clause": ("Apache-2.0 OR MIT", "BSD-3-Clause"),
    "(MIT OR Apache-2.0) AND Unicode-3.0": ("MIT OR Apache-2.0", "Unicode-3.0"),
}


def select_license(key, expression, texts):
    if not expression or ("MPL" in expression and key != "option-ext-0.2.0"):
        raise ValueError(f"{key}: review license and source availability for {expression}")
    if " AND " in expression and expression not in COMPOUND:
        raise ValueError(f"{key}: review compound license {expression}")
    # A vendored library's terms cannot stand in for the package's own license.
    normalized = [
        " ".join(text.lower().split())
        for name, text in texts.items()
        if "/" not in name and "(header)" not in name
        and name.lower().startswith(("licen", "copying", "supplement:"))
        and "third-party" not in name.lower()
    ]
    selected = []
    for group in COMPOUND.get(expression, (expression,)):
        for option in re.split(r"\s+OR\s+|\s*/\s*", group):
            if option in MARKERS and any(
                all(marker in text for marker in MARKERS[option]) for text in normalized
            ):
                selected.append(option)
                break
        else:
            raise ValueError(f"{key}: missing or unreviewed license text for {group}")
    return " AND ".join(selected)


def render(packages):
    entries = [
        "Hanji third-party notices", "",
        "Each package lists its selected license, source archive and numbered texts.",
        "These include notices provided by the upstream projects.", "",
    ]
    # Preserve distinct copyright lines even when license names match.
    numbers = {}
    for package in packages:
        name, version = package["name"], package["version"]
        key = f"{name}-{version}"
        root = Path(package["manifest_path"]).parent
        texts = documents(root, key)
        selected = select_license(key, package["license"], texts)
        entries.append(f"{name} {version} — {selected}")
        entries.append(f"Source: https://static.crates.io/crates/{name}/{key}.crate")
        if selected == "MPL-2.0":
            entries.append("The archive above contains the unmodified source under MPL-2.0.")
        for filename, text in texts.items():
            number = numbers.setdefault(text, len(numbers) + 1)
            entries.append(f"  [{number}] {filename}")
        entries.append("")

    entries.append("License texts and notices")
    for body, number in numbers.items():
        entries.extend(["", f"----- [{number}] -----", "", body])
    return "\n".join(entries) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--target")
    args = parser.parse_args()
    target = args.target
    if not target:
        version = subprocess.check_output(["rustc", "-vV"], text=True)
        target = next(line.split()[1] for line in version.splitlines() if line.startswith("host:"))
    select_license("Hanji", "MIT", {"LICENSE": read_notice(ROOT / "LICENSE", "Hanji")})
    packages = dependencies(target)
    notices = render(packages)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(notices, encoding="utf-8")
    print(f"Wrote notices for {len(packages)} third-party packages ({target}) to {args.output}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as error:
        raise SystemExit(f"License generation failed: {error}")
