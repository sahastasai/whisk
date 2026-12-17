import Std

/-! Finite 1:1 Whisk model. Ticks represent multiples of 1/256. Each root-to-stock
    path contains at most as many mixes as the acyclic physical plan. -/

namespace Whisk

private def stock : Nat := 256

def stride (depth : Nat) : Nat := 2 ^ (8 - depth)

/-- A droplet obtainable with depth at most `depth` using only endpoint inputs. -/
inductive Reachable : Nat → Nat → Prop
  | buffer (depth) : Reachable depth 0
  | reactant (depth) : Reachable depth 256
  | mix {depth left right output} :
      Reachable depth left → Reachable depth right →
      left + right = 2 * output → Reachable (depth + 1) output

theorem grid_pair_iff (left right output : Nat) :
    left + right = 2 * output ↔
      (left ≤ output ∧ ∃ offset, output = left + offset ∧ right = output + offset) ∨
      (right ≤ output ∧ ∃ offset, output = right + offset ∧ left = output + offset) := by
  constructor
  · intro equality
    by_cases h : left ≤ output
    · exact Or.inl ⟨h, output - left, by omega, by omega⟩
    · exact Or.inr ⟨by omega, output - right, by omega, by omega⟩
  · rintro (⟨_, offset, hl, hr⟩ | ⟨_, offset, hr, hl⟩) <;> omega

/-- The concentration projection of expanding a tick to a self-mix, taking
    outward unit nudges within the grid, and swapping the two inputs. -/
inductive NudgePair (tick : Nat) : Nat → Nat → Prop
  | center : tick ≤ 256 → NudgePair tick tick tick
  | outward {left right} :
      NudgePair tick left right → 0 < left → right < 256 → NudgePair tick (left - 1) (right + 1)
  | swap {left right} : NudgePair tick left right → NudgePair tick right left

private theorem nudge_offset {tick : Nat} (offset : Nat) (lo : offset ≤ tick)
    (hi : tick + offset ≤ 256) : NudgePair tick (tick - offset) (tick + offset) := by
  induction offset with
  | zero => simpa using NudgePair.center (tick := tick) (by omega)
  | succ offset ih =>
      have inner := ih (by omega) (by omega)
      have step := NudgePair.outward inner (by omega) (by omega)
      have left : tick - offset - 1 = tick - (offset + 1) := by omega
      simpa [left, Nat.add_assoc] using step

theorem nudge_pair_iff {tick left right : Nat} :
    NudgePair tick left right ↔ left ≤ 256 ∧ right ≤ 256 ∧ left + right = 2 * tick := by
  constructor
  · intro nudged
    induction nudged with
    | center bounded => omega
    | outward inner positive bounded ih => omega
    | swap inner ih => omega
  · rintro ⟨leftIn, rightIn, mean⟩
    rcases (grid_pair_iff left right tick).mp mean with
      ⟨_, offset, leftEq, rightEq⟩ | ⟨_, offset, rightEq, leftEq⟩
    · have pair := nudge_offset (tick := tick) offset (by omega) (by omega)
      have sameLeft : tick - offset = left := by omega
      rw [sameLeft, ← rightEq] at pair
      exact pair
    · have pair := (nudge_offset (tick := tick) offset (by omega) (by omega)).swap
      have sameRight : tick - offset = right := by omega
      rw [sameRight, ← leftEq] at pair
      exact pair

/-- Concentrations exposed by repeatedly expanding inputs of reachable ticks. -/
inductive Exposed (seed : Nat) : Nat → Prop
  | root : Exposed seed seed
  | input {tick left right} :
      Exposed seed tick → NudgePair tick left right → Exposed seed left

