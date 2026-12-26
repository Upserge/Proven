#!/usr/bin/env bash
# Downloads the exact proof tools this project uses into $1 (default: ~/.cache/proven-tools).
# Linux x86-64 only. The first run compiles or downloads a large maths library.
set -euo pipefail
T=${1:-$HOME/.cache/proven-tools}
AENEAS=nightly-2026.12.26-b8ec57b
LEAN=4.38.0-rc2
SUM_AENEAS=7e66d524375d1f2e6fa2a577891bd81bbdb009dae04f8397f44aa30267858655
SUM_LEAN=b812fbdacc61221f732a61f451e5a67a334e271a634272d4fca2f537a2e4f84a
SUM_LIB=d960a565caa96bb4d0eb3e77a07206b41a2439d17f180ae841028acd8b00b328
get() { # url, sha256, file
  [ -f "$3" ] || curl -fsSL --retry 3 -o "$3.part" "$1"
  [ -f "$3" ] || mv "$3.part" "$3"
  echo "$2  $3" | sha256sum -c --quiet
}
mkdir -p "$T"/{dl,aeneas,lean}
R=https://github.com/AeneasVerif/aeneas/releases/download/$AENEAS
get "$R/aeneas-linux-x86_64.tar.gz" $SUM_AENEAS "$T/dl/aeneas-$AENEAS.tgz"
get "$R/lean-build-aeneas-x86_64-unknown-linux-gnu.tar.gz" $SUM_LIB "$T/dl/lib-$AENEAS.tgz"
get "https://github.com/leanprover/lean4/releases/download/v$LEAN/lean-$LEAN-linux.tar.zst" $SUM_LEAN "$T/dl/lean-$LEAN.tzst"
tar xzf "$T/dl/aeneas-$AENEAS.tgz" -C "$T/aeneas"
[ -x "$T/lean/bin/lean" ] || tar --zstd -xf "$T/dl/lean-$LEAN.tzst" -C "$T/lean" --strip-components=1
if [ ! -f "$T/lib-ready-$AENEAS" ]; then
  export PATH="$T/lean/bin:$PATH"
  L="$T/aeneas/backends/lean"
  mkdir -p "$L/.lake/build"
  tar xzf "$T/dl/lib-$AENEAS.tgz" -C "$L/.lake/build"
  # The download is only a shortcut: without it, the next line compiles the library.
  (cd "$L" && (lake exe cache get || true) && lake build Aeneas)
  touch "$T/lib-ready-$AENEAS"
fi
echo "Proof tools are ready in $T"
