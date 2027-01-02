#!/usr/bin/env bash
# Translates crates/core to Lean and checks every proof. Fails if anything is unproven, or if a rule
# was removed. `check.sh --update` also saves the new translation.
set -euo pipefail
cd "$(dirname "$0")/.."
T=${PROVEN_TOOLS:-$HOME/.cache/proven-tools}
export PATH="$T/aeneas:$T/lean/bin:$PATH"
W=$(mktemp -d)
trap 'rm -rf -- "$W"' EXIT

(cd crates/core && charon cargo --preset=aeneas --dest-file "$W/proven_core.llbc") >"$W/charon.log" 2>&1 || { cat "$W/charon.log"; exit 1; }
aeneas -backend lean "$W/proven_core.llbc" -dest "$W" >"$W/aeneas.log" 2>&1 || { cat "$W/aeneas.log"; exit 1; }
if [ "${1:-}" = --update ]; then cp "$W/ProvenCore.lean" proofs/ProvenCore.lean; fi
if ! cmp -s "$W/ProvenCore.lean" proofs/ProvenCore.lean; then
  echo "proofs/ProvenCore.lean does not match the Rust code. Run proofs/check.sh --update."; exit 1
fi
if grep -nE '^\s*(axiom|opaque)\b' proofs/ProvenCore.lean proofs/Proofs.lean; then
  echo "Something is assumed instead of proven."; exit 1
fi

L=$T/aeneas/backends/lean
LEAN_PATH=$L/.lake/build/lib/lean:$W
for d in "$L"/.lake/packages/*/; do LEAN_PATH=$LEAN_PATH:${d}.lake/build/lib/lean; done
export LEAN_PATH
lean proofs/ProvenCore.lean -o "$W/ProvenCore.olean" -i "$W/ProvenCore.ilean"
lean proofs/Proofs.lean -o "$W/Proofs.olean" >"$W/out" 2>&1 || { cat "$W/out"; exit 1; }

# Asked from a separate file, so nothing in Proofs.lean can fake the answer.
{ echo "import Proofs"; sed 's/^/#print axioms proven_core./' proofs/rules.txt; } >"$W/Ask.lean"
lean "$W/Ask.lean" >"$W/axioms" 2>&1 || { cat "$W/axioms"; exit 1; }
while read -r rule; do
  if ! grep -qxF "'proven_core.$rule' depends on axioms: [propext, Classical.choice, Quot.sound]" "$W/axioms" &&
     ! grep -qxF "'proven_core.$rule' does not depend on any axioms" "$W/axioms" &&
     ! grep -qxF "'proven_core.$rule' depends on axioms: [propext]" "$W/axioms" &&
     ! grep -qxF "'proven_core.$rule' depends on axioms: [propext, Quot.sound]" "$W/axioms"; then
    echo "NOT PROVEN: $rule"; cat "$W/axioms"; exit 1
  fi
  echo "proven: $rule"
done <proofs/rules.txt

# Code that runs while Lean reads Proofs.lean can add a statement that Lean's kernel never looked at, and
# the question above does not notice. So every rule, and all it rests on, goes through the kernel again.
mapfile -t rules < <(sed 's/^/proven_core./' proofs/rules.txt)
leanexport Proofs -- "${rules[@]}" >"$W/export"
if ! leanchecker --from-export "$W/export" >"$W/replay" 2>&1; then
  echo "NOT PROVEN: Lean's kernel refuses what Proofs.lean says it has proven."; cat "$W/replay"; exit 1
fi
echo "Lean's kernel has checked all ${#rules[@]} rules again."
