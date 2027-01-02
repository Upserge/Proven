#!/usr/bin/env python3
"""Writes the licence files that go into a download, into the folder given. With `mac`, into the one for the Mac.

Looks up every library that ends up in the programs, whatever system this runs on, and takes its
licence files and the copyright notices in its source. Stops if one comes without its licence text:
put the text from its repository in release/licences/ and name it in MISSING.
"""
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
TARGET = "aarch64-apple-darwin" if "mac" in sys.argv[2:] else "x86_64-pc-windows-msvc"
# Published without their licence text. These copies come from their repositories. The one of dispatch has none
# either, so that is the licence that it names, with its author.
MISSING = {
    "accesskit": "accesskit",
    "accesskit_consumer": "accesskit",
    "accesskit_macos": "accesskit",
    "accesskit_windows": "accesskit",
    "accesskit_winit": "accesskit",
    "block2": "objc2",
    "clipboard-win": "clipboard-win",
    "dispatch": "dispatch",
    "dispatch2": "objc2",
    "lyon_algorithms": "lyon",
    "lyon_extra": "lyon",
    "lyon_geom": "lyon",
    "lyon_path": "lyon",
    "objc-sys": "objc2",
    "objc2": "objc2",
    "objc2-app-kit": "objc2",
    "objc2-core-foundation": "objc2",
    "objc2-core-graphics": "objc2",
    "objc2-core-text": "objc2",
    "objc2-encode": "objc2",
    "objc2-foundation": "objc2",
    "objc2-quartz-core": "objc2",
    "taffy": "taffy",
    "webview2-com": "webview2-rs",
    "webview2-com-macros": "webview2-rs",
    "webview2-com-sys": "webview2-rs",
}
# Contain code of others: ported, with its licence only named in the source, or a library from Microsoft that
# opens WebView2.
EXTRA = {"i-slint-core": "flutter", "webview2-com-sys": "webview2-sdk"}
# Only used while building, but its buttons and pictures end up in the window.
ALSO = {"i-slint-compiler"}
# Slint lets you choose a licence. Proven uses the royalty-free one, not these.
NOT_CHOSEN = {"GPL-3.0-only.txt", "LicenseRef-Slint-Software-3.0.md"}
TEXT = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense)", re.I)
NOTICE = re.compile(r"copyright\W+(\(c\)|©|\d{4})|(\(c\)|©)\s*\d{4}", re.I)
SKIP = {"tests", "examples", "benches"}


def run(*command):
    return subprocess.run(command, cwd=HERE.parent, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


def shipped():
    """(name, version) of every library in the finished programs."""
    tree = run("cargo", "tree", "--locked", "--workspace", "--target", TARGET,
               "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}")
    return {(name, version[1:]) for name, version in (line.split()[:2] for line in tree.splitlines() if line)}


def notices(code):
    """The comments in a source file that carry a copyright notice. Some licences are only there."""
    comments, marker = [], None
    for line in code.splitlines():
        line = line.strip()
        if marker == "/*":
            comments[-1].append(line)
            marker = None if "*/" in line else marker
            continue
        if not line:
            continue  # a licence can have empty lines between its parts
        now = next((m for m in ("///", "//!", "//", "/*") if line.startswith(m)), None)
        if now and now != marker:
            comments.append([])
        if now:
            comments[-1].append(line)
        marker = None if now == "/*" and "*/" in line else now
    return ["\n".join(comment) for comment in comments if NOTICE.search("\n".join(comment))]


def own(name):
    return (HERE / "licences" / (name + ".txt")).read_text(encoding="utf-8").strip()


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
    result = [path.read_text(encoding="utf-8").strip() for path in found]
    if not found and package["name"] in MISSING:
        result.append(own(MISSING[package["name"]]))
    if not result:
        return []
    if package["name"] in EXTRA:
        result.append(own(EXTRA[package["name"]]))
    for path in sorted(folder.rglob("*.rs")):
        if not SKIP & set(path.relative_to(folder).parts):
            result += notices(path.read_text(encoding="utf-8"))
    return result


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
