# From a target to a search

![Whisk search, from input targets through grid enumeration or rewrite diagnostics, exact candidate pricing, and regularization.](flow.svg)

## Why the search became slow

The December 15 recording describes an earlier cloud run that failed
at roughly 256 GB and a newer version that avoided that failure. The
speaker's explanation was that the e-graph kept too many alternatives
in RAM. The recording gives neither the failing commit nor a query and
measurement trace, so the memory figure is historical evidence rather
than a benchmark result.

The early public source shows the mechanism. It seeded the target with
a huge modeled volume and expanded a fluid by halving that volume again.
The same concentrations could appear at many volume scales. At each
scale, the nudge rules generated both mix alternatives and symbolic
arithmetic. Equivalent expressions still need candidate nodes,
classes, parent links, and memo entries until the engine folds or
deduplicates them. The configured node limit was far beyond practical
memory. A time limit limits elapsed search, and a large rewrite batch
can still allocate many candidates before control returns to the runner.

The published 1:1 baseline, `449ab6c`, had already fixed volume at one
unit and folded arithmetic into literals. The direct grid takes the
next step. A fixed 1:1 model needs a finite arithmetic table, so Whisk
constructs the table directly. The optimizer still selects a low-cost
physical design from the admissible choices.

[Early volume-bearing generator](https://github.com/ucr-riple/whisk/blob/672f79f/fluido-generation/src/lib.rs) · [Published 1:1 baseline](https://github.com/ucr-riple/whisk/blob/449ab6c/fluido-generation/src/lib.rs)

## Start with one target

Take 1/256 from buffer and pure stock. Any path from stock to that
droplet needs at least eight mixes. One mix can add at most one factor
of two to the reduced denominator. Turn the question around and double
the target tick. To stay on the grid, choose buffer when the tick is at
most 128 and pure stock above 128. Each backward step reduces the
denominator by a factor of two. Reading the steps in reverse gives eight
mixes, which attains the lower bound. For 1/4, this reads as a chain
of two mixes. Make 1/2 from buffer and stock, then mix 1/2 with buffer.
This shortcut constructs the recipe itself and returns it without
building an e-graph.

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

## Reuse work across large requests

Every output remains a physical demand. A repeated sequence can still
produce identical cyclic trials. For 64 copies of the same target,
each possible starting position gives the same trial. Whisk runs that
trial once and still asks it for all 64 droplets. If a target is
already inside a pinned subgraph, the search cannot change that
target's chosen producers. Whisk charges one more output on the fixed
graph directly, including a new physical instance whenever required.
Identical joint and merged expressions also share one regularization
calculation. The public API continues to return both candidate records.

Storage optimization works at another level. It explores the sets of
mixes that could already have run. Different schedules reaching the
same set can leave different historical peak storage, so Whisk keeps
the smallest peak per set. Which mix is ready and how many droplets
are open depend only on the set. The compact solver derives both from
its mask and packs the peak into the same word when possible. It can
solve disconnected components separately while preserving the total
state limit. [Memory and very large batches](memory-batches.md)

## Give independent work its own workers

A target-order trial can run to completion with its own scratch
workspace. A shared counter hands out the next unclaimed trial so
a worker that finishes a quick trial can take another. The winner
is still selected by cost, mix count, and the original starting
position. The choices made within a trial remain sequential.

Joint and merged graphs can be regularized independently. Inside
one storage round, all candidate changes read the same starting
graph. Workers can price those candidates concurrently. An
incumbent can prune a candidate only when its bound and original
position rule out a win. At the end of the round, the chosen
change becomes the input to the next round. The two plans share
a worker budget, and a completed plan releases its slot for the
other plan's storage work.

The same dependency analysis applies to split errors. Separate
Monte Carlo batches can evaluate different samples once each
batch knows where to start in the seeded random stream. Whisk
returns the per-sample errors to an ordered accumulator to retain
the original floating-point arithmetic. In exhaustive split
analysis, corner masks are independent and each worker returns
a maximum, so there is no ordered sum.

### Audit the dependency boundaries with psync

An audit against psync revision `bed23b9` used two async adapters
around the actual Whisk calls, one for joint and merged
regularization and one for two sampling batches. For example, the
first adapter asked psync to explain this shape:

```rust,ignore
#[psync::graph(explain)]
async fn compare_plans(joint: &str, merged: &str) -> Result<(String, String), String> {
    let joint = plan(joint).await?;
    let merged = plan(merged).await?;
    Ok((joint, merged))
}
```

Here `plan` wraps `regularize_dot`, and the sampling adapter wraps
`expected_split_errors_dot`. With the psync checker installed, run
`cargo psync check --facts --deny` on the adapters, then
`cargo psync pdg compare_plans` or
`cargo psync pdg independent_sample_batches`. The compiler-facts
check found two concurrent levels and emitted zero warnings or
notes. The two calls in each adapter were in the same level;
the environment access it reported was a read of `FLUIDO_JOBS`.
The audit checked the adapter boundaries. Production executes
the CPU-bound operations on scoped worker threads and checks
ordered selection and numerical replay independently.

[psync](https://github.com/sahastasai/psync)

[Measure the complete CLI](benchmarks.md) · [Read the contract](contract.md)
