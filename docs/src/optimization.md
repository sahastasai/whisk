# How the search got faster

![Whisk search, from input targets through grid enumeration or rewrite diagnostics, exact candidate pricing, and regularization.](flow.svg)

## Build the finite graph directly

The older rewrite search starts from a target, creates a pair of equal
concentrations, then nudges one input up and the other down. The December
recording described an older memory failure around 256 GB. The latest
published branch at the time, `449ab6c`, had already fixed the volume at one
unit and folded concentration arithmetic. The benchmark uses that branch.

A concentration tick `t` represents `t / 256`. For its mix pairs, the first
tick ranges from `max(0, 2t − 256)` through `min(256, 2t)`. For each first
tick `a`, the other tick is `2t − a`. This enumerates every ordered mix
that the smallest nudge step can reach from `(t, t)`. A target at either
endpoint stays there. From an interior tick, reachable child ticks grow
toward the midpoint, whose children cover the entire grid. The full grid
has 33,025 ordered mix pairs and at most 514 concentration, volume, and
fluid classes combined. Both operand orders are present because they can
matter to greedy tie resolution.

Whisk inserts those pairs into `egg` directly. That skips repeated pattern
matching, matches held in memory, and arithmetic enodes that were only needed
to generate mix alternatives. A regression test compares the complete ordered
mix projection against rewrite saturation for endpoint-only, boundary, and
interior target sets.

## Keep exact pricing with a bounded memo

Extraction still selects a shared directed acyclic graph. One mix that
supplies `u` droplets costs `ceil(u / 2)` physical mix instances, and
each instance consumes two input droplets. The extractor reuses pricing
workspace, deduplicates reverse dependencies, and delays candidate
closure cleanup until a candidate improves the incumbent.

The bounded memo holds 16,384 buckets per active search. Each hit checks
the exact e-class, enode index, and child solution versions. A miss reads
the current child solutions and recomputes the candidate against the graph.
A sampled replacement policy admits an unrelated key competing for an
occupied bucket with probability approximately one quarter. An empty bucket
or the same candidate with new versions is updated immediately. This helps
keep useful entries through a large scan and bounds cache storage as the
candidate set grows.

The slower tier is exact recomputation from the resident graph and child
solutions. It needs no scratch files or network. For a lookup cost `L`,
cold pricing cost `C`, and hit probability `h`, the expected lookup and
pricing time is approximately `L + (1 − h)C`. The memo pays off when
`hC > L`. The benchmark compares the default with the memo disabled.
A collision can cost time, and full tags prevent it from accepting an
unrelated result.

## Share work across targets

The optimizer computes one standalone fixpoint for all target roots.
Every target-order trial uses it for its first target. The same fixpoint
also supplies the individual designs that the regularizer can merge.
Trials on the same graph can run concurrently, and ties are resolved in
the original trial order. A worker owns its temporary state, and workers
share the immutable graph and standalone solutions.

The extractor remains greedy. Candidate order can change the chosen plan,
and physical metrics can vary on unmeasured cases. The equivalence test
covers candidate generation. It is separate from testing selected plans,
which checks target concentrations, available input leaves, and costs.

[Measure the complete CLI](benchmarks.md).
