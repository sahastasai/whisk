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

use hashbrown::{hash_table::Entry, HashTable};
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::EdgeRef;
use petgraph::Direction;
use std::{
    collections::{BinaryHeap, HashMap, HashSet},
    cmp::Reverse,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Condvar, Mutex,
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
/// A mix whose droplets feed two different mixes forces 1: only one of them can run next.
///
/// Every mix must be made, so the largest label anywhere is a bound. Labels never decrease from a
/// mix to its consumers, so with one target this is the target's label.
fn lower_bound(dag: &MixDag) -> usize {
    let shared = dag.consumers.iter().any(|consumers| {
        consumers.split_first().is_some_and(|(first, rest)| rest.iter().any(|other| other != first))
    });
    if !dag.inputs.iter().any(|inputs| matches!(inputs.as_slice(), [a, b] if a != b)) {
        return usize::from(shared);
    }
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
    label.iter().copied().max().unwrap_or(0).max(usize::from(shared))
}

/// Kahn's algorithm, smallest position first.
fn topological_order(dag: &MixDag) -> Vec<usize> {
    let mut waiting: Vec<usize> = dag.inputs.iter().map(Vec::len).collect();
    let mut ready: BinaryHeap<_> = (0..dag.len()).filter(|&m| waiting[m] == 0).map(Reverse).collect();
    let mut order = Vec::with_capacity(dag.len());
    while let Some(Reverse(m)) = ready.pop() {
        order.push(m);
        for &c in &dag.consumers[m] {
            waiting[c] -= 1;
            if waiting[c] == 0 {
                ready.push(Reverse(c));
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
    let mut ready: BinaryHeap<_> = (0..dag.len()).filter(|&m| waiting[m] == 0)
        .map(|m| (to_target[m], Reverse(m))).collect();
    let mut order = Vec::with_capacity(dag.len());
    while let Some((_, Reverse(m))) = ready.pop() {
        order.push(m);
        for &c in &dag.consumers[m] {
            waiting[c] -= 1;
            if waiting[c] == 0 {
                ready.push((to_target[c], Reverse(c)));
            }
        }
    }
    orders.push(order);

    let mut best = orders
        .iter()
        .filter(|o| o.len() == dag.len())
        .map(|o| dag.peak(o))
        .min()
        .unwrap_or(0);

    if dag.len() > 64 && best != 0 {
        if let Some(peak) = consumer_first_peak(dag) {
            best = best.min(peak);
        }
    }
    best
}

/// A second achievable schedule for large graphs. Prefer ready mixes that
/// consume droplets already held, then mixes that add the fewest open droplets.
/// Score it directly from the cut, counting each parallel edge separately.
fn consumer_first_peak(dag: &MixDag) -> Option<usize> {
    let rank = |mix: usize| {
        let inputs = dag.inputs[mix].len();
        (inputs, Reverse(dag.consumers[mix].len()), Reverse(mix))
    };
    let mut waiting: Vec<_> = dag.inputs.iter().map(Vec::len).collect();
    let mut ready: BinaryHeap<_> = (0..dag.len())
        .filter(|&mix| waiting[mix] == 0)
        .map(rank)
        .collect();
    let (mut open, mut peak, mut scheduled) = (0, 0, 0);
    while let Some((inputs, Reverse(outputs), Reverse(mix))) = ready.pop() {
        let held = open - inputs;
        peak = peak.max(held);
        open = held + outputs;
        scheduled += 1;
        for &consumer in &dag.consumers[mix] {
            waiting[consumer] -= 1;
            if waiting[consumer] == 0 {
                ready.push(rank(consumer));
            }
        }
    }
    (scheduled == dag.len()).then_some(peak)
}

/// Byte reservations for the exact frontiers of one design request.
pub struct StorageBudget {
    available: Mutex<usize>,
    wake: Condvar,
    limit: usize,
}

impl Default for StorageBudget {
    fn default() -> Self {
        let mib = std::env::var("FLUIDO_STORAGE_MIB").ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(fluido_types::resource::STORAGE_MIB);
        Self::new(mib.saturating_mul(1024 * 1024))
    }
}

impl StorageBudget {
    pub fn new(bytes: usize) -> Self {
        let limit = bytes.max(1);
        Self { available: Mutex::new(limit), wake: Condvar::new(), limit }
    }

    fn reserve(&self, bytes: usize) -> StorageReservation<'_> {
        // An oversized single solve may use the budget exclusively so throttling never changes
        // which exact results can be computed.
        let bytes = bytes.min(self.limit);
        let mut available = self.wake.wait_while(self.available.lock().unwrap(),
            |available| *available < bytes).unwrap();
        *available -= bytes;
        StorageReservation { budget: self, bytes }
    }
}

struct StorageReservation<'a> {
    budget: &'a StorageBudget,
    bytes: usize,
}

impl Drop for StorageReservation<'_> {
    fn drop(&mut self) {
        *self.budget.available.lock().unwrap() += self.bytes;
        self.budget.wake.notify_all();
    }
}

/// Weak components of the mix graph. Each returned list preserves the original mix order.
fn components(dag: &MixDag) -> Vec<Vec<usize>> {
    let mut groups = Vec::new();
    let mut seen = vec![false; dag.len()];
    for start in 0..dag.len() {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut group = vec![start];
        let mut i = 0;
        while i < group.len() {
            let m = group[i];
            i += 1;
            for &n in dag.inputs[m].iter().chain(&dag.consumers[m]) {
                if !std::mem::replace(&mut seen[n], true) {
                    group.push(n);
                }
            }
        }
        group.sort_unstable();
        groups.push(group);
    }
    groups
}

/// Finished sets of independent components form a Cartesian product. Keep the original
/// global state cap by counting the component sets and multiplying their counts.
fn exact_minimum_with_budget(dag: &MixDag, ceiling: usize, budget: &StorageBudget) -> Option<usize> {
    if dag.len() > 64 {
        return None;
    }
    let mut peak = 0;
    let mut reached = 1;
    for group in components(dag) {
        let (component_peak, component_states) =
            exact_component(dag, &group, EXACT_STATE_LIMIT / reached, ceiling, budget)?;
        reached *= component_states;
        peak = peak.max(component_peak);
    }
    Some(peak)
}

#[cfg(test)]
fn exact_minimum(dag: &MixDag) -> Option<usize> {
    exact_minimum_with_budget(dag, usize::MAX, &StorageBudget::default())
}

/// Counts ideals up to `stop`, with bounded work. For any vertex, an ideal
/// either contains it and all of its predecessors or omits it and all of its
/// successors. Disconnected remaining vertices multiply independently.
/// Inconclusive probes fall back to the exact frontiers.
fn count_ideals(
    remaining: u64,
    above: &[u64; 64],
    below: &[u64; 64],
    stop: usize,
    steps: &mut usize,
) -> Option<usize> {
    if remaining == 0 || stop <= 1 {
        return Some(1);
    }
    *steps = steps.checked_sub(1)?;
    let mut part = remaining & remaining.wrapping_neg();
    let mut visit = part;
    while visit != 0 {
        let i = visit.trailing_zeros() as usize;
        visit &= visit - 1;
        let neighbors = (above[i] | below[i]) & remaining & !part;
        part |= neighbors;
        visit |= neighbors;
    }
    if part != remaining {
        let count = count_ideals(part, above, below, stop, steps)?;
        let rest = count_ideals(remaining ^ part, above, below, stop.div_ceil(count), steps)?;
        return Some((count * rest).min(stop));
    }
    let mut choose = remaining;
    let mut vertex = choose.trailing_zeros() as usize;
    let mut best = 0;
    while choose != 0 {
        let i = choose.trailing_zeros() as usize;
        choose &= choose - 1;
        let score = ((above[i] & remaining).count_ones() + 1)
            * ((below[i] & remaining).count_ones() + 1);
        if score > best {
            best = score;
            vertex = i;
        }
    }
    let without = count_ideals(remaining & !above[vertex], above, below, stop, steps)?;
    if without == stop {
        return Some(stop);
    }
    let with = count_ideals(remaining & !below[vertex], above, below, stop - without, steps)?;
    Some(without + with)
}

/// Solve one component. For a finished set S, an edge is open exactly when its producer
/// is in S and its consumer is outside S. The open cut is the sum of the signed degrees
/// of S. A mix is ready if it is unfinished and has no unfinished producer.
fn exact_component(
    dag: &MixDag,
    group: &[usize],
    state_limit: usize,
    ceiling: usize,
    budget: &StorageBudget,
) -> Option<(usize, usize)> {
    if state_limit <= group.len() {
        return None; // A schedule with n mixes visits at least n+1 sets.
    }
    if group.len() == 1 {
        return dag.inputs[group[0]].is_empty().then_some((0, 2));
    }
    let mut local = [0; 64];
    for (index, &mix) in group.iter().enumerate() {
        local[mix] = index;
    }
    let mut effects = [(0u64, 0isize); 64];
    for (index, &m) in group.iter().enumerate() {
        let successors = dag.consumers[m].iter().fold(0, |mask, &c| mask | 1 << local[c]);
        effects[index] = (successors, dag.consumers[m].len() as isize - dag.inputs[m].len() as isize);
    }

    let n = group.len();
    let full = u64::MAX >> (64 - n);
    let mut above = [0; 64];
    let mut below = [0; 64];
    for (i, effect) in effects.iter().enumerate().take(n) {
        above[i] = effect.0 | 1 << i;
    }
    for k in 0..n {
        for i in 0..n {
            if above[i] & (1 << k) != 0 {
                above[i] |= above[k];
            }
        }
    }
    for (i, &(direct, _)) in effects.iter().enumerate().take(n) {
        let mut direct = direct;
        while direct != 0 {
            let successor = direct.trailing_zeros() as usize;
            if above[successor] & (1 << i) != 0 {
                return None;
            }
            direct &= direct - 1;
        }
    }
    for (i, &successors) in above.iter().enumerate().take(n) {
        let mut successors = successors;
        while successors != 0 {
            below[successors.trailing_zeros() as usize] |= 1 << i;
            successors &= successors - 1;
        }
    }
    let mut count_steps = fluido_types::resource::STORAGE_COUNT_STEPS;
    let count = count_ideals(full, &above, &below, state_limit + 1, &mut count_steps);
    if count.is_some_and(|count| count > state_limit) {
        return None;
    }
    let state_limit = count.unwrap_or(state_limit);

    // Eight small lookup tables replace two fields in every hash entry. OR-ing the
    // successors of unfinished mixes determines blocking, including parallel edges.
    let chunks = group.len().div_ceil(8);
    let mut lookup = vec![[(0u64, 0isize); 256]; chunks];
    for (table, effects) in lookup.iter_mut().zip(effects.chunks_exact(8)) {
        for mask in 1usize..256 {
            let (successors, degree) = effects[mask.trailing_zeros() as usize];
            let (others, sum) = table[mask & (mask - 1)];
            table[mask] = (others | successors, sum + degree);
        }
    }

    let ceiling = ceiling.min(group.iter().map(|&m| dag.inputs[m].len()).sum());
    let failed_limit = fluido_types::resource::STORAGE_FAILED_STATES;
    if let Some(count) = count.filter(|&count| {
        failed_limit > 0 && count >= fluido_types::resource::STORAGE_FEASIBILITY_MIN
    }) {
        // Once the old cutoff outcome is known, a bounded feasibility search
        // can certify the optimum without keeping the complete frontiers.
        // A growing hash table may retain half as many old buckets during a resize.
        let buckets = (failed_limit * 8).div_ceil(7).next_power_of_two().max(4);
        let bytes = (buckets + buckets / 2) * (std::mem::size_of::<u64>() + 1) + 64;
        let _reservation = budget.reserve(bytes.next_power_of_two());
        if let Some(peak) = minimum_feasible(dag, group, ceiling, &lookup, failed_limit) {
            return Some((peak, count));
        }
    }
    let bits = group.len() + (usize::BITS - ceiling.leading_zeros()) as usize;
    if bits <= 32 {
        solve_component::<u32>(dag, group, state_limit, ceiling, budget, &lookup)
    } else if bits <= 64 && group.len() < 64 {
        solve_component::<u64>(dag, group, state_limit, ceiling, budget, &lookup)
    } else {
        solve_component::<(u64, usize)>(dag, group, state_limit, ceiling, budget, &lookup)
    }
}

type CutLookup = [[(u64, isize); 256]];

fn open_and_ready(remaining: u64, lookup: &CutLookup) -> (usize, u64) {
    let mut blocked = 0;
    let mut degree = 0;
    for (i, table) in lookup.iter().enumerate() {
        let (successors, sum) = table[((remaining >> (i * 8)) & 255) as usize];
        blocked |= successors;
        degree += sum;
    }
    ((-degree) as usize, remaining & !blocked)
}

fn minimum_feasible(
    dag: &MixDag,
    group: &[usize],
    ceiling: usize,
    lookup: &CutLookup,
    failed_limit: usize,
) -> Option<usize> {
    struct Trial<'a> {
        dag: &'a MixDag,
        group: &'a [usize],
        lookup: &'a CutLookup,
        failed: HashTable<u64>,
        failed_limit: usize,
        limit: usize,
    }
    impl Trial<'_> {
        fn visit(&mut self, remaining: u64) -> Option<bool> {
            if remaining == 0 {
                return Some(true);
            }
            if self.failed.find(hash_mask(remaining), |&old| old == remaining).is_some() {
                return Some(false);
            }
            let (open, mut ready) = open_and_ready(remaining, self.lookup);
            while ready != 0 {
                let mix = ready.trailing_zeros() as usize;
                ready &= ready - 1;
                if open - self.dag.inputs[self.group[mix]].len() <= self.limit
                    && self.visit(remaining ^ (1 << mix))?
                {
                    return Some(true);
                }
            }
            if self.failed.len() == self.failed_limit {
                return None;
            }
            self.failed.insert_unique(hash_mask(remaining), remaining, |&mask| hash_mask(mask));
            Some(false)
        }
    }
    let mut trial = Trial { dag, group, lookup, failed: HashTable::new(), failed_limit, limit: 0 };
    let mut lowest = 0;
    let mut highest = ceiling;
    let full = u64::MAX >> (64 - group.len());
    while lowest < highest {
        trial.limit = lowest + (highest - lowest) / 2;
        trial.failed.clear();
        if trial.visit(full)? {
            highest = trial.limit;
        } else {
            lowest = trial.limit + 1;
        }
    }
    Some(lowest)
}

