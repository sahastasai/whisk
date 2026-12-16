# From a target to a search

![Whisk search, from input targets through grid enumeration or rewrite diagnostics, exact candidate pricing, and regularization.](flow.svg)

## Why the search became slow

The earliest search asked a general-purpose rewrite engine to discover
a finite arithmetic table. Every perturbation revisited combinations
of concentrations, and the runner built temporary match lists and
symbolic arithmetic terms before deduplicating alternatives. Earlier
versions also varied volume inside the graph. The same concentration
could then occur at many volume scales. That multiplied the search
space, which is where the historical memory problem came from.

The published 1:1 baseline fixed volume and folded arithmetic. It
still found the table by repeating rule matches, and extraction then
became the main expense for several targets. Each target-order trial
selected and repriced many candidate subgraphs. The important division
is between discovering which mixes are possible and selecting which
ones should actually run. The first has a closed form. The second
still needs a cost-aware search when stock costs or cross-target
sharing matter.

## Start with one target

Take 1/256 from buffer and pure stock. Any path from stock to that
droplet needs at least eight mixes. One mix can add at most one factor
of two to the reduced denominator. Turn the question around and double
the target tick. To stay on the grid, choose buffer when the tick is at
most 128 and pure stock above 128. Each backward step reduces the
denominator by a factor of two. Reading the steps in reverse gives eight
mixes, which attains the lower bound.

The certified shortcut applies to one target with only endpoint
concentrations in its input space and with zero pure-reactant weight.
An interior target needs both endpoints. A directly requested endpoint
needs only its corresponding dispense. Weighted
requests, intermediate stock solutions, and shared targets continue
through the general solver. Diagnostic rewrite runs still call the
rewrite runner.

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

While preparing the graph, Whisk resolves canonical children and computes
each node's base cost once. Pricing then reads contiguous records and
uses indexed counters with a generation stamp. In the small finite grid
the version memo is a dense exact array. Above 35,000 nodes the
diagnostic graph uses a bounded sampled memo of 16,384 buckets. Each
sampled hit checks the exact e-class, node index, and child versions.
An unrelated key competing for an occupied bucket is admitted with
probability approximately one quarter.

With unit mix cost and free stock, a candidate that keeps its first
child and adds a new mix costs at least that child's incremental cost
plus one. This bound can discard a candidate before allocating its
combined choices.

The slower tier is exact recomputation from the resident graph and child
solutions. It needs no scratch files or network. For a lookup cost `L`,
cold pricing cost `C`, and hit probability `h`, the expected lookup and
pricing time is approximately `L + (1 − h)C`. The memo pays off when
`hC > L`. The benchmark compares the current exact memo with candidate
pricing recomputed on every lookup. In the sampled memo, a collision can
cost time, and full tags prevent it from accepting an unrelated result.

## Share work across targets

The optimizer computes one standalone fixpoint for all target roots.
Every target-order trial uses it for its first target. The same fixpoint
also supplies the individual designs that the regularizer can merge.
Trials on the same graph can run concurrently, and ties are resolved in
the original trial order. A worker owns its temporary state, and workers
share the immutable graph and standalone solutions. Within a worker, a
bounded cache can reuse a completed search for the same target and the
same pinned choice map and ordered output requests. A target requested
twice remains two requests in that key.

The extractor remains greedy. Candidate order can change the chosen plan,
and physical metrics can vary on unmeasured cases. The equivalence test
covers candidate generation. It is separate from testing selected plans,
which checks target concentrations, available input leaves, and costs.

[Measure the complete CLI](benchmarks.md).
