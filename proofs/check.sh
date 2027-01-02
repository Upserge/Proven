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
# Code that runs while Lean reads the file could put other rules in place of the written ones, or change
# what the words in them mean. Proofs do not need it.
CODE='\b(run_[a-z]+|by_elab|(builtin_)?(elab|macro|d?simproc|initialize|syntax|notation)[a-z0-9_]*|declare_[a-z_]+|infix[lr]?|prefix|postfix|eval%|set_option|attribute|instance|deriving|unsafe|partial|extern|implemented_by|csimp)\b|\bLean\.[A-Z]|^(open|import).*\bLean\b|(^|[[:space:]])#[a-z]|@\['
if grep -nE "$CODE" proofs/Proofs.lean; then
  echo "NOT PROVEN: Proofs.lean may only hold definitions and proofs, and no code for Lean to run."; exit 1
fi

L=$T/aeneas/backends/lean
LEAN_PATH=$L/.lake/build/lib/lean:$W
for d in "$L"/.lake/packages/*/; do LEAN_PATH=$LEAN_PATH:${d}.lake/build/lib/lean; done
export LEAN_PATH
lean proofs/ProvenCore.lean -o "$W/ProvenCore.olean" -i "$W/ProvenCore.ilean"
lean proofs/Proofs.lean -o "$W/Proofs.olean" >"$W/out" 2>&1 || { cat "$W/out"; exit 1; }

# Lean keeps what it read without looking at it again, so a rule could be there that its kernel never saw. So
# every rule, and all it rests on, goes through the kernel again, outside of anything Proofs.lean can touch.
mapfile -t rules < <(sed 's/^/proven_core./' proofs/rules.txt)
LEAN_ABORT_ON_PANIC=1 leanexport Proofs -- "${rules[@]}" >"$W/export"
python3 proofs/replay.py "$W/export" proofs/rules.txt
if ! leanchecker --from-export "$W/export" >"$W/replay" 2>&1; then
  echo "NOT PROVEN: Lean's kernel refuses a rule or something it rests on."; cat "$W/replay"; exit 1
fi
printf 'proven: %s\n' "${rules[@]#proven_core.}"
