use egg::{rewrite as rw, *};
use fluido_types::{
    cost::CostConfig,
    error::MixerGenerationError,
    fluid::{Concentration, Fluid, LimitedFloat, Volume},
};
use std::{collections::{HashSet, HashMap}, sync::Arc, time::Duration};

mod extractor;
mod grid;
use extractor::GreedyDAGExtractor;

define_language! {
    pub enum MixLang {
        LimitedFloat(LimitedFloat),
        "+" = Add([Id; 2]),
        "-" = Sub([Id; 2]),
        "/" = Div([Id; 2]),
        "*" = Mult([Id; 2]),
        "mix" = Mix([Id; 2]),
        "fluid" = Fluid([Id; 2]),
    }
}
#[derive(Default)]
struct ArithmeticAnalysis;

#[derive(Debug, PartialEq, Eq, Clone)]
enum ArithmeticAnalysisPayload {
    LimitedFloat(LimitedFloat),
    Fluid(Fluid),
    None,
}

impl ArithmeticAnalysisPayload {
    pub fn expect_limited_float(self) -> Option<LimitedFloat> {
        match self {
            ArithmeticAnalysisPayload::LimitedFloat(lf) => Some(lf),
            _ => None,
        }
    }
}

impl MixLang {
    pub fn expect_limited_float(self) -> Option<LimitedFloat> {
        match self {
            MixLang::LimitedFloat(lf) => Some(lf),
            _ => None,
        }
    }
}

impl Analysis<MixLang> for ArithmeticAnalysis {
    type Data = ArithmeticAnalysisPayload;

    fn make(egraph: &EGraph<MixLang, Self>, enode: &MixLang) -> Self::Data {
        match enode {
            MixLang::Mix(mix) => {
                let fluid_a = &egraph[mix[0]];
                let fluid_b = &egraph[mix[1]];

                let fluid_a_conc_id = &fluid_a.nodes[0].children()[0];
                let fluid_a_vol_id = &fluid_a.nodes[0].children()[1];
                let fluid_a_conc = &egraph[*fluid_a_conc_id].nodes[0]
                    .clone()
                    .expect_limited_float();
                let fluid_a_vol = &egraph[*fluid_a_vol_id].nodes[0]
                    .clone()
                    .expect_limited_float();

                let fluid_b_conc_id = &fluid_b.nodes[0].children()[0];
                let fluid_b_vol_id = &fluid_b.nodes[0].children()[1];
                let fluid_b_conc = &egraph[*fluid_b_conc_id].nodes[0]
                    .clone()
                    .expect_limited_float();
                let fluid_b_vol = &egraph[*fluid_b_vol_id].nodes[0]
                    .clone()
                    .expect_limited_float();

                if let (
                    Some(fluid_a_conc),
                    Some(fluid_a_vol),
                    Some(fluid_b_conc),
                    Some(fluid_b_vol),
                ) = (fluid_a_conc, fluid_a_vol, fluid_b_conc, fluid_b_vol)
                {
                    let fluid_a = Fluid::new(fluid_a_conc.clone(), fluid_a_vol.clone());
                    let fluid_b = Fluid::new(fluid_b_conc.clone(), fluid_b_vol.clone());

                    // Every mix is strictly 1 unit : 1 unit, so the result is just the average
                    // concentration. Volume carries no information; pin it to 1.0 so the e-graph
                    // never grows a volume dimension. That dimension (dozens of halved-volume
                    // copies of the whole concentration space) was the main saturation blowup and
                    // it starved the concentration search before it could reach the inputs.
                    let mixed_fluid = fluid_a.mix(&fluid_b);
                    let mixed_fluid =
                        Fluid::new(mixed_fluid.concentration().clone(), Volume::from(1.0));
                    ArithmeticAnalysisPayload::Fluid(mixed_fluid)
                } else {
                    ArithmeticAnalysisPayload::None
                }
            }
            MixLang::Fluid(fl) => {
                let node_a_id = fl[0];
                let node_b_id = fl[1];

                let node_a = &egraph[node_a_id].data.clone().expect_limited_float();
                let node_b = &egraph[node_b_id].data.clone().expect_limited_float();

                if let (Some(conc), Some(vol)) = (node_a, node_b) {
                    let fl = Fluid::new(conc.clone(), vol.clone());
                    ArithmeticAnalysisPayload::Fluid(fl)
                } else {
                    ArithmeticAnalysisPayload::None
                }
            }
            MixLang::LimitedFloat(fl) => ArithmeticAnalysisPayload::LimitedFloat(fl.clone()),
            MixLang::Add(add) => {
                let node_a_id = add[0];
                let node_b_id = add[1];

                let node_a = &egraph[node_a_id].data;
                let node_b = &egraph[node_b_id].data;

                let val_a = node_a.clone().expect_limited_float().unwrap();
                let val_b = node_b.clone().expect_limited_float().unwrap();
                let result = val_a + val_b;
                ArithmeticAnalysisPayload::LimitedFloat(result)
            }
            MixLang::Sub(sub) => {
                let node_a_id = sub[0];
                let node_b_id = sub[1];

                let node_a = &egraph[node_a_id].data;
                let node_b = &egraph[node_b_id].data;

                let val_a = node_a.clone().expect_limited_float().unwrap();
                let val_b = node_b.clone().expect_limited_float().unwrap();

                let result = val_a - val_b;
                ArithmeticAnalysisPayload::LimitedFloat(result)
            }
            MixLang::Div(div) => {
                let node_a_id = div[0];
                let node_b_id = div[1];

                let node_a = egraph[node_a_id].clone().data;
                let node_b = egraph[node_b_id].clone().data;

                let val_a = node_a.clone().expect_limited_float().unwrap();
                let val_b = node_b.clone().expect_limited_float().unwrap();
                let result = val_a.clone() / val_b.clone();
                ArithmeticAnalysisPayload::LimitedFloat(result)
            }
            MixLang::Mult(mult) => {
                let node_a_id = mult[0];
                let node_b_id = mult[1];

                let node_a = egraph[node_a_id].clone().data;
                let node_b = egraph[node_b_id].clone().data;

                let val_a = node_a.clone().expect_limited_float().unwrap();
                let val_b = node_b.clone().expect_limited_float().unwrap();
                let result = val_a.clone() * val_b.clone();
                ArithmeticAnalysisPayload::LimitedFloat(result)
            }
        }
    }

