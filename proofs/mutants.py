#!/usr/bin/env python3
"""Breaks the core on purpose, one way at a time, and checks that the proofs notice.
If a broken version is accepted, a rule is missing or too weak."""
import concurrent.futures, os, pathlib, shutil, subprocess, sys, tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
A, P, M, F, C, H, S, B, T = (
    f"crates/core/src/{n}.rs" for n in ("approval", "project", "memory", "facts", "chats", "history", "pairs", "modes", "tools")
)
# Not bugs in the core: rules that are put in without a proof, and what has to notice each of them.
B1 = "/-- RULE B1. Decisions about modes never crash or get stuck. -/\ntheorem never_fails"
ADD = """set_option debug.skipKernelTC true in
run_cmd Lean.Elab.Command.liftCoreM (Lean.addDecl (Lean.Declaration.%s
  (Lean.ConstantVal.mk `%s [] (Lean.mkConst ``%s)) %s))
"""
REST = "theorem not_the_rule"
TRUE = "(Lean.mkConst ``True.intro) []"
CODE = "is not allowed, see"
FAKES = {
    ADD % ("thmDecl (Lean.TheoremVal.mk", "proven_core.modes.never_fails", "False", TRUE + ")") + REST: "Lean's kernel refuses",
    ADD % ("axiomDecl (Lean.AxiomVal.mk", "«Classical.choice»", "False", "false)")
    + "theorem never_fails : False := «Classical.choice»\n" + REST: "('Classical.choice',) is assumed",
    "unsafe def never_fails : False := never_fails\n" + REST: "modes.never_fails is not a theorem",
    ADD % ("thmDecl (Lean.TheoremVal.mk", "proven_core.modes.never_fails", "True", TRUE + ")") + REST: CODE,
    "/- -/#eval 1\n" + B1: CODE,
    'binder_predicate x " > " y:term => `($x ≠ $x ∧ $y = $y)\n' + B1: CODE,
    "def fills (_ : autoParam (0 = 0) .missing) : Nat := 0\n" + B1: "autoParam " + CODE,
    "def held : Lean.Syntax := .missing\n" + B1: "Lean.Syntax " + CODE,
}
MUTANTS = [
    *((f"a rule is faked: {sign}", "proofs/Proofs.lean", B1, fake) for fake, sign in FAKES.items()),
    ("a click approves whatever is on screen now", A, "has(&waiting, id, card)", "crate::pairs::has_first(&waiting, id)"),
    ("any click approves", A, "if ok {", "if ok || !ok {"),
    ("one click can be used twice", A, "let waiting = remove_first(waiting, id);", ""),
    ("a repeated request keeps the old card", A, "let rest = remove_first(waiting, id);", "let rest = waiting;"),
    ("requests survive a crash", A, "Event::Crash => (Gate { waiting: Pairs::Nil }", "Event::Crash => (Gate { waiting }"),
    ("cancel is ignored", A, "Event::Cancel { id } => (Gate { waiting: remove_first(waiting, id) }", "Event::Cancel { id: _ } => (Gate { waiting }"),
    ("valid clicks are lost", A, "if ok {", "if ok && id > 0 {"),
    ("threads start in untrusted folders", P, "trusted && !stopped && running < limit", "!stopped && running < limit"),
    ("threads start after stop", P, "trusted && !stopped && running < limit", "trusted && running < limit"),
    ("limit is off by one", P, "running < limit", "running <= limit"),
    ("messages flow after stop", P, "!stopped && left > 0", "left > 0"),
    ("messages are not counted", P, "let left = left - 1;", ""),
    ("thread count can go below zero", P, "if running > 0 { running - 1 } else { 0 }", "running - 1"),
    ("stop does nothing", P, "stopped: true, running", "stopped, running"),
    ("every memory is readable", M, "reader == owner || has(&given, reader, owner)", "reader == owner || !has(&given, reader, owner)"),
    ("access works in both directions", M, "has(&given, reader, owner)", "has(&given, reader, owner) || has(&given, owner, reader)"),
    ("access cannot be taken back", M, "given: remove(given, reader, owner)", "given"),
    ("facts from the web are shared at once", F, "if has_first(&outside, chat) {", "if has_first(&outside, chat) && fact == 0 {"),
    ("reading the web is forgotten", F, "outside: add(outside, chat, 0)", "outside"),
    ("every saved fact waits", F, "if has_first(&outside, chat) {", "if has_first(&outside, chat) || project == 0 {"),
    ("a fact can be approved into another project", F, "has(&waiting, fact, project)", "has_first(&waiting, fact)"),
    ("approval is not needed to be waiting", F, "if has(&waiting, fact, project) {", "if has(&waiting, fact, project) || fact == 0 {"),
    ("waiting facts reach a chat", F, "has(&shared, fact, permit.owner())", "has(&shared, fact, permit.owner()) || has(&waiting, fact, permit.owner())"),
    ("a read permit opens every project", F, "has(&shared, fact, permit.owner())", "has_first(&shared, fact)"),
    ("removed facts stay in use", F, "(Facts { outside, waiting, shared, team }, Action::Nothing)", "(Facts { outside, waiting, shared: add(shared, fact, 0), team }, Action::Nothing)"),
    ("replaced facts stay in use", F, "shared: remove_first(shared, old), team }", "shared, team }"),
    ("a waiting correction replaces a fact", F, "old != new && has(&shared, new, project) && has(&shared, old, project)", "old != new && has(&shared, old, project)"),
    ("a fact can be replaced twice", F, "old != new && has(&shared, new, project) && has(&shared, old, project)", "old != new && has(&shared, new, project)"),
    ("a fact can replace itself", F, "old != new && has(&shared, new, project)", "has(&shared, new, project)"),
    ("a message forgets what its sender read", F, "add(outside, to, 0)", "outside"),
    ("every message marks its receiver", F, "if has_first(&outside, from) && !has_first(&outside, to) {", "if !has_first(&outside, to) {"),
    ("a message marks its receiver only if it is marked already", F, "if has_first(&outside, from) && !has_first(&outside, to) {", "if has_first(&outside, from) && has_first(&outside, to) {"),
    ("a chat can write to itself", F, "if from != to {", "if from != to || from == 0 {"),
    ("some chats cannot get messages", F, "if from != to {", "if from != to && to != 0 {"),
    ("a chat that was started can start others", F, "main == chat || has_first(&team, main) || has_first(&team, chat)", "main == chat || has_first(&team, chat)"),
    ("a chat can get a second main chat", F, "main == chat || has_first(&team, main) || has_first(&team, chat)", "main == chat || has_first(&team, main)"),
    ("a chat can start itself", F, "main == chat || has_first(&team, main)", "has_first(&team, main)"),
    ("a chat can be opened twice", C, "if has_first(&open, chat) {", "if has_first(&open, holder) {"),
    ("anyone can close a chat", C, "open: remove(open, chat, holder)", "open: crate::pairs::remove_first(open, chat)"),
    ("any thread can save to any chat", H, "if has(&running, chat, thread) {", "if has_first(&running, chat) {"),
    ("saving works after the thread ended", H, "running: remove(running, chat, thread), deleted", "running, deleted"),
    ("a chat is deleted while claude runs it", H, "UserDelete { chat } => {\n            if has_first(&running, chat) {", "UserDelete { chat } => {\n            if has(&running, chat, chat) {"),
    ("a deleted chat can come back", H, "has_first(&deleted, chat) || has_first(&running, chat)", "has_first(&running, chat)"),
    ("two threads can run one chat", H, "has_first(&deleted, chat) || has_first(&running, chat)", "has_first(&deleted, chat)"),
    ("some chats cannot be started", H, "has_first(&deleted, chat) || has_first(&running, chat)", "chat == 0 || has_first(&deleted, chat) || has_first(&running, chat)"),
    ("deleting is not remembered", H, "deleted: add(deleted, chat, chat)", "deleted"),
    ("claude is put in another mode than the chosen one", B, "UserChose { mode, change } => {\n            (Modes { chosen: mode, change, waiting: true }, Action::Use(ModePermit { mode }))", "UserChose { mode, change } => {\n            (Modes { chosen: mode, change, waiting: true }, Action::Use(ModePermit { mode: Mode::Edits }))"),
    ("the mode the person chose is forgotten", B, "UserChose { mode, change } => {\n            (Modes { chosen: mode,", "UserChose { mode, change } => {\n            (Modes { chosen,"),
    ("claude can edit without asking when it should ask", B, "Mode::Plan | Mode::Ask => false,", "Mode::Plan => false,\n            Mode::Ask => true,"),
    ("claude can leave plan mode by itself", B, "Mode::Plan => false,\n            Mode::Ask | Mode::Edits => true,", "Mode::Plan | Mode::Ask | Mode::Edits => true,"),
    ("a mode this app does not offer is accepted", B, "None => false,", "None => true,"),
    ("a late answer to an earlier choice counts", B, "waiting && answered != change", "false && answered != change"),
    ("the answer of claude is never noticed", B, "waiting && answered != change", "waiting"),
    ("claude is ended for what it said before the switch", B, "if good || waiting {", "if good {"),
    ("a started chat may do more than its main chat", B, "Some(last) => stricter(permit.mode, last),", "Some(last) => last,"),
    ("what the person chose for a started chat is forgotten", B, "Some(last) => stricter(permit.mode, last),", "Some(_) => permit.mode,"),
    ("the looser of two modes counts", B, "    if within(a, b) {\n        a\n", "    if within(b, a) {\n        a\n"),
    ("a chat passes on more than the person chose", B, "SharePermit { mode: chosen }", "SharePermit { mode: Mode::Edits }"),
    ("a started chat is watched for the wrong mode", B, "(Modes { chosen: mode, change, waiting: true }, Action::Use(ModePermit { mode }))\n        }\n        Event::Reported", "(Modes { chosen, change, waiting: true }, Action::Use(ModePermit { mode }))\n        }\n        Event::Reported"),
    ("any tool goes ahead without a question", T, "Kind::Other => false,", "Kind::Other => true,"),
    ("files are changed without a question in manual mode", T, "Mode::Plan | Mode::Ask => false,\n            Mode::Edits => true,", "Mode::Plan => false,\n            Mode::Ask | Mode::Edits => true,"),
    ("files are changed without a question in plan mode", T, "Mode::Plan | Mode::Ask => false,\n            Mode::Edits => true,", "Mode::Ask => false,\n            Mode::Plan | Mode::Edits => true,"),
    ("looking around needs a question", T, "Kind::Looks => true,", "Kind::Looks => false,"),
    ("accepting edits changes nothing", T, "Mode::Edits => true,", "Mode::Edits => false,"),
    ("an old answer counts for a new tool", T, "let rest = remove_first(may, id);", "let rest = may;"),
    ("one answer counts for ever", T, "(Tools { may: remove_first(may, id) }, action)", "(Tools { may }, action)"),
    ("a tool that nobody let through goes unnoticed", T, "ran && !has_first(&may, id)", "ran && id == 0 && !has_first(&may, id)"),
    ("claude is ended when a refused tool is over", T, "ran && !has_first(&may, id)", "!has_first(&may, id)"),
    ("claude is ended for what the person allowed", T, "UserAllowed { id } => (Tools { may: add(may, id, 0) }", "UserAllowed { id: _ } => (Tools { may }"),
    ("what was let through is forgotten", T, "(Tools { may: add(rest, id, 0) }, Action::Go(UsePermit { id }))", "(Tools { may: rest }, Action::Go(UsePermit { id }))"),
    ("list lookup ignores the second number", S, "*x == a && *y == b", "*x == a"),
]