private theorem exposed_midpoint {seed : Nat} (distance tick : Nat)
    (reached : Exposed seed tick) (positive : 0 < tick) (interior : tick < 256)
    (low : 128 ≤ tick + distance) (high : tick ≤ 128 + distance) : Exposed seed 128 := by
  induction distance generalizing tick with
  | zero =>
      have equal : tick = 128 := by omega
      rwa [equal] at reached
  | succ distance ih =>
      by_cases same : tick = 128
      · rwa [same] at reached
      by_cases below : tick < 128
      · have next : Exposed seed (tick + 1) := .input reached
          (nudge_pair_iff.mpr ⟨by omega, by omega, by omega⟩ :
            NudgePair tick (tick + 1) (tick - 1))
        exact ih (tick + 1) next (by omega) (by omega) (by omega) (by omega)
      · have next : Exposed seed (tick - 1) := .input reached
          (nudge_pair_iff.mpr ⟨by omega, by omega, by omega⟩ :
            NudgePair tick (tick - 1) (tick + 1))
        exact ih (tick - 1) next (by omega) (by omega) (by omega) (by omega)

/-- The closed unit-nudge graph contains exactly the concentrations selected by
    the direct builder: just the seed at an endpoint, or the full interior closure. -/
theorem exposed_iff {seed tick : Nat} (seedIn : seed ≤ 256) :
    Exposed seed tick ↔ tick ≤ 256 ∧ (seed = 0 → tick = 0) ∧ (seed = 256 → tick = 256) := by
  constructor
  · intro reached
    induction reached with
    | root => exact ⟨seedIn, id, id⟩
    | input parent nudges ih =>
        have legal := nudge_pair_iff.mp nudges
        obtain ⟨_, atZero, atStock⟩ := ih
        refine ⟨legal.1, ?_, ?_⟩
        · intro isZero
          have atZero := atZero isZero
          omega
        · intro isStock
          have atStock := atStock isStock
          omega
  · rintro ⟨bounded, atZero, atStock⟩
    by_cases isZero : seed = 0
    · rw [atZero isZero, ← isZero]
      exact .root
    by_cases isStock : seed = 256
    · rw [atStock isStock, ← isStock]
      exact .root
    have center := exposed_midpoint 128 seed (.root : Exposed seed seed)
      (by omega) (by omega) (by omega) (by omega)
    exact .input center
      (nudge_pair_iff.mpr ⟨bounded, by omega, by omega⟩ : NudgePair 128 tick (256 - tick))

theorem direct_projection_iff {seed tick left right : Nat} (seedIn : seed ≤ 256) :
    (Exposed seed tick ∧ NudgePair tick left right) ↔
      ((tick ≤ 256 ∧ (seed = 0 → tick = 0) ∧ (seed = 256 → tick = 256)) ∧
        left ≤ 256 ∧ right ≤ 256 ∧ left + right = 2 * tick) := by
  rw [exposed_iff seedIn, nudge_pair_iff]

/-- The inclusive loop bounds used by the Rust grid builder. -/
theorem enumerated_range_iff (tick left right : Nat) :
    (2 * tick - 256 ≤ left ∧ left ≤ min 256 (2 * tick) ∧ right = 2 * tick - left) ↔
      left ≤ 256 ∧ right ≤ 256 ∧ left + right = 2 * tick := by
  omega

/-- A larger symmetric nudge adds no candidate to the legal unit-nudge projection. -/
theorem coarse_nudge_preserves {tick left right step : Nat}
    (pair : NudgePair tick left right) (enough : step ≤ right) (room : left + step ≤ 256) :
    NudgePair tick (left + step) (right - step) := by
  have legal := nudge_pair_iff.mp pair
  exact nudge_pair_iff.mpr ⟨room, by omega, by omega⟩