    fn merge(&mut self, to: &mut Self::Data, from: Self::Data) -> DidMerge {
        let mut to = match to {
            ArithmeticAnalysisPayload::None => None,
            a => Some(a),
        };
        let mut binding = match from {
            ArithmeticAnalysisPayload::None => None,
            a => Some(a),
        };
        let from = binding.as_mut();

        merge_option(&mut to, from, |a, b| {
            assert_eq!(*a, b, "Merged non-equal constants");
            DidMerge(false, false)
        })
    }

    fn modify(egraph: &mut EGraph<MixLang, Self>, id: Id) {
        match egraph[id].data.clone() {
            ArithmeticAnalysisPayload::Fluid(fl) => {
                let concentration = fl.concentration();
                let concentration_node = egraph.add(MixLang::LimitedFloat(concentration.clone()));
                let volume = fl.unit_volume();
                let volume_node = egraph.add(MixLang::LimitedFloat(volume.clone()));
                let added = egraph.add(MixLang::Fluid([concentration_node, volume_node]));
                egraph.union(id, added);
            }
            // Constant-fold arithmetic: union any concentration-valued eclass with its literal.
            // Without this, the `diff` nudge rules build unbounded `(+ (+ ... 0.01) 0.01)` chains
            // that all evaluate to the same value but stay distinct enodes, so the e-graph never
            // saturates. Folding them collapses every concentration to a single eclass, bounding
            // the search by the (finite) concentration grid.
            ArithmeticAnalysisPayload::LimitedFloat(lf) => {
                let lit = egraph.add(MixLang::LimitedFloat(lf));
                egraph.union(id, lit);
            }
            ArithmeticAnalysisPayload::None => {}
        }
    }
}