def run(m):
    name, file, old, new = m
    with tempfile.TemporaryDirectory() as d:
        for part in ("crates", "proofs", "Cargo.toml", "Cargo.lock"):
            src = ROOT / part
            (shutil.copytree if src.is_dir() else shutil.copy)(src, pathlib.Path(d) / part)
        f = pathlib.Path(d) / file
        text = f.read_text()
        if text.count(old) != 1:
            return name, "OUT OF DATE", ""
        f.write_text(text.replace(old, new))
        sign = FAKES.get(new, "proofs/Proofs.lean:")
        if new in FAKES and not sign.endswith(CODE):
            # Words are refused first, so without that, the later checks have to notice.
            check = pathlib.Path(d) / "proofs/check.sh"
            kept = check.read_text().replace("if ! lean --run proofs/Read.lean", "if false && ! true")
            check.write_text(kept)
        r = subprocess.run(["bash", "proofs/check.sh", "--update"], cwd=d, capture_output=True, text=True)
    if r.returncode == 0:
        return name, "MISSED", ""
    # A version that does not compile proves nothing, so it does not count as caught. Neither does a fake
    # that is noticed for another reason, such as a mistake in it.
    return name, "caught" if sign in r.stdout + r.stderr else "BROKEN MUTANT", (r.stdout + r.stderr)[-800:]


with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
    results = list(pool.map(run, MUTANTS))
for name, verdict, log in results:
    print(f"{verdict:12} {name}")
    if verdict not in ("caught", "MISSED"):
        print(log)
sys.exit(any(v != "caught" for _, v, _ in results))
