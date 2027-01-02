# Try Proven on a Mac

Any Mac with macOS 11 or newer. Use a personal Mac, unless work has approved this. It uses your own Claude account, so it counts towards your normal usage.

`claude` has to be installed and signed in: run it once in Terminal.

## Build it on your Mac

This takes a few minutes, and macOS opens the result without a warning. It needs Apple's command line tools (`xcode-select --install`) and [Rust](https://rustup.rs). In the folder of this repository:

```
release/mac.sh --install
```

This puts Proven in Applications and opens it. To get a newer version, quit Proven, run `git pull` and then the same line.

## Or download it

1. Sign in to GitHub and open the newest green run of [Checks](https://github.com/Upserge/Proven/actions/workflows/checks.yml?query=branch%3Amain) on `main`. At the bottom, download **proven-mac**.
2. Open the zip file, then `Proven.dmg`, and drag Proven to Applications. If you have an older version, quit it first and choose **Replace**.
3. Open Proven. It is not signed by a developer that Apple knows, so macOS refuses. Open **System Settings**, **Privacy & Security**, and press **Open Anyway** next to Proven. This is only needed once for each version. A Mac that is managed by work may not allow it.

Chats go on in the background when you quit. If some still run in the old version, the new one says so and offers to end them. They stay saved.

## Test

The table in [try-on-windows.md](try-on-windows.md) works here too, with Command instead of Ctrl. macOS asks before Proven or Claude may read folders such as Documents and Desktop, and asks again after each new version.

To remove it, quit it and delete it from Applications. Your chats, notes and settings are in `~/Library/Application Support/Proven`.
