# Whisk experiment record and reproduction protocol

[Download the report, runnable scripts, fixtures, and raw output](reproduction/whisk-reproduction.zip).

This report covers the Whisk compiler experiments from the historical
rewrite engine through the parallel implementation at `73821db`.
The input is a dilution request or a mixer graph. The measured device
is the computer that runs Whisk. The experiment does not measure
liquid handling time, pipette precision, or a fabricated microfluidic
device.

## 1. Device and software

| Item | Setting |
|---|---|
| Benchmark computer | HP EliteBook 845 G7 Notebook PC |
| Processor | AMD Ryzen 7 PRO 4750U, x86-64, 8 physical cores and 16 logical CPUs |
| Installed RAM | 32 GB class machine, `/proc/meminfo` reported 32,168,420 KiB, about 30.7 GiB usable |
| Operating system | NixOS 26.05, Linux x86-64. Kernel `7.3.4` observed while packaging the record |
| Rust and Cargo | Rust 1.100.0, commit `0ef1bc386059496dada8fb35b50425aab2ea637a`, LLVM 23.1.5; Cargo 1.100.0 |
| Build | `cargo build --locked --release -p fluido`, using each revision's lockfile. The default feature set was used for timing. The early public revision links Z3 |
| Driver | Python 3.13.18, Linux `wait4` and `RLIMIT_AS` |
| Parallel CPU affinity | Linux CPUs `0,2,4,6,8,10,12,14`, one logical CPU from each of the eight physical cores |
| Memory envelope | 512 MiB address-space limit for each measured process |
| Proof tool | Lean 4.22.0 |
| psync audit | `bed23b9afb0f3e98f1c9823b321a9f6b5c96182b`, Rust nightly `2026-11-20` |

The CPU affinity above applies to the controlled parallel comparison
and split-analysis checks. Earlier measurements did not use that
affinity mask. The time values are elapsed wall time, not CPU time.
CLI timing starts before process launch and ends at process exit. It
includes search, extraction, regularization and output. The probe
also reports an inner timer covering the split-analysis API call,
including DOT parsing, but excluding process launch and output.
On Linux `wait4` reports peak RSS in KiB. The tables divide by 1024
to report MiB. The address-space limit and resident-memory reading
measure different things. Frequency, thermal state, and competing
host activity were not fixed, so timing should be reproduced within
an environment rather than treated as an exact prediction.

There was no physical assay, pipette, or OpenDrop board connected
to the timed runs. The modeled operation consumes two equal-volume
droplets and produces two droplets at the mean concentration.
The split-noise experiments change daughter volumes numerically.
They do not measure new split-error data. The December meeting's
roughly 256 GB failure is a historical report with an unknown exact
command and workload. The bounded local reproduction below is a
separate experiment.

## 2. Sources and query definitions

| Label | Git revision | Role |
|---|---|---|
| `historical` | `672f79fe523e02f3248125f64fef925820d4bacb` | June 2024 volume-bearing rewrite implementation |
| `initial` | `449ab6cb5966939a5c82ea06f5275921f1d0943f` | Original published 1:1 comparison baseline |
| `grid` | `e69fef88a9947ffe1d26120578993a230a2e73dd` | Direct e-graph and bounded pricing memo |
| `certified` | `b4535d2346550da5bf0fdce3ba6f9b903aceeb9a` | Endpoint shortcut and indexed/DAG extraction |
| `batch` | `cc5a19bb90e690a3371b2ede22f2beacf42e31f2` | Batch extraction and storage baseline for the parallel pass |
| `current` | `73821db558faee3ea2caa494651bb9b6419bfae3` | Shared worker budget and split-analysis parallelism |

The timed compiler uses decimal CLI flags. To avoid ambiguity the
table expresses modern concentration inputs and outputs as integer
ticks. A tick `t` is `t/256`. Target order and multiplicity are part
of the query. Every target below becomes a separate
`--target-concentration` argument. Defaults are
`--time-limit 10`, one mix-cost unit, zero reactant-cost units, and
three storage-cost units. The time-limit argument bounds the rewrite
runner when selected. It is separate from the harness wall-clock cutoff.

