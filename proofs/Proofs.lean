import ProvenCore
/-!
# What the safety core promises

Search for "RULE". Those statements are the part to read and agree with; everything else is
checked by Lean. `ProvenCore.lean` is generated from the Rust code, so the rules are about that code.
-/
open Aeneas Aeneas.Std Result
namespace proven_core

/-! ## Shared vocabulary -/

/-- Everything that has happened so far, newest first, as (event, decision). -/
inductive History {S E A : Type} (step : S → E → Result (S × A)) (init : S) : List (E × A) → S → Prop
  | start : History step init [] init
  | next {h s e s' a} : History step init h s → step s e = ok (s', a) →
      History step init ((e, a) :: h) s'

/-- Something matching `begins` happened, and nothing matching `ends` has happened since. -/
def Since {X : Type} (h : List X) (begins ends : X → Prop) : Prop :=
  ∃ newer x older, h = newer ++ x :: older ∧ begins x ∧ ∀ y ∈ newer, ¬ ends y

theorem since_nil {X} {b n : X → Prop} : ¬ Since [] b n := by
  rintro ⟨a, x, o, h, _⟩; simp at h

theorem since_cons {X} {b n : X → Prop} {x : X} {h : List X} :
    Since (x :: h) b n ↔ b x ∨ (Since h b n ∧ ¬ n x) := by
  constructor
  · rintro ⟨newer, y, older, e, hb, hn⟩
    cases newer with
    | nil => simp at e; left; rw [e.1]; exact hb
    | cons z t =>
      simp at e; obtain ⟨rfl, rfl⟩ := e; right
      exact ⟨⟨t, y, older, rfl, hb, fun q hq => hn q (List.mem_cons_of_mem _ hq)⟩, hn x List.mem_cons_self⟩
  · rintro (hb | ⟨⟨newer, y, older, rfl, hb, hn⟩, hx⟩)
    · exact ⟨[], x, h, rfl, hb, by simp⟩
    · exact ⟨x :: newer, y, older, rfl, hb, by simpa using ⟨hx, hn⟩⟩

theorem spec_val {α} {m : Result α} {p : α → Prop} (h : WP.spec m p) : ∃ v, m = ok v ∧ p v := by
  cases m with
  | ret v => exact ⟨v, rfl, by simpa using h⟩
  | vis e k => simp at h
  | div => simp at h