theorem multi_seed_exposed_iff (seeds : List Nat) (tick : Nat)
    (valid : ∀ seed, seed ∈ seeds → seed ≤ 256) :
    (∃ seed, seed ∈ seeds ∧ Exposed seed tick) ↔
      tick ≤ 256 ∧ (tick ∈ seeds ∨ ∃ seed, seed ∈ seeds ∧ 0 < seed ∧ seed < 256) := by
  constructor
  · rintro ⟨seed, member, exposed⟩
    obtain ⟨tickIn, fromZero, fromStock⟩ := (exposed_iff (valid seed member)).mp exposed
    refine ⟨tickIn, ?_⟩
    by_cases zero : seed = 0
    · exact Or.inl (by simpa [zero, fromZero zero] using member)
    by_cases full : seed = 256
    · exact Or.inl (by simpa [full, fromStock full] using member)
    have seedIn := valid seed member
    exact Or.inr ⟨seed, member, by omega, by omega⟩
  · rintro ⟨tickIn, direct | ⟨seed, member, positive, interior⟩⟩
    · exact ⟨tick, direct, .root⟩
    · exact ⟨seed, member, (exposed_iff (valid seed member)).mpr
        ⟨tickIn, by omega, by omega⟩⟩

/-- A step carries its output tick followed by its ordered pair of input ticks. -/
abbrev GridStep := Nat × Nat × Nat

def RewriteStep (seed : Nat) (step : GridStep) : Prop :=
    Exposed seed step.1 ∧ NudgePair step.1 step.2.1 step.2.2

def EnumeratedStep (seed : Nat) (step : GridStep) : Prop :=
    (step.1 ≤ 256 ∧ (seed = 0 → step.1 = 0) ∧ (seed = 256 → step.1 = 256)) ∧
      step.2.1 ≤ 256 ∧ step.2.2 ≤ 256 ∧ step.2.1 + step.2.2 = 2 * step.1

theorem equivalent_steps_give_equivalent_results {Result : Type}
    {first second : GridStep → Prop} (same : ∀ step, first step ↔ second step)
    (physical : List GridStep → Prop) (observe : List GridStep → Result) (result : Result) :
    (∃ schedule, physical schedule ∧
      (∀ step, step ∈ schedule → first step) ∧ observe schedule = result) ↔
    (∃ schedule, physical schedule ∧
      (∀ step, step ∈ schedule → second step) ∧ observe schedule = result) := by
  constructor <;> rintro ⟨schedule, feasible, legal, returned⟩
  · exact ⟨schedule, feasible, fun step member => (same step).mp (legal step member), returned⟩
  · exact ⟨schedule, feasible, fun step member => (same step).mpr (legal step member), returned⟩

/-- Any common physical predicate (stock, order, and demand) and any observation
    of a feasible schedule give the same set of possible results for both grammars.
    This does not choose a particular schedule or prove the extractor optimal. -/
theorem same_achievable_results {Result : Type} {seed : Nat} (seedIn : seed ≤ 256)
    (physical : List GridStep → Prop) (observe : List GridStep → Result) (result : Result) :
    (∃ schedule, physical schedule ∧
      (∀ step, step ∈ schedule → RewriteStep seed step) ∧ observe schedule = result) ↔
    (∃ schedule, physical schedule ∧
      (∀ step, step ∈ schedule → EnumeratedStep seed step) ∧ observe schedule = result) := by
  exact equivalent_steps_give_equivalent_results
    (fun _ => direct_projection_iff seedIn) physical observe result

def RewriteStepFrom (seeds : List Nat) (step : GridStep) : Prop :=
    (∃ seed, seed ∈ seeds ∧ Exposed seed step.1) ∧ NudgePair step.1 step.2.1 step.2.2

def EnumeratedStepFrom (seeds : List Nat) (step : GridStep) : Prop :=
    (step.1 ≤ 256 ∧ (step.1 ∈ seeds ∨ ∃ seed, seed ∈ seeds ∧ 0 < seed ∧ seed < 256)) ∧
      step.2.1 ≤ 256 ∧ step.2.2 ≤ 256 ∧ step.2.1 + step.2.2 = 2 * step.1

