# Could Proven be written in Blood?

An experiment, not part of Proven. It is the same small piece of Proven twice: start `claude`, show its
reply as it comes, and ask before it uses a tool.

- `slice/` is in [Blood](https://github.com/anomalyco/blood) 0.0.30. It has its own copy of the approval gate.
- `rust/` is in Rust, on Proven's own gate from `crates/core`.
- `mutants.py` breaks the Blood version in 12 ways and checks that Blood notices.
- `try.py` plays the same conversations with both versions, compares them and times them.

`slice/gate_tests.blood` tries every state the gate can reach with three requests and three cards.
Proven's Lean proof covers every number of requests, so this is a weaker promise.
