#!/usr/bin/env bash
# Downloads the exact proof tools this project uses into $1 (default: $PROVEN_TOOLS, or
# ~/.cache/proven-tools). `tools.sh --ready` downloads nothing and only tells whether they are there.
# Linux x86-64 only. Needs about 8 GB of disk.
set -euo pipefail
ONLY_ASK=
if [ "${1:-}" = --ready ]; then ONLY_ASK=1; shift; fi
T=${1:-${PROVEN_TOOLS:-$HOME/.cache/proven-tools}}
AENEAS=nightly-2026.12.26-b8ec57b
LEAN=4.38.0-rc2
SUM_AENEAS=7e66d524375d1f2e6fa2a577891bd81bbdb009dae04f8397f44aa30267858655
SUM_LEAN=b812fbdacc61221f732a61f451e5a67a334e271a634272d4fca2f537a2e4f84a
SUM_LIB=d960a565caa96bb4d0eb3e77a07206b41a2439d17f180ae841028acd8b00b328
READY=$T/ready-$AENEAS-$LEAN
if [ -f "$READY" ]; then echo "Proof tools are ready in $T"; exit 0; fi
if [ -n "$ONLY_ASK" ]; then echo "These proof tools are not in $T"; exit 1; fi
mkdir -p "$T"
command -v zstd >/dev/null || { echo "This needs zstd. On Ubuntu: sudo apt-get install zstd"; exit 1; }

D=$(mktemp -d "$T.XXXXXX") # next to $T, so big files never land on a small temporary disk
trap 'rm -rf -- "$D"' EXIT
get() { # url, sha256, file
  curl -fsSL --retry 3 -o "$D/$3" "$1"
  echo "$2  $D/$3" | sha256sum -c --quiet
}
L=$T/aeneas/backends/lean
mkdir -p "$T/aeneas" "$T/lean" "$L/.lake/build"
R=https://github.com/AeneasVerif/aeneas/releases/download/$AENEAS
get "$R/aeneas-linux-x86_64.tar.gz" $SUM_AENEAS aeneas
get "$R/lean-build-aeneas-x86_64-unknown-linux-gnu.tar.gz" $SUM_LIB lib
get "https://github.com/leanprover/lean4/releases/download/v$LEAN/lean-$LEAN-linux.tar.zst" $SUM_LEAN lean
tar xzf "$D/aeneas" -C "$T/aeneas"
tar xzf "$D/lib" -C "$L/.lake/build"
tar --zstd -xf "$D/lean" -C "$T/lean" --strip-components=1
export PATH="$T/lean/bin:$PATH" MATHLIB_CACHE_DIR="$D/mathlib"
cd "$L"
# Only the parts of the maths library that Aeneas uses. Without this shortcut, the last line
# compiles them.
mapfile -t PARTS < <(grep -rhoE 'import (all )?Mathlib[.A-Za-z0-9]*' --include='*.lean' --exclude-dir=.lake . | awk '{print $NF}' | sort -u)
lake exe cache get "${PARTS[@]}" || true
lake build Aeneas
touch "$READY"
echo "Proof tools are ready in $T"
