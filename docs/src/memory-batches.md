# Memory and very large batches

One target request asks for one physical droplet. Equal concentrations share a logical expression, but still require one output per occurrence. On the default 1:1 lattice, there can be at most 257 distinct concentrations. A batch with thousands of outputs can therefore put pressure on two different parts of the system. Lots of occurrences create a large physical graph. Lots of distinct roots create many expensive choices about the shared plan.

## From an expression to a mixer graph

A batch shares normalized expression DAGs by reference. The graph builder interns leaves and ordered pairs of child IDs. A physical mix gets an instance for each pair of demands. Stock leaves are split into separate dispenses during regularization. This keeps repeated edge multiplicity and output order observable while avoiding a recursive expression tree for every occurrence.

The graph crosses into regularization as a sequence of labels and physical edges. DOT is formatted at the API and CLI boundary. The normal generated-graph path only evaluates producers over their physical capacity. It computes the default DFS storage score from subtree peaks and retains lifetime ordering without constructing an interference graph. DOT imports and paper-mode diagnostic analysis keep their existing entry points.

## From a finished set to a scheduling state

The exact scheduler needs the finished-set mask and the best peak so far. Ready mixes and the open cut follow from the mask. The cut equals the sum of the finished mixes’ outgoing degrees minus their incoming degrees, with parallel edges counted separately. The table stores the mask and peak in one 32- or 64-bit word when possible, with a wider representation for other components. A byte reservation limits overlapping allocations across both strategies. A solve that exceeds the reservation budget runs alone. `FLUIDO_STORAGE_MIB` sets the per-request reservation budget in MiB. The default is 32.

For independent components, consecutive schedules attain the largest component minimum. Restricting any interleaved schedule to one component can only lower its storage use, so no interleaving can beat that maximum. Each finished set is a tuple of finished sets from its components. The product of their counts preserves the prior 200,000-state cutoff. A bounded counting pass can detect an over-cap search before allocating its frontiers. When it establishes that the original search fits the cap, a bounded feasibility search can certify the minimum, with the packed frontiers as fallback.

