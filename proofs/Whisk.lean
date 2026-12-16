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
#print axioms chain_total
#print axioms chain_exact
#print axioms chain_optimal

end Whisk
