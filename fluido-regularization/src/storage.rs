//! Peak storage of a mixer graph, and the storage-aware un-sharing pass built on it.
//!
//! Storage model (this matches OpenDropTranslator's scheduler with one mix module): mixes run
//! one at a time in a topological order, and dispenses arrive just in time, so they never wait
//! in storage. A droplet that one mix passes to another goes straight across if the consumer runs
//! next. Otherwise it waits in a storage module during every mix in between. The peak storage of
//! an order is the most droplets waiting at once. The storage a graph needs is the smallest peak
//! over all of its orders.
//!
//! Finding that minimum is NP-hard for DAGs in general, so it is bracketed:
//! - `lower`: a bound no order can beat (Strahler-style, see `lower_bound`).
//! - `upper`: the peak of the best of a few concrete orders, so it is achievable.
//! - `exact`: the true minimum, by dynamic programming over the sets of mixes already run, when
//!   the graph is small enough (mixer graphs almost always are).

use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::EdgeRef;
use petgraph::Direction;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use crate::dot_parser::Node;
use fluido_types::{cost::CostConfig, parallelism::WorkerBudget};

/// Give up on the exact minimum once this many sets of finished mixes have been reached.
const EXACT_STATE_LIMIT: usize = 200_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageBounds {
    /// No order needs fewer storage modules than this.
    pub lower: usize,
    /// Some concrete order needs no more than this.
    pub upper: usize,
    /// The minimum over all orders, when it was cheap to compute.
    pub exact: Option<usize>,
}

impl StorageBounds {
    /// The storage figure regularization prices: the exact minimum when known, otherwise the
    /// upper bound (a schedule that achieves it exists).
    pub fn measure(&self) -> usize {
        self.exact.unwrap_or(self.upper)
    }
}

/// The mix-to-mix part of a mixer graph: the only droplets that can need storage.
struct MixDag {
    /// Mix nodes, sorted by index so every result is deterministic.
    mixes: Vec<NodeIndex>,
    /// For each mix (by position in `mixes`), the positions of the mixes feeding it, one entry per
    /// droplet (a `mix(x, x)` lists x twice).
    inputs: Vec<Vec<usize>>,
    /// For each mix, the positions of the mixes consuming its droplets, one entry per droplet.
    consumers: Vec<Vec<usize>>,
    /// Positions of the mixes with no mix consumer: the target, or in a multi-target graph each
    /// target that no other target is made from. Droplets sent to an output leave at once, so
    /// they never wait in storage.
    sinks: Vec<usize>,
}

impl MixDag {
    fn new(graph: &DiGraph<Node, String>) -> Self {
        let mut mixes: Vec<NodeIndex> = graph
            .node_indices()
            .filter(|&n| graph[n].label == "mix")
            .collect();
        mixes.sort();
        let position: HashMap<NodeIndex, usize> =
            mixes.iter().enumerate().map(|(i, &n)| (n, i)).collect();
        let mut inputs = vec![Vec::new(); mixes.len()];
        let mut consumers = vec![Vec::new(); mixes.len()];
        let mut edges: Vec<(usize, usize)> = graph
            .edge_references()
            .filter_map(|e| Some((*position.get(&e.source())?, *position.get(&e.target())?)))
            .collect();
        edges.sort();
        for (from, to) in edges {
            inputs[to].push(from);
            consumers[from].push(to);
        }
        let sinks: Vec<usize> = (0..mixes.len()).filter(|&m| consumers[m].is_empty()).collect();
        Self { mixes, inputs, consumers, sinks }
    }

    fn len(&self) -> usize {
        self.mixes.len()
    }

    /// Peak storage when the mixes run in `order` (positions into `mixes`).
    fn peak(&self, order: &[usize]) -> usize {
        let mut step = vec![0; self.len()];
        for (i, &m) in order.iter().enumerate() {
            step[m] = i;
        }
        // A droplet from step a to step b waits during steps a+1 .. b-1.
        let mut change = vec![0i64; order.len() + 1];
        for from in 0..self.len() {
            for &to in &self.consumers[from] {
                if step[to] > step[from] + 1 {
                    change[step[from] + 1] += 1;
                    change[step[to]] -= 1;
                }
            }
        }
        let (mut running, mut peak) = (0i64, 0i64);
        for d in change {
            running += d;
            peak = peak.max(running);
        }
        peak as usize
    }
}

