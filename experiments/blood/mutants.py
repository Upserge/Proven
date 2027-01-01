#!/usr/bin/env python3
"""Breaks the Blood version on purpose, one way at a time, and checks that Blood notices: the first
seven by running the tests, the rest by refusing to compile."""
import concurrent.futures, pathlib, shutil, subprocess, sys, tempfile

SLICE = pathlib.Path(__file__).resolve().parent / "slice"
ALLOW = "out.push_str(slice.protocol.allow(move permit, c.request, c.input))"
TESTS, COMPILER = "violated gate approval", "rejected"
MUTANTS = [
    ("an old click approves new text", TESTS, "gate", "g.waiting.contains(Waiting { id, card })", "g.waiting.any { w => w.id == id }"),
    ("any click approves", TESTS, "gate", "if ok {", "if ok || !ok {"),
    ("one click can be used twice", TESTS, "gate", "            g.forget(id)\n            if ok", "            if ok"),
    ("a repeated request keeps the old card", TESTS, "gate", "            g.forget(id)\n            g.waiting.push", "            g.waiting.push"),
    ("requests survive a crash", TESTS, "gate", "            g.waiting = []\n", ""),
    ("cancel is ignored", TESTS, "gate", ".Cancel { id } => {\n            g.forget(id)", ".Cancel { .. } => {"),
    ("valid clicks are lost", TESTS, "gate", "if ok {", "if ok && id > 0 {"),
    ("a permit is made up", COMPILER, "protocol", "pub fn deny(", 'pub fn forged() -> str { allow(slice.gate.Approval { id: 1, card: 1 }, "r", "{}") }\n\npub fn deny('),
    ("a permit is used twice", COMPILER, "session", ALLOW, "{\n" + ALLOW + "\n" + ALLOW + "\n}"),
    ("a permit is lost", COMPILER, "session", ALLOW, "{}"),
    ("a kind of event is forgotten", COMPILER, "gate", "        .Unknown => Action.Nothing\n", ""),
    ("the parser prints without saying so", COMPILER, "protocol", "-> Incoming {\n    // A line", '-> Incoming {\n    std.sys.Stdio.eprintln("x")\n    // A line'),
]


def caught(mutant):
    name, by, file, old, new = mutant
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        d = pathlib.Path(t) / "slice"
        shutil.copytree(SLICE, d, ignore=shutil.ignore_patterns(".blood", "*.exe"))
        text = (d / f"{file}.blood").read_text(encoding="utf-8")
        assert text.count(old) == 1, name
        (d / f"{file}.blood").write_text(text.replace(old, new), encoding="utf-8", newline="\n")
        said = ""
        for command in ("check", "test"):
            r = subprocess.run(["blood", command], cwd=d, capture_output=True, text=True, encoding="utf-8", errors="replace")
            said += r.stdout + r.stderr
            if r.returncode:
                break
        return r.returncode != 0 and by in said, name, said


with concurrent.futures.ThreadPoolExecutor(3) as pool:
    results = list(pool.map(caught, MUTANTS))
for ok, name, said in results:
    print("caught" if ok else "MISSED", name, "" if ok else said)
sys.exit(not all(r[0] for r in results))