theorem multi_seed_achievable_results {Result : Type} {seeds : List Nat}
    (valid : ∀ seed, seed ∈ seeds → seed ≤ 256)
    (physical : List GridStep → Prop) (observe : List GridStep → Result) (result : Result) :
    (∃ schedule, physical schedule ∧
      (∀ step, step ∈ schedule → RewriteStepFrom seeds step) ∧ observe schedule = result) ↔
    (∃ schedule, physical schedule ∧
      (∀ step, step ∈ schedule → EnumeratedStepFrom seeds step) ∧ observe schedule = result) := by
  apply equivalent_steps_give_equivalent_results _ physical observe result
  intro step
  unfold RewriteStepFrom EnumeratedStepFrom
  rw [multi_seed_exposed_iff seeds step.1 valid, nudge_pair_iff]

private theorem stride_step {depth : Nat} (h : depth < 8) :
    stride depth = 2 * stride (depth + 1) := by
  have step : 8 - depth = (8 - (depth + 1)) + 1 := by omega
  unfold stride
  rw [step, Nat.pow_succ, Nat.mul_comm]

theorem reachable_stride {depth tick : Nat} (reachable : Reachable depth tick) :
    stride depth ∣ tick := by
  induction reachable with
  | buffer _ => exact Nat.dvd_zero _
  | reactant depth =>
      exact Nat.pow_dvd_pow 2 (Nat.sub_le 8 depth)
  | @mix depth left right output _ _ equality ihLeft ihRight =>
      by_cases shallow : depth < 8
      · have both : stride depth ∣ 2 * output := equality ▸ Nat.dvd_add ihLeft ihRight
        rw [stride_step shallow] at both
        exact (Nat.dvd_of_mul_dvd_mul_left (by decide : 0 < 2) both)
      · have h : 8 - (depth + 1) = 0 := by omega
        simp [stride, h]

inductive Recipe where
  | buffer
  | reactant
  | dilute (endpoint : Bool) (previous : Recipe)
  deriving DecidableEq

private def endpoint (reactant : Bool) : Nat := if reactant then stock else 0

def recipeTick : Recipe → Nat
  | .buffer => 0
  | .reactant => stock
  | .dilute reactant recipe => (endpoint reactant + recipeTick recipe) / 2

def exactRecipe : Recipe → Bool
  | .buffer | .reactant => true
  | .dilute reactant recipe =>
      exactRecipe recipe && (endpoint reactant + recipeTick recipe) % 2 == 0

def recipeMixes : Recipe → Nat
  | .buffer | .reactant => 0
  | .dilute _ previous => recipeMixes previous + 1

/-- Fuel bounds the reconstruction loop. Doubling a tick reduces its dyadic denominator. -/
def chain : Nat → Nat → Option Recipe
  | fuel, tick =>
    if tick == 0 then some .buffer
    else if tick == stock then some .reactant
    else match fuel with
      | 0 => none
      | fuel + 1 =>
        let reactant := tick > stock / 2
        (chain fuel (2 * tick - endpoint reactant)).map (.dilute reactant)

private theorem endpoint_stride (depth : Nat) (useStock : Bool) :
    stride depth ∣ endpoint useStock := by
  cases useStock
  · exact Nat.dvd_zero _
  · exact Nat.pow_dvd_pow 2 (Nat.sub_le 8 depth)