/// A bucket contains the finished mask and the best peak. The remaining bits
/// of the mask word can hold the peak when a concrete schedule bounds it.
trait FrontierState: Copy {
    fn from_parts(mask: u64, peak: usize, bits: u32) -> Self;
    fn parts(self, full: u64, bits: u32) -> (u64, usize);
}

impl FrontierState for u32 {
    fn from_parts(mask: u64, peak: usize, bits: u32) -> Self {
        u64::from_parts(mask, peak, bits) as u32
    }

    fn parts(self, full: u64, bits: u32) -> (u64, usize) {
        u64::from(self).parts(full, bits)
    }
}

impl FrontierState for u64 {
    fn from_parts(mask: u64, peak: usize, bits: u32) -> Self {
        (peak as u64) << bits | mask
    }

    fn parts(self, full: u64, bits: u32) -> (u64, usize) {
        (self & full, (self >> bits) as usize)
    }
}

impl FrontierState for (u64, usize) {
    fn from_parts(mask: u64, peak: usize, _: u32) -> Self {
        (mask, peak)
    }

    fn parts(self, _: u64, _: u32) -> (u64, usize) {
        self
    }
}

fn hash_mask(mask: u64) -> u64 {
    let hash = (mask ^ (mask >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93);
    (hash ^ (hash >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93)
}

fn solve_component<T: FrontierState>(
    dag: &MixDag,
    group: &[usize],
    state_limit: usize,
    ceiling: usize,
    budget: &StorageBudget,
    lookup: &CutLookup,
) -> Option<(usize, usize)> {
    let bits = group.len() as u32;
    let full = u64::MAX >> (64 - bits);
    let key = |state: &T| state.parts(full, bits).0;
    let hash = |state: &T| hash_mask(key(state));
    // Account for two resident hash tables and the previous allocation during a resize.
    // Each table can hold at most the cap, with a load factor of 7/8.
    let states = state_limit.min(1usize.checked_shl(bits).unwrap_or(usize::MAX));
    let buckets = (states * 8).div_ceil(7).next_power_of_two().max(4);
    let _reservation = budget.reserve(3 * buckets * (std::mem::size_of::<T>() + 1));
    let mut frontier = HashTable::new();
    frontier.insert_unique(hash_mask(0), T::from_parts(0, 0, bits), hash);
    let mut next = HashTable::new();
    let mut reached = 1;
    while !frontier.is_empty() {
        for &state in &frontier {
            let (finished, previous_peak) = state.parts(full, bits);
            if finished == full {
                return Some((previous_peak, reached));
            }
            let (open, mut ready) = open_and_ready(full ^ finished, lookup);
            while ready != 0 {
                let mix = ready.trailing_zeros() as usize;
                let bit = 1 << mix;
                ready &= !bit;
                let held = open - dag.inputs[group[mix]].len();
                // Clamping can only change prices above an achievable upper bound.
                // It does not prune states or affect the exact result below that bound.
                let peak = previous_peak.max(held).min(ceiling);
                let scheduled = finished | bit;
                match next.entry(hash_mask(scheduled), |state| key(state) == scheduled, hash) {
                    Entry::Occupied(mut entry) => {
                        if peak < entry.get().parts(full, bits).1 {
                            *entry.get_mut() = T::from_parts(scheduled, peak, bits);
                        }
                    }
                    Entry::Vacant(entry) => {
                        if reached == state_limit {
                            return None;
                        }
                        reached += 1;
                        entry.insert(T::from_parts(scheduled, peak, bits));
                    }
                }
            }
        }
        std::mem::swap(&mut frontier, &mut next);
        next.clear();
    }
    None
}

fn bounds_for(dag: &MixDag, lower: usize, budget: &StorageBudget) -> StorageBounds {
    let upper = upper_bound(dag);
    let exact = if lower == upper {
        Some(lower)
    } else {
        exact_minimum_with_budget(dag, upper, budget)
    };
    StorageBounds {
        lower,
        upper,
        exact,
    }
}

pub fn storage_bounds(graph: &DiGraph<Node, String>) -> StorageBounds {
    storage_bounds_with_budget(graph, &StorageBudget::default())
}

pub fn storage_bounds_with_budget(graph: &DiGraph<Node, String>, budget: &StorageBudget) -> StorageBounds {
    let dag = MixDag::new(graph);
    bounds_for(&dag, lower_bound(&dag), budget)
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
    storage: usize,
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
    memory: &StorageBudget,
    worth_pricing: impl FnOnce(f64) -> bool,
) -> Option<Unsharing> {
    let candidate = unshare(graph, mix);
    let (m, r) = mix_and_reactant_counts(&candidate);
    let dag = MixDag::new(&candidate);
    let lower = lower_bound(&dag);
    if !worth_pricing(total_cost(params, m, r, lower)) {
        return None;
    }
    let storage = bounds_for(&dag, lower, memory).measure();
    let cost = total_cost(params, m, r, storage);
    Some(Unsharing {
        mix,
        cost,
        storage,
        graph: candidate,
    })
}

fn best_unsharing(
    graph: &DiGraph<Node, String>,
    params: &CostConfig,
    shared: &[NodeIndex],
    current: f64,
    budget: &WorkerBudget,
    memory: &StorageBudget,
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
            if let Some(candidate) = evaluate_unsharing(graph, mix, params, memory, |lower| {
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
            let Some(candidate) = evaluate_unsharing(graph, mix, params, memory, |lower| {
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
    memory: &StorageBudget,
) -> Option<usize> {
    if params.storage_unit_cost <= 0.0 {
        return None; // Storage is free: un-sharing only adds mixes and reactants.
    }
    let (mixes, reactants) = mix_and_reactant_counts(graph);
    let mut storage = storage_bounds_with_budget(graph, memory).measure();
    let mut current = total_cost(params, mixes, reactants, storage);
    loop {
        if storage == 0 && params.mixing_unit_cost >= 0.0 && params.reactant_cost >= 0.0 {
            return Some(storage);
        }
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

        match best_unsharing(graph, params, &shared, current, budget, memory) {
            Some(best) => {
                current = best.cost;
                storage = best.storage;
                *graph = best.graph;
            }
            None => return Some(storage),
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
            storage: 0,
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
                let optimum = minimum_by_orders(&dag, &mut Vec::new());
                assert_eq!(exact_minimum(&dag), Some(optimum));
                assert!(consumer_first_peak(&dag).unwrap() >= optimum);
            }
        }
    }

    #[test]
    fn two_droplets_to_the_same_next_mix_need_no_storage() {
        let mut graph = DiGraph::new();
        let producer = graph.add_node(Node { id: 0, label: "mix".into() });
        let consumer = graph.add_node(Node { id: 1, label: "mix".into() });
        graph.add_edge(producer, consumer, "()".into());
        graph.add_edge(producer, consumer, "()".into());
        let bounds = storage_bounds(&graph);
        assert_eq!(bounds, StorageBounds { lower: 0, upper: 0, exact: Some(0) });
    }

    #[test]
    fn component_product_preserves_the_original_cutoff() {
        let make = |leaves: &[usize]| {
            let mut graph = DiGraph::new();
            for &count in leaves {
                let root = graph.add_node(Node { id: 0, label: "mix".into() });
                for _ in 0..count {
                    let leaf = graph.add_node(Node { id: 0, label: "mix".into() });
                    graph.add_edge(leaf, root, "()".into());
                }
            }
            MixDag::new(&graph)
        };
        // Each star has 2^leaves + 1 reachable states. During the final leaf
        // operation all earlier leaf outputs need storage.
        assert_eq!(exact_minimum(&make(&[11])), Some(10));
        assert_eq!(exact_minimum(&make(&[11, 4])), Some(10));
        assert_eq!(exact_minimum(&make(&[11, 7])), None);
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
