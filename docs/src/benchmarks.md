# Measure speed and memory

The [Linux benchmark script](benchmark.py) compares two release executables.
It validates exact ideal concentrations and available leaves in every printed
plan. It checks that the optimized modes return the same expressions and
costs, and reports the baseline costs for comparison. The process address
space limit for each invocation is 512 MiB.

```sh
git worktree add --detach /tmp/whisk-before 449ab6c
(cd /tmp/whisk-before && cargo build --locked --release -p fluido)
cargo build --locked --release -p fluido
python3 docs/src/benchmark.py \
  /tmp/whisk-before/target/release/fluido target/release/fluido
```

## Measured results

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
