#!/usr/bin/env bash
# The checks that can run on this computer, in the order that finds mistakes soonest. Run it before
# each push. It does not replace the checks on GitHub, which also use Windows and the real claude.
# Set CLAUDE_BIN to the real claude program to test with that too. It needs no account.
set -euo pipefail
cd "$(dirname "$0")"

W=$(mktemp -d)
trap 'rm -rf -- "$W"' EXIT

cargo fmt --check
# The licences do not depend on the rest, so they are collected meanwhile. The tests run alone,
# because some of them measure time.
"$(command -v python3 || command -v python)" release/licences.py "$W" >"$W/log" 2>&1 &
licences=$!
cargo clippy --locked --all-targets -- -D warnings || { wait "$licences" || true; exit 1; }
wait "$licences" || { cat "$W/log"; exit 1; }
cargo test --locked
if [ -n "${CLAUDE_BIN:-}" ]; then
  cargo test --locked -p testkit -p proven-history --test real -- --ignored
fi

# The proofs take longest, and their tools only run on Linux.
git fetch -q origin main
base=$(git merge-base FETCH_HEAD HEAD)
if git diff --quiet "$base" -- crates/core proofs && [ -z "$(git ls-files -o --exclude-standard crates/core proofs)" ]; then
  echo "Passed. The proofs were not run, because nothing they depend on changed."
elif [ "$(uname -s)" != Linux ]; then
  echo "Passed, but the proofs were NOT run: that needs Linux. GitHub will run them."
else
  proofs/tools.sh
  proofs/check.sh
  python3 proofs/mutants.py
  echo "Passed, with the proofs."
fi
