#!/usr/bin/env bash
# Uses the real app on a Mac the way a person would, with a stand-in for claude. Takes the folder with
# Proven.app and the stand-in. Pictures go to the folder "shots".
set -euo pipefail
app=$1/Proven.app stand_in=$2
tests=$(cd "$(dirname "$0")" && pwd)
here=$(cd "$(mktemp -d)" && pwd -P)
mkdir -p shots "$here/bin" "$here/shell" "$here/project/docs"
cp "$stand_in" "$here/bin/claude"
echo words >"$here/project/docs/report.md"
# Only the person's shell knows where claude is. The app has to ask it.
printf 'echo Welcome\nexport PATH="%s/bin:$PATH"\n' "$here" >"$here/shell/.zprofile"
# GitHub's computers set this for everyone. Macs do not.
echo 'unset LANG LC_ALL LC_CTYPE' >"$here/shell/.zlogin"
swiftc -O "$tests/hands.swift" -o "$here/hands"

hands() { "$here/hands" "$@" || { shot missing; "$here/hands" all | head -150; echo "Line ${BASH_LINENO[0]}: $*"; exit 1; }; }
shot() { screencapture -x "shots/$1.png" || true; }
running() { pgrep -f "$app/Contents/MacOS/$1" >/dev/null; }
gone() { for _ in {1..75}; do running "$1" || return 0; sleep 0.2; done; echo "$1 still runs"; exit 1; }
start() {
  # As the Finder does it: `open` hands on what it was told itself, and the Finder was told almost nothing.
  env -i HOME="$HOME" USER="$USER" TMPDIR="$TMPDIR" PATH=/usr/bin:/bin:/usr/sbin:/sbin \
    open -n "$app" --env "PROVEN_HOME=$here/home" --env "ZDOTDIR=$here/shell" --env SHELL=/bin/zsh
}
trap 'pkill -f "$app/Contents/MacOS/" || true; rm -rf -- "$here"' EXIT

start
hands press 'Folder: *'
hands press 'Folder path'
hands type "$here/project"
hands key 36
hands press Message
hands type 'Why does export fail?'
shot 1-new
hands key 36
hands press 'Trust and start'
hands find 'Allow once' && shot 2-card
hands press 'Allow once'
hands find 'All 12 tests pass now.' && shot 3-allowed

# The keys of a Mac. Control+C goes to the program in the terminal, and Command+V does not.
hands key 50 control
hands find 'Close the panel'
sleep 2
hands type 'sleep 100'
hands key 36
sleep 1
hands key 8 control
hands type 'echo it "stopped $?"'
hands key 36
hands find '*it stopped 130*' && shot 4-terminal
hands key 50 control
hands key 43 command
hands find 'Appearance*' && shot 5-settings
hands key 53
hands key 44 command
hands find 'Show or hide the terminal' && shot 6-shortcuts
hands key 53

# Quitting leaves Claude in the background, and the chat is there again.
hands key 12 command
gone proven-window
running proven-engine || { echo "the background process ended too"; exit 1; }
start
hands find 'Why does export fail?*' && shot 7-again
# What the person's shell did not set is as in Terminal.
ps -Eww -o command= -p "$(pgrep -f "$app/Contents/MacOS/proven-engine")" | grep -q ' LC_CTYPE=UTF-8' ||
  { echo "claude would not know the person's letters"; exit 1; }

# A newer copy takes the place of this one, while a chat still runs in the old one.
hands key 12 command
gone proven-window
old=$(pgrep -f "$app/Contents/MacOS/proven-engine")
cp -R "$app" "$here/new.app"
rm -rf "$app"
mv "$here/new.app" "$app"
start
hands press 'End chats'
hands find 'Why does export fail?*' && shot 8-replaced
for _ in {1..75}; do kill -0 "$old" 2>/dev/null || break; sleep 0.2; done
kill -0 "$old" 2>/dev/null && { echo "the old background process still runs"; exit 1; }
for _ in {1..75}; do running proven-engine && break; sleep 0.2; done
running proven-engine || { echo "no new background process"; exit 1; }
# As the Dock does it.
osascript -e 'tell application id "io.github.upserge.proven" to quit'
gone proven-window
# With no window and no chat that works, the background process goes too.
echo "Everything worked."