| Query | Supplied ticks | Requested ticks, in order | Weight override |
|---|---|---|---|
| Stock | 0, 256 | 0 | |
| Half | 0, 256 | 128 | |
| Grid edge | 0, 256 | 1 | |
| Weighted | 0, 256 | 95 | `--reactant-cost 2` |
| Three targets | 0, 256 | 5, 31, 95 | |
| Repeated target | 0, 256 | 64, 128, 128 | |
| Intermediate stock | 0, 208 | 52, 104 | |
| Mixes cost zero | 0, 256 | 128, 128 | `--mixing-unit-cost 0` |
| Unavailable target | 0 | 1 | |
| Eight distinct | 0, 256 | 5, 11, 31, 47, 65, 95, 123, 191 | |
| Sixteen distinct | 0, 256 | 5, 11, 17, 23, 31, 47, 61, 65, 77, 95, 109, 123, 143, 171, 191, 229 | |
| 64 identical | 0, 256 | 64 occurrences of 128 | |
| 48 periodic | 0, 256 | 16 consecutive copies of [64, 128, 128] | |
| 32 distinct | 0, 256 | `8k + 1` for `k = 0, …, 31`, in ascending order | |
| 256 identical | 0, 256 | 256 occurrences of 128 | |
| New quarter | 0, 256 | 64 | |

For example, the three-target reproduction is exactly:

```sh
FLUIDO_JOBS=2 ./target/release/fluido --time-limit 10 \
  --input-space 0 --input-space 1 \
  --target-concentration 0.01953125 \
  --target-concentration 0.12109375 \
  --target-concentration 0.37109375
```

The historical workload uses the old CLI's decimal semantics.
The quarter query supplied `0` and `1`, requested `0.25`, and
used rewrite budgets of 1, 5, and 10 seconds. The README workload
supplied `0` and `0.04`, requested `0.01`, and used a one-second
rewrite budget. These are single observations. The 2024 version
allowed volume-bearing expressions, which makes its output and cost
model different from the published 1:1 baseline.

The two split-analysis inputs are exact archived DOT fixtures:

- [Regularized 32-target graph](reproduction/fixtures/regularized-32-targets.dot).
  This was the graph emitted for the ascending 32-target batch from
  the batch revision. The probe calls `expected_split_errors_dot`
  with 300,000 samples, `MEASURED_SPLIT_BIAS`,
  tolerance `0.005`, and seed `12345`. There are 32 result rows.
- [Synthetic 21-mix chain](reproduction/fixtures/21-mix-chain.dot).
  The first mix uses stock and buffer; every subsequent mix uses the
  preceding result and a new buffer droplet. The probe calls
  `split_errors_dot` with `epsilon=0.05`. There are 20 relevant
  splits and 1,048,576 sign patterns. The result has one row.

## 3. Outputs and observed measurements

### Historical growth

| Query and budget | Wall time | Peak RSS | Output |
|---|---:|---:|---|
| Old quarter, 1 s | 1.343 s | 56.3 MiB | 143,904 e-nodes; stopped at time limit |
| Old quarter, 5 s | 5.740 s | 338.5 MiB | 374,494 e-nodes; stopped at time limit |
| Old quarter, 10 s | 9.681 s | 469.9 MiB | Allocation failed under the process cap |
| Old README sample, 1 s | 1.190 s | 107.2 MiB | 60,310 e-nodes; `(mix (fluid 0.04 1.0) (fluid 0.0 3.0))` |
| Current quarter, median of 3 | 0.006 s | 12.6 MiB | `(mix (fluid 0.0 1.0) (mix (fluid 0.0 1.0) (fluid 1.0 1.0)))`; cost 2 |