theorem add_one {x y : Std.U32} (h : x < y) : ∃ z, x + 1#u32 = ok z ∧ z.val = x.val + 1 := by
  have hb : x.val + (1#u32).val ≤ U32.max := by scalar_tac
  obtain ⟨z, hz, hv⟩ := spec_val (U32.add_spec hb)
  exact ⟨z, hz, by simpa using hv⟩

theorem sub_one {x : Std.U32} (h : x > 0#u32) : ∃ z, x - 1#u32 = ok z ∧ z.val + 1 = x.val := by
  have hb : (1#u32).val ≤ x.val := by scalar_tac
  obtain ⟨z, hz, hv⟩ := spec_val (U32.sub_spec hb)
  exact ⟨z, hz, by scalar_tac⟩

/-! ## The list of pairs behaves like a set -/
namespace pairs

def toList : Pairs → List (Std.U64 × Std.U64)
  | .Nil => []
  | .Cons a b r => (a, b) :: toList r

theorem has_eq (p : Pairs) (a b) : has p a b = ok (decide ((a, b) ∈ toList p)) := by
  induction p with
  | Nil => rw [has]; simp [toList]
  | Cons x y r ih => rw [has, ih]; simp only [toList]; split <;> (try split) <;> simp_all [eq_comm]

open Classical in
theorem has_first_eq (p : Pairs) (a) : has_first p a = ok (decide (∃ b, (a, b) ∈ toList p)) := by
  induction p with
  | Nil => rw [has_first]; simp [toList]
  | Cons x y r ih => rw [has_first, ih]; simp only [toList]; split <;> simp_all [eq_comm]

theorem remove_eq (p : Pairs) (a b) :
    ∃ q, remove p a b = ok q ∧ ∀ x, x ∈ toList q ↔ x ∈ toList p ∧ x ≠ (a, b) := by
  induction p with
  | Nil => exact ⟨.Nil, by rw [remove], by simp [toList]⟩
  | Cons x y r ih =>
    obtain ⟨q, hq, hm⟩ := ih
    rw [remove, hq]; simp only [Std.bind_ok]
    split <;> (try split) <;> refine ⟨_, rfl, ?_⟩ <;> rintro ⟨u, v⟩ <;> simp only [toList, List.mem_cons, hm] <;>
      constructor <;> simp_all <;> grind

theorem remove_first_eq (p : Pairs) (a) :
    ∃ q, remove_first p a = ok q ∧ ∀ x, x ∈ toList q ↔ x ∈ toList p ∧ x.1 ≠ a := by
  induction p with
  | Nil => exact ⟨.Nil, by rw [remove_first], by simp [toList]⟩
  | Cons x y r ih =>
    obtain ⟨q, hq, hm⟩ := ih
    rw [remove_first, hq]; simp only [Std.bind_ok]
    split <;> refine ⟨_, rfl, ?_⟩ <;> rintro ⟨u, v⟩ <;> simp only [toList, List.mem_cons, hm] <;>
      constructor <;> simp_all <;> grind

theorem add_eq (p : Pairs) (a b) : add p a b = ok (.Cons a b p) := rfl
end pairs

/-! ## Tool requests -/
namespace approval
open pairs

/-- Events after which a request is no longer waiting. -/
def Ends (id : Std.U64) (x : Event × Action) : Prop :=
  match x.1 with
  | .Request i _ | .UserAllow i _ | .UserDeny i | .Cancel i => i = id
  | .Crash => True
  | .Unknown => False

def Waiting (h : List (Event × Action)) (id card : Std.U64) : Prop :=
  Since h (fun x => x.1 = .Request id card) (Ends id)

theorem facts (g : Gate) (e : Event) : ∃ g' a, step g e = ok (g', a) ∧
    (∀ i c, (i, c) ∈ toList g'.waiting ↔
      e = .Request i c ∨ ((i, c) ∈ toList g.waiting ∧ ¬ Ends i (e, a))) ∧
    (∀ p, a = .Allow p ↔ e = .UserAllow p.id p.card ∧ (p.id, p.card) ∈ toList g.waiting) := by
  cases e with
  | Request id card =>
    obtain ⟨q, hq, hm⟩ := remove_first_eq g.waiting id
    refine ⟨_, _, by simp only [step, hq, Std.bind_ok, add_eq]; rfl, ?_, by simp⟩
    intro i c; simp [toList, hm, Ends]; grind
  | UserAllow id card =>
    obtain ⟨q, hq, hm⟩ := remove_first_eq g.waiting id
    by_cases hw : (id, card) ∈ toList g.waiting
    · refine ⟨⟨q⟩, .Allow ⟨id, card⟩, by simp [step, has_eq, hq, hw], ?_, ?_⟩
      · intro i c; simp [hm, Ends]; grind
      · rintro ⟨i, c⟩; simp; grind
    · refine ⟨⟨q⟩, .Deny id, by simp [step, has_eq, hq, hw], ?_, ?_⟩
      · intro i c; simp [hm, Ends]; grind
      · rintro ⟨i, c⟩; simp; grind
  | UserDeny id =>
    obtain ⟨q, hq, hm⟩ := remove_first_eq g.waiting id
    refine ⟨_, _, by simp only [step, hq, Std.bind_ok]; rfl, ?_, by simp⟩
    intro i c; simp [hm, Ends]; grind
  | Cancel id =>
    obtain ⟨q, hq, hm⟩ := remove_first_eq g.waiting id
    refine ⟨_, _, by simp only [step, hq, Std.bind_ok]; rfl, ?_, by simp⟩
    intro i c; simp [hm, Ends]; grind
  | Crash => exact ⟨_, _, by simp only [step, add_eq, Std.bind_ok]; rfl, by simp [toList, Ends], by simp⟩
  | Unknown => exact ⟨_, _, by simp only [step, add_eq, Std.bind_ok]; rfl, by simp [Ends], by simp⟩

/-- RULE A1. The approval gate never crashes or gets stuck. -/
theorem never_fails (g : Gate) (e : Event) : ∃ r, step g e = ok r := by
  obtain ⟨g', a, h, _⟩ := facts g e; exact ⟨_, h⟩

theorem inv {init h g} (n : new = ok init) (H : History step init h g) :
    ∀ i c, (i, c) ∈ toList g.waiting ↔ Waiting h i c := by
  induction H with
  | start => simp [new] at n; subst n; simp [toList, Waiting, since_nil]
  | @next h g e g' a _ st ih =>
    obtain ⟨g2, a2, st2, m, _⟩ := facts g e
    rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
    intro i c; rw [m, Waiting, since_cons, ih]; rfl

/-- RULE A2. A tool request is approved exactly when the person allows it, for the exact card
    shown, while that request is still waiting. Nothing else is ever approved, and a valid click
    is never lost. -/
theorem approved_iff {init h g e g' a} (n : new = ok init) (H : History step init h g)
    (st : step g e = ok (g', a)) (p : Approval) :
    a = .Allow p ↔ e = .UserAllow p.id p.card ∧ Waiting h p.id p.card := by
  obtain ⟨g2, a2, st2, _, m⟩ := facts g e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [m, inv n H]
end approval

/-! ## Threads and messages in a project -/
namespace project

def Trusted (h : List (Event × Action)) : Prop :=
  Since h (fun x => x.1 = .TrustFolder) (fun x => x.1 = .DistrustFolder)

def Stopped (h : List (Event × Action)) : Prop :=
  Since h (fun x => x.1 = .StopAll) (fun x => x.1 = .Resume)

/-- Messages delivered since the person last spoke. -/
def sent : List (Event × Action) → Nat
  | [] => 0
  | (.UserSpoke, _) :: _ => 0
  | (_, .Deliver _) :: h => sent h + 1
  | _ :: h => sent h

theorem facts (p : Project) (e : Event) : ∃ p' a, step p e = ok (p', a) ∧
    p'.limit = p.limit ∧ p'.cap = p.cap ∧
    (p'.trusted = true ↔ e = .TrustFolder ∨ (p.trusted = true ∧ e ≠ .DistrustFolder)) ∧
    (p'.stopped = true ↔ e = .StopAll ∨ (p.stopped = true ∧ e ≠ .Resume)) ∧
    (p.running.val ≤ p.limit.val → p'.running.val ≤ p.limit.val) ∧
    (∀ t, a = .Start t ↔ e = .StartThread ∧ p.trusted = true ∧ p.stopped = false ∧ p.running.val < p.limit.val) ∧
    (∀ t, a = .Deliver t ↔ e = .SendMessage ∧ p.stopped = false ∧ 0 < p.left.val) ∧
    (e = .UserSpoke → p'.left = p.cap) ∧
    (e ≠ .UserSpoke → (∀ t, a = .Deliver t → p'.left.val + 1 = p.left.val) ∧
      ((∀ t, a ≠ .Deliver t) → p'.left = p.left)) := by
  cases e with
  | StartThread =>
    by_cases hc : p.trusted = true ∧ p.stopped = false ∧ p.running < p.limit
    · obtain ⟨h1, h2, h3⟩ := hc
      obtain ⟨z, hz, hv⟩ := add_one h3
      refine ⟨{ p with running := z }, .Start (), by simp [step, h1, h2, h3, hz], ?_⟩
      have : p.running.val < p.limit.val := by scalar_tac
      simp_all
    · refine ⟨p, .Refuse, by simp only [step]; split <;> (try split) <;> (try split) <;> simp_all, ?_⟩
      have hr : p.running.val < p.limit.val ↔ p.running < p.limit := by scalar_tac
      refine ⟨rfl, rfl, by simp, by simp, _root_.id, fun t => ⟨by simp, ?_⟩, by simp, by simp, by simp⟩
      rintro ⟨_, a, b, c⟩; exact absurd ⟨a, b, hr.1 c⟩ hc
  | ThreadEnded =>
    by_cases h : p.running > 0#u32
    · obtain ⟨z, hz, hv⟩ := sub_one h
      refine ⟨_, _, by simp only [step, h, hz, Std.bind_ok, ite_true]; rfl, ?_⟩
      simp; omega
    · exact ⟨_, _, by simp only [step, h, ite_false]; rfl, by simp⟩
  | SendMessage =>
    have hl : 0 < p.left.val ↔ p.left > 0#u32 := by scalar_tac
    by_cases hc : p.stopped = false ∧ p.left > 0#u32
    · obtain ⟨h2, h⟩ := hc
      obtain ⟨z, hz, hv⟩ := sub_one h
      refine ⟨{ p with left := z }, .Deliver (), by simp [step, h2, h, hz], ?_⟩
      simp_all
    · refine ⟨p, .Refuse, by simp only [step]; split <;> (try split) <;> simp_all, ?_⟩
      simp_all
  | _ => exact ⟨_, _, by simp only [step]; rfl, by simp⟩

/-- RULE P1. Project decisions never crash or get stuck. -/
theorem never_fails (p : Project) (e : Event) : ∃ r, step p e = ok r := by
  obtain ⟨g', a, h, _⟩ := facts p e; exact ⟨_, h⟩

theorem inv {init h p limit cap} (n : new limit cap = ok init) (H : History step init h p) :
    p.limit = limit ∧ p.cap = cap ∧ (p.trusted = true ↔ Trusted h) ∧ (p.stopped = true ↔ Stopped h) ∧
    p.running.val ≤ limit.val ∧ sent h + p.left.val = cap.val := by
  induction H with
  | start => simp [new] at n; subst n; simp [Trusted, Stopped, since_nil, sent]
  | @next h p e p' a _ st ih =>
    obtain ⟨p2, a2, st2, l, c, t, s, r, _, d, u, k⟩ := facts p e
    rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
    obtain ⟨il, ic, it, is, ir, im⟩ := ih
    refine ⟨by rw [l, il], by rw [c, ic], ?_, ?_, by rw [il] at r; exact r ir, ?_⟩
    · rw [t, Trusted, since_cons, it]; rfl
    · rw [s, Stopped, since_cons, is]; rfl
    · by_cases he : e = .UserSpoke
      · subst he; simp [sent, u rfl, ic]
      · obtain ⟨k1, k2⟩ := k he
        cases a with
        | Deliver m =>
          have := k1 m rfl
          have hs : sent ((e, .Deliver m) :: h) = sent h + 1 := by cases e <;> simp_all [sent]
          omega
        | _ =>
          have := k2 (by simp)
          rw [this]
          cases e <;> simp_all [sent]

/-- RULE P2. A thread starts exactly when one is asked for, the folder is trusted right now,
    "stop everything" is not in force and there is room under the limit. -/
theorem starts_iff {init h p e p' a limit cap} (n : new limit cap = ok init) (H : History step init h p)
    (st : step p e = ok (p', a)) (t : StartPermit) :
    a = .Start t ↔ e = .StartThread ∧ Trusted h ∧ ¬ Stopped h ∧ p.running.val < limit.val := by
  obtain ⟨p2, a2, st2, _, _, _, _, _, m, _⟩ := facts p e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  obtain ⟨il, _, it, is, _⟩ := inv n H
  rw [m, il, it, ← is]; simp

/-- RULE P3. The number of running threads never goes over the limit. -/
theorem limit_holds {init h p limit cap} (n : new limit cap = ok init) (H : History step init h p) :
    p.running.val ≤ limit.val := (inv n H).2.2.2.2.1

/-- RULE P4. Between two things the person says, at most `cap` messages are delivered, so a
    message loop always stops. -/
theorem loops_stop {init h p limit cap} (n : new limit cap = ok init) (H : History step init h p) :
    sent h ≤ cap.val := by have := (inv n H).2.2.2.2.2; omega

/-- RULE P5. After "stop everything", no message is delivered until the person resumes. -/
theorem stop_holds {init h p e p' t limit cap} (n : new limit cap = ok init) (H : History step init h p)
    (st : step p e = ok (p', .Deliver t)) : ¬ Stopped h := by
  obtain ⟨p2, a2, st2, _, _, _, _, _, _, m, _⟩ := facts p e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [← (inv n H).2.2.2.1]; have := (m t).1 rfl; simp [this]
end project

/-! ## Reading another project's memory -/
namespace memory
open pairs

def Granted (h : List (Event × Action)) (reader owner : Std.U64) : Prop :=
  Since h (fun x => x.1 = .UserGrant reader owner) (fun x => x.1 = .UserRevoke reader owner)

theorem facts (g : Grants) (e : Event) : ∃ g' a, step g e = ok (g', a) ∧
    (∀ r o, (r, o) ∈ toList g'.given ↔
      e = .UserGrant r o ∨ ((r, o) ∈ toList g.given ∧ e ≠ .UserRevoke r o)) ∧
    (∀ p, a = .Read p ↔ ∃ r, e = .Read r p.owner ∧ (r = p.owner ∨ (r, p.owner) ∈ toList g.given)) := by
  cases e with
  | UserGrant r o => exact ⟨_, _, by simp only [step, add_eq, Std.bind_ok]; rfl, by intro i c; simp [toList]; grind, by simp⟩
  | UserRevoke r o =>
    obtain ⟨q, hq, hm⟩ := remove_eq g.given r o
    refine ⟨_, _, by simp only [step, hq, Std.bind_ok]; rfl, ?_, by simp⟩
    intro i c; simp [hm]; grind
  | Read r o =>
    by_cases h1 : r = o
    · exact ⟨g, .Read ⟨o⟩, by simp [step, h1], by simp, by rintro ⟨x⟩; simp; grind⟩
    · by_cases h2 : (r, o) ∈ toList g.given
      · exact ⟨g, .Read ⟨o⟩, by simp [step, h1, has_eq, h2], by simp, by rintro ⟨x⟩; simp; grind⟩
      · exact ⟨g, .Refuse, by simp [step, h1, has_eq, h2], by simp, by rintro ⟨x⟩; simp; grind⟩

/-- RULE M1. Memory decisions never crash or get stuck. -/
theorem never_fails (g : Grants) (e : Event) : ∃ r, step g e = ok r := by
  obtain ⟨g', a, h, _⟩ := facts g e; exact ⟨_, h⟩

theorem inv {init h g} (n : new = ok init) (H : History step init h g) :
    ∀ r o, (r, o) ∈ toList g.given ↔ Granted h r o := by
  induction H with
  | start => simp [new] at n; subst n; simp [toList, Granted, since_nil]
  | @next h g e g' a _ st ih =>
    obtain ⟨g2, a2, st2, m, _⟩ := facts g e
    rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
    intro i c; rw [m, Granted, since_cons, ih]; rfl

/-- RULE M2. A project reads a memory exactly when it is its own, or when the person granted that
    reader access to that owner and has not taken it back. -/
theorem read_iff {init h g reader owner g' a} (n : new = ok init) (H : History step init h g)
    (st : step g (.Read reader owner) = ok (g', a)) (p : ReadPermit) :
    a = .Read p ↔ p.owner = owner ∧ (reader = owner ∨ Granted h reader owner) := by
  obtain ⟨g2, a2, st2, _, m⟩ := facts g (.Read reader owner)
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [m]; simp only [inv n H]; simp; grind
end memory

/-! ## One program per chat -/
namespace chats
open pairs

/-- This holder was given the chat and has not closed it. -/
def Holds (h : List (Event × Action)) (chat holder : Std.U64) : Prop :=
  Since h (fun x => x = (.Open chat holder, .Opened ⟨chat, holder⟩)) (fun x => x.1 = .Close chat holder)

theorem facts (g : Chats) (e : Event) : ∃ g' a, step g e = ok (g', a) ∧
    (∀ c w, (c, w) ∈ toList g'.open ↔
      (e, a) = (.Open c w, .Opened ⟨c, w⟩) ∨ ((c, w) ∈ toList g.open ∧ e ≠ .Close c w)) ∧
    (∀ p, a = .Opened p ↔ e = .Open p.chat p.holder ∧ ¬ ∃ w, (p.chat, w) ∈ toList g.open) := by
  cases e with
  | Open c w =>
    by_cases h : ∃ b, (c, b) ∈ toList g.open
    · exact ⟨g, .Busy, by simp [step, has_first_eq, h], by simp, by rintro ⟨x, y⟩; simp; grind⟩
    · exact ⟨⟨.Cons c w g.open⟩, .Opened ⟨c, w⟩, by simp [step, has_first_eq, h, add_eq],
        by intro i j; simp [toList]; grind, by rintro ⟨x, y⟩; simp; grind⟩
  | Close c w =>
    obtain ⟨q, hq, hm⟩ := remove_eq g.open c w
    refine ⟨_, _, by simp only [step, hq, Std.bind_ok]; rfl, ?_, by simp⟩
    intro i j; simp [hm]; grind

/-- RULE C1. Chat locking never crashes or gets stuck. -/
theorem never_fails (g : Chats) (e : Event) : ∃ r, step g e = ok r := by
  obtain ⟨g', a, h, _⟩ := facts g e; exact ⟨_, h⟩

theorem inv {init h g} (n : new = ok init) (H : History step init h g) :
    ∀ c w, (c, w) ∈ toList g.open ↔ Holds h c w := by
  induction H with
  | start => simp [new] at n; subst n; simp [toList, Holds, since_nil]
  | @next h g e g' a _ st ih =>
    obtain ⟨g2, a2, st2, m, _⟩ := facts g e
    rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
    intro i c; rw [m, Holds, since_cons, ih]; rfl

/-- RULE C2. A chat is opened exactly when it is asked for and nobody is holding it. -/
theorem opened_iff {init h g e g' a} (n : new = ok init) (H : History step init h g)
    (st : step g e = ok (g', a)) (p : ChatPermit) :
    a = .Opened p ↔ e = .Open p.chat p.holder ∧ ¬ ∃ w, Holds h p.chat w := by
  obtain ⟨g2, a2, st2, _, m⟩ := facts g e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [m]; simp only [inv n H]
end chats

/-! ## Saving and deleting chats -/
namespace history
open pairs

/-- This thread was let onto the chat and its program has not exited. -/
def Running (h : List (Event × Action)) (chat thread : Std.U64) : Prop :=
  Since h (fun x => x = (.Begin chat thread, .Nothing)) (fun x => x.1 = .End chat thread)

/-- The person asked to delete this chat, and that was allowed. -/
def Deleted (h : List (Event × Action)) (chat : Std.U64) : Prop :=
  (.UserDelete chat, .Delete ⟨chat⟩) ∈ h

theorem facts (g : History) (e : Event) : ∃ g' a, step g e = ok (g', a) ∧
    (∀ c t, (c, t) ∈ toList g'.running ↔
      (e, a) = (.Begin c t, .Nothing) ∨ ((c, t) ∈ toList g.running ∧ e ≠ .End c t)) ∧
    (∀ c, (∃ x, (c, x) ∈ toList g'.deleted) ↔
      (e, a) = (.UserDelete c, .Delete ⟨c⟩) ∨ ∃ x, (c, x) ∈ toList g.deleted) ∧
    (∀ c t, e = .Begin c t → (a = .Nothing ↔
      (¬ ∃ x, (c, x) ∈ toList g.deleted) ∧ ¬ ∃ x, (c, x) ∈ toList g.running)) ∧
    (∀ p, a = .Save p ↔ e = .Save p.chat p.thread ∧ (p.chat, p.thread) ∈ toList g.running) ∧
    (∀ p, a = .Delete p ↔ e = .UserDelete p.chat ∧ ¬ ∃ t, (p.chat, t) ∈ toList g.running) := by
  cases e with
  | Begin c t =>
    by_cases hd : ∃ b, (c, b) ∈ toList g.deleted
    · exact ⟨g, .Refuse, by simp [step, has_first_eq, hd], by simp, by simp, by simp; grind, by simp, by simp⟩
    · by_cases hr : ∃ b, (c, b) ∈ toList g.running
      · exact ⟨g, .Refuse, by simp [step, has_first_eq, hd, hr], by simp, by simp, by simp; grind, by simp, by simp⟩
      · exact ⟨{ g with running := .Cons c t g.running }, .Nothing,
          by simp [step, has_first_eq, hd, hr, add_eq],
          by intro i j; simp [toList]; grind, by simp, by simp; grind, by simp, by simp⟩
  | Save c t =>
    by_cases hr : (c, t) ∈ toList g.running
    · exact ⟨g, .Save ⟨c, t⟩, by simp [step, has_eq, hr], by simp, by simp, by simp,
        by rintro ⟨x, y⟩; simp; grind, by simp⟩
    · exact ⟨g, .Refuse, by simp [step, has_eq, hr], by simp, by simp, by simp,
        by rintro ⟨x, y⟩; simp; grind, by simp⟩
  | End c t =>
    obtain ⟨q, hq, hm⟩ := remove_eq g.running c t
    refine ⟨_, _, by simp only [step, hq, Std.bind_ok]; rfl, ?_, by simp, by simp, by simp, by simp⟩
    intro i j; simp [hm]; grind
  | UserDelete c =>
    by_cases hr : ∃ b, (c, b) ∈ toList g.running
    · exact ⟨g, .Refuse, by simp [step, has_first_eq, hr], by simp, by simp, by simp, by simp,
        by rintro ⟨x⟩; simp; grind⟩
    · exact ⟨{ g with deleted := .Cons c c g.deleted }, .Delete ⟨c⟩, by simp [step, has_first_eq, hr, add_eq],
        by simp, by intro i; simp [toList]; grind, by simp, by simp, by rintro ⟨x⟩; simp; grind⟩

/-- RULE H1. Decisions about saving and deleting never crash or get stuck. -/
theorem never_fails (g : History) (e : Event) : ∃ r, step g e = ok r := by
  obtain ⟨g', a, h, _⟩ := facts g e; exact ⟨_, h⟩

theorem inv {init h g} (n : new = ok init) (H : proven_core.History step init h g) :
    (∀ c t, (c, t) ∈ toList g.running ↔ Running h c t) ∧
    (∀ c, (∃ x, (c, x) ∈ toList g.deleted) ↔ Deleted h c) ∧
    (∀ c t, Running h c t → ¬ Deleted h c) := by
  induction H with
  | start => simp [new] at n; subst n; simp [toList, Running, Deleted, since_nil]
  | @next h g e g' a _ st ih =>
    obtain ⟨g2, a2, st2, r, d, b, _, x⟩ := facts g e
    rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
    obtain ⟨ir, id, ix⟩ := ih
    have r' : ∀ c t, (c, t) ∈ toList g'.running ↔ Running ((e, a) :: h) c t := by
      intro c t; rw [r, Running, since_cons, ir]; rfl
    have d' : ∀ c, (∃ y, (c, y) ∈ toList g'.deleted) ↔ Deleted ((e, a) :: h) c := by
      intro c; rw [d, id]; simp [Deleted, eq_comm]
    refine ⟨r', d', ?_⟩
    intro c t hr hd
    rw [← r', r] at hr; rw [← d', d] at hd
    rcases hr with hr | ⟨hr, _⟩ <;> rcases hd with hd | hd
    · simp at hr hd; simp [hr.1] at hd
    · simp at hr; exact ((b c t hr.1).1 hr.2).1 hd
    · simp at hd; exact ((x ⟨c⟩).1 hd.2).2 ⟨t, hr⟩
    · exact ix c t ((ir c t).1 hr) ((id c).1 hd)

/-- RULE H2. A thread is let onto a chat exactly when the chat is not deleted and no thread is
    running it. -/
theorem begins_iff {init h g chat thread g' a} (n : new = ok init) (H : proven_core.History step init h g)
    (st : step g (.Begin chat thread) = ok (g', a)) :
    a = .Nothing ↔ ¬ Deleted h chat ∧ ¬ ∃ t, Running h chat t := by
  obtain ⟨g2, a2, st2, _, _, b, _⟩ := facts g (.Begin chat thread)
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [b _ _ rfl, (inv n H).2.1]; simp only [(inv n H).1]

/-- RULE H3. Something is saved to a chat exactly when it comes from the thread that is running it. -/
theorem saved_iff {init h g e g' a} (n : new = ok init) (H : proven_core.History step init h g)
    (st : step g e = ok (g', a)) (p : SavePermit) :
    a = .Save p ↔ e = .Save p.chat p.thread ∧ Running h p.chat p.thread := by
  obtain ⟨g2, a2, st2, _, _, _, s, _⟩ := facts g e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [s, (inv n H).1]

/-- RULE H4. A chat is deleted exactly when the person asks and no thread is running it. -/
theorem deleted_iff {init h g e g' a} (n : new = ok init) (H : proven_core.History step init h g)
    (st : step g e = ok (g', a)) (p : DeletePermit) :
    a = .Delete p ↔ e = .UserDelete p.chat ∧ ¬ ∃ t, Running h p.chat t := by
  obtain ⟨g2, a2, st2, _, _, _, _, d⟩ := facts g e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [d]; simp only [(inv n H).1]

/-- RULE H5. A deleted chat never comes back: nothing is ever saved to it again. -/
theorem stays_deleted {init h g e g' p} (n : new = ok init) (H : proven_core.History step init h g)
    (st : step g e = ok (g', .Save p)) : ¬ Deleted h p.chat :=
  (inv n H).2.2 _ _ ((saved_iff n H st p).1 rfl).2
end history
end proven_core
