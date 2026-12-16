# Make your first change

A useful first exercise is to change the running example from
two half-strength outputs to three, or to make storage expensive.
Predict which physical resource should change, then inspect the
weighted costs and graph. This is how to turn a change in a command
line into a testable claim about a plan.

```sh
cargo build --locked --release -p fluido
./target/release/fluido --time-limit 10 --input-space 0 --input-space 1 \
  --target-concentration 0.25 --target-concentration 0.5 --target-concentration 0.5 \
  --show-dot
```

## Put the change at the layer that owns the rule

| What is changing? | Start in | Check before calling the change correct |
|---|---|---|
| Concentration representation or parsing | `fluido-types/src/number.rs` and `fluido-parse/src/` | A decimal maps to the intended grid tick, and expression round trips preserve its value. |
| Which mixes are legal | `fluido-generation/src/grid.rs` and the rewrite rules in `fluido-generation/src/lib.rs` | Re-evaluate each pair and check the projection against the diagnostic runner if the grammar is supposed to be equivalent. |
| Search order, pruning, or memoization | `fluido-generation/src/extractor.rs` | Compare success, exact concentration, leaves, physical cost, and duplicate targets before timing. A cache key has to cover every dependency of the saved value. |
| Materialization or storage | `fluido-ir/src/graph.rs` and `fluido-regularization/src/` | Count outputs and edges, including duplicate uses and repeated targets. Verify all outputs survive regularization. |
| Split robustness | `fluido-regularization/src/split_error.rs` and `duplication.rs` | Compare ideal output concentrations and physical output error independently. Report the cost of added mixes. |
| CLI or reporting | `fluido/src/` and `fluido-core/src/lib.rs` | Exercise both entry points. Choose whether a field describes extraction, regularization, or optional allocation. |

## Diagnose an unexpected plan

Ask the same question at each boundary. Did the CLI round the target
as intended? Does the selected expression evaluate to that tick using
only supplied leaves? Did graph construction pair physical outputs
the way extraction priced them? Which storage or duplication choice
changed the regularized count?

Use `--show-dot` to inspect the materialized and regularized graphs.
Use `--show-ir` on a single-target command to see the lowered instructions.
For a candidate-space question set `FLUIDO_DUMP_EGRAPH=/tmp/whisk-egraph.dot`.
That selects rewrite saturation and records equivalence classes and
alternatives, which is a different object from the chosen mixer graph.
Set `FLUIDO_PRICE_CACHE=0` to compare candidate pricing with the memo
disabled. Try a single worker before comparing concurrent extraction.

## Check the claim and then measure

```sh
cargo test --locked --release --workspace
cargo run --locked --release --bin e2e-tests
lean +leanprover/lean4:v4.22.0 proofs/Whisk.lean
```

Use a two-output case to check sharing, a repeated target to check
multiplicity, a weighted case to check the advertised objective, and
an unavailable input case to check error behavior. Inspect a small
diagnostic case before scaling the search. Add model evidence when
changing the math and graph-level evidence when changing a physical
operation. Report end-to-end time, peak memory, and mixer cost
together. A faster search is useful only when the resulting plan
still answers the requested physical problem.

[Contract](contract.md) · [Benchmark procedure](benchmarks.md)

## Extend the model deliberately

For a new device, begin by specifying what one operation consumes
and produces. The current exact-pair rule follows from unit volumes
and 1:1 mixing. The sharing rule follows from two output droplets.
A device with an unequal-volume merge, more inputs, or fewer output
droplets changes both the candidate relation and the physical cost
model. Start with a small material-balance example. Then update the
candidate generator, extraction pricing, graph builder, and
regularization together. Preserve the 1:1 path as an independent
contract and benchmark against it on workloads that still fit it.

## Publish the book

Generate HTML with `mdbook build docs`. `wrangler.jsonc` configures a
static-assets Worker at `whisk.used.rs`. The deploy directory is
`target/whisk-book`. With the Cloudflare account selected, check the
deployment with `bunx wrangler deploy --dry-run`, publish with
`bunx wrangler deploy`, and verify the home page, proof chapter,
benchmark report, and diagram on the custom domain.
