#!/usr/bin/env python3
"""Reads what Lean exported for the rules, and refuses it if a rule is missing from it or rests on something
that is assumed. Lean's checker only looks at what is in this file, and takes every assumption in it as given."""
import json, sys

# A name is kept in its parts, because a part may hold a dot itself.
ALLOWED = {("propext",), ("Classical", "choice"), ("Quot", "sound")}
export, rules = sys.argv[1:]
names, axioms, theorems = {0: ()}, set(), set()
for line in open(export, encoding="utf-8"):
    entry = json.loads(line)
    if "in" in entry:
        part = entry.get("str") or entry["num"]
        names[entry["in"]] = (*names[part["pre"]], part["str"] if "str" in part else part["i"])
    elif "axiom" in entry:
        axioms.add(names[entry["axiom"]["name"]])
    elif "thm" in entry:
        theorems.add(names[entry["thm"]["name"]])
wrong = [f"{a} is assumed" for a in sorted(axioms - ALLOWED)]
wrong += [f"{r} is not a theorem" for r in open(rules).read().split() if ("proven_core", *r.split(".")) not in theorems]
if wrong:
    sys.exit("NOT PROVEN: " + ", ".join(wrong))
