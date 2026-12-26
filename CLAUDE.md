# Working on Proven

- Decisions about what Claude may do belong in `crates/core`, with a rule in `proofs/Proofs.lean` and its name in `proofs/rules.txt`. Add a deliberate bug to `proofs/mutants.py` for each new rule.
- `crates/core` has no files, network, clock, threads or `unsafe`. Keep it to simple recursion and matches, so it can be translated.
- Never weaken a rule, remove a line from `rules.txt`, or skip a check to make a change pass. Say what is in the way instead.
- `proofs/ProvenCore.lean` is generated. Never edit it.
- When `claude` sends something unknown, refuse it and carry on. Never treat it as permission.
- Windows is the first platform. Code that differs by platform needs a test that runs on both.
- Write message definitions from observed traffic. Do not copy Anthropic's Agent SDK.
