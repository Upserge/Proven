import Lean
/-! Reads `Proofs.lean` without running any of it, and refuses every kind of word that is not in `words.txt`.
Code in that file could put other rules in place of the written ones, or change what their words mean. Here,
nothing in it is carried out except `namespace`, `open`, `section` and `end`, which later words are read by.

A new proof may need a word that is not in the list yet. Add it only if it cannot run code that is written in
the file, such as `run_tac`, and cannot change what other words mean, such as `notation`.

Code can also be held in an ordinary value. Lean only runs such a value as the way to fill in an argument, which
takes the name `autoParam`, and making one takes names from `Lean`. So neither name may be used. -/
open Lean Parser Elab Command

def carried : List Name := [``Command.«namespace», ``Command.«open», ``Command.«section», ``Command.«end»]

/-- The first word that is not allowed, and where it is. -/
partial def refused (allowed : NameSet) (near : String.Pos.Raw) : Syntax → Option (Name × String.Pos.Raw)
  | stx@(.node _ kind args) =>
    let near := stx.getPos?.getD near
    if allowed.contains kind then args.findSome? (refused allowed near) else some (kind, near)
  | stx@(.ident _ _ name _) =>
    if name.components.any [`autoParam, `Lean].contains then some (name, stx.getPos?.getD near) else none
  | _ => none

unsafe def main (args : List String) : IO UInt32 := do
  let [path, words] := args | return 2
  let allowed := (← IO.FS.lines words).foldl (fun s w => s.insert w.toName) ({} : NameSet)
  let input := mkInputContext (← IO.FS.readFile path) path
  enableInitializersExecution
  initSearchPath (← findSysroot)
  let (header, parser, messages) ← parseHeader input
  let (env, messages) ← processHeader header {} messages input
  let mut state := Command.mkState env messages
  let mut parser := parser
  let mut stx : Syntax := header
  repeat
    if state.messages.hasErrors then
      for m in state.messages.toList do IO.println (← m.toString)
      return 1
    if let some (kind, pos) := refused allowed 0 stx then
      IO.println s!"{path}:{(input.fileMap.toPosition pos).line}: {kind} is not allowed, see proofs/Read.lean"
      return 1
    if carried.contains stx.getKind then
      let ctx := { fileName := path, fileMap := input.fileMap, snap? := none, cancelTk? := none }
      match ← (elabCommandTopLevel stx ctx |>.run state).toIO' with
      | .ok (_, after) => state := after
      | .error _ => IO.println s!"{path}: cannot be read"; return 1
    let scope := state.scopes.head!
    let (next, after, messages) := parseCommand input
      { env := state.env, options := scope.opts, currNamespace := scope.currNamespace, openDecls := scope.openDecls }
      parser state.messages
    if isTerminalCommand next && !messages.hasErrors then return 0
    stx := next
    parser := after
    state := { state with messages }
  return 1