The first two old quarter runs printed
`(mix (fluid 0.37 1.0) (fluid 0.13 1.0))`. Those leaves are
unavailable for the request. This is evidence of historical search
growth. The valid-plan performance comparison starts at
`449ab6c`. [Historical terminal output](reproduction/evidence/historical-quarter-5.txt) · [Allocation failure](reproduction/evidence/historical-quarter-10.txt)

### Valid modern plans

The following samples align the key outcomes across the experiment
series. Costs are the program's costs. Physical counts in parentheses
are `mixes, pure-stock dispenses, storage units`, after regularization.
Dashes indicate a comparison without a measurement. The 45-second
cutoffs are censored observations, not completed run times.

| Query | Initial 1:1 wall time | Later measured wall time | Verified output cost |
|---|---:|---:|---|
| Half | 0.813 s | 0.006 s, certified | 1 |
| Grid edge | 0.876 s | 0.007 s, certified | 8 |
| Weighted | 1.029 s | 0.059 s, certified | 12 |
| Three targets | 12.787 s | 0.089 s, certified with 2 workers | joint 12; regularized 21 (12, 3, 3) |
| Repeated target | 10.593 s | 0.064 s, certified with 1 worker | joint 3; regularized 3 (3, 2, 0) |
| Eight distinct | >45 s | 0.902 s, current with 8 workers | joint 26; regularized 42 (27, 6, 5) |
| Sixteen distinct | — | 1.626 s, current with 8 workers | joint 45; regularized 69 (45, 9, 8) |
| 64 identical | >45 s | 0.045 s, batch with 1 worker | joint 32; regularized 32 (32, 32, 0) |
| 48 periodic | — | 0.046 s, current with 8 workers | joint 28; regularized 28 (28, 20, 0) |
| 32 distinct | — | 5.939 s, current with 8 workers | joint 71; regularized 114 (72, 27, 14) |
| 256 identical | — | 0.214 s, batch stress run | joint 128; regularized 128 (128, 128, 0) |

The main timing tables use the median of three runs per setting.
The reported peak RSS is the highest of those runs. The separate
two historical large cutoffs and the original 32/256 stress checks
were single observations. The rows above come from several campaigns
with different worker counts; use the equal-budget comparison to
attribute the extra gain to parallel scheduling. For example, 16
distinct targets took **2.999 s** with the prior four-worker
implementation, **2.414 s** with the new four-worker implementation,
and **1.626 s** with eight workers. [First pass](reproduction/evidence/first-pass.txt) · [Parallel medians and output digests](reproduction/evidence/parallel-medians.txt) · [Batch medians](reproduction/evidence/large-batches.txt) · [Stress output](reproduction/evidence/stress.txt)

The benchmark checks each leaf against the supplied stocks, evaluates
each mix with rational arithmetic, and compares the ordered expression
results with the requested ticks, including repeated outputs. It compares
reported joint and regularized costs across compatible revisions. The
paired parallel campaign also compared hashes of the complete stdout,
including the graph. For example, the 16-target query had the same
output digest in all tested modes. The unavailable-target control checks
for the explicit `No valid mixer found` error. Tests also cover graph
regularization, physical-use pairing, storage, diagnostic paths, and the
optional allocation feature. The rational expression replay verifies
concentrations and leaves. The regularizer's graph and physical capacity
properties have separate Rust tests.

### Split-analysis results

| Probe | Prior or one worker | Four workers | Eight workers | Output comparison |
|---|---:|---:|---:|---|
| 300,000 seeded samples | 0.692 s prior; 0.690 s current serial | 0.196 s | 0.215 s | Every target's nominal concentration, mean, and fraction within tolerance matched bit for bit |
| 1,048,576 exact corners | 0.451 s current serial | 0.130 s | 0.081 s | Nominal concentration, maximum error, sensitivities, split count, and exact flag matched bit for bit |

