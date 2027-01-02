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

/-! ## Facts shared between chats -/
namespace facts
open pairs

/-- The chat has read the web or a connected tool at some point, or was given a message by a chat for
    which this held at that time. -/
def Outside : List (Event × Action) → Std.U64 → Prop
  | [], _ => False
  | (e, a) :: h, chat => e = .ReadOutside chat ∨
      (∃ sender p, e = .Message sender chat ∧ a = .Pass p ∧ Outside h sender) ∨ Outside h chat

/-- The main chat started this chat, and that was allowed. -/
def Team (h : List (Event × Action)) (chat main : Std.U64) : Prop :=
  (.Starts main chat, .Joined) ∈ h

/-- After these, a fact no longer waits for the person. -/
def WaitEnds (fact : Std.U64) (x : Event × Action) : Prop :=
  match x with
  | (.ChatSaves _ f _, _) | (.UserSaves f _, _) | (.Remove f, _) | (.UserApproves f _, .Shared) => f = fact
  | _ => False

/-- The fact was held for the person, who has not dealt with it yet. -/
def Waiting (h : List (Event × Action)) (fact project : Std.U64) : Prop :=
  Since h (fun x => ∃ chat, x = (.ChatSaves chat fact project, .Waits)) (WaitEnds fact)

/-- After these, a fact is no longer in use. -/
def UseEnds (fact : Std.U64) (x : Event × Action) : Prop :=
  match x with
  | (.ChatSaves _ f _, _) | (.UserSaves f _, _) | (.Remove f, _) | (.Replace f _ _, .Replaced) => f = fact
  | _ => False

/-- The fact came into use in this project, and has not been removed or replaced since. -/
def InUse (h : List (Event × Action)) (fact project : Std.U64) : Prop :=
  Since h (fun x => x = (.UserSaves fact project, .Shared) ∨ x = (.UserApproves fact project, .Shared) ∨
    ∃ chat, x = (.ChatSaves chat fact project, .Shared)) (UseEnds fact)

