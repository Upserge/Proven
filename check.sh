#!/usr/bin/env bash
# The checks that can run on this computer, in the order that finds mistakes soonest. Run it before
# each push. It does not replace the checks on GitHub, which also use Windows and the real claude.
# Set CLAUDE_BIN to the real claude program to test with that too. It needs no account.
set -euo pipefail
cd "$(dirname "$0")"

W=$(mktemp -d)
trap 'rm -rf -- "$W"' EXIT

# Windows has a python3 that only says where to get Python, so try each one.
for python in python3 python ""; do
  if [ -z "$python" ]; then echo "This needs Python."; exit 1; fi
  if "$python" -c "" >/dev/null 2>&1; then break; fi
done

cargo fmt --check
# The licences do not depend on the rest, so they are collected meanwhile. The tests run alone,
# because some of them measure time.
"$python" release/licences.py "$W" >"$W/log" 2>&1 &
licences=$!
cargo clippy --locked --all-targets -- -D warnings || { wait "$licences" || true; exit 1; }
wait "$licences" || { cat "$W/log"; exit 1; }
cargo test --locked
if [ -n "${CLAUDE_BIN:-}" ]; then
  cargo test --locked -p testkit -p proven-history --test real -- --ignored
fi

# The proofs take longest, and run only where their tools are ready: getting those can take hours.
git fetch -q origin main
# Without a shared commit, as in a shallow copy, this compares with main itself. That can only run
# the proofs too often.
base=$(git merge-base FETCH_HEAD HEAD) || base=FETCH_HEAD
needs=(crates/core proofs Cargo.toml Cargo.lock)
if git diff --quiet "$base" -- "${needs[@]}" && [ -z "$(git ls-files -o --exclude-standard "${needs[@]}")" ]; then
  echo "Passed. The proofs were not run, because nothing they depend on changed."
elif ! compgen -G "${PROVEN_TOOLS:-$HOME/.cache/proven-tools}/ready-*" >/dev/null; then
  echo "Passed, but the proofs were NOT run, because their tools are not on this computer. GitHub will"
  echo "run them. On Linux on x86-64, proofs/tools.sh gets the tools. It needs cache.mathlib.org."
else
  proofs/tools.sh
  proofs/check.sh
  python3 proofs/mutants.py
  echo "Passed, with the proofs."
fi
