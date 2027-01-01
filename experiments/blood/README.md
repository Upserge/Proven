# Could Proven be written in Blood?

An experiment, not part of Proven. It is the same small piece of Proven twice: start `claude`, show its
reply as it comes, and ask before it uses a tool.

- `slice/` is in [Blood](https://github.com/anomalyco/blood) 0.0.30. It has its own copy of the approval gate.
- `rust/` is in Rust, on Proven's own gate from `crates/core`.
- `line/` is the program of the slice, for a terminal.
- `window/` is one chat screen in Blood's own window library, on the same slice: the conversation with its
  Markdown, the message box and the permission card. `compare.ps1` uses it and Proven's present window on
  Windows in the same way, takes pictures of both and measures them.
- `mutants.py` breaks the Blood version in 16 ways and checks that Blood notices.
- `try.py` plays the same conversations with both versions, compares them and times them.

`slice/gate_tests.blood` tries every state the gate can reach with three requests and three cards.
Proven's Lean proof covers every number of requests, so this is a weaker promise.

What `window/` leaves out: everything around one chat (saved chats, several at once, settings, files, the
terminal, the browser, updates), opening links, copying text from a reply, and dark colours.

What came of it, with Blood 0.0.30 on Windows, on GitHub's computers without a graphics card and on a PC with one:

- The two windows look almost the same, and the Blood one needs a tenth of the space on disk (2.4 and 21.8 MB).
- Without a graphics card the Blood window keeps more than two processor cores busy while a reply comes (about
  230% and 6% of one core), and takes about 100 MB of memory when new, where the present one takes 8.
- On a PC with an RTX 4070 Ti SUPER and a Core i7-14700K, that processor use is fine (5.2% and 9.6%). It shows
  its window later (209 and 38 ms) and takes 188 MB when new, where the present one takes 8. The present
  window's engine is a program of its own and is not counted. It took about 2.5 MB on GitHub's computers.
- A screen reader gets a paragraph with bold words or links in pieces, and new parts of the screen out of order.
  The library does not tell it about news on Windows, such as a new permission card.
- The library has no text with more than one style, no text that can be selected except in a field, and no
  command to keep the end of a list in view. `window/screen.blood` and `window/main.blood` work around the first
  and the last.