Times above are probe API times. Current times are three-run medians.
The prior Monte Carlo value is a single comparison run. The exact
result has `splits=20` and `exact=true`. Hexadecimal fields are
IEEE-754 `f64` bit patterns in the order printed by the probe,
which avoids tolerances and decimal rounding in comparison.
[Complete expected sample output](reproduction/evidence/monte-carlo-expected.hex) · [Complete expected corner output](reproduction/evidence/corner-expected.hex)

## 4. Formal equivalence and its scope

### Search space

The Lean model works over ticks `0…256` and the **ordered mix-pair
projection**: each candidate is the triple `(output, left, right)`.
It abstracts away e-class IDs, arithmetic-term nodes, and the order
in which the rewrite runner finds candidates.

1. `nudge_pair_iff` checks both directions. Start from the self-mix
   `(t,t)`, nudge one input up and the other down by one tick, and
   optionally swap the inputs. These operations generate exactly
   the in-range ordered pairs with `left + right = 2t`. The proof
   reconstructs an arbitrary valid pair by induction on its offset.
   `coarse_nudge_preserves` shows that larger symmetric grid shifts
   add no extra pairs.
2. `exposed_iff` proves which concentrations become expandable.
   An endpoint seed only exposes itself. From any interior tick
   the pair `(t−1,t+1)` exposes neighboring ticks. We can reach
   the midpoint, and the midpoint can expose every in-range tick
   using pairs `(k,256−k)`. `multi_seed_exposed_iff` proves the
   union rule for several seeds.
3. `enumerated_range_iff` identifies the exact inclusive bounds used
   by the direct builder. `direct_projection_iff` joins candidate
   arithmetic and reachable classes into the projection equivalence.

Thus completed saturation of the modeled 1:1 rules and direct
enumeration describe the same legal step relation. The Rust test
`direct_grid_matches_saturated_mix_projection` independently
compares the actual builders' exact ordered triples for three seed
lists, including endpoints, the grid edge, and mixed interior
requests. A rewrite run stopped by a diagnostic time, node, or
iteration limit can expose a partial graph.

### Result equivalence

`same_achievable_results` lifts the projected step equivalence to
schedules, and `multi_seed_achievable_results` applies that result
to joint target lists. If stock availability, dependency order, droplet
multiplicity, and device capacity are represented by the same
physical predicate on both sides, the two sets of admissible
schedules coincide. Any common observation of such a schedule,
including its cost, therefore has the same set of achievable
results. The theorem leaves the physical predicate abstract and
does not require a particular greedy extractor to choose the same
witness among tied solutions.

For the shortcut, `chain_total` and `chain_exact` prove that every
tick is built exactly using only endpoint stock and buffer.
`reachable_stride` and `chain_optimal` prove the minimum mix count
under that shortcut's preconditions using the target's dyadic
denominator. Rust independently checks the implementation at all
257 ticks.

For later scheduling changes, Lean checks the supporting invariants:
periodic requests yield identical cyclic trials, storage can keep
the best prefix for a completed set, lower-bound pruning preserves
an earlier tie, and jumping the additive random-stream state
agrees with stepping through the prefix. The Rust tests and output
comparisons check implementation behavior, including deterministic
selection and ordered floating-point accumulation. The kernel
accepted these proofs. A full refinement proof from every Rust
code path to the model remains open.

```sh
lean +leanprover/lean4:v4.22.0 proofs/Whisk.lean
cargo test --locked --release --workspace
cargo run --locked --release --bin e2e-tests
cargo test --locked --release --workspace --all-features
```