theorem facts (s : Facts) (e : Event) : ∃ s' a, step s e = ok (s', a) ∧
    (∀ c, (∃ b, (c, b) ∈ toList s'.outside) ↔ e = .ReadOutside c ∨
      (∃ o p, e = .Message o c ∧ a = .Pass p ∧ ∃ b, (o, b) ∈ toList s.outside) ∨
      ∃ b, (c, b) ∈ toList s.outside) ∧
    (∀ f p, (f, p) ∈ toList s'.waiting ↔
      (∃ c, (e, a) = (.ChatSaves c f p, .Waits)) ∨ ((f, p) ∈ toList s.waiting ∧ ¬ WaitEnds f (e, a))) ∧
    (∀ f p, (f, p) ∈ toList s'.shared ↔
      ((e, a) = (.UserSaves f p, .Shared) ∨ (e, a) = (.UserApproves f p, .Shared) ∨
        ∃ c, (e, a) = (.ChatSaves c f p, .Shared)) ∨ ((f, p) ∈ toList s.shared ∧ ¬ UseEnds f (e, a))) ∧
    (∀ c f p, e = .ChatSaves c f p → (a = .Waits ↔ ∃ b, (c, b) ∈ toList s.outside) ∧
      (a = .Shared ↔ ¬ ∃ b, (c, b) ∈ toList s.outside)) ∧
    (∀ f p, e = .UserApproves f p → (a = .Shared ↔ (f, p) ∈ toList s.waiting)) ∧
    (∀ o n p, e = .Replace o n p →
      (a = .Replaced ↔ o ≠ n ∧ (n, p) ∈ toList s.shared ∧ (o, p) ∈ toList s.shared)) ∧
    (∀ q, a = .Give q ↔ ∃ t, e = .Give q.fact t ∧ (q.fact, t.owner) ∈ toList s.shared) ∧
    (∀ c m, (c, m) ∈ toList s'.team ↔ (e, a) = (.Starts m c, .Joined) ∨ (c, m) ∈ toList s.team) ∧
    (∀ m c, e = .Starts m c → (a = .Joined ↔ m ≠ c ∧ (¬ ∃ x, (m, x) ∈ toList s.team) ∧
      ¬ ∃ x, (c, x) ∈ toList s.team)) ∧
    (∀ q, a = .Pass q ↔ e = .Message q.«from» q.to ∧ q.«from» ≠ q.to) := by
  cases e with
  | ReadOutside c =>
    exact ⟨_, _, by simp only [step, add_eq, Std.bind_ok]; rfl, by intro i; simp [toList]; grind,
      by simp [WaitEnds], by simp [UseEnds], by simp, by simp, by simp, by simp, by simp, by simp, by simp⟩
  | ChatSaves c f p =>
    obtain ⟨w, hw, mw⟩ := remove_first_eq s.waiting f
    obtain ⟨u, hu, mu⟩ := remove_first_eq s.shared f
    by_cases h : ∃ b, (c, b) ∈ toList s.outside
    · refine ⟨⟨s.outside, .Cons f p w, u, s.team⟩, .Waits, by simp [step, hw, hu, has_first_eq, h, add_eq], by simp,
        ?_, ?_, ?_, by simp, by simp, by simp, by simp, by simp, by simp⟩
      · intro i j; simp [toList, mw, WaitEnds]; grind
      · intro i j; simp [mu, UseEnds]; grind
      · intro _ _ _ he; simp at he; obtain ⟨rfl, _, _⟩ := he; simpa using h
    · refine ⟨⟨s.outside, w, .Cons f p u, s.team⟩, .Shared, by simp [step, hw, hu, has_first_eq, h, add_eq], by simp,
        ?_, ?_, ?_, by simp, by simp, by simp, by simp, by simp, by simp⟩
      · intro i j; simp [mw, WaitEnds]; grind
      · intro i j; simp [toList, mu, UseEnds]; grind
      · intro _ _ _ he; simp at he; obtain ⟨rfl, _, _⟩ := he; simpa using h
  | UserSaves f p =>
    obtain ⟨w, hw, mw⟩ := remove_first_eq s.waiting f
    obtain ⟨u, hu, mu⟩ := remove_first_eq s.shared f
    refine ⟨⟨s.outside, w, .Cons f p u, s.team⟩, .Shared, by simp [step, hw, hu, add_eq], by simp,
      ?_, ?_, by simp, by simp, by simp, by simp, by simp, by simp, by simp⟩
    · intro i j; simp [mw, WaitEnds]; grind
    · intro i j; simp [toList, mu, UseEnds]; grind
  | UserApproves f p =>
    obtain ⟨w, hw, mw⟩ := remove_first_eq s.waiting f
    by_cases h : (f, p) ∈ toList s.waiting
    · refine ⟨⟨s.outside, w, .Cons f p s.shared, s.team⟩, .Shared, by simp [step, has_eq, h, hw, add_eq], by simp,
        ?_, ?_, by simp, ?_, by simp, by simp, by simp, by simp, by simp⟩
      · intro i j; simp [mw, WaitEnds]; grind
      · intro i j; simp [toList, UseEnds]; grind
      · intro _ _ he; simp at he; obtain ⟨rfl, rfl⟩ := he; simpa using h
    · refine ⟨s, .Refuse, by simp [step, has_eq, h], by simp, by simp [WaitEnds], by simp [UseEnds],
        by simp, ?_, by simp, by simp, by simp, by simp, by simp⟩
      intro _ _ he; simp at he; obtain ⟨rfl, rfl⟩ := he; simpa using h
  | Remove f =>
    obtain ⟨w, hw, mw⟩ := remove_first_eq s.waiting f
    obtain ⟨u, hu, mu⟩ := remove_first_eq s.shared f
    refine ⟨⟨s.outside, w, u, s.team⟩, .Nothing, by simp [step, hw, hu], by simp,
      ?_, ?_, by simp, by simp, by simp, by simp, by simp, by simp, by simp⟩
    · intro i j; simp [mw, WaitEnds]; grind
    · intro i j; simp [mu, UseEnds]; grind
  | Replace o n p =>
    obtain ⟨u, hu, mu⟩ := remove_first_eq s.shared o
    by_cases h : o ≠ n ∧ (n, p) ∈ toList s.shared ∧ (o, p) ∈ toList s.shared
    · obtain ⟨h1, h2, h3⟩ := h
      refine ⟨⟨s.outside, s.waiting, u, s.team⟩, .Replaced, by simp [step, has_eq, h1, h2, h3, hu], by simp,
        by simp [WaitEnds], ?_, by simp, by simp, ?_, by simp, by simp, by simp, by simp⟩
      · intro i j; simp [mu, UseEnds]; grind
      · intro _ _ _ he; simp at he; obtain ⟨rfl, rfl, rfl⟩ := he; simp [h1, h2, h3]
    · refine ⟨s, .Refuse, ?_, by simp, by simp [WaitEnds], by simp [UseEnds], by simp, by simp, ?_, by simp, by simp, by simp, by simp⟩
      · simp only [step, has_eq, Std.bind_ok]; split <;> (try split) <;> (try split) <;> simp_all
      · intro _ _ _ he; simp at he; obtain ⟨rfl, rfl, rfl⟩ := he; simpa using h
  | Give f t =>
    by_cases h : (f, t.owner) ∈ toList s.shared
    · exact ⟨s, .Give ⟨f⟩, by simp [step, memory.ReadPermit.impl.owner, has_eq, h], by simp, by simp [WaitEnds],
        by simp [UseEnds], by simp, by simp, by simp, by rintro ⟨x⟩; simp; grind, by simp, by simp, by simp⟩
    · exact ⟨s, .Refuse, by simp [step, memory.ReadPermit.impl.owner, has_eq, h], by simp, by simp [WaitEnds],
        by simp [UseEnds], by simp, by simp, by simp, by rintro ⟨x⟩; simp; grind, by simp, by simp, by simp⟩
  | Starts m c =>
    by_cases h : m ≠ c ∧ (¬ ∃ x, (m, x) ∈ toList s.team) ∧ ¬ ∃ x, (c, x) ∈ toList s.team
    · obtain ⟨h1, h2, h3⟩ := h
      refine ⟨{ s with team := .Cons c m s.team }, .Joined, by simp [step, has_first_eq, h1, h2, h3, add_eq],
        by simp, by simp [WaitEnds], by simp [UseEnds], by simp, by simp, by simp, by simp, ?_, ?_, by simp⟩
      · intro i j; simp [toList]; grind
      · intro _ _ he; simp at he; obtain ⟨rfl, rfl⟩ := he; simp only [true_iff]; exact ⟨h1, h2, h3⟩
    · refine ⟨s, .Refuse, ?_, by simp, by simp [WaitEnds], by simp [UseEnds], by simp, by simp, by simp,
        by simp, by simp, ?_, by simp⟩
      · simp only [step, has_first_eq, Std.bind_ok]; split <;> (try split) <;> (try split) <;> simp_all
      · intro _ _ he; simp at he; obtain ⟨rfl, rfl⟩ := he; simpa using h
  | Message o t =>
    by_cases h : o = t
    · refine ⟨s, .Refuse, by simp [step, h], by simp, by simp [WaitEnds], by simp [UseEnds], by simp, by simp,
        by simp, by simp, by simp, by simp, ?_⟩
      rintro ⟨x, y⟩; simp; grind
    · by_cases w1 : ∃ b, (o, b) ∈ toList s.outside
      · by_cases w2 : ∃ b, (t, b) ∈ toList s.outside
        · refine ⟨s, .Pass ⟨o, t⟩, by simp [step, h, has_first_eq, w1, w2], ?_, by simp [WaitEnds],
            by simp [UseEnds], by simp, by simp, by simp, by simp, by simp, by simp, ?_⟩
          · intro c; constructor
            · exact fun x => .inr (.inr x)
            · rintro (x | ⟨_, _, x, _, _⟩ | x)
              · cases x
              · cases x; exact w2
              · exact x
          · rintro ⟨x, y⟩; simp; rintro rfl rfl; exact fun e => h (by scalar_tac)
        · refine ⟨{ s with outside := .Cons t 0#u64 s.outside }, .Pass ⟨o, t⟩, by simp [step, h, has_first_eq, w1, w2, add_eq],
            ?_, by simp [WaitEnds], by simp [UseEnds], by simp, by simp, by simp, by simp, by simp, by simp, ?_⟩
          · intro c; simp [toList]; grind
          · rintro ⟨x, y⟩; simp; rintro rfl rfl; exact fun e => h (by scalar_tac)
      · refine ⟨s, .Pass ⟨o, t⟩, by simp [step, h, has_first_eq, w1], ?_, by simp [WaitEnds],
          by simp [UseEnds], by simp, by simp, by simp, by simp, by simp, by simp, ?_⟩
        · intro c; constructor
          · exact fun x => .inr (.inr x)
          · rintro (x | ⟨_, _, x, _, y⟩ | x)
            · cases x
            · cases x; exact absurd y w1
            · exact x
        · rintro ⟨x, y⟩; simp; rintro rfl rfl; exact fun e => h (by scalar_tac)

/-- RULE F1. Decisions about facts never crash or get stuck. -/
theorem never_fails (s : Facts) (e : Event) : ∃ r, step s e = ok r := by
  obtain ⟨s', a, h, _⟩ := facts s e; exact ⟨_, h⟩

theorem inv {init h s} (n : new = ok init) (H : History step init h s) :
    (∀ c, (∃ b, (c, b) ∈ toList s.outside) ↔ Outside h c) ∧
    (∀ f p, (f, p) ∈ toList s.waiting ↔ Waiting h f p) ∧
    (∀ f p, (f, p) ∈ toList s.shared ↔ InUse h f p) ∧
    (∀ c m, (c, m) ∈ toList s.team ↔ Team h c m) := by
  induction H with
  | start => simp [new] at n; subst n; simp [toList, Outside, Waiting, InUse, Team, since_nil]
  | @next h s e s' a _ st ih =>
    obtain ⟨s2, a2, st2, mo, mw, mu, _, _, _, _, mt, _⟩ := facts s e
    rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
    obtain ⟨io, iw, iu, it⟩ := ih
    refine ⟨?_, ?_, ?_, ?_⟩
    · intro c; rw [mo]; simp only [io, Outside]
    · intro f p; rw [mw, iw]; unfold Waiting; rw [since_cons]
    · intro f p; rw [mu, iu]; unfold InUse; rw [since_cons]
    · intro c m; rw [mt, it]; simp [Team, eq_comm]

/-- RULE F2. A fact goes into a message exactly when it is in use in the very project whose memory
    the read permit is for. A fact that waits, was removed or was replaced is never given. -/
theorem given_iff {init h s fact permit s' a} (n : new = ok init) (H : History step init h s)
    (st : step s (.Give fact permit) = ok (s', a)) (p : GivePermit) :
    a = .Give p ↔ p.fact = fact ∧ InUse h fact permit.owner := by
  obtain ⟨s2, a2, st2, _, _, _, _, _, _, m, _⟩ := facts s (.Give fact permit)
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [m]; simp only [(inv n H).2.2.1]; simp; grind

/-- RULE F3. A fact that a chat saves waits for the person exactly when that chat has ever read the
    web or a connected tool, or a message from a chat that had. Otherwise it comes into use at once. -/
theorem saved_iff {init h s chat fact project s' a} (n : new = ok init) (H : History step init h s)
    (st : step s (.ChatSaves chat fact project) = ok (s', a)) :
    (a = .Waits ↔ Outside h chat) ∧ (a = .Shared ↔ ¬ Outside h chat) := by
  obtain ⟨s2, a2, st2, _, _, _, m, _⟩ := facts s (.ChatSaves chat fact project)
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  have := m _ _ _ rfl; rwa [(inv n H).1] at this

/-- RULE F4. The person's approval brings a fact into use exactly when that fact is waiting. -/
theorem approved_iff {init h s fact project s' a} (n : new = ok init) (H : History step init h s)
    (st : step s (.UserApproves fact project) = ok (s', a)) : a = .Shared ↔ Waiting h fact project := by
  obtain ⟨s2, a2, st2, _, _, _, _, m, _⟩ := facts s (.UserApproves fact project)
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [m _ _ rfl, (inv n H).2.1]

/-- RULE F5. A correction takes the old fact out of use exactly when both facts are in use in the same
    project. So a correction that still waits removes nothing, and no fact is replaced twice. -/
theorem replaced_iff {init h s old new' project s' a} (n : new = ok init) (H : History step init h s)
    (st : step s (.Replace old new' project) = ok (s', a)) :
    a = .Replaced ↔ old ≠ new' ∧ InUse h new' project ∧ InUse h old project := by
  obtain ⟨s2, a2, st2, _, _, _, _, _, m, _⟩ := facts s (.Replace old new' project)
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [m _ _ _ rfl, (inv n H).2.2.1, (inv n H).2.2.1]

theorem shared_clean {init h s} (n : new = ok init) (H : History step init h s) :
    ∀ newer older c f p, h = newer ++ (.ChatSaves c f p, .Shared) :: older → ¬ Outside older c := by
  induction H with
  | start => simp
  | @next h s e s' a H st ih =>
    intro newer older c f p eq
    cases newer with
    | nil =>
      simp at eq; obtain ⟨⟨rfl, rfl⟩, rfl⟩ : (e = _ ∧ a = _) ∧ h = _ := by simpa [and_assoc] using eq
      exact (saved_iff n H st).2.1 rfl
    | cons x t => simp at eq; exact ih t older c f p eq.2

/-- RULE F6. Whatever goes into a message was written by the person, approved by the person, or saved
    by a chat that before saving it had not read the web or a connected tool, nor a message from a chat
    that had. -/
theorem outside_needs_person {init h s fact permit s' p} (n : new = ok init) (H : History step init h s)
    (st : step s (.Give fact permit) = ok (s', .Give p)) :
    (∃ x ∈ h, x.1 = .UserSaves fact permit.owner ∨ x.1 = .UserApproves fact permit.owner) ∨
    ∃ newer older chat, h = newer ++ (.ChatSaves chat fact permit.owner, .Shared) :: older ∧
      ¬ Outside older chat := by
  obtain ⟨_, newer, x, older, eq, hb, _⟩ := (given_iff n H st p).1 rfl
  rcases hb with rfl | rfl | ⟨c, rfl⟩
  · exact .inl ⟨(.UserSaves fact permit.owner, .Shared), by simp [eq], .inl rfl⟩
  · exact .inl ⟨(.UserApproves fact permit.owner, .Shared), by simp [eq], .inr rfl⟩
  · exact .inr ⟨newer, older, c, eq, shared_clean n H _ _ _ _ _ eq⟩

/-- RULE F7. A chat joins the main chat that started it exactly when neither of them was started by a
    chat before. So a chat that was started cannot start others, and has one main chat. -/
theorem joined_iff {init h s main chat s' a} (n : new = ok init) (H : History step init h s)
    (st : step s (.Starts main chat) = ok (s', a)) :
    a = .Joined ↔ main ≠ chat ∧ (¬ ∃ m, Team h main m) ∧ ¬ ∃ m, Team h chat m := by
  obtain ⟨s2, a2, st2, _, _, _, _, _, _, _, _, m, _⟩ := facts s (.Starts main chat)
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [m _ _ rfl]; simp only [(inv n H).2.2.2]

/-- RULE F8. A message can pass from every chat to every other one, also in another project, and is given
    only to the chat that it is for. By the meaning of `Outside`, the receiver then counts as having read
    whatever the sender had. -/
theorem passed_iff {s e s' a} (st : step s e = ok (s', a)) (p : PassPermit) :
    a = .Pass p ↔ e = .Message p.«from» p.to ∧ p.«from» ≠ p.to := by
  obtain ⟨s2, a2, st2, _, _, _, _, _, _, _, _, _, m⟩ := facts s e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  exact m p
end facts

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
/-! ## How much `claude` may do without asking -/
namespace modes

/-- `m` lets `claude` do no more without asking than `most` does. In order: plan, ask, edits. -/
def Within : Mode → Mode → Prop
  | .Plan, _ => True
  | .Ask, .Plan => False
  | .Ask, _ => True
  | .Edits, .Edits => True
  | .Edits, _ => False

/-- The one of the two that lets `claude` do less without asking. -/
def Stricter : Mode → Mode → Mode
  | .Plan, _ | _, .Plan => .Plan
  | .Ask, _ | _, .Ask => .Ask
  | .Edits, .Edits => .Edits

/-- The mode for a chat that another chat starts or writes to: what the person lets that other chat do, or
    what was chosen last for this one if that is less. -/
def Shared (p : SharePermit) : Option Mode → Mode
  | none => p.mode
  | some last => Stricter p.mode last

/-- What the person chose last, or let the chat have that started this one or wrote to it. Before that, the
    strictest. -/
def chosen : List (Event × Action) → Mode
  | [] => .Plan
  | (.UserChose m _, _) :: _ => m
  | (.StartedBy p last _, _) :: _ => Shared p last
  | _ :: h => chosen h

/-- The number of that choice. -/
def change : List (Event × Action) → Std.U64
  | [] => 0#u64
  | (.UserChose _ c, _) :: _ | (.StartedBy _ _ c, _) :: _ => c
  | _ :: h => change h

/-- `claude` has not answered the last choice yet. -/
def Unanswered : List (Event × Action) → Prop
  | [] => False
  | (.UserChose _ _, _) :: _ | (.StartedBy _ _ _, _) :: _ => True
  | (.Answered c, _) :: h => Unanswered h ∧ c ≠ change h
  | _ :: h => Unanswered h

theorem within_eq (m most : Mode) : ∃ b, within m most = ok b ∧ (b = true ↔ Within m most) := by
  cases m <;> cases most <;> simp [within, Within]

theorem stricter_eq (m most : Mode) : stricter m most = ok (Stricter m most) := by
  cases m <;> cases most <;> simp [stricter, within, Stricter]

theorem facts (g : Modes) (e : Event) : ∃ g' a, step g e = ok (g', a) ∧
    (∀ p, a = .Share p ↔ e = .StartsChat ∧ p.mode = g.chosen) ∧
    (∀ p, a = .Use p ↔ ∃ c, e = .UserChose p.mode c ∨ ∃ q last, e = .StartedBy q last c ∧ p.mode = Shared q last) ∧
    (a = .End ↔ ∃ r, e = .Reported r ∧ g.waiting = false ∧ ¬ ∃ m, r = some m ∧ Within m g.chosen) ∧
    (∀ h x, g.chosen = chosen h → g.change = change h → (g.waiting = true ↔ Unanswered h) →
      g'.chosen = chosen ((e, x) :: h) ∧ g'.change = change ((e, x) :: h) ∧
      (g'.waiting = true ↔ Unanswered ((e, x) :: h))) := by
  obtain ⟨ch, n, w⟩ := g
  cases e with
  | UserChose m c =>
    exact ⟨⟨m, c, true⟩, .Use ⟨m⟩, by simp [step], by simp, by rintro ⟨k⟩; simp, by simp,
      by intro h x _ _ _; simp [chosen, change, Unanswered]⟩
  | StartsChat =>
    refine ⟨⟨ch, n, w⟩, .Share ⟨ch⟩, by simp [step], by rintro ⟨k⟩; simp; grind, by simp, by simp, ?_⟩
    intro h x h1 h2 h3; simpa [chosen, change, Unanswered] using ⟨h1, h2, h3⟩
  | StartedBy q last c =>
    refine ⟨⟨Shared q last, c, true⟩, .Use ⟨Shared q last⟩, ?_, by simp, ?_, by simp,
      by intro h x _ _ _; simp [chosen, change, Unanswered]⟩
    · cases last <;> simp [step, stricter_eq, Shared]
    · rintro ⟨k⟩; simp; grind
  | Answered c =>
    refine ⟨⟨ch, n, w && decide (c ≠ n)⟩, .Nothing, ?_, by simp, by simp, by simp, ?_⟩
    · cases w <;> simp [step, bne] <;> by_cases hc : c = n <;> simp_all <;> scalar_tac
    · intro h x h1 h2 h3
      simp only at h1 h2 h3
      cases w <;> simp_all [chosen, change, Unanswered]
  | Reported r =>
    have keep : ∀ h x, ch = chosen h → n = change h → (w = true ↔ Unanswered h) →
        ch = chosen ((.Reported r, x) :: h) ∧ n = change ((.Reported r, x) :: h) ∧
        (w = true ↔ Unanswered ((.Reported r, x) :: h)) := by
      intro h x h1 h2 h3; simpa [chosen, change, Unanswered] using ⟨h1, h2, h3⟩
    cases r with
    | none =>
      cases w
      · exact ⟨⟨ch, n, false⟩, .End, by simp [step], by simp, by simp, by simp, keep⟩
      · exact ⟨⟨ch, n, true⟩, .Nothing, by simp [step], by simp, by simp, by simp, keep⟩
    | some m =>
      obtain ⟨b, hb, hw⟩ := within_eq m ch
      cases b <;> cases w
      · exact ⟨⟨ch, n, false⟩, .End, by simp [step, hb], by simp, by simp, by simp_all, keep⟩
      all_goals exact ⟨_, .Nothing, by simp [step, hb]; rfl, by simp, by simp, by simp_all, keep⟩

/-- RULE B1. Decisions about modes never crash or get stuck. -/
theorem never_fails (g : Modes) (e : Event) : ∃ r, step g e = ok r := by
  obtain ⟨g', a, h, _⟩ := facts g e; exact ⟨_, h⟩

theorem inv {init h g} (n : new = ok init) (H : History step init h g) :
    g.chosen = chosen h ∧ g.change = change h ∧ (g.waiting = true ↔ Unanswered h) := by
  induction H with
  | start => simp [new] at n; subst n; simp [chosen, change, Unanswered]
  | @next h g e g' a _ st ih =>
    obtain ⟨g2, a2, st2, _, _, _, k⟩ := facts g e
    rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
    exact k h a ih.1 ih.2.1 ih.2.2

/-- RULE B2. `claude` is put in a mode exactly when the person chooses that very mode, or when another
    chat starts it or writes to it, and it is the stricter of what the person lets that chat do and what was
    chosen last for this one. -/
theorem used_iff {g e g' a} (st : step g e = ok (g', a)) (p : ModePermit) :
    a = .Use p ↔ ∃ c, e = .UserChose p.mode c ∨
      ∃ q last, e = .StartedBy q last c ∧ p.mode = Shared q last := by
  obtain ⟨g2, a2, st2, _, m, _⟩ := facts g e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  exact m p

/-- RULE B4. What a chat passes on to the chats it starts or writes to is exactly the mode that is chosen for it. -/
theorem shared_iff {init h g e g' a} (n : new = ok init) (H : History step init h g)
    (st : step g e = ok (g', a)) (p : SharePermit) :
    a = .Share p ↔ e = .StartsChat ∧ p.mode = chosen h := by
  obtain ⟨g2, a2, st2, m, _⟩ := facts g e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [m, (inv n H).1]

/-- RULE B3. `claude` is ended exactly when it says that it is in a mode that this app does not offer, or
    in one that does more without asking than what was last chosen as above. While it has not
    answered that choice yet, what it says still belongs to the time before, and does not count. -/
theorem ended_iff {init h g e g' a} (n : new = ok init) (H : History step init h g)
    (st : step g e = ok (g', a)) :
    a = .End ↔ ∃ r, e = .Reported r ∧ ¬ Unanswered h ∧ ¬ ∃ m, r = some m ∧ Within m (chosen h) := by
  obtain ⟨g2, a2, st2, _, _, m, _⟩ := facts g e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  obtain ⟨i1, _, i3⟩ := inv n H
  rw [m, i1, ← i3]; simp
end modes

/-! ## Every tool that `claude` uses -/
namespace tools
open pairs

/-- This use of a tool may go ahead: it was let through or the person allowed it, and since then it has not
    finished and its number was not used again. -/
def May (h : List (Event × Action)) (id : Std.U64) : Prop :=
  Since h (fun x => x.1 = .UserAllowed id ∨ x.2 = .Go ⟨id⟩)
    (fun x => (∃ ran, x.1 = .Finished id ran) ∨ ∃ kind permit, x.1 = .Uses id kind permit)

/-- A tool of this kind needs no question when the person lets the chat do this much. -/
def Free (kind : Kind) (mode : modes.Mode) : Prop := kind = .Looks ∨ (kind = .Edits ∧ mode = .Edits)

theorem free_eq (kind mode) : ∃ b, free kind mode = ok b ∧ (b = true ↔ Free kind mode) := by
  cases kind <;> cases mode <;> exact ⟨_, by simp only [free]; rfl, by simp [Free]⟩

theorem facts (t : Tools) (e : Event) : ∃ t' a, step t e = ok (t', a) ∧
    (∀ i, (∃ b, (i, b) ∈ toList t'.may) ↔ (e = .UserAllowed i ∨ a = .Go ⟨i⟩) ∨
      ((∃ b, (i, b) ∈ toList t.may) ∧
        ¬ ((∃ ran, e = .Finished i ran) ∨ ∃ kind permit, e = .Uses i kind permit))) ∧
    (∀ p, a = .Go p ↔ ∃ kind permit, e = .Uses p.id kind permit ∧ Free kind permit.mode) ∧
    (a = .Ask ↔ ∃ i kind permit, e = .Uses i kind permit ∧ ¬ Free kind permit.mode) ∧
    (a = .End ↔ ∃ i, e = .Finished i true ∧ ¬ ∃ b, (i, b) ∈ toList t.may) := by
  cases e with
  | Uses i kind permit =>
    obtain ⟨q, hq, hm⟩ := remove_first_eq t.may i
    obtain ⟨b, hb, hf⟩ := free_eq kind permit.mode
    cases b with
    | true =>
      refine ⟨⟨.Cons i 0#u64 q⟩, .Go ⟨i⟩, by simp [step, hq, hb, add_eq, modes.SharePermit.impl.mode], ?_, ?_, ?_, by simp⟩
      · intro j; simp [toList, hm]; grind
      · rintro ⟨j⟩; simp; grind
      · simp; grind
    | false =>
      refine ⟨⟨q⟩, .Ask, by simp [step, hq, hb, modes.SharePermit.impl.mode], ?_, ?_, ?_, by simp⟩
      · intro j; simp [hm]; grind
      · rintro ⟨j⟩; simp; grind
      · simp; grind
  | UserAllowed i =>
    refine ⟨⟨.Cons i 0#u64 t.may⟩, .Nothing, by simp [step, add_eq], ?_, by simp, by simp, by simp⟩
    intro j; simp [toList]; grind
  | Finished i ran =>
    obtain ⟨q, hq, hm⟩ := remove_first_eq t.may i
    by_cases hc : ran = true ∧ ¬ ∃ b, (i, b) ∈ toList t.may
    · refine ⟨⟨q⟩, .End, ?_, ?_, by simp, by simp, ?_⟩
      · obtain ⟨rfl, h⟩ := hc; simp only [step, has_first_eq, hq, h]; simp
      · intro j; simp [hm]; grind
      · simp; grind
    · refine ⟨⟨q⟩, .Nothing, ?_, ?_, by simp, by simp, ?_⟩
      · simp only [step, has_first_eq, hq]; cases ran <;> simp_all
      · intro j; simp [hm]; grind
      · simp; grind

/-- RULE T1. Decisions about tools never crash or get stuck. -/
theorem never_fails (t : Tools) (e : Event) : ∃ r, step t e = ok r := by
  obtain ⟨t', a, h, _⟩ := facts t e; exact ⟨_, h⟩

theorem inv {init h t} (n : new = ok init) (H : History step init h t) :
    ∀ i, (∃ b, (i, b) ∈ toList t.may) ↔ May h i := by
  induction H with
  | start => simp [new] at n; subst n; simp [toList, May, since_nil]
  | @next h t e t' a _ st ih =>
    obtain ⟨t2, a2, st2, m, _⟩ := facts t e
    rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
    intro i; rw [m, May, since_cons, ih]; rfl

/-- RULE T2. The app lets a tool go ahead without a question exactly when `claude` is about to use it and it
    only looks around, or only changes files in the project folder while the person lets this chat do that.
    What `claude`'s own settings allow makes no difference. -/
theorem goes_iff {t e t' a} (st : step t e = ok (t', a)) (p : UsePermit) :
    a = .Go p ↔ ∃ kind permit, e = .Uses p.id kind permit ∧ Free kind permit.mode := by
  obtain ⟨t2, a2, st2, _, m, _⟩ := facts t e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  exact m p

/-- RULE T3. Before every other use of a tool, `claude` is told to ask the person. -/
theorem asks_iff {t e t' a} (st : step t e = ok (t', a)) :
    a = .Ask ↔ ∃ id kind permit, e = .Uses id kind permit ∧ ¬ Free kind permit.mode := by
  obtain ⟨t2, a2, st2, _, _, m, _⟩ := facts t e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  exact m

/-- RULE T4. `claude` is ended exactly when it says that a tool ran which was neither let through nor
    allowed by the person. So a `claude` that stops telling the app about its tools does not go unnoticed. -/
theorem ended_iff {init h t e t' a} (n : new = ok init) (H : History step init h t)
    (st : step t e = ok (t', a)) : a = .End ↔ ∃ id, e = .Finished id true ∧ ¬ May h id := by
  obtain ⟨t2, a2, st2, _, _, _, m⟩ := facts t e
  rw [st] at st2; simp at st2; obtain ⟨rfl, rfl⟩ := st2
  rw [m]; simp only [inv n H]
end tools

end proven_core