/// Lower bound on the peak storage of every order.
///
/// Each mix gets a label, computed from its inputs:
/// - no mix inputs: 0;
/// - one mix input, or the same mix twice: that input's label;
/// - two different mix inputs with equal labels and no common ancestor: that label + 1, because
///   whichever input finishes first must wait while the other reaches its own peak;
/// - otherwise: the larger label (shared ancestry can let one input's work serve the other).
///
/// A mix whose droplets feed two mixes also forces 1: only one of them can run next.
///
/// Every mix must be made, so the largest label anywhere is a bound. Labels never decrease from a
/// mix to its consumers, so with one target this is the target's label.
fn lower_bound(dag: &MixDag) -> usize {
    let order = topological_order(dag);
    let mut label = vec![0; dag.len()];
    let mut ancestors: Vec<HashSet<usize>> = vec![HashSet::new(); dag.len()];
    for &m in &order {
        let mut own: HashSet<usize> = HashSet::from([m]);
        for &input in &dag.inputs[m] {
            own.extend(ancestors[input].iter().copied());
        }
        label[m] = match dag.inputs[m].as_slice() {
            [] => 0,
            [a] => label[*a],
            [a, b] if a == b => label[*a],
            [a, b] => {
                let disjoint = ancestors[*a].is_disjoint(&ancestors[*b]);
                if label[*a] == label[*b] && disjoint {
                    label[*a] + 1
                } else {
                    label[*a].max(label[*b])
                }
            }
            _ => dag.inputs[m].iter().map(|&i| label[i]).max().unwrap_or(0),
        };
        ancestors[m] = own;
    }
    if dag.len() == 0 {
        return 0;
    }
    let shared = dag.consumers.iter().any(|c| c.len() >= 2);
    label.iter().copied().max().unwrap_or(0).max(usize::from(shared))
}

/// Kahn's algorithm, smallest position first.
fn topological_order(dag: &MixDag) -> Vec<usize> {
    let mut waiting: Vec<usize> = dag.inputs.iter().map(Vec::len).collect();
    let mut ready: Vec<usize> = (0..dag.len()).filter(|&m| waiting[m] == 0).collect();
    let mut order = Vec::with_capacity(dag.len());
    while let Some(m) = ready.iter().copied().min() {
        ready.retain(|&r| r != m);
        order.push(m);
        for &c in &dag.consumers[m] {
            waiting[c] -= 1;
            if waiting[c] == 0 {
                ready.push(c);
            }
        }
    }
    order
}

/// Upper bound: the best peak among a few concrete orders.
/// - Depth-first from the target, running the input with the larger label first (Sethi-Ullman),
///   and the same with the smaller first. A shared mix runs once, at its first use. With several
///   targets, they are built one after another, the one with the larger label first (or last).
/// - OpenDropTranslator's own rule: the ready mix with the longest path to the target first.
fn upper_bound(dag: &MixDag) -> usize {
    if dag.len() == 0 {
        return 0;
    }
    let mut label = vec![0; dag.len()];
    for &m in &topological_order(dag) {
        label[m] = match dag.inputs[m].as_slice() {
            [] => 0,
            [a] => label[*a],
            [a, b] if a == b => label[*a],
            [a, b] if label[*a] == label[*b] => label[*a] + 1,
            inputs => inputs.iter().map(|&i| label[i]).max().unwrap_or(0),
        };
    }

    let mut orders = Vec::new();
    for heavier_first in [true, false] {
        let mut order = Vec::with_capacity(dag.len());
        let mut done = vec![false; dag.len()];
        // Iterative postorder: (mix, inputs already pushed). Like inputs, the sink to build first
        // is pushed last.
        let mut sinks = dag.sinks.clone();
        sinks.sort_by_key(|&m| (label[m], m));
        if !heavier_first {
            sinks.reverse();
        }
        let mut stack: Vec<(usize, bool)> = sinks.into_iter().map(|m| (m, false)).collect();
        while let Some((m, expanded)) = stack.pop() {
            if expanded {
                order.push(m);
                continue;
            }
            if done[m] {
                continue;
            }
            done[m] = true;
            stack.push((m, true));
            let mut inputs = dag.inputs[m].clone();
            inputs.dedup();
            // The stack pops last-pushed first, so push the input to run first last.
            inputs.sort_by_key(|&i| (label[i], i));
            if !heavier_first {
                inputs.reverse();
            }
            for i in inputs {
                if !done[i] {
                    stack.push((i, false));
                }
            }
        }
        orders.push(order);
    }

    let mut to_target = vec![0; dag.len()];
    for &m in topological_order(dag).iter().rev() {
        to_target[m] = 1 + dag.consumers[m].iter().map(|&c| to_target[c]).max().unwrap_or(0);
    }
    let mut waiting: Vec<usize> = dag.inputs.iter().map(Vec::len).collect();
    let mut ready: Vec<usize> = (0..dag.len()).filter(|&m| waiting[m] == 0).collect();
    let mut order = Vec::with_capacity(dag.len());
    while !ready.is_empty() {
        let pick = (0..ready.len())
            .max_by_key(|&i| (to_target[ready[i]], std::cmp::Reverse(ready[i])))
            .unwrap();
        let m = ready.swap_remove(pick);
        order.push(m);
        for &c in &dag.consumers[m] {
            waiting[c] -= 1;
            if waiting[c] == 0 {
                ready.push(c);
            }
        }
    }
    orders.push(order);

    orders
        .iter()
        .filter(|o| o.len() == dag.len())
        .map(|o| dag.peak(o))
        .min()
        .unwrap_or(0)
}

