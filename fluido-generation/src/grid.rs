use egg::{EGraph, Id};
use fluido_types::fluid::{Concentration, LimitedFloat};

use crate::{ArithmeticAnalysis, MixLang};

type MixerGraph = EGraph<MixLang, ArithmeticAnalysis>;
const MAX_TICK: usize = (1.0 / Concentration::EPSILON) as usize;

/// Construct the mix/dispense projection of the fully saturated 1:1 grammar.
pub(super) fn build(targets: &[Concentration]) -> (MixerGraph, Vec<Id>) {
    let mut graph = MixerGraph::default();
    let volume = graph.add(MixLang::LimitedFloat(1.0.into()));
    let mut fluids = [None; MAX_TICK + 1];
    let has_interior = targets
        .iter()
        .any(|t| t.wrapped > 0 && t.wrapped < MAX_TICK as i64);
    for (tick, fluid) in fluids.iter_mut().enumerate() {
        if has_interior || targets.iter().any(|t| t.wrapped == tick as i64) {
            let value = graph.add(MixLang::LimitedFloat(LimitedFloat {
                wrapped: tick as i64,
            }));
            *fluid = Some(graph.add(MixLang::Fluid([value, volume])));
        }
    }

    // The unit nudge from (tick, tick) reaches every ordered pair with sum 2*tick.
    // Each new child becomes expandable. From any interior tick, its children include
    // every tick within its distance to the nearer endpoint. Repeating reaches the
    // midpoint, which reaches the entire grid. Endpoint-only requests stay at the endpoints.
    for (tick, fluid) in fluids.iter().enumerate() {
        let Some(output) = *fluid else { continue };
        let low = (2 * tick).saturating_sub(MAX_TICK);
        let high = (2 * tick).min(MAX_TICK);
        for left in low..=high {
            let right = 2 * tick - left;
            let pair = [fluids[left].unwrap(), fluids[right].unwrap()];
            let mixed = graph.add(MixLang::Mix(pair));
            graph.union(output, mixed);
        }
    }
    graph.rebuild();
    let roots = targets
        .iter()
        .map(|target| graph.find(fluids[target.wrapped as usize].unwrap()))
        .collect();
    (graph, roots)
}