The Lean model checks the cut identity, the minimum-peak recurrence and its clamping rule, serial composition and projection dominance, and the independent state-count product. Rust tests check the implementation against exhaustive topological orders on small DAGs and exercise the component cutoff. The repeated-root regression compares occurrence-by-occurrence and counted extraction for every cyclic start in its fixture. The replay checker independently verifies each stock source, mix input, producer capacity, ordered output concentration, and reported mix and reactant counts. [Lean source](https://github.com/sahastasai/whisk/blob/optimize/compact-grid/proofs/Whisk.lean)

## Earlier latency and memory campaign

| Query | Previous peak RSS | New peak RSS | Previous median | New median |
| --- | ---: | ---: | ---: | ---: |
| 8 distinct concentrations | 48.12 MiB | 14.66 MiB | 397 ms | 244 ms |
| 16 distinct concentrations | 41.64 MiB | 15.84 MiB | 1,565 ms | 958 ms |
| 32 distinct concentrations | 18.12 MiB | 17.30 MiB | 5.480 s | 6.040 s |
| 48 periodic outputs | 11.47 MiB | 10.62 MiB | 53 ms | 45 ms |
| 512 periodic outputs | 12.48 MiB | 11.61 MiB | 1.582 s | 62 ms |

The table records a paired campaign immediately before the final root lookup fast path. Replaying all five cases on commit `ebb4ce1` also gave identical byte hashes and cut peak RSS from 45.98 to 14.63 MiB for eight targets and from 43.26 to 15.96 MiB for sixteen. Recheck timings for 32 distinct targets varied under load. [First paired runs](reproduction/memory-paired.txt) · [Final recheck](reproduction/memory-recheck.txt)

All five paired cases had identical CLI output bytes across both builds. The 8- and 16-target cases used 70% and 62% less peak memory, respectively. The 32-distinct case spent most of its time in extraction and was slower in this run.

| Stress query | New elapsed | New peak RSS |
| --- | ---: | ---: |
| 4,096 periodic outputs | 102 ms | 11.87 MiB |
| 32,768 periodic outputs | 426 ms | 33.00 MiB |
| 44,000 periodic outputs | 541 ms | 50.65 MiB |
| 32,768 endpoint outputs | 254 ms | 32.93 MiB |
| 8,192 outputs across 32 concentrations | 90 s timeout | 121.61 MiB at cancellation |

The previous build timed out at 90 seconds on 4,096 and 32,768 periodic outputs, and on 32,768 endpoint outputs. The independent replay checker verified all completed output graphs in the table. [Stress run output](reproduction/memory-stress.txt) The build from that campaign also timed out before extraction finished on one request at each of the 257 grid points, reaching 18.94 MiB RSS at cancellation. A development build timed out on 16,384 outputs across 256 concentrations. [Full-grid recheck](reproduction/memory-full-grid.txt)

The 8,192-output run printed its joint mix count before timing out, placing the bottleneck in regularization. With storage priced at zero, a diagnostic run completed in 5.23 seconds. It reported 2,455 storage units for the chosen graph. The large-graph upper-bound heuristics can interleave many independent regions. They can also reprice many candidates by cloning and traversing the whole physical graph. Those measurements motivated the later test of a schedule that consumes ready droplets earlier.

## E-graph design campaign

Single targets use the same e-graph extraction path as batches. With only
endpoint stocks and free reactant, the extracted standalone plan matches the
dyadic minimum mix count at all 257 concentration ticks. This check covers a
known optimum in that setting. Joint extraction and regularization use their
configured cost models and make no global optimality claim.

For graphs with more than 64 mixes, storage analysis now also tries a schedule
that prioritizes ready operations that consume held droplets. It prices the
best achievable peak among the schedules it tries. Both the mix graph and the
legal schedules stay available. Different achievable bounds can change which
physical design wins the cost comparison. For the earlier 8,192-output
diagnostic graph, a consumer-first schedule used 23 storage units, compared
with 2,455 reported by the old scheduler for that same graph. Those numbers
compare schedule witnesses on a fixed graph, before cost-driven graph edits.

The design campaign used a 2 GiB Linux address-space limit per Whisk process,
an hour-long outer timeout, eight workers, default costs, and stock at 0 and
1 on the HP EliteBook 845 G7 (Ryzen 7 PRO 4750U). Some runs overlapped on
sibling hardware threads of the same cores, so elapsed times are completion evidence.
The large plans were checked independently for ordered output concentrations,
per-producer capacity, stock availability, and physical operation counts.

| Query | Elapsed | Peak RSS | Regularized cost and operation counts |
| --- | ---: | ---: | --- |
| All 257 grid concentrations | 207.48 s | 19.29 MiB | 575 (512 mixes, 217 pure-reactant dispenses, 21 storage) |
| 8,192 outputs across 32 concentrations | 273.10 s | 99.27 MiB | 10,927 (10,858 mixes, 4,000 pure-reactant dispenses, 23 storage) |
| 44,000 periodic outputs | 0.94 s | 50.65 MiB | 27,500 (27,500 mixes, 22,000 pure-reactant dispenses, 0 storage) |

All three completed and passed the independent graph checker under the 2 GiB
address-space cap. This establishes a measured envelope for these workloads.
[Design campaign log](reproduction/design-campaign.txt)

## Replay the experiment

Use release binaries from commit `279d850` and the memory-batch implementation at commit `ebb4ce1`. The commands use Linux, Python 3, and `prlimit` from util-linux. The runner contains all ordered target lists. It uses stock and buffer at concentrations 1 and 0, the default costs, eight workers, and a ten-second generation limit. The outer timeout is 90 seconds. The paired campaign used a 512 MiB address-space limit. The stress campaign used a 7 GiB limit on the Ryzen 7 PRO 4750U laptop. Keep long stress runs separate from timed comparisons.

```sh
taskset -c 0,2,4,6,8,10,12,14 python3 docs/src/reproduction/memory_batches.py \
  --binary /path/to/whisk-before --binary /path/to/whisk-after \
  --runs 3 --limit-mib 512 --case distinct-8 --case distinct-16 \
  --case distinct-32 --case periodic-48 --case periodic-512

taskset -c 0,2,4,6,8,10,12,14 python3 docs/src/reproduction/memory_batches.py \
  --binary /path/to/whisk-after --case periodic-4096 --case periodic-32768 \
  --case periodic-44000 --case endpoint-32768 --case diverse-8192 \
  --case all-257 --case mixed-16384
```

The runner reports median elapsed time, the largest sampled Linux `VmHWM` after the Whisk executable starts, and SHA-256 of combined CLI output. It reports `wait4` RSS separately because that measurement can inherit a larger peak from the launcher. A timeout row measures elapsed time and memory up to cancellation. [Replay script](reproduction/memory_batches.py)

To replay the diagnostic, add `--case diverse-8192 --storage-cost 0` to a run of the new binary. This disables cost-driven unsharing and changes the optimization objective.

To replay the design campaign, build commit `1d404c7` with
`cargo build --locked --release -p fluido` and run:

```sh
taskset -c 0,2,4,6,8,10,12,14 python3 docs/src/reproduction/memory_batches.py \
  --binary target/release/fluido --jobs 8 --timeout 3600 --limit-mib 2048 \
  --case all-257 --case diverse-8192 --case periodic-44000
```