theorem chain_exists {fuel tick : Nat} (bounded : tick ≤ 256) (possible : stride fuel ∣ tick) :
    ∃ r, chain fuel tick = some r ∧ exactRecipe r = true ∧ recipeTick r = tick ∧
      recipeMixes r ≤ fuel := by
  induction fuel generalizing tick with
  | zero =>
      change 256 ∣ tick at possible
      obtain ⟨q, eq⟩ := possible
      have endpt : tick = 0 ∨ tick = 256 := by omega
      rcases endpt with eq | eq
      · rw [eq]
        exact ⟨.buffer, rfl, rfl, rfl, by decide⟩
      · rw [eq]
        exact ⟨.reactant, rfl, rfl, rfl, by decide⟩
  | succ depth ih =>
      by_cases zero : tick = 0
      · subst tick
        exact ⟨.buffer, rfl, rfl, rfl, Nat.zero_le _⟩
      by_cases full : tick = 256
      · subst tick
        exact ⟨.reactant, rfl, rfl, rfl, Nat.zero_le _⟩
      let useStock : Bool := decide (tick > stock / 2)
      let other := 2 * tick - endpoint useStock
      have pair : endpoint useStock + other = 2 * tick := by
        by_cases h : tick > 128 <;> simp [useStock, endpoint, other, stock, h] <;> omega
      have within : other ≤ 256 := by
        by_cases h : tick > 128 <;> simp [useStock, endpoint, other, stock, h] <;> omega
      have otherPossible : stride depth ∣ other := by
        by_cases h : depth < 8
        · apply Nat.dvd_sub ?_ (endpoint_stride depth useStock)
          rw [stride_step h]
          exact Nat.mul_dvd_mul_left 2 possible
        · have exp : 8 - depth = 0 := by omega
          simp [stride, exp]
      obtain ⟨r, rec, ex, conc, mixes⟩ := ih within otherPossible
      refine ⟨.dilute useStock r, ?_, ?_, ?_, ?_⟩
      · simp [chain, zero, full, stock, ← rec, useStock, other]
      · simp [exactRecipe, ex, conc, pair]
      · simp [recipeTick, conc, pair]
      · exact Nat.succ_le_succ mixes

private theorem chain_buffer (fuel : Nat) : chain fuel 0 = some .buffer := by
  cases fuel <;> rfl

private theorem chain_reactant (fuel : Nat) : chain fuel 256 = some .reactant := by
  cases fuel <;> rfl

theorem chain_agrees {a b tick : Nat} {r s : Recipe}
    (first : chain a tick = some r) (second : chain b tick = some s) : r = s := by
  induction a generalizing b tick r s with
  | zero =>
    by_cases h0 : tick = 0
    · rw [h0, chain_buffer] at first second
      exact Option.some.inj (first.symm.trans second)
    by_cases h1 : tick = 256
    · rw [h1, chain_reactant] at first second
      exact Option.some.inj (first.symm.trans second)
    simp [chain, h0, h1, stock] at first
  | succ a ih =>
    by_cases h0 : tick = 0
    · rw [h0, chain_buffer] at first second
      exact Option.some.inj (first.symm.trans second)
    by_cases h1 : tick = 256
    · rw [h1, chain_reactant] at first second
      exact Option.some.inj (first.symm.trans second)
    cases b with
    | zero => simp [chain, h0, h1, stock] at second
    | succ b =>
        simp only [chain, h0, h1, stock, beq_iff_eq, if_false, Option.map_eq_some_iff] at first second
        obtain ⟨left, hl, rfl⟩ := first
        obtain ⟨right, hr, rfl⟩ := second
        exact congrArg (Recipe.dilute _) (ih hl hr)

theorem chain_total (tick : Fin 257) : ∃ r, chain 8 tick.val = some r := by
  have bounded : tick.val ≤ 256 := by have h := tick.isLt; omega
  have available : stride 8 ∣ tick.val := by simp [stride]
  obtain ⟨r, built, _, _, _⟩ := chain_exists bounded available
  exact ⟨r, built⟩

