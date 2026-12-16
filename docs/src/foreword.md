# Foreword

Start with a droplet of stock and a droplet of buffer. A device that can mix
only equal volumes can make a 50% droplet in one step. How many steps does
it take to make a droplet at 1/256, and what changes if someone also asks for
two droplets at 1/2? The first question is about a concentration. The second
is about a supply of physical droplets. Whisk needs both concepts before
it can choose a plan.

The book follows those ideas in dependency order. First define a droplet,
then the mix and the concentration grid, then the graph that tracks sharing.
Once that model is in place, trace how Whisk searches it and what the
evidence establishes about the result.

| If you want to… | Start here |
|---|---|
| Build and run a dilution | [Run a dilution](usage.md) |
| Understand what Whisk counts | [From droplets to plans](intro.md) |
| Trace a request into the code | [Follow a dilution through the compiler](pipeline.md) |
| Follow the solver and its design decisions | [From a target to a search](optimization.md) |
| Make and verify a change | [Contributor workflow](contributing.md) |
| See what a change must preserve | [The Whisk contract](contract.md) |
| Separate proofs from measurements | [What the proof covers](verification.md) and [measurements](benchmarks.md) |
