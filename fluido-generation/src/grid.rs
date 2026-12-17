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

#[cfg(test)]
mod tests {
    use super::*;

    use crate::Sequence;
    use egg::RecExpr;
    use fluido_types::{cost::CostConfig, fluid::Fluid};

    /// With only stock and buffer and zero stock cost, the reduced denominator gives a lower
    /// bound on mix count. Each edge can add at most one factor of two to the denominator.
    /// Mixing with an endpoint attains the bound by halving the denominator in reverse.
    fn minimum_mix_chain(
        target: &Concentration,
        inputs: &[Fluid],
        cost: CostConfig,
    ) -> Option<Sequence> {
        let stock = MAX_TICK as i64;
        let mixes_cost = cost.mixing_unit_cost;
        if !MAX_TICK.is_power_of_two()
            || cost.reactant_cost != 0.0
            || !mixes_cost.is_finite()
            || mixes_cost < 0.0
            || !inputs.iter().all(|fluid| {
                let tick = fluid.concentration().wrapped;
                tick == 0 || tick == stock
            })
        {
            return None;
        }
        let has_endpoint = |tick| {
            inputs
                .iter()
                .any(|fluid| fluid.concentration().wrapped == tick)
        };
        let mut chain = Vec::new();
        let mut tick = target.wrapped;
        while tick != 0 && tick != stock {
            let endpoint = if tick <= stock / 2 { 0 } else { stock };
            chain.push(endpoint);
            tick = 2 * tick - endpoint;
        }
        if !has_endpoint(tick) || !chain.iter().copied().all(has_endpoint) {
            return None;
        }

        let cost = chain.iter().fold(0.0, |cost, _| cost + mixes_cost);
        if !cost.is_finite() {
            return None;
        }
        let mut best_expr = RecExpr::default();
        let unit = best_expr.add(MixLang::LimitedFloat(1.0.into()));
        let dispense = |expr: &mut RecExpr<MixLang>, tick| {
            let literal = if tick == stock {
                unit
            } else {
                expr.add(MixLang::LimitedFloat(LimitedFloat { wrapped: tick }))
            };
            expr.add(MixLang::Fluid([literal, unit]))
        };
        let mut result = dispense(&mut best_expr, tick);
        for endpoint in chain.into_iter().rev() {
            let input = dispense(&mut best_expr, endpoint);
            result = best_expr.add(MixLang::Mix([input, result]));
        }
        Some(Sequence { cost, best_expr })
    }

    #[test]
    fn certified_chain_matches_dyadic_bound_at_every_tick() {
        let endpoints = [
            Fluid::new(0.0.into(), 1.0.into()),
            Fluid::new(1.0.into(), 1.0.into()),
        ];
        for tick in 0..=MAX_TICK {
            let target = LimitedFloat {
                wrapped: tick as i64,
            };
            let sequence = minimum_mix_chain(&target, &endpoints, CostConfig::default()).unwrap();
            let mut values = Vec::new();
            let mut mixes = 0;
            for node in sequence.best_expr.as_ref() {
                let tick = match node {
                    MixLang::LimitedFloat(value) => value.wrapped,
                    MixLang::Fluid([concentration, volume]) => {
                        assert_eq!(values[usize::from(*volume)], MAX_TICK as i64);
                        let tick = values[usize::from(*concentration)];
                        assert!(tick == 0 || tick == MAX_TICK as i64);
                        tick
                    }
                    MixLang::Mix([left, right]) => {
                        mixes += 1;
                        let sum = values[usize::from(*left)] + values[usize::from(*right)];
                        assert_eq!(sum % 2, 0);
                        sum / 2
                    }
                    other => panic!("unexpected node in certified plan: {other:?}"),
                };
                values.push(tick);
            }
            let bound = MAX_TICK
                .trailing_zeros()
                .saturating_sub(tick.trailing_zeros());
            assert_eq!(values.last(), Some(&(tick as i64)));
            assert_eq!(mixes, bound);
            assert_eq!(sequence.cost, f64::from(bound));
        }
    }
}
