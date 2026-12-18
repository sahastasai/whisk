# Choose a build for a workload

A **workload** is an ordered collection of Whisk requests with weights. Each
request specifies the stock concentrations, every requested output, and any
design cost weights. The workload describes what a scientist needs. A
**build configuration** describes how much CPU concurrency and reusable
workspace Whisk can use to solve those requests. This distinction lets you
change solver resources while keeping the experiment design problem fixed.

EdForge uses a parameterized template, filters configurations by deployment
constraints, and selects from a Pareto frontier. Whisk uses that separation and
measures its candidates on the current Linux host. A recommendation speaks for
the workload and machine that measured it.

## Build configuration

Each axis is independent. Pick a value directly at compilation or provide a
list of values for that axis in a workload query. Cargo tracks changes to the
compile-time variables and rebuilds affected code.

| Compile-time setting | Default | What it controls |
| --- | ---: | --- |
| `FLUIDO_BUILD_WORKERS` | 8 | Maximum concurrent workers, from 1 to 64 and bounded by the CPUs available to the request |
| `FLUIDO_BUILD_DENSE_NODES` | 35,000 | Largest graph using a dense exact price memo per worker. Zero bypasses the dense memo |
| `FLUIDO_BUILD_MEMO_SLOTS` | 16,384 | Capacity of the sampled price memo per worker, as a power of two or zero to disable it |
| `FLUIDO_BUILD_PINNED_ENTRIES` | 16 | Number of exact pinned-search entries retained per extraction worker. Zero disables the memo |
| `FLUIDO_BUILD_STORAGE_MIB` | 32 | Default shared reservation for simultaneous exact storage searches, in MiB |
| `FLUIDO_BUILD_BATCH_PARALLEL_MIN` | 8 | Minimum batch size for automatic parallel work. The worker cap still applies |
| `FLUIDO_BUILD_PINNED_MAX_TERMS` | 512 | Maximum total number of requested roots and selected nodes in a pinned memo entry. Zero prevents caching those entries |
| `FLUIDO_BUILD_STORAGE_COUNT_STEPS` | 1,024 | Work budget for counting reachable storage states before using the exact frontier. Zero skips the counting probe |
| `FLUIDO_BUILD_STORAGE_FEASIBILITY_MIN` | 512 | Minimum known reachable state count at which to try the faster exact feasibility search |
| `FLUIDO_BUILD_STORAGE_FAILED_STATES` | 8,192 | Maximum failed states retained by each feasibility search. Zero uses the exact frontier directly |

For example, compile a serial build that recomputes prices and uses an 8 MiB
reservation for exact storage search.

```sh
FLUIDO_BUILD_WORKERS=1 FLUIDO_BUILD_DENSE_NODES=0 \
FLUIDO_BUILD_MEMO_SLOTS=0 FLUIDO_BUILD_PINNED_ENTRIES=0 \
FLUIDO_BUILD_STORAGE_MIB=8 cargo build --locked --release -p fluido
```

A cache miss recomputes from the e-graph. A cache hit compares the full key.
A worker cap changes which searches can overlap. A storage reservation may
make a solve wait, and a larger individual solve can run alone. The reservation
accounts for exact frontier workspaces. Whole-process peak RSS also includes
the e-graph, other workspaces, and materialized output. `FLUIDO_JOBS` can reduce
the baked worker cap at runtime. `FLUIDO_STORAGE_MIB` can replace the baked
storage reservation. The explorer clears runtime overrides when measuring.

The storage knobs choose how Whisk attempts an exact solve. If a probe is
inconclusive or a feasibility search exhausts its memo allowance, Whisk
falls back to the exact frontier. The 200,000-state cutoff that determines
when Whisk reports an achievable upper bound stays fixed.

## Query, measure, and select

Open the Rust terminal UI from the repository root. With no arguments it
uses the [example query](reproduction/tune.toml). To try your own workload
and build settings, copy the example and pass the path to your edited file.
Linux and `prlimit` from util-linux are required.

For example, add the following lines to the example query's `[space]` table
to compare two counting budgets and two feasibility memo capacities. Omitted
axes use their defaults. Each additional value multiplies the number of
builds in an exhaustive run.

```toml
storage_count_steps = [0, 1024]
storage_feasibility_min = [256]
storage_failed_states = [0, 8192]
```

```sh
cargo whisk-tune
cargo whisk-tune my-workload.toml
```

The TUI shows the feasible Pareto frontier, ordered by the selected objective.
Use **↑/↓** to inspect a build, **L** to order by latency, **M** to order by
memory, and **W** to write the selected build command to `whisk-build.sh`.
Run the exported recipe with `sh whisk-build.sh`. Use `--export PATH` for a different destination. An existing file is protected
from overwrite. `--batch` prints the same frontier for a scripted run.
The explorer keeps its candidate builds in a separate Cargo target directory.

For each configuration, Whisk measures median elapsed time for each workload
case, then takes the weighted mean of those medians. Peak RSS is the largest
observed high-water mark across all repetitions and cases. Each run also has
an address-space cap. A configuration is eligible only if every measured run
finishes within the deadline and RSS constraint and matches the reference
build's complete stdout on that request. The reference has its own time limit.
A timeout, build failure, missing measurement, or output mismatch disqualifies
that point. The matching-output check is a differential test and covers only
the submitted workload.

One feasible build dominates another when it improves at least one measured
metric and is at least as good in the other. The frontier retains all feasible
builds that survive this comparison. Selection uses the chosen metric first,
then the other metric, then the build parameters for deterministic ties.

The default search evaluates the entire declared space. Set `trials` and
optionally `seed` in the query to give the adaptive search a candidate budget.
That search uses a lightweight bandit policy. It learns how each setting has
performed, samples untried configurations, and gives a negative reward to
failed trials. It can miss better builds because it measures only a subset
and setting interactions matter. The two modes apply identical admission rules
and compute the same frontier over whichever feasible points they measured.

## Measurement on the example query

On the Ryzen 7 PRO 4750U laptop, all four example configurations matched the
reference on both requests. The measured frontier included a one-worker build
at 10.26 MiB and 0.886 s weighted latency and an eight-worker build at
12.31 MiB and 0.290 s. Both kept the dense memo. These observations show the
tradeoff for this query. A three-candidate adaptive run with seed 42 also retained both of those build configurations on its measured frontier. [Exhaustive run](reproduction/tune-run.txt) · [Adaptive run](reproduction/tune-adaptive.txt)