fn generate_rewrite_rules() -> Vec<Rewrite<MixLang, ArithmeticAnalysis>> {
    vec![
        // 1 unit : 1 unit mixing, so expansion keeps the (inert) volume and just splits a fluid
        // into a mix of two identical fluids. No volume division and no precision guard are needed
        // anymore: the result is the same concentration, so the analysis unions it straight back
        // into this eclass and saturation stays bounded by the (finite) concentration grid.
        rw!("expand-fluid-to-mix";
            "(fluid ?a ?b)" => "(mix (fluid ?a ?b) (fluid ?a ?b))"),
        // Finest possible step: 1/256, the grid unit when EPSILON = 1/256. The coarse 0.01/0.1
        // steps can't walk a concentration the last hop onto exactly 0.0 or 1.0 near the edges,
        // which left boundary targets (e.g. 1/256, 2/256) unreachable. This unit step closes that
        // gap so every k/256 is reachable.
        rw!("diff-mixers-l-unit";
            "(mix (fluid ?a ?b) (fluid ?c ?b))" => "(mix (fluid (+ ?a 0.00390625) ?b) (fluid (- ?c 0.00390625) ?b))"
        if concentration_valid("?a", Op::Add, "?c", Op::Remove, 0.00390625)),
        rw!("diff-mixers-l-0.01";
            "(mix (fluid ?a ?b) (fluid ?c ?b))" => "(mix (fluid (+ ?a 0.01) ?b) (fluid (- ?c 0.01) ?b))"
        if concentration_valid("?a", Op::Add, "?c", Op::Remove, 0.01)),
        rw!("diff-mixers-l-0.1";
            "(mix (fluid ?a ?b) (fluid ?c ?b))" => "(mix (fluid (+ ?a 0.1) ?b) (fluid (- ?c 0.1) ?b))"
            if concentration_valid("?a", Op::Add, "?c", Op::Remove, 0.1)),
        rw!("mixer-assoc";
            "(mix (fluid ?a ?b) (fluid ?c ?d))" => "(mix (fluid ?c ?d) (fluid ?a ?b))"),
    ]
}

enum Op {
    Add,
    Remove,
}

fn concentration_valid(
    concentration_a: &'static str,
    op_a: Op,
    concentration_b: &'static str,
    op_b: Op,
    step: f64,
) -> impl Fn(&mut EGraph<MixLang, ArithmeticAnalysis>, Id, &Subst) -> bool {
    let var_concentration_a: Var = concentration_a.parse().unwrap();
    let var_concentration_b: Var = concentration_b.parse().unwrap();
    move |egraph, _, subst| {
        let conc_a = subst[var_concentration_a];
        let conc_node_a = &egraph[conc_a];
        let concentration_a = conc_node_a.data.clone().expect_limited_float().unwrap();
        let concentration_a: f64 = concentration_a.into();

        let res_a = match op_a {
            Op::Add => concentration_a + step,
            Op::Remove => concentration_a - step,
        };
        let concentration_a = Concentration::from(res_a);

        let conc_b = subst[var_concentration_b];
        let conc_node_b = &egraph[conc_b];
        let concentration_b = conc_node_b.data.clone().expect_limited_float().unwrap();
        let concentration_b: f64 = concentration_b.into();
        let res_b = match op_b {
            Op::Add => concentration_b + step,
            Op::Remove => concentration_b - step,
        };
        let concentration_b = Concentration::from(res_b);

        concentration_a.valid() && concentration_b.valid()
    }
}

