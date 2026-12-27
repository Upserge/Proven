#!/usr/bin/env python3
"""Writes the licence files that go into the Windows download, into the folder given.

Looks up every library that ends up in the programs, whatever system this runs on. Stops if one
comes without its licence text: put the text from its repository in release/licences/ and name it
in MISSING.
"""
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
TARGET = "x86_64-pc-windows-msvc"
# Published without their licence text. These copies come from their repositories.
MISSING = {
    "accesskit": "accesskit",
    "accesskit_consumer": "accesskit",
    "accesskit_windows": "accesskit",
    "accesskit_winit": "accesskit",
    "clipboard-win": "clipboard-win",
    "lyon_algorithms": "lyon",
    "lyon_extra": "lyon",
    "lyon_geom": "lyon",
    "lyon_path": "lyon",
    "taffy": "taffy",
}
# Only used while building, but its buttons and pictures end up in the window.
ALSO = {"i-slint-compiler"}
# Slint lets you choose a licence. Proven uses the royalty-free one, not these.
NOT_CHOSEN = {"GPL-3.0-only.txt", "LicenseRef-Slint-Software-3.0.md"}
TEXT = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense)", re.I)
SKIP = {"tests", "examples", "benches"}


def run(*command):
    return subprocess.run(command, cwd=HERE.parent, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


def shipped():
    """(name, version) of every library in the finished programs."""
    tree = run("cargo", "tree", "--locked", "--workspace", "--target", TARGET,
               "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
    return {(name, version[1:]) for name, version in (line.split()[:2] for line in tree.splitlines() if line)}


def texts(package):
    folder = Path(package["manifest_path"]).parent
    found = [
        path for path in sorted(folder.rglob("*"))
        if path.is_file()
        and path.suffix not in {".rs", ".py"}
        and not SKIP & set(path.relative_to(folder).parts)
        and (TEXT.match(path.name) or path.parent.name == "LICENSES")
        and not (package["name"].startswith(("slint", "i-slint")) and path.name in NOT_CHOSEN)
    ]
    if not found and package["name"] in MISSING:
        found = [HERE / "licences" / (MISSING[package["name"]] + ".txt")]
    return [path.read_text(encoding="utf-8").strip() for path in found]


def main():
    out = Path(sys.argv[1])
    wanted = shipped()
    packages = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
    users, without = {}, []
    for p in sorted(packages, key=lambda p: (p["name"], p["version"])):
        if p["source"] is None or not ((p["name"], p["version"]) in wanted or p["name"] in ALSO):
            continue
        found = texts(p)
        if not found:
            without.append(f"{p['name']} {p['version']} ({p['license']}) {p['repository']}")
        for text in found:
            users.setdefault(text, []).append(f"{p['name']} {p['version']} ({p['license']})")
    if without:
        sys.exit("No licence text for:\n" + "\n".join(without))

    parts = ["Proven contains the libraries below, each under its own licence. Proven's own licence is in\n"
             "LICENSE.txt. The licences of Rust's standard library are in RUST-LICENCES.html."]
    for text, names in users.items():
        parts.append("\n".join(dict.fromkeys(names)) + "\n\n" + text)
    (out / "THIRD-PARTY-LICENCES.txt").write_text(("\n\n" + "=" * 80 + "\n\n").join(parts) + "\n", encoding="utf-8")
    shutil.copyfile(HERE.parent / "LICENSE", out / "LICENSE.txt")
    rust = Path(run("rustc", "--print", "sysroot").strip()) / "share/doc/rust/COPYRIGHT-library.html"
    shutil.copyfile(rust, out / "RUST-LICENCES.html")
    print(f"{len(set(sum(users.values(), [])))} libraries, {len(users)} different texts")


main()
