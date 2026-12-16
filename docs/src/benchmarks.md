# Measure speed and memory

[Experimental setup, exact queries, outputs, and reproduction protocol](reproducibility.md)

The [Linux benchmark script](benchmark.py) compares two release executables.
It validates exact ideal concentrations and available leaves in every printed
plan. It checks that the optimized modes return the same expressions and
costs and that those costs agree with the baseline. The
`Intermediate stock`, `Mixes cost zero`, and `Unavailable target` cases
exercise fallback inputs and failure behavior. Select a workload with
`--case`. The address-space limit for each process is 512 MiB.

```sh
git worktree add --detach /tmp/whisk-before 449ab6c
(cd /tmp/whisk-before && cargo build --locked --release -p fluido)
cargo build --locked --release -p fluido
python3 docs/src/benchmark.py \
  /tmp/whisk-before/target/release/fluido target/release/fluido
```

## Reproducing memory growth in the early public revision

The June 2024 public revision `672f79f` predates the fixed-volume
1:1 search. I ran its release binary with inputs 0 and 1 and target
0.25 under the same 512 MiB address-space cap. Each historical row
is one run. A larger rewrite budget let this same small query build
substantially more graph and consume more RAM.

| Revision and case | Requested rewrite time | Complete CLI time | Peak RSS | Outcome |
|---|---:|---:|---:|---|
| 2024, quarter strength | 1 s | 1.343 s | 56.3 MiB | 143,904 enodes, then time limit |
| 2024, quarter strength | 5 s | 5.740 s | 338.5 MiB | 374,494 enodes, then time limit |
| 2024, quarter strength | 10 s | 9.681 s | 469.9 MiB | Allocation failed under the process cap |
| 2024, README sample, 0 and 0.04 to 0.01 | 1 s | 1.190 s | 107.2 MiB | 60,310 enodes, then time limit |
| Current, quarter strength | Direct 1:1 path | 0.006 s | 12.6 MiB | Valid 1:1 plan, two mixes |

The first two historical quarter-strength runs printed a candidate
using concentrations 0.37 and 0.13, which the request did not supply.
The earlier cost function penalized those leaves. The current request
contract requires every dispense to come from the input space. Treat
the historical measurements as evidence about graph growth, with
the published 1:1 revision below providing the valid-plan
comparisons. The current quarter time is a median of three runs.

To reproduce the first historical row using a release binary from
`672f79f` on Linux:

```sh
(ulimit -v 524288; ./target/release/fluido --time-limit 1 \
  --input-space 0 --input-space 1 --target-concentration 0.25)
```

## Parallelism pass

For this comparison the process was pinned to one logical CPU per
core on the same eight-core Ryzen 7 PRO 4750U, with a 512 MiB
address-space limit. The times are three-run medians in seconds.
The first two time columns compare equal worker budgets. The
prior release capped the worker count at four.

| Workload | Prior, 4 workers | Current, 4 workers | Current, 8 workers | Current peak RSS at 8 |
|---|---:|---:|---:|---:|
| 8 distinct targets | 1.605 | 1.258 | 0.902 | 41.9 MiB |
| 16 distinct targets | 2.999 | 2.414 | 1.626 | 41.7 MiB |
| 32 distinct targets | 9.038 | 8.888 | 5.939 | 17.5 MiB |
| 48 periodic outputs | 0.050 | 0.050 | 0.046 | 12.0 MiB |

All four workloads produced byte-identical CLI output across
three repeats, worker counts, and revisions. The larger peak
on two cases comes from scoring storage candidates concurrently.
The 32-target workload spends most of its time on extraction,
where the larger pool of workers accounts for most of the gain.

To repeat the large-query checks, use `cc5a19b` as the baseline and
pass `--large --baseline-jobs 4 --jobs 4` or change `--jobs` to `8`. Select
`--case '32 distinct'` to include the wider workload.

### Split-error analysis

On the regularized graph from the 32-target case, 300,000
Monte Carlo samples took a median **0.690 s** with one worker
and **0.196 s** with four. A run from the preceding revision
took **0.692 s**. The per-target means and tolerance counts
matched bit for bit at one, four, and eight workers. The sample
call used `MEASURED_SPLIT_BIAS`, tolerance `0.005`, and seed `12345`.

A synthetic 21-mix chain with 20 relevant splits has 1,048,576
sign patterns. With split bound `0.05`, exhaustive error analysis
took **0.451 s** with one worker, **0.130 s** with four, and
**0.081 s** with eight, all three-run medians. The numerical
report agreed bit for bit with the serial implementation.
The complete corner search stayed exact.

## Larger workloads

All runs use a 512 MiB address-space cap. This table separates the
initial published 1:1 revision, the previous optimized release, and
the new batch and storage changes. The new times are medians of
three full runs per worker setting. The preceding-pass column is
one paired serial run per workload. The initial revision was timed
to 45 seconds for the eight-distinct and 64-identical cases.

