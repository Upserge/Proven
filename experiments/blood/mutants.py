#!/usr/bin/env python3
"""Breaks the Blood version on purpose, one way at a time, and checks that Blood notices: by running the
tests, or by refusing to compile."""
import concurrent.futures, pathlib, shutil, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent
ALLOW = "out.push_str(slice.protocol.allow(move permit, c.request, c.input))"
TESTS, COMPILER, SCREEN = "violated gate approval", "rejected", "assert failed in chat"
MUTANTS = [
    ("an old click approves new text", TESTS, "slice/gate", "g.waiting.contains(Waiting { id, card })", "g.waiting.any { w => w.id == id }"),
    ("any click approves", TESTS, "slice/gate", "if ok {", "if ok || !ok {"),
    ("one click can be used twice", TESTS, "slice/gate", "            g.forget(id)\n            if ok", "            if ok"),
    ("a repeated request keeps the old card", TESTS, "slice/gate", "            g.forget(id)\n            g.waiting.push", "            g.waiting.push"),
    ("requests survive a crash", TESTS, "slice/gate", "            g.waiting = []\n", ""),
    ("cancel is ignored", TESTS, "slice/gate", ".Cancel { id } => {\n            g.forget(id)", ".Cancel { .. } => {"),
    ("valid clicks are lost", TESTS, "slice/gate", "if ok {", "if ok && id > 0 {"),
    ("a permit is made up", COMPILER, "slice/protocol", "pub fn deny(", 'pub fn forged() -> str { allow(slice.gate.Approval { id: 1, card: 1 }, "r", "{}") }\n\npub fn deny('),
    ("a permit is used twice", COMPILER, "slice/session", ALLOW, "{\n" + ALLOW + "\n" + ALLOW + "\n}"),
    ("a permit is lost", COMPILER, "slice/session", ALLOW, "{}"),
    ("a kind of event is forgotten", COMPILER, "slice/gate", "        .Unknown => Action.Nothing\n", ""),
    ("the parser prints without saying so", COMPILER, "slice/protocol", "-> Incoming {\n    // A line", '-> Incoming {\n    std.sys.Stdio.eprintln("x")\n    // A line'),
    ("an early click allows", SCREEN, "window/chat", "(c.cards[i].settled || !yes)", "true"),
    ("the old card of a repeated request stays", SCREEN, "window/chat", "            c.cards = c.cards.filter { k => c.session.waits_for(k.card) }\n", ""),
    ("Enter presses the button", SCREEN, "window/screen", "    v.on_key(.Enter, ui.Mods {}, .Nothing)\n", ""),
    ("cards outlive claude", SCREEN, "window/chat", "    c.cards = []\n", ""),
]


def caught(mutant):
    name, by, file, old, new = mutant
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        d = pathlib.Path(t) / "blood"
        # A change in the slice is tried without the window, which takes longer to build.
        parts = ["slice", "line", "window", "workspace.blood", "package.lock"] if file.startswith("window") else ["slice"]
        for part in parts:
            copy = shutil.copytree if (HERE / part).is_dir() else shutil.copyfile
            d.mkdir(exist_ok=True)
            copy(HERE / part, d / part)
        text = (d / f"{file}.blood").read_text(encoding="utf-8")
        assert text.count(old) == 1, name
        (d / f"{file}.blood").write_text(text.replace(old, new), encoding="utf-8", newline="\n")
        if len(parts) == 1:
            d = d / "slice"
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