fn normalize_expr_by_min_volume(expr: &RecExpr<MixLang>) -> String {
    // Find the smallest volume in the expression
    let mut min_volume: Option<f64> = None;
    for node in expr.as_ref() {
        if let MixLang::Fluid(fluid) = node {
            if let MixLang::LimitedFloat(vol) = &expr[fluid[1]] {
                let vol_float: f64 = vol.clone().into();
                min_volume = Some(min_volume.map_or(vol_float, |min| min.min(vol_float)));
            }
        }
    }

    // If there's no fluid node or min_volume is still None, return the original expression as a string
    let min_volume = match min_volume {
        Some(vol) => vol,
        None => return format!("{}", expr),
    };

    // Helper function to format the nodes
    fn format_node(expr: &RecExpr<MixLang>, id: Id, min_volume: f64) -> String {
        match &expr[id] {
            MixLang::Fluid(fluid) => {
                let conc = &expr[fluid[0]];
                let vol = &expr[fluid[1]];
                if let MixLang::LimitedFloat(vol) = vol {
                    let vol_float: f64 = vol.clone().into();
                    let normalized_vol = vol_float / min_volume;
                    if let MixLang::LimitedFloat(conc) = conc {
                        return format!("(fluid {} {})", conc, normalized_vol);
                    }
                }
                String::new()
            }
            MixLang::Mix(mix) => {
                let left = format_node(expr, mix[0], min_volume);
                let right = format_node(expr, mix[1], min_volume);
                format!("(mix {} {})", left, right)
            }
            MixLang::Add(add) => {
                let left = format_node(expr, add[0], min_volume);
                let right = format_node(expr, add[1], min_volume);
                format!("(+ {} {})", left, right)
            }
            MixLang::Sub(sub) => {
                let left = format_node(expr, sub[0], min_volume);
                let right = format_node(expr, sub[1], min_volume);
                format!("(- {} {})", left, right)
            }
            MixLang::Div(div) => {
                let left = format_node(expr, div[0], min_volume);
                let right = format_node(expr, div[1], min_volume);
                format!("(/ {} {})", left, right)
            }
            MixLang::Mult(mult) => {
                let left = format_node(expr, mult[0], min_volume);
                let right = format_node(expr, mult[1], min_volume);
                format!("(* {} {})", left, right)
            }
            MixLang::LimitedFloat(lf) => format!("{}", lf),
        }
    }

    // Format the root node
    let root_id = expr.as_ref().len() - 1;
    format_node(expr, Id::from(root_id), min_volume)
}

/// Saturate to find out an optimized sequence according to the cost function.
pub fn saturate(
    target_concentration: Concentration,
    time_limit: u64,
    input_space: &[Fluid],
) -> Result<Sequence, MixerGenerationError> {
    saturate_with_cost(target_concentration, time_limit, input_space, CostConfig::default())
}

/// Like `saturate`, but with an explicit cost configuration. Every configuration is extracted
/// with the DAG-aware extractor (`GreedyDAGExtractor`), which prices each candidate exactly as
/// the mixer graph will be built: a mix used u times runs ⌈u/2⌉ times (one run yields two
/// droplets) and each run draws its inputs once.
pub fn saturate_with_cost(
    target_concentration: Concentration,
    time_limit: u64,
    input_space: &[Fluid],
    cost: CostConfig,
) -> Result<Sequence, MixerGenerationError> {
    let (egraph, targets) = saturate_targets(std::slice::from_ref(&target_concentration), time_limit)?;
    let target = targets[0];

    // DAG-aware extractor for every cost configuration: a mix used twice is one physical
    // operation, and each candidate is priced exactly as the mixer graph will be built (see
    // `GreedyDAGExtractor`).
    let (best_expr, extracted_cost) = GreedyDAGExtractor::new(concentrations(input_space), cost)
        .find_best(&egraph, target)
        .ok_or(MixerGenerationError::NoValidMixerFound(target_concentration.clone()))?;

    // Non-finite cost means every extracted candidate relied on a concentration we don't have.
    if !extracted_cost.is_finite() {
        return Err(MixerGenerationError::NoValidMixerFound(
            target_concentration,
        ));
    }

    let best_expr_normalized_str = normalize_expr_by_min_volume(&best_expr);
    let best_expr_normalized = best_expr_normalized_str
        .parse::<RecExpr<MixLang>>()
        .map_err(|e| MixerGenerationError::SaturationError(e.to_string()))?;

    println!("{best_expr_normalized} cost {extracted_cost}");
    let sequence = Sequence {
        cost: extracted_cost,
        best_expr: best_expr_normalized,
    };
    Ok(sequence)
}