theorem chain_exact {tick : Fin 257} {r : Recipe} (built : chain 8 tick.val = some r) :
    exactRecipe r = true ∧ recipeTick r = tick.val := by
  have bounded : tick.val ≤ 256 := by have h := tick.isLt; omega
  have available : stride 8 ∣ tick.val := by simp [stride]
  obtain ⟨r', built', ex, conc, _⟩ := chain_exists bounded available
  rw [chain_agrees built built']
  exact ⟨ex, conc⟩

theorem chain_optimal {tick : Fin 257} {r : Recipe} (built : chain 8 tick.val = some r)
    {depth : Nat} (plan : Reachable depth tick.val) : recipeMixes r ≤ depth := by
  have bounded : tick.val ≤ 256 := by have h := tick.isLt; omega
  obtain ⟨r', built', _, _, shortest⟩ := chain_exists bounded (reachable_stride plan)
  rwa [chain_agrees built built']

/-- Sharing can keep the physical cost flat, and adding uses cannot lower it. -/
theorem physical_mixes_mono {before after : Nat} (h : before ≤ after) :
    (before + 1) / 2 ≤ (after + 1) / 2 := by omega

theorem unpinned_parent_cost_bound {childCost extraCost incumbent : Nat}
    (h : incumbent ≤ childCost + 1) :
    incumbent ≤ childCost + 1 + extraCost := by omega

/-- The result of a memo hit equals recomputation when the complete key agrees. -/
theorem exact_memo_hit {Key Value : Type} (compute : Key → Value)
    {saved requested : Key} {value : Value}
    (stored : value = compute saved) (same : saved = requested) :
    value = compute requested := by simpa [same] using stored

/-- A periodic request has the same ordered targets at starts one period apart. -/
theorem periodic_trial {Target : Type} (request : Nat → Target) {period : Nat}
    (periodic : ∀ index, request (index + period) = request index)
    (start position : Nat) :
    request (start + period + position) = request (start + position) := by
  simpa [Nat.add_assoc, Nat.add_comm, Nat.add_left_comm] using periodic (start + position)

/-- Taking the best peak to a finished-set state is compatible with extending that state. -/
theorem best_prefix_suffices (first second held : Nat) :
    max (min first second) held = min (max first held) (max second held) := by omega

/-- Update the open cut by consuming the inputs of a mix and adding its outputs. -/
theorem cut_update (waiting incoming outgoing openBefore : Nat)
    (before : openBefore = waiting + incoming) :
    openBefore - incoming + outgoing = waiting + outgoing := by omega

/-- A stale incumbent may admit extra work, but a safe lower bound cannot
    prune a cheaper candidate or an equal candidate earlier in source order. -/
theorem parallel_prune_safe {lower actual incumbent position incumbentPosition : Nat}
    (bound : lower ≤ actual)
    (prune : incumbent < lower ∨ lower = incumbent ∧ incumbentPosition ≤ position) :
    ¬ (actual < incumbent ∨ actual = incumbent ∧ position < incumbentPosition) := by
  omega

/-- Jumping to the beginning of a batch and drawing its prefix gives the
    same additive generator state as visiting every earlier draw. -/
theorem splitmix_batch_state (modulus seed increment skipped withinBatch : Nat) :
    ((seed + increment * skipped) + increment * withinBatch) % modulus =
      (seed + increment * (skipped + withinBatch)) % modulus := by
  rw [Nat.mul_add, Nat.add_assoc]

/-- A mix can only enable a later mix to which it supplies an input. -/
theorem ready_unchanged_without_edge {Mix : Type} (finished : Mix → Prop)
    (feeds : Mix → Mix → Prop) (scheduled candidate : Mix)
    (unrelated : ¬ feeds scheduled candidate) :
    (∀ dependency, feeds dependency candidate → finished dependency ∨ dependency = scheduled) ↔
    (∀ dependency, feeds dependency candidate → finished dependency) := by
  constructor
  · intro ready dependency isInput
    rcases ready dependency isInput with done | same
    · exact done
    · exact False.elim (unrelated (same ▸ isInput))
  · intro ready dependency isInput
    exact Or.inl (ready dependency isInput)

#print axioms reachable_stride
#print axioms direct_projection_iff
#print axioms multi_seed_exposed_iff
#print axioms same_achievable_results
#print axioms multi_seed_achievable_results
#print axioms chain_total
#print axioms chain_exact
#print axioms chain_optimal

end Whisk

namespace Whisk.Storage

/-- The signed degree contribution of each physical edge to a finished set.
    Edges are listed with multiplicity, even when they share both endpoints. -/
def delta : List (Bool × Bool) → Int
  | [] => 0
  | (producer, consumer) :: edges =>
      (if producer then 1 else 0) - (if consumer then 1 else 0) + delta edges

def cut : List (Bool × Bool) → Int
  | [] => 0
  | (producer, consumer) :: edges =>
      (if producer && !consumer then 1 else 0) + cut edges

/-- A finished consumer implies its producer is finished. -/
def Closed (edges : List (Bool × Bool)) : Prop :=
  ∀ e ∈ edges, e.2 = true → e.1 = true

theorem cut_eq_signed_degrees (edges : List (Bool × Bool)) (closed : Closed edges) :
    cut edges = delta edges := by
  induction edges with
  | nil => rfl
  | cons edge edges ih =>
      have tail : Closed edges := fun e hm => closed e (List.mem_cons_of_mem _ hm)
      rcases edge with ⟨producer, consumer⟩
      cases producer <;> cases consumer
      · simpa [cut, delta] using ih tail
      · have contradiction := closed (false, true) (by simp) rfl
        contradiction
      · simp [cut, delta, ih tail]
      · simpa [cut, delta] using ih tail

/-- The bottleneck recurrence used for one additional scheduling step. -/
theorem extend_min (a b step : Nat) :
    max (min a b) step = min (max a step) (max b step) := by omega

/-- Clamping all intermediate values to an achievable ceiling commutes with the
    transition. If the optimum is at most the ceiling, its final value is unchanged. -/
theorem clamp_extend (peak step ceiling : Nat) :
    min (max (min peak ceiling) step) ceiling = min (max peak step) ceiling := by omega

def peak : List Nat → Nat
  | [] => 0
  | x :: xs => max x (peak xs)

theorem peak_append (xs ys : List Nat) :
    peak (xs ++ ys) = max (peak xs) (peak ys) := by
  induction xs with
  | nil => simp [peak]
  | cons x xs ih => simp only [List.cons_append, peak, ih]; omega

/-- In a combined schedule, restricting to one component can only lower each
    surviving step's storage. -/
inductive Dominated : List Nat → List Nat → Prop where
  | nil : Dominated [] []
  | skip : Dominated xs ys → Dominated xs (y :: ys)
  | keep : x ≤ y → Dominated xs ys → Dominated (x :: xs) (y :: ys)

theorem peak_projection {xs ys : List Nat} (h : Dominated xs ys) :
    peak xs ≤ peak ys := by
  induction h with
  | nil => exact Nat.le_refl _
  | skip _ ih => simp only [peak]; omega
  | keep h _ ih => simp only [peak]; omega

/-- A serial schedule realizes the component maximum whenever both components
    can attain their minima. Every other schedule is bounded below by it. -/
theorem independent_peak (xs ys zs : List Nat)
    (left : Dominated xs zs) (right : Dominated ys zs) :
    peak (xs ++ ys) ≤ peak zs := by
  rw [peak_append]
  have hl := peak_projection left
  have hr := peak_projection right
  omega

def pairedStates (left : List α) (right : List β) : List (α × β) :=
  left.flatMap (fun l => right.map (fun r => (l, r)))

theorem independent_state_count (left : List α) (right : List β) :
    (pairedStates left right).length = left.length * right.length := by
  induction left with
  | nil => simp [pairedStates]
  | cons l ls ih =>
      simp only [pairedStates, List.flatMap_cons, List.length_append, List.length_map,
        List.length_cons] at ih ⊢
      rw [ih, Nat.add_mul]
      simp [Nat.add_comm]

end Whisk.Storage