/// The minimum peak over all orders, or `None` if the graph is too large to search.
///
/// A state is the set of mixes already run (always closed under inputs). Running mix k next from
/// state S holds every droplet made in S whose consumer is outside S and is not k. The best way
/// to reach each state is kept, and states are expanded in order of size, so every state's value
/// is final before it is expanded.
fn exact_minimum(dag: &MixDag) -> Option<usize> {
    let n = dag.len();
    if n > 64 {
        return None;
    }
    let mut needs = vec![0u64; n];
    for m in 0..n {
        for &i in &dag.inputs[m] {
            needs[m] |= 1 << i;
        }
    }
    let full = if n == 64 { u64::MAX } else { (1u64 << n) - 1 };
    #[derive(Clone, Copy)]
    struct State {
        peak: usize,
        open: usize,
        ready: u64,
    }

    let ready = (0..n)
        .filter(|&m| needs[m] == 0)
        .fold(0, |mask, m| mask | 1 << m);
    let mut frontier = HashMap::from([(
        0,
        State {
            peak: 0,
            open: 0,
            ready,
        },
    )]);
    let mut next: HashMap<u64, State> = HashMap::new();
    let mut reached = 1;
    while !frontier.is_empty() {
        for (&finished, state) in &frontier {
            if finished == full {
                return Some(state.peak);
            }
            let mut ready = state.ready;
            while ready != 0 {
                let mix = ready.trailing_zeros() as usize;
                let bit = 1 << mix;
                ready &= !bit;
                let scheduled = finished | bit;
                // Remove this mix's incoming droplets from storage for the current
                // step. Its outgoing droplets enter the open cut after it runs.
                let held = state.open - dag.inputs[mix].len();
                let peak = state.peak.max(held);
                match next.entry(scheduled) {
                    std::collections::hash_map::Entry::Occupied(mut entry) => {
                        // Open droplets and ready mixes depend only on the finished set.
                        let next_state = entry.get_mut();
                        next_state.peak = next_state.peak.min(peak);
                    }
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        if reached == EXACT_STATE_LIMIT {
                            return None;
                        }
                        reached += 1;
                        let mut next_ready = state.ready & !bit;
                        for &consumer in &dag.consumers[mix] {
                            if needs[consumer] & !scheduled == 0 {
                                next_ready |= 1 << consumer;
                            }
                        }
                        entry.insert(State {
                            peak,
                            open: held + dag.consumers[mix].len(),
                            ready: next_ready,
                        });
                    }
                }
            }
        }
        std::mem::swap(&mut frontier, &mut next);
        next.clear();
    }
    None
}

fn bounds_for(dag: &MixDag, lower: usize) -> StorageBounds {
    let upper = upper_bound(dag);
    let exact = if lower == upper {
        Some(lower)
    } else {
        exact_minimum(dag)
    };
    StorageBounds {
        lower,
        upper,
        exact,
    }
}