/// Saturates one e-graph seeded with every target and extracts a single shared design that
/// builds all of them (see `GreedyDAGExtractor::find_best_multi`). An intermediate one target
/// makes can feed another, and its cost is counted once per physical instance across the whole
/// design, so the joint cost is at most the sum of the targets' separate costs.
pub fn saturate_multi_with_cost(
    target_concentrations: &[Concentration],
    time_limit: u64,
    input_space: &[Fluid],
    cost: CostConfig,
) -> Result<MultiSequence, MixerGenerationError> {
    let design = extract_multi(target_concentrations, time_limit, input_space, cost)?;
    let normalize = |exprs: &[Arc<RecExpr<MixLang>>]| {
        exprs.iter().map(|expr| normalize_expr_by_min_volume(expr)
            .parse::<RecExpr<MixLang>>()
            .map_err(|e| MixerGenerationError::SaturationError(e.to_string())))
            .collect::<Result<Vec<_>, _>>()
    };
    let best_exprs = normalize(&design.exprs)?;
    let solo_exprs = normalize(&design.solo_exprs)?;
    log_multi(target_concentrations, &best_exprs, design.total, design.mixes);
    Ok(MultiSequence { cost: design.total, mixes: design.mixes, best_exprs, solo_exprs })
}

fn extract_multi(
    target_concentrations: &[Concentration],
    time_limit: u64,
    input_space: &[Fluid],
    cost: CostConfig,
) -> Result<extractor::MultiDesign, MixerGenerationError> {
    let (egraph, targets) = saturate_targets(target_concentrations, time_limit)?;
    let unreachable = || {
        // Name the first target that has no valid mixer on its own, or the first target if each
        // is reachable alone (which can't happen: the joint design only adds to them).
        let extractor = GreedyDAGExtractor::new(concentrations(input_space), cost);
        let culprit = targets
            .iter()
            .position(|&t| extractor.find_best(&egraph, t).map_or(true, |(_, c)| !c.is_finite()))
            .unwrap_or(0);
        MixerGenerationError::NoValidMixerFound(target_concentrations[culprit].clone())
    };

    let design = GreedyDAGExtractor::new(concentrations(input_space), cost)
        .find_best_multi(&egraph, &targets)
        .ok_or_else(unreachable)?;
    if !design.total.is_finite() {
        return Err(unreachable());
    }

    Ok(design)
}

fn log_multi(targets: &[Concentration], exprs: &[impl std::fmt::Display], total: f64, mixes: u64) {
    for (target, expr) in targets.iter().zip(exprs) {
        println!("{target}: {expr}");
    }
    println!("joint cost {total} ({mixes} mixes)");
}

pub type MixerExpression = RecExpr<MixLang>;

/// Joint and separate expression DAGs, with repeated target expressions shared by reference.
pub struct CompactMultiSequence {
    pub best_exprs: Vec<Arc<RecExpr<MixLang>>>,
    pub solo_exprs: Vec<Arc<RecExpr<MixLang>>>,
}

pub fn saturate_multi_compact(
    target_concentrations: &[Concentration],
    time_limit: u64,
    input_space: &[Fluid],
    cost: CostConfig,
) -> Result<CompactMultiSequence, MixerGenerationError> {
    let design = extract_multi(target_concentrations, time_limit, input_space, cost)?;
    let normalize = |exprs: Vec<Arc<RecExpr<MixLang>>>| {
        let mut cached = HashMap::new();
        exprs.iter().map(|expr| {
            let key = Arc::as_ptr(expr);
            if let Some(normalized) = cached.get(&key) {
                return Ok(Arc::clone(normalized));
            }
            let normalized = Arc::new(normalize_dag(expr)?);
            cached.insert(key, Arc::clone(&normalized));
            Ok(normalized)
        }).collect::<Result<Vec<_>, MixerGenerationError>>()
    };
    let best_exprs = normalize(design.exprs)?;
    let solo_exprs = normalize(design.solo_exprs)?;
    log_multi(target_concentrations, &best_exprs, design.total, design.mixes);
    Ok(CompactMultiSequence { best_exprs, solo_exprs })
}