[Verification chapter](verification.md) · [Lean source](https://github.com/sahastasai/whisk/blob/optimize/compact-grid/proofs/Whisk.lean)

### Reproduce the psync audit

The audit used a separate Cargo crate with path dependencies on Whisk's
`fluido-regularization` crate and psync at the revision above. The
[audit adapters](reproduction/psync_audit.rs) call the actual library
functions. Give the scratch crate the dependencies
`fluido-regularization = { path = ".../whisk/fluido-regularization" }`
and `psync = { path = ".../psync", default-features = false, features = ["std"] }`.
Install the checker from that psync checkout at its pinned nightly,
then run in the scratch crate:

```sh
cargo +nightly-2026-11-20 psync check --facts --deny
cargo +nightly-2026-11-20 psync pdg compare_plans
cargo +nightly-2026-11-20 psync pdg independent_sample_batches
```

The facts pass found two concurrent levels with zero reported findings.
The audit describes the call boundaries and read effects. The production
CPU implementation and its timing use Whisk's scoped threads.
[Plan dependence graph](reproduction/evidence/psync-plans-pdg.txt) · [Sample dependence graph](reproduction/evidence/psync-samples-pdg.txt)

## 5. Run the protocol

Use Linux, Git, the Rust toolchain above, Python 3.11 or newer,
and sufficient disk for independent Cargo target directories.
Checkout the optimization branch to obtain the runner, fixture
files and archived expected bits. A pinned worktree is created
for each requested implementation label. No source files in
your main checkout are modified.

```sh
git clone --branch optimize/compact-grid https://github.com/sahastasai/whisk.git
cd whisk
export RUSTUP_TOOLCHAIN=1.100.0

bash docs/src/reproduction/build.sh . ../whisk-build current batch
python3 docs/src/reproduction/reproduce.py \
  --build-root ../whisk-build --out ../whisk-run \
  --suite quick --suite parallel --suite stress --suite robustness \
  --cpus 0,2,4,6,8,10,12,14 --runs 3
```

On a CPU with different topology, choose one allowed logical CPU
from each physical core using `lscpu -e=CPU,CORE,ONLINE`, or omit
`--cpus` to inherit affinity. The runner records the actual CPU
mask. Each output directory must be new.

For the earlier comparisons:

```sh
bash docs/src/reproduction/build.sh . ../whisk-build initial grid certified
python3 docs/src/reproduction/reproduce.py \
  --build-root ../whisk-build --out ../whisk-earlier \
  --suite initial --suite certification --suite large --runs 3

python3 docs/src/reproduction/reproduce.py \
  --build-root ../whisk-build --out ../whisk-censored \
  --suite censored --runs 1
```

Building the historical revision requires a C++ toolchain, CMake,
and libclang for the vendored Z3 dependency. On the NixOS/GCC 15
host, the historical build used `CMAKE_POLICY_VERSION_MINIMUM=3.5`,
`CXXFLAGS=-Wno-template-body`, and `LIBCLANG_PATH` pointing to the
libclang directory. Its runtime needed the GCC C++ library directory
on `LD_LIBRARY_PATH`. With these set where required, run:

```sh
bash docs/src/reproduction/build.sh . ../whisk-build historical
python3 docs/src/reproduction/reproduce.py \
  --build-root ../whisk-build --out ../whisk-historical \
  --suite historical --runs 1
```

The runner writes `setup.json` with revision labels, executable and
fixture hashes, CPU affinity, environment metadata, and memory limit.
`runs.jsonl` stores each exact argument vector, worker and cache
settings, exit code, timeout flag, wall time, peak RSS, validation
status, and output hashes. `raw/` contains the separate stdout and
stderr bytes. `summary.json` preserves the per-configuration median
and maximum RSS. `--match` selects a subset of query names.

The first execution of the packaged protocol recorded 93 trials across
the quick, robustness, parallel, and stress suites, plus five historical
comparisons. Every planned validation passed. The historical entries
are diagnostic records, including the capped allocation failure, rather
than successful-plan tests. The archive includes the per-run records and
original summary logs, including selected original raw outputs.
Earlier timing campaigns for which only summaries survived are labeled
as such. The new runner retains the complete record for every replay.
[Fresh run summary](reproduction/evidence/replay-summary.json) · [Historical replay summary](reproduction/evidence/replay-historical.json)

[Build script](reproduction/build.sh) · [Experiment runner](reproduction/reproduce.py) · [Split probe](reproduction/split_probe.rs)