pub fn storage_bounds(graph: &DiGraph<Node, String>) -> StorageBounds {
    let dag = MixDag::new(graph);
    bounds_for(&dag, lower_bound(&dag))
}

/// Whether a leaf label is the pure reactant (concentration 1.0). Labels look like
/// `(fluid 1.0 1.0)` from the pipeline or `(1,1)` in hand-written graphs.
fn is_reactant(label: &str) -> bool {
    let inner = label.trim_start_matches('(').trim_end_matches(')');
    inner
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty() && *t != "fluid")
        .next()
        .and_then(|t| t.parse::<f64>().ok())
        == Some(1.0)
}

fn mix_and_reactant_counts(graph: &DiGraph<Node, String>) -> (usize, usize) {
    let mixes = graph.node_weights().filter(|n| n.label == "mix").count();
    let reactants = graph.node_weights().filter(|n| is_reactant(&n.label)).count();
    (mixes, reactants)
}

fn total_cost(params: &CostConfig, mixes: usize, reactants: usize, storage: usize) -> f64 {
    mixes as f64 * params.mixing_unit_cost
        + reactants as f64 * params.reactant_cost
        + storage as f64 * params.storage_unit_cost
}

/// Gives the last consumer of `mix` its own copy of everything `mix` is made from. The original
/// keeps its other consumer; its spare droplet becomes waste.
fn unshare(graph: &DiGraph<Node, String>, mix: NodeIndex) -> DiGraph<Node, String> {
    let mut graph = graph.clone();
    let mut sources: Vec<NodeIndex> = Vec::new();
    let mut seen: HashSet<NodeIndex> = HashSet::new();
    let mut stack = vec![mix];
    while let Some(n) = stack.pop() {
        if seen.insert(n) {
            sources.push(n);
            stack.extend(graph.neighbors_directed(n, Direction::Incoming));
        }
    }
    sources.sort();

    let copy: HashMap<NodeIndex, NodeIndex> = sources
        .iter()
        .map(|&n| (n, graph.add_node(graph[n].clone())))
        .collect();
    let mut inner: Vec<(NodeIndex, NodeIndex, String)> = graph
        .edge_references()
        .filter(|e| seen.contains(&e.source()) && seen.contains(&e.target()))
        .map(|e| (e.source(), e.target(), e.weight().clone()))
        .collect();
    inner.sort_by_key(|(a, b, _)| (*a, *b));
    for (a, b, w) in inner {
        graph.add_edge(copy[&a], copy[&b], w);
    }

    let last = graph
        .edges_directed(mix, Direction::Outgoing)
        .map(|e| (e.id(), e.target(), e.weight().clone()))
        .max_by_key(|(id, _, _)| *id)
        .expect("a shared mix has consumers");
    graph.remove_edge(last.0);
    graph.add_edge(copy[&mix], last.1, last.2);
    graph
}

struct Unsharing {
    mix: NodeIndex,
    cost: f64,
    graph: DiGraph<Node, String>,
}

fn can_improve(best: &Option<Unsharing>, current: f64, cost: f64, mix: NodeIndex) -> bool {
    // An item can finish before an earlier, equally good item. Node order, rather
    // than completion order, decides equal costs just as it does in the serial scan.
    cost < current
        && best.as_ref().map_or(true, |best| {
            cost < best.cost || (cost == best.cost && mix < best.mix)
        })
}

fn evaluate_unsharing(
    graph: &DiGraph<Node, String>,
    mix: NodeIndex,
    params: &CostConfig,
    worth_pricing: impl FnOnce(f64) -> bool,
) -> Option<Unsharing> {
    let candidate = unshare(graph, mix);
    let (m, r) = mix_and_reactant_counts(&candidate);
    let dag = MixDag::new(&candidate);
    let lower = lower_bound(&dag);
    if !worth_pricing(total_cost(params, m, r, lower)) {
        return None;
    }
    let cost = total_cost(params, m, r, bounds_for(&dag, lower).measure());
    Some(Unsharing {
        mix,
        cost,
        graph: candidate,
    })
}