/// Apply the legacy volume rounding to each leaf without serializing the DAG.
fn normalize_dag(expr: &RecExpr<MixLang>) -> Result<RecExpr<MixLang>, MixerGenerationError> {
    let number = |id| match &expr[id] {
        MixLang::LimitedFloat(value) => Some(value.clone()),
        _ => None,
    };
    let minimum = expr.as_ref().iter().filter_map(|node| match node {
        MixLang::Fluid([_, volume]) => number(*volume).map(f64::from),
        _ => None,
    }).reduce(f64::min);
    let Some(minimum) = minimum else {
        return Ok(expr.clone());
    };
    let mut normalized = RecExpr::default();
    let mut ids = Vec::with_capacity(expr.as_ref().len());
    for node in expr.as_ref() {
        let node = if let MixLang::Fluid([concentration, volume]) = node {
            let (Some(concentration), Some(volume)) = (number(*concentration), number(*volume)) else {
                return normalize_expr_by_min_volume(expr).parse::<RecExpr<MixLang>>()
                    .map_err(|e| MixerGenerationError::SaturationError(e.to_string()));
            };
            MixLang::Fluid([
                normalized.add(MixLang::LimitedFloat(concentration)),
                normalized.add(MixLang::LimitedFloat(LimitedFloat::from(f64::from(volume) / minimum))),
            ])
        } else {
            node.clone().map_children(|id| ids[usize::from(id)])
        };
        ids.push(normalized.add(node));
    }
    Ok(normalized)
}

/// A shared design for several targets.
pub struct MultiSequence {
    /// Exact cost of building every target once from the shared design.
    pub cost: f64,
    /// Physical mix operations in the shared design.
    pub mixes: u64,
    /// One expression per target, in the order the targets were given. A subexpression shared
    /// between targets is structurally identical in each, so building them into one graph with
    /// shared nodes (`fluido_ir::graph::Graph::from_targets`) reproduces the priced design.
    pub best_exprs: Vec<RecExpr<MixLang>>,
    /// Each target's best design on its own, from the same e-graph. Built into one graph, mixes
    /// that are structurally identical across them are shared and their uses paired, which
    /// never costs more than building them apart: ceil((a + b) / 2) <= ceil(a / 2) + ceil(b / 2).
    /// So the better of this and `best_exprs` is never worse than separate designs.
    pub solo_exprs: Vec<RecExpr<MixLang>>,
}

fn concentrations(input_space: &[Fluid]) -> HashSet<Concentration> {
    input_space
        .iter()
        .map(|fluid| fluid.concentration())
        .cloned()
        .collect()
}

/// Saturates one e-graph seeded with every target concentration and returns it with each
/// target's e-class, in the order given.
fn saturate_targets(
    target_concentrations: &[Concentration],
    time_limit: u64,
) -> Result<(EGraph<MixLang, ArithmeticAnalysis>, Vec<Id>), MixerGenerationError> {
    if direct_grid_enabled(target_concentrations, time_limit) {
        return Ok(grid::build(target_concentrations));
    }
    saturate_with_rewrites(target_concentrations, time_limit)
}

fn direct_grid_enabled(target_concentrations: &[Concentration], time_limit: u64) -> bool {
    // Keep the iteration-based runner for callers inspecting partial saturation or DOT output.
    time_limit > 0
        && target_concentrations.iter().all(Concentration::valid)
        && [
            "FLUIDO_LEGACY_SATURATION",
            "FLUIDO_NODE_LIMIT",
            "FLUIDO_ITER_LIMIT",
            "FLUIDO_TIME_LIMIT",
            "FLUIDO_DUMP_EGRAPH",
        ]
        .iter()
        .all(|key| std::env::var_os(key).is_none())
}

