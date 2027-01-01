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
