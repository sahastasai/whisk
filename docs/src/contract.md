# The Whisk contract

The compiler receives a set of concentrations it may dispense and an
ordered sequence of output requests. It is asked to construct a valid
1:1 dilution plan and select a low-cost physical graph. Performance
changes must preserve that problem definition.

## 1. Concentration and availability

- The current concentration grid is 257 ticks from 0 through 256. Tick
  `t` denotes `t / 256`; decimal CLI inputs are rounded to the nearest
  tick by the existing representation.
- An ideal mix consumes two equal-volume droplets. Each output has the
  same concentration. An exact grid mix producing `t` has
  `left + right = 2t`.
- Roots represent requested outputs. Leaves that dispense a fluid must
  use a provided concentration. Every dependency path must terminate
  in dispenses. An unavailable target yields a generation error if
  the search cannot construct a valid recipe.
- Direct grid construction and completed rewrite saturation have the
  same ordered exact mix-pair projection in the 1:1 model. A diagnostic
  rewrite run may be intentionally partial.

## 2. Multiplicity, cost, and storage

- Each occurrence in the target list requests one physical droplet.
  An output edge consumes a droplet even if its producer also feeds a mix.
- One physical mix yields two droplets. Hence `u` demands on a selected
  mix need `ceil(u / 2)` instances. Count duplicate dependency edges
  separately. One physical instance consumes its two inputs once.
- Mix cost counts physical instances. Reactant cost applies to each
  pure-stock dispense. Regularized cost also includes storage at the
  given weight. Keep extraction cost and regularized cost separate in
  interfaces and measurements.
- The regularized graph retains every output and a valid schedule for
  the described 1:1 device. The storage analysis reports the minimum
  peak when exact search completes, or an achievable upper bound when
  the configured state cap prevents an exact result. The cap counts
  distinct finished sets, including the initial set.
- Both the joint and merged candidates remain available to library
  callers. Selection compares their regularized costs and keeps the
  joint candidate on a tie. Across search implementations, equivalent
  tied plans may use different expression or DOT representations.

## 3. Optimization obligations

- The certified single-target shortcut may use its minimum-mix theorem
  only for endpoint-only stocks and zero reactant weight. The other
  cases continue through the general search and pricing model.
- Memo lookups must require exact key equality. In a pinned search the
  key includes the root, ordered requested outputs with multiplicity,
  and all pinned choices. Cached and recomputed results must agree.
- A pinned root can be repriced directly only when its full dependency
  closure is already fixed. Repricing adds an output demand and can
  require extra physical instances.
- A skipped cyclic trial must have the exact same ordered roots as an
  earlier trial. Omitting a duplicate trial cannot omit one of its
  output requests.
- In the storage solver, keep the smallest peak of any prefix reaching
  the same finished set. Ready mixes and open droplets depend only on
  that set. Each transition adds one finished mix, allowing old layers
  to be released. Parallel dependency edges count separately in the
  open cut.
- Independent trials and candidate scores may complete in any order.
  Price, physical mixes where applicable, and the original index
  determine the same winner as the serial order. Each storage
  unsharing round commits at most one candidate from its fixed
  input graph. Joint and merged regularization share one worker cap
  within a query.
- Changing the worker count preserves the numerical split-error
  reports. Each Monte Carlo batch starts at the original seeded
  generator state for its first sample. Accumulate results in
  sample order. Exact corner enumeration still evaluates every
  mask and reports the largest absolute error.
- Rewrite limits, e-graph dumps, graph output, flat IR where supported,
  and the optional allocation path remain available. The split-error
  tools continue to evaluate the physically regularized graph under
  their own error models.

## 4. Evidence for a change

Run workspace and end-to-end tests, then reproduce both the small and
large differential workloads. Check target concentrations, leaves,
multiplicity, physical mix counts, regularized cost, and unavailable
input behavior before comparing elapsed time and peak RSS. For storage
changes, compare the exact result against an independent walk through
every topological order of small graphs, including parallel edges.
Use the existing worker counts when making arithmetic or layout
comparisons.

Lean proves the grid arithmetic, the endpoint-chain result, and
specific memo, periodicity, and storage-transition properties.
Rust tests and cross-revision benchmarks connect those statements to
the implementation. The greedy global search makes no universal
optimality promise. The evidence page lists the measured cases and
the limits of the comparison.

[Verification](verification.md) · [Measured workloads](benchmarks.md)