fn saturate_with_rewrites(
    target_concentrations: &[Concentration],
    time_limit: u64,
) -> Result<(EGraph<MixLang, ArithmeticAnalysis>, Vec<Id>), MixerGenerationError> {
    let mut initial_egraph = EGraph::new(ArithmeticAnalysis);
    let mut targets = Vec::with_capacity(target_concentrations.len());
    for target_concentration in target_concentrations {
        // Volume is inert (all mixing is 1:1), so the starting volume is just a constant 1.0 and
        // is never divided. This is what keeps the e-graph free of a volume dimension.
        let target_node = format!("(fluid {} 1.0)", target_concentration)
            .parse::<RecExpr<MixLang>>()
            .map_err(|_| MixerGenerationError::FailedToParseTarget(target_concentration.clone()))?;
        targets.push(initial_egraph.add_expr(&target_node));
    }

    // Limits default to "effectively unlimited" so production runs are bounded only by
    // `time_limit`. For reproducing/iterating on bugs these can be capped via env vars so a
    // run finishes quickly and with bounded memory (saturation is otherwise multi-GB):
    //   FLUIDO_NODE_LIMIT, FLUIDO_ITER_LIMIT, FLUIDO_TIME_LIMIT (seconds, overrides arg).
    //   FLUIDO_DUMP_EGRAPH=path writes the saturated e-graph as Graphviz DOT to `path` (use
    //   `EGraph::dot().to_dot`, not `.to_svg`/`.to_png` — those shell out to a `dot` binary,
    //   and old Graphviz builds segfault on this output; render the .dot file with a modern
    //   Graphviz instead, e.g. viz.js in a browser).
    let node_limit = env_usize("FLUIDO_NODE_LIMIT").unwrap_or(10000000000000000);
    let iter_limit = env_usize("FLUIDO_ITER_LIMIT").unwrap_or(100000);
    let time_limit = env_usize("FLUIDO_TIME_LIMIT")
        .map(|v| v as u64)
        .unwrap_or(time_limit);

    let runner: Runner<MixLang, ArithmeticAnalysis, ()> = Runner::new(ArithmeticAnalysis)
        .with_egraph(initial_egraph)
        .with_node_limit(node_limit)
        .with_iter_limit(iter_limit)
        .with_time_limit(Duration::from_secs(time_limit))
        .run(&generate_rewrite_rules());

    runner.print_report();

    if let Ok(path) = std::env::var("FLUIDO_DUMP_EGRAPH") {
        runner.egraph.dot().to_dot(&path).expect("dump egraph dot");
        eprintln!("dumped egraph to {path}");
    }

    let egraph = runner.egraph;
    let targets = targets.into_iter().map(|t| egraph.find(t)).collect();
    Ok((egraph, targets))
}

pub struct Sequence {
    pub cost: f64,
    pub best_expr: RecExpr<MixLang>,
}

fn env_usize(key: &str) -> Option<usize> {
    std::env::var(key).ok().and_then(|v| v.parse().ok())
}

