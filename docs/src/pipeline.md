# Follow a dilution through the compiler

Give Whisk 0.0 and 1.0 as inputs and ask for 0.25, 0.5, and 0.5. Read the
three numbers as three requested droplets. If 0.25 is made by diluting a
0.5 droplet with buffer, the quarter consumes a third 0.5 droplet. Two
mixes at 0.5 supply those three droplets. A third mix produces the
quarter. This calculation is the difference between an expression that
has the right value and a graph that can supply the right outputs.

```text
concentrations and requested output droplets
       ↓
concentration ticks and legal input pairs
       ↓
selected mix expressions and a shared graph
       ↓
regularized physical graph and its costs
```

[Optimization flow chart](flow.svg)

## 1. A request becomes ticks

The CLI binary is `fluido`. It parses repeated `--input-space` and
`--target-concentration` flags and converts their values through
`Concentration::from`. Concentration is represented by a quantized
`LimitedFloat`. In the current mixing model, tick 0 is pure buffer,
128 is one-half, and 256 is pure stock. The example asks for ticks
64, 128, and 128 using ticks 0 and 256.

The admissible terminal expressions are dispenses from the supplied
input concentrations. A tick can exist in the search graph even if the
user cannot dispense it. Extraction must either derive it from supplied
inputs or report that it cannot find a valid plan.

Start in `fluido/src/main.rs` at `handle_args` and in
`fluido-types/src/number.rs` at `LimitedFloat`.

## 2. A tick becomes a choice of recipes

Two equal-volume inputs at ticks `a` and `b` yield tick `t` when
`a + b = 2t`. For tick 128, `(0, 256)` and `(64, 192)` are both
candidates. The first pair can be dispensed directly for this request.
The second needs more recipes.

An **equivalence class** groups all known ways of making the same
concentration. A **candidate node** is one way of making it, such
as a dispense or an ordered pair of child classes. An **e-graph**
holds those classes and candidates together. Cycles are natural in
this representation. A mix of a tick with itself produces that
same tick. A usable recipe must bottom out at real dispenses and
have acyclic dependencies.

The general fast path enumerates the legal pairs and inserts them into
the graph directly. The diagnostic rewrite path arrives at them by
expansion and opposite nudges. A single target can also take the
certified stock-and-buffer shortcut when its input and cost conditions
hold.

Start in `fluido-generation/src/lib.rs` at `saturate_with_cost` or
`saturate_multi_with_cost`. The direct representation is in
`fluido-generation/src/grid.rs`. The CLI routes multi-target requests
through the same shared grid.

## 3. An expression becomes a physical plan

The DAG extractor chooses one candidate per class used by a design.
A **DAG** is a directed graph with no dependency cycles. The extractor
starts with available leaves and revisits a class when the selected
solution for a child improves. When two child plans share a class, the
first child's choice takes precedence. They still agree on the value
that class must produce. This makes the search tractable and explains
why it is greedy.

The cost of a candidate is evaluated on its selected DAG. A mix
with `u` requests runs `ceil(u / 2)` times because each physical
instance delivers two droplets. A physical instance draws its
inputs once. Each use of a stock leaf is a dispense. A parent
drawing two identical droplets contributes two uses even though
their graph labels match.

For the running example, the fixed-point search supplies a standalone
solution per target. The joint search tries target orders, holding
previously selected choices fixed while adding a target. It then checks
whether revisiting targets improves the design. Whisk also merges
standalone designs when they have structurally identical subexpressions.
The distinction matters because two plans for the same concentration
can have different reusable intermediates.

Start in `fluido-generation/src/extractor.rs` at `find_best_multi`,
`search`, and `price_with_scratch`. Follow the resulting expressions
into `fluido-ir/src/graph.rs` at `Graph::from_targets`. Mixer graph
edges run from producer to consumer. Explicit output edges consume
droplets just like edges to mixes do.

## 4. A physical plan becomes a usable schedule representation

The **regularizer** takes the mixer graph in DOT form and applies
sharing, duplication, and storage decisions. A shared intermediate
can save a mix and also tie up storage while it waits for its consumer.
If copying a mix costs less than keeping the spare droplet, the
regularizer can duplicate it. The multi-target API regularizes both
the joint and merged designs and chooses the smaller weighted cost.
Its report gives mix, pure-reactant, and storage counts alongside
the total.

The single-target path can also emit flat intermediate representation
(IR). It builds that IR from the selected mixer graph before DOT
regularization. With the optional `regalloc` feature, it computes live
values across the IR and colors the resulting interference graph to
estimate storage units. The multi-target CLI reports its regularized
graph and costs through a separate path.

Start in `fluido-core/src/lib.rs` at `search_mixer_design`,
`multi_target_candidates`, or `build_multi_target_design`. The graph
transform and storage policy live in `fluido-regularization`. Flat IR
and optional allocation live in `fluido-ir`.

## 5. A physical deviation is a separate question

The plan above assumes ideal equal splits. A physical device can split
unevenly. The regularization crate has functions to bound that error or
estimate its expected magnitude given a distribution of split biases.
Its duplication experiment changes which droplets share a producer,
then measures the resulting error. It gives researchers a way to study
the trade between robustness and extra mixes. It has its own inputs,
tests, and examples.

[Contributor workflow](contributing.md)
