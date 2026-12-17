# What the proof covers

You asked for 1/256 from stock and buffer. Whisk produced a chain of
eight mixes in 7 ms. A stopwatch tells you how long the program took.
What would it take to believe that every link in the chain yields the
right concentration, and that a shorter plan cannot exist?

A **concentration model** says which ticks a mix may produce. A **physical
plan** says how many times each operation runs. These are separate facts.
For example, a mix makes 1/2 from 0 and 1. It also provides only two
droplets, so three uses require a second physical mix.

## Statements checked by Lean

- An ordered pair averages exactly to a target tick if and only if its
  elements sit at equal offsets on either side. This is the arithmetic
  underlying direct grid construction. `direct_projection_iff` and
  `multi_seed_exposed_iff` connect completed unit-nudge expansion to
  the direct grid, including both operand orders and endpoint seeds.
- `same_achievable_results` lifts the common legal-step relation to
  schedules under the same physical validity predicate. The
  attainable results and costs coincide at that model boundary.
- A tick reachable using stock and buffer at mix depth `d` is divisible by
  `2^(8 − d)`, where subtraction on natural numbers stops at zero.
  Every dependency path in an acyclic physical plan is bounded by that
  plan's mix count.
- The reverse-doubling procedure terminates and produces an exact
  recipe for every tick in the grid. The proof follows the reduced
  denominator as it changes, and applies to every tick at once.
  The resulting mix count is at most the depth of any stock-and-buffer
  recipe for that tick. This gives the minimum possible mix count
  for the endpoint-only reference case.
- Increasing uses cannot decrease `ceil(uses / 2)`. With a retained first
  child and a new parent mix, one extra mix gives a lower bound on the
  candidate. An exact memo key returns the value of recomputing that key.
- A periodic request has identical orders one period apart. For storage,
  the smallest prefix peak suffices, advancing a mix changes the open
  cut by its incoming and outgoing droplets, and an unrelated mix
  cannot enable a consumer.

## Connect the model to the implementation

The Rust tests independently evaluate the endpoint-only reference chain at every tick
and compare the direct grid's ordered pair projection with saturation from
the rewrite rules. The workspace suite checks multi-target and repeated-target
sharing, unavailable inputs, storage, graph regularization, and split-error
behavior. The storage test enumerates all topological orders on small DAGs,
including graphs with parallel edges, and compares the optimum with the
layered solver. The benchmark evaluates the ideal concentration of each returned
plan and compares the costs against the preceding implementation.

The Lean file models the arithmetic, chain construction, and supporting
cost and memo lemmas. Its proofs check in the Lean kernel without
a native decision procedure or admitted lemmas. The connection to the
Rust CLI and its greedy multi-target extractor is tested by conformance
and differential checks. A full Rust-to-Lean refinement proof remains
open.

[Experimental setup and equivalence procedure](reproducibility.md) · [Lean source](https://github.com/sahastasai/whisk/blob/optimize/compact-grid/proofs/Whisk.lean)

```sh
lean +leanprover/lean4:v4.22.0 proofs/Whisk.lean
cargo test --locked --workspace --release
cargo run --locked --release --bin e2e-tests
```