/// Collect the concentrations of every `fluid` leaf used in `expr`.
///
/// "Leaf" here means a `(fluid <conc> <vol>)` node whose concentration is a literal. A correct
/// mixer should only bottom out at concentrations present in the input space; any other
/// concentration in this list is the symptom of the off-grid/proximity bug.
pub fn leaf_concentrations(expr: &RecExpr<MixLang>) -> Vec<LimitedFloat> {
    expr.as_ref()
        .iter()
        .filter_map(|node| match node {
            MixLang::Fluid(fluid) => match &expr[fluid[0]] {
                MixLang::LimitedFloat(conc) => Some(conc.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn endpoint_only_single_target_returns_the_extracted_choice() {
        let target = Concentration::from(0.75);
        let stocks = [Fluid::new(0.0.into(), 1.0.into()), Fluid::new(1.0.into(), 1.0.into())];
        let cost = CostConfig::default();
        let (graph, roots) = saturate_targets(std::slice::from_ref(&target), 10).unwrap();
        let (selected, expected_cost) = GreedyDAGExtractor::new(concentrations(&stocks), cost)
            .find_best(&graph, roots[0]).unwrap();
        let actual = saturate_with_cost(target, 10, &stocks, cost).unwrap();
        assert_eq!(actual.cost, expected_cost);
        let expected = normalize_expr_by_min_volume(&selected).parse::<RecExpr<MixLang>>().unwrap();
        assert_eq!(actual.best_expr, expected);
    }

    #[test]
    fn direct_grid_matches_saturated_mix_projection() {
        fn pairs(graph: &EGraph<MixLang, ArithmeticAnalysis>) -> BTreeSet<(i64, i64, i64)> {
            let tick = |id: Id| match &graph[id].data {
                ArithmeticAnalysisPayload::Fluid(fluid) => fluid.concentration().wrapped,
                other => panic!("expected a fluid class, got {other:?}"),
            };
            graph
                .classes()
                .flat_map(|class| {
                    class.nodes.iter().filter_map(move |node| match node {
                        MixLang::Mix([left, right]) => {
                            Some((tick(class.id), tick(*left), tick(*right)))
                        }
                        _ => None,
                    })
                })
                .collect()
        }
        for targets in [vec![0.0, 1.0, 1.0], vec![1.0 / 256.0], vec![0.5, 1.0, 0.75]] {
            let targets: Vec<_> = targets.into_iter().map(Concentration::from).collect();
            let (grid, roots) = grid::build(&targets);
            let (rewrites, _) = saturate_with_rewrites(&targets, 30).unwrap();
            assert_eq!(pairs(&grid), pairs(&rewrites));
            for (target, root) in targets.iter().zip(roots) {
                assert_eq!(
                    grid[root].data,
                    ArithmeticAnalysisPayload::Fluid(Fluid::new(target.clone(), 1.0.into()))
                );
            }
        }
    }

    /// Compares the joint design with extracting each target alone on the same e-graph, over
    /// pseudo-random sets of 2-3 targets k/256. Prints every set where the joint design costs
    /// more than the separate ones together. Slow (real saturation), so ignored by default:
    ///   cargo test --release -p fluido-generation joint_vs_separate -- --ignored --nocapture
    #[test]
    #[ignore]
    fn joint_vs_separate() {
        let sets: usize = env_usize("FLUIDO_JOINT_SETS").unwrap_or(30);
        let input_space: HashSet<Concentration> =
            [0.0, 1.0].map(Concentration::from).into_iter().collect();
        let configs = [CostConfig::new(1.0, 1.0, 0.0), CostConfig::new(1.0, 0.0, 3.0), CostConfig::new(0.0, 1.0, 0.0)];
        let mut seed: u64 = 0x9e3779b97f4a7c15;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            1 + (seed >> 33) % 255
        };
        let (mut worse, mut better, mut equal) = (0, 0, 0);
        for _ in 0..sets {
            let n = 2 + (next() % 2) as usize;
            let targets: Vec<Concentration> =
                (0..n).map(|_| Concentration::from(next() as f64 / 256.0)).collect();
            let (egraph, roots) = saturate_targets(&targets, 2).unwrap();
            for cost in configs {
                let extractor = GreedyDAGExtractor::new(input_space.clone(), cost);
                let separate: f64 =
                    roots.iter().map(|&r| extractor.find_best(&egraph, r).unwrap().1).sum();
                let joint = extractor.find_best_multi(&egraph, &roots).unwrap().total;
                let names: Vec<String> = targets.iter().map(|t| t.to_string()).collect();
                if joint > separate + 1e-9 {
                    worse += 1;
                    eprintln!("WORSE {names:?} {cost:?}: joint {joint} > separate {separate}");
                } else if joint < separate - 1e-9 {
                    better += 1;
                } else {
                    equal += 1;
                }
            }
        }
        eprintln!("joint better {better}, equal {equal}, worse {worse}");
        assert_eq!(worse, 0);
    }
}