| Workload | Initial `449ab6c` | Before batch changes | Now, 1 worker | Now, up to 4 workers | Now, maximum RSS | Regularized mixes / storage |
|---|---:|---:|---:|---:|---:|---:|
| 8 distinct targets | >45 s | 10.100 s | 2.705 s | 1.231 s | 17.3 MiB | 27 / 5 |
| 16 distinct targets | | 17.490 s | 7.684 s | 3.819 s | 18.1 MiB | 45 / 8 |
| 64 identical outputs | >45 s | 35.180 s | 0.045 s | 0.045 s | 13.0 MiB | 32 / 0 |
| 48 periodic outputs | | 34.218 s | 0.058 s | 0.061 s | 13.0 MiB | 28 / 0 |

Blank cells are unmeasured. The two initial timeouts had peaked at
17.1 and 17.6 MiB RSS at cutoff. These timings measure the published
branch after it fixed the volume blow-up. The earlier 256 GB incident
was reported in the recording with no recoverable benchmark setup.

For all four cases, the output concentrations and full regularized
cost tuples matched the preceding optimized release. The 64-output
case still requires 32 mixes. The speedup comes from running one
distinct search trial and repricing fixed graphs, not from losing
any of the 64 outputs. The wide distinct workload still performs
more genuine search. In a separate 16-target diagnostic run, 2.84 s
was extraction and about 1.34 s was regularization.

Two additional stress queries were run on the final revision with
up to four workers and the same limit. The 32-distinct-target query
finished in **11.051 s** at **13.9 MiB** peak RSS. Its regularized
graph used 72 mixes, 27 reactant dispenses, and 14 storage units.
The 256-identical-output query finished in **0.214 s** at **12.9 MiB**,
with 128 mixes and zero storage. The checker evaluated every
returned expression and verified the target count and concentration.
These two cases are selectable with `--case` and have final-revision
measurements only.

```sh
git worktree add --detach /tmp/whisk-pre-batch b4535d2
(cd /tmp/whisk-pre-batch && cargo build --locked --release -p fluido)
cargo build --locked --release -p fluido
python3 docs/src/benchmark.py \
  /tmp/whisk-pre-batch/target/release/fluido target/release/fluido \
  --large --jobs 4 --runs 1
```

## Second optimization pass

The same AMD Ryzen 7 PRO 4750U and 512 MiB process limit were used for
the second optimization pass. The previous column is the first
optimized release at `e69fef8`. Each time is the median of three complete
CLI invocations. All requested concentrations and reported costs agree
across the benchmark.

| Case | First pass | Current serial | Current with two workers |
|---|---:|---:|---:|
| Direct stock, 0 | 5 ms | 4 ms | |
| 1/2 | 156 ms | 6 ms | |
| 1/256 | 157 ms | 7 ms | |
| 95/256, reactant weight 2 | 150 ms | 59 ms | |
| 5/256, 31/256, 95/256 | 2,857 ms | 97 ms | 89 ms |
| 1/4, 1/2, 1/2 | 2,243 ms | 64 ms | 71 ms |

Peak RSS across these rows was 11.1 MiB. Disabling the candidate memo raised the two
serial multi-target cases to 169 ms and 111 ms. Use one worker by
default. In the repeated-target case a single worker reused more of its
pinned searches.

To reproduce this comparison, replace `449ab6c` in the command above
with `e69fef8`.

## First optimization pass

AMD Ryzen 7 PRO 4750U, x86-64 Linux, Rust 1.100.0, release profile. Time is
the median of three complete CLI processes. Peak RSS is the highest of
those three runs. The launch, graph construction, extraction, and
regularization are included. Baseline is the published
[`449ab6c` branch tip](https://github.com/ucr-riple/whisk/tree/449ab6c).

| Case | Baseline time | One worker | Two workers | Baseline peak RSS | Optimized peak RSS |
|---|---:|---:|---:|---:|---:|
| Direct stock, 0 | 0.006 s | 0.005 s | | 10.7 MiB | 10.7 MiB |
| 1/2 | 0.813 s | 0.164 s | | 17.6 MiB | 10.7 MiB |
| 1/256 | 0.876 s | 0.169 s | | 17.6 MiB | 10.7 MiB |
| 95/256, reactant weight 2 | 1.029 s | 0.164 s | | 17.7 MiB | 10.8 MiB |
| 5/256, 31/256, 95/256 | 12.787 s | 2.990 s | 1.738 s | 17.5 MiB | 11.0 MiB |
| 1/4, 1/2, 1/2 | 10.593 s | 2.305 s | 1.613 s | 16.8 MiB | 11.0 MiB |

All rows used pure stock and buffer. Every measured cost matched the
baseline. For the two multi-target cases, the one-worker cache-disabled
times were 3.684 s and 2.776 s. The sampled memo lowered median
one-worker time by about 19% and 17%, respectively. The observed 11 MiB
peak and successful 512 MiB capped runs leave headroom on an 8 GB machine
for workloads of this size. Runtime depends on CPU, the number of
requested targets, and the selected cost weights.

The release workspace tests and CLI fixture pass. Additional extraction
checks cover all 257 output ticks from stock and buffer. The rewrite
comparison checks the candidate graph independently from the finished
mixers. Measurements cover the default 1:1 model on Linux.

The three-distinct-target case was also run three times with the process
restricted to one logical CPU and the same 512 MiB limit. The median
was 2.987 s and the highest peak RSS was 11.3 MiB. The eligibility check
kept this run serial even with `FLUIDO_JOBS=2`.
