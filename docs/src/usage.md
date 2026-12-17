# Build and run Whisk

From the Whisk checkout, build the release executable with a current Rust
toolchain.

```sh
cargo build --locked --release -p fluido
./target/release/fluido --help
```

## Run a single target

```sh
./target/release/fluido \
  --time-limit 10 \
  --input-space 0 --input-space 1 \
  --target-concentration 0.25 \
  --show-dot
```

The printed expression describes the mixes. This example needs two physical
mixes. `--show-dot` prints the computation graph in Graphviz format and
`--show-ir` prints the flat intermediate representation. The optional
`fluido/regalloc` Cargo feature enables storage-unit allocation and requires
the Z3 toolchain.

## Share intermediates across targets

Repeat `--target-concentration` to request one output for every occurrence. For
example, two occurrences of the same target can consume the two droplets
produced by one physical mix.

```sh
FLUIDO_JOBS=2 ./target/release/fluido \
  --time-limit 10 \
  --input-space 0 --input-space 1 \
  --target-concentration 0.25 \
  --target-concentration 0.5 \
  --target-concentration 0.5
```

The CLI compares a jointly extracted plan with a plan that merges independently
extracted targets. It prints the winning strategy and regularized graph.
`joint cost` prices the design before regularization. `regularized cost` reports
the resulting mix, pure-reactant, and storage counts with the requested weights.
The flags are `--mixing-unit-cost`, `--reactant-cost`, and
`--storage-unit-cost`. Use nonnegative weights.

Whisk defaults to one extraction worker for fewer than eight distinct
target-order trials. Larger batches can use four workers, or eight on
hosts reporting at least twelve available CPUs. Set `FLUIDO_JOBS=1`
for serial runs or choose a cap up to eight. Extraction shares one
graph with separate pricing workspaces. The joint and merged plans
share one budget for regularization and its nested storage work.
The split-error tools honor the same setting and keep small jobs
serial by default.

## Inspect the original rewrite search

A positive `--time-limit` selects direct e-graph construction under normal
use. This applies to single targets and batches. In normal use the flag
does not stop extraction or regularization after that number of seconds.
`FLUIDO_LEGACY_SATURATION=1` selects the original rewrite runner and applies
that time limit to its saturation phase. `FLUIDO_NODE_LIMIT`,
`FLUIDO_ITER_LIMIT`, `FLUIDO_TIME_LIMIT`, and `FLUIDO_DUMP_EGRAPH` also
select the rewrite runner. A zero-second limit selects the original limited
behavior. Extraction and regularization run after graph construction.

```sh
FLUIDO_DUMP_EGRAPH=/tmp/whisk-egraph.dot ./target/release/fluido \
  --time-limit 10 --input-space 0 --input-space 1 --target-concentration 0.25
```

`FLUIDO_PRICE_CACHE=0` forces exact recomputation at every candidate cache
lookup. Use it to inspect the cold path or reproduce the cache comparison.