fn best_unsharing(
    graph: &DiGraph<Node, String>,
    params: &CostConfig,
    shared: &[NodeIndex],
    current: f64,
    budget: &WorkerBudget,
) -> Option<Unsharing> {
    let extra = if shared.len() >= 4 && graph.node_count() >= 24 {
        shared.len() - 1
    } else {
        0
    };
    let slots = budget.claim(extra);
    if slots.count() == 0 {
        let mut best = None;
        for &mix in shared {
            if let Some(candidate) = evaluate_unsharing(graph, mix, params, |lower| {
                can_improve(&best, current, lower, mix)
            }) {
                if can_improve(&best, current, candidate.cost, mix) {
                    best = Some(candidate);
                }
            }
        }
        return best;
    }

    let best = Mutex::new(None);
    let next = AtomicUsize::new(0);
    let evaluate = || {
        while let Some(&mix) = shared.get(next.fetch_add(1, Ordering::Relaxed)) {
            let Some(candidate) = evaluate_unsharing(graph, mix, params, |lower| {
                can_improve(&best.lock().unwrap(), current, lower, mix)
            }) else {
                continue;
            };
            let mut best = best.lock().unwrap();
            if can_improve(&best, current, candidate.cost, mix) {
                *best = Some(candidate);
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..slots.count() {
            scope.spawn(evaluate);
        }
        evaluate();
    });
    best.into_inner().unwrap()
}

/// Storage-aware un-sharing. A mix whose two droplets feed two consumers forces one droplet to
/// wait; giving the second consumer its own copy can lower the peak, at the price of the copied
/// mixes and reactants. Repeatedly apply the single un-sharing that lowers
/// `mixes * mixing cost + reactants * reactant cost + peak storage * storage cost` the most, until
/// none does. A candidate whose cost with storage at its lower bound is no better is skipped
/// without computing its exact storage.
pub fn unshare_for_storage(
    graph: &mut DiGraph<Node, String>,
    params: &CostConfig,
    budget: &WorkerBudget,
) {
    if params.storage_unit_cost <= 0.0 {
        return; // Storage is free: un-sharing only adds mixes and reactants.
    }
    let (mixes, reactants) = mix_and_reactant_counts(graph);
    let mut current = total_cost(params, mixes, reactants, storage_bounds(graph).measure());
    loop {
        let mut shared: Vec<NodeIndex> = graph
            .node_indices()
            .filter(|&n| {
                graph[n].label == "mix"
                    && graph
                        .neighbors_directed(n, Direction::Outgoing)
                        .collect::<HashSet<_>>()
                        .len()
                        >= 2
            })
            .collect();
        shared.sort();

        match best_unsharing(graph, params, &shared, current, budget) {
            Some(best) => {
                current = best.cost;
                *graph = best.graph;
            }
            None => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dot_parser::{build_petgraph, parse_dot};

    #[test]
    fn parallel_pruning_preserves_the_earliest_equal_cost_candidate() {
        let best = Some(Unsharing {
            mix: NodeIndex::new(7),
            cost: 4.0,
            graph: DiGraph::new(),
        });
        assert!(can_improve(&best, 5.0, 4.0, NodeIndex::new(6)));
        assert!(!can_improve(&best, 5.0, 4.0, NodeIndex::new(8)));
        assert!(can_improve(&best, 5.0, 3.0, NodeIndex::new(8)));
        assert!(!can_improve(&None, 5.0, 5.0, NodeIndex::new(6)));
    }

    #[test]
    fn layered_search_matches_every_order_on_small_dags() {
        fn minimum_by_orders(dag: &MixDag, order: &mut Vec<usize>) -> usize {
            if order.len() == dag.len() {
                return dag.peak(order);
            }
            let mut minimum = usize::MAX;
            for mix in 0..dag.len() {
                if !order.contains(&mix) && dag.inputs[mix].iter().all(|p| order.contains(p)) {
                    order.push(mix);
                    minimum = minimum.min(minimum_by_orders(dag, order));
                    order.pop();
                }
            }
            minimum
        }

        let mut seed = 0x5a3c_12d4_u32;
        for n in 0..=7 {
            for _ in 0..12 {
                let mut inputs = vec![Vec::new(); n];
                let mut consumers = vec![Vec::new(); n];
                for (source, outputs) in consumers.iter_mut().enumerate() {
                    for (target, incoming) in inputs.iter_mut().enumerate().skip(source + 1) {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        let multiplicity = (seed >> 28 == 0) as usize + (seed >> 30 == 0) as usize;
                        for _ in 0..multiplicity {
                            incoming.push(source);
                            outputs.push(target);
                        }
                    }
                }
                let sinks = (0..n).filter(|&mix| consumers[mix].is_empty()).collect();
                let dag = MixDag {
                    mixes: (0..n).map(NodeIndex::new).collect(),
                    inputs,
                    consumers,
                    sinks,
                };
                assert_eq!(
                    exact_minimum(&dag),
                    Some(minimum_by_orders(&dag, &mut Vec::new()))
                );
            }
        }
    }

    fn graph(dot: &str) -> DiGraph<Node, String> {
        build_petgraph(&parse_dot(dot).unwrap())
    }

    /// A chain of mixes each fed by the previous one never needs storage.
    #[test]
    fn chain_needs_no_storage() {
        let g = graph(
            r#"digraph {
    0 [ label = "mix"]
    1 [ label = "mix"]
    2 [ label = "(fluid 1.0 1.0)"]
    3 [ label = "(fluid 0.0 1.0)"]
    4 [ label = "(fluid 0.0 1.0)"]
    2 -> 1 [ label = "()"]
    3 -> 1 [ label = "()"]
    1 -> 0 [ label = "()"]
    4 -> 0 [ label = "()"]
}"#,
        );
        assert_eq!(storage_bounds(&g), StorageBounds { lower: 0, upper: 0, exact: Some(0) });
    }

    /// mix(mix(R, B), mix(R, B)) with separate inputs: whichever input mix runs first waits.
    #[test]
    fn two_independent_inputs_need_one_slot() {
        let g = graph(
            r#"digraph {
    0 [ label = "mix"]
    1 [ label = "mix"]
    2 [ label = "mix"]
    3 [ label = "(fluid 1.0 1.0)"]
    4 [ label = "(fluid 0.0 1.0)"]
    5 [ label = "(fluid 1.0 1.0)"]
    6 [ label = "(fluid 0.0 1.0)"]
    3 -> 1 [ label = "()"]
    4 -> 1 [ label = "()"]
    5 -> 2 [ label = "()"]
    6 -> 2 [ label = "()"]
    1 -> 0 [ label = "()"]
    2 -> 0 [ label = "()"]
}"#,
        );
        assert_eq!(storage_bounds(&g), StorageBounds { lower: 1, upper: 1, exact: Some(1) });
    }

    /// Every order's peak lies between the bounds, and the exact minimum is one of them.
    #[test]
    fn bounds_bracket_every_order() {
        // A balanced tree of 7 mixes: the minimum is 2 (Sethi-Ullman).
        let mut dot = String::from("digraph {\n");
        for m in 0..7 {
            dot += &format!("    {m} [ label = \"mix\"]\n");
        }
        for leaf in 7..15 {
            dot += &format!("    {leaf} [ label = \"(fluid 1.0 1.0)\"]\n");
        }
        for (child, parent) in [(1, 0), (2, 0), (3, 1), (4, 1), (5, 2), (6, 2)] {
            dot += &format!("    {child} -> {parent} [ label = \"()\"]\n");
        }
        for (i, leaf) in (7..15).enumerate() {
            dot += &format!("    {leaf} -> {} [ label = \"()\"]\n", 3 + i / 2);
        }
        dot += "}\n";
        let g = graph(&dot);
        let bounds = storage_bounds(&g);
        assert_eq!(bounds.exact, Some(2));
        assert!(bounds.lower <= 2 && 2 <= bounds.upper);

        let dag = MixDag::new(&g);
        let mut order: Vec<usize> = (0..dag.len()).collect();
        let mut checked = 0;
        permute(&mut order, 0, &mut |o| {
            if is_topological(&dag, o) {
                assert!(dag.peak(o) >= 2);
                checked += 1;
            }
        });
        assert!(checked > 0);
    }

    fn is_topological(dag: &MixDag, order: &[usize]) -> bool {
        let mut step = vec![0; order.len()];
        for (i, &m) in order.iter().enumerate() {
            step[m] = i;
        }
        (0..dag.len()).all(|m| dag.inputs[m].iter().all(|&i| step[i] < step[m]))
    }

    fn permute(v: &mut Vec<usize>, k: usize, f: &mut impl FnMut(&[usize])) {
        if k == v.len() {
            f(v);
            return;
        }
        for i in k..v.len() {
            v.swap(k, i);
            permute(v, k + 1, f);
            v.swap(k, i);
        }
    }
}
