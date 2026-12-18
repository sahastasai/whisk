use egg::{Id, Language, RecExpr};
use rustc_hash::{FxHashMap, FxHashSet};
use std::{
    collections::{HashSet, VecDeque},
    hash::{BuildHasher, RandomState},
    sync::{Arc, atomic::{AtomicUsize, Ordering}},
};

use crate::{ArithmeticAnalysis, MixLang};
use fluido_types::{cost::CostConfig, fluid::Concentration, parallelism::batch_worker_limit};

type EGraph = egg::EGraph<MixLang, ArithmeticAnalysis>;

/// The best known way to build one e-class: the e-node chosen for every e-class reachable from
/// it, and the exact cost of building that sub-DAG.
#[derive(Clone)]
struct Solution {
    /// e-class → index into `egraph[class].nodes` of the e-node chosen for it. Holds exactly the
    /// e-classes reachable from this solution's root, so it is closed and acyclic.
    choices: FxHashMap<Id, usize>,
    /// Sum over the sub-DAG of each chosen e-node's base cost times its physical instances.
    total: f64,
    /// Physical mix operations in the sub-DAG. Breaks ties between equal-cost solutions: when
    /// mixing is free, a leaner sub-DAG leaves spare droplets that a parent can share for free.
    mixes: u64,
}

/// A fixed partial design the search builds on top of: the sub-DAG already chosen for some
/// roots (in multi-target extraction, every target except the one being re-extracted). Its
/// e-classes are pinned to their chosen e-node, and every candidate is priced by what it adds to
/// the base: the exact cost of building the base's roots plus the candidate, minus the base's own
/// cost. A droplet the base makes anyway (the spare output of a mix run once for one use) is
/// therefore free to the candidate, which is what lets targets share intermediates.
#[derive(Default)]
struct Base {
    /// e-class → chosen e-node, closed under children like `Solution::choices`.
    choices: FxHashMap<Id, usize>,
    roots: Vec<(Id, u64)>,
    total: f64,
    mixes: u64,
}

/// A joint design for several targets: one e-node per e-class of the shared sub-DAG.
pub struct MultiDesign {
    /// One expression per target, built from the shared choices, so a subexpression used by
    /// several targets is structurally identical in each of them.
    pub exprs: Vec<Arc<RecExpr<MixLang>>>,
    pub solo_exprs: Vec<Arc<RecExpr<MixLang>>>,
    /// Exact cost of building every target once from the shared sub-DAG.
    pub total: f64,
    /// Physical mix operations in the shared sub-DAG.
    pub mixes: u64,
}

struct Rotation {
    start: usize,
    choices: FxHashMap<Id, usize>,
    total: f64,
    mixes: u64,
}

/// A periodic sequence of target requests has only this many different rotations.
/// Count every request in each trial, including identical roots.
fn distinct_rotation_count(roots: &[Id]) -> usize {
    let n = roots.len();
    (1..n)
        .find(|&period| n % period == 0 && roots[period..] == roots[..n - period])
        .unwrap_or(n)
}

/// Pricing visits roots from last to first. Retaining the last occurrence and exact
/// multiplicity of each root preserves both the traversal and floating-point sum order.
fn push_root(roots: &mut Vec<(Id, u64)>, root: Id, uses: u64) {
    let previous = roots.iter().position(|&(id, _)| id == root)
        .map_or(0, |position| roots.remove(position).1);
    roots.push((root, previous + uses));
}

struct PinnedSearch {
    root: Id,
    base: Base,
    solution: Solution,
}

impl Rotation {
    fn is_better_than(&self, other: &Self) -> bool {
        // The sequential scan ignored unordered challengers. If the first trial
        // itself was unordered it stayed selected and the caller rejected it.
        match (self.total.is_nan(), other.total.is_nan()) {
            (true, true) => self.start < other.start,
            (true, false) => self.start == 0,
            (false, true) => other.start != 0,
            (false, false) => {
                self.total < other.total
                    || (self.total == other.total
                        && (self.mixes, self.start) < (other.mixes, other.start))
            }
        }
    }
}

/// Fixpoint state shared across `GreedyDAGExtractor::improve` calls.
struct Search {
    /// e-class → best solution found so far.
    best: Solutions,
    /// e-class → how many times its best solution has changed (absent = no solution yet).
    version: Vec<u32>,
    /// (e-class, e-node index) → its children's versions when it was last priced. Every e-node in
    /// `MixLang` has at most two children.
    priced: PriceMemo,
    scratch: PricingScratch,
    candidate: FxHashMap<Id, usize>,
}

struct Solutions(Vec<Option<Solution>>);

impl Solutions {
    fn get(&self, id: &Id) -> Option<&Solution> {
        self.0[usize::from(*id)].as_ref()
    }

    fn remove(&mut self, id: &Id) -> Option<Solution> {
        self.0[usize::from(*id)].take()
    }
}

enum PriceMemo {
    Disabled,
    Dense(Vec<u64>),
    Sampled(SampledMemo),
}

impl PriceMemo {
    fn new(graph: &PricingGraph) -> Self {
        if crate::env_usize("FLUIDO_PRICE_CACHE") == Some(0) {
            Self::Disabled
        } else if graph.node_count <= fluido_types::resource::DENSE_NODES {
            Self::Dense(vec![0; graph.node_count])
        } else if fluido_types::resource::MEMO_SLOTS == 0 {
            Self::Disabled
        } else {
            Self::Sampled(SampledMemo::default())
        }
    }

    fn unchanged(&mut self, graph: &PricingGraph, tag: PriceTag) -> bool {
        match self {
            Self::Disabled => false,
            Self::Dense(versions) => {
                let slot = &mut versions[graph.offsets[usize::from(tag.class)] + tag.index];
                let [left, right] = tag.versions;
                let key = (u64::from(left) << 32 | u64::from(right)).wrapping_add(1);
                // Zero also covers the sole tag that cannot be represented.
                std::mem::replace(slot, key) == key && key != 0
            }
            Self::Sampled(memo) => memo.unchanged(tag),
        }
    }
}

/// Exact tags on hits, with sampled replacement to limit eviction by full-class scans.
/// On a miss the e-graph and current child solutions are the backing source.
struct SampledMemo {
    slots: Vec<Option<PriceTag>>,
    hash: RandomState,
    sample: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PriceTag {
    class: Id,
    index: usize,
    versions: [u32; 2],
}

impl Default for SampledMemo {
    fn default() -> Self {
        Self {
            slots: vec![None; fluido_types::resource::MEMO_SLOTS],
            hash: RandomState::new(),
            sample: 1,
        }
    }
}

impl SampledMemo {
    fn unchanged(&mut self, tag: PriceTag) -> bool {
        let bucket = self.hash.hash_one((tag.class, tag.index)) as usize & (self.slots.len() - 1);
        let slot = &mut self.slots[bucket];
        if *slot == Some(tag) {
            return true;
        }
        self.sample = self
            .sample
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1);
        if slot.is_none()
            || slot.is_some_and(|old| (old.class, old.index) == (tag.class, tag.index))
            || self.sample >> 62 == 0
        {
            *slot = Some(tag);
        }
        false
    }
}

#[derive(Default)]
struct PricingScratch {
    order: Vec<(Id, usize)>,
    stack: Vec<(Id, Option<usize>)>,
    visits: Vec<Visit>,
    epoch: u32,
}

#[derive(Clone, Default)]
struct Visit {
    epoch: u32,
    uses: u64,
}

/// The graph used by every pricing pass. Keep egg's node indices for reconstruction,
/// and resolve canonical children and costs once before the first fixpoint.
struct PricingGraph {
    classes: Vec<Id>,
    nodes: Vec<Vec<PricingNode>>,
    offsets: Vec<usize>,
    node_count: usize,
    parents: FxHashMap<Id, Vec<Id>>,
    costs: [f64; 5],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PricingKind {
    Free,
    Mix,
    Reactant,
    Arithmetic,
    Unavailable,
}

struct PricingNode {
    children: Option<[Id; 2]>,
    kind: PricingKind,
}

impl PricingNode {
    fn children(&self) -> &[Id] {
        self.children.as_ref().map_or(&[], |pair| pair.as_slice())
    }
}

/// DAG-aware extractor implementing the paper's sharing rule, priced the way the mixer is built.
///
/// Mixing and splitting happen in one physical step, so one mix instance yields two droplets: a
/// mix e-class used N times needs ceil(N/2) instances (`fluido_ir::graph::Graph::add_expr` pairs
/// uses the same way: 1 use = 1 op, 2 uses = 1 op, 3 uses = 2 ops, ...), and every instance draws
/// its own inputs once. A fluid dispense is never shared: each use of a leaf is its own droplet
/// (regularization splits them). Each candidate is priced by pushing these instance counts down its
/// concrete sub-DAG, so the cost reported for the extracted expression is exactly what the mixer
/// graph will contain.
///
/// The search is a bottom-up fixpoint over every e-node: an e-class is re-examined whenever one of
/// its children finds a better solution, until nothing improves. It is not a memoized DFS: almost
/// every class in this e-graph can reach itself (`mix(x, x) = x`, and mix pairs whose inputs average
/// back to an ancestor), so a DFS that cuts cycles and caches its first answer freezes choices that
/// depended on which classes happened to be on the stack at the time.
pub struct GreedyDAGExtractor {
    input_space: HashSet<Concentration>,
    cost: CostConfig,
}

impl GreedyDAGExtractor {
    pub fn new(input_space: HashSet<Concentration>, cost: CostConfig) -> Self {
        Self { input_space, cost }
    }

    pub fn find_best(&self, egraph: &EGraph, root: Id) -> Option<(RecExpr<MixLang>, f64)> {
        let root = egraph.find(root);
        let graph = self.pricing_graph(egraph);
        let best = self.search(&graph, &Base::default());
        let solution = best.get(&root)?;
        let mut expr = RecExpr::default();
        build_expression(
            egraph,
            root,
            &solution.choices,
            &mut expr,
            &mut FxHashMap::default(),
        );
        Some((expr, solution.total))
    }

    /// Extracts one sub-DAG that builds every root, priced jointly: an intermediate used by
    /// several targets is paid for by its physical instances across all of them, exactly as for
    /// uses within one target. Duplicate roots (the same concentration asked for twice) are
    /// built once per request.
    ///
    /// The joint optimum is not searched exhaustively. Starting from each rotation of the target
    /// order, targets are extracted one at a time on top of the ones before them (each one exact
    /// given the rest), then each target is re-extracted on top of all the others until a full
    /// round improves nothing. The best design over all starting orders is returned. Every design
    /// it returns is priced exactly, and it is never worse than extracting each target alone and
    /// merging the results: the first target of every start is extracted alone, and each later
    /// one is free to ignore what came before it.
    pub fn find_best_multi(&self, egraph: &EGraph, roots: &[Id]) -> Option<MultiDesign> {
        let roots: Vec<Id> = roots.iter().map(|&root| egraph.find(root)).collect();
        if roots.is_empty() {
            return None;
        }
        let graph = self.pricing_graph(egraph);

        let standalone = self.search(&graph, &Base::default());
        let mut solo_cache = FxHashMap::default();
        let solo_exprs = roots
            .iter()
            .map(|&root| {
                let choices = &standalone.get(&root)?.choices;
                Some(Arc::clone(solo_cache.entry(root).or_insert_with(|| {
                    let mut expr = RecExpr::default();
                    build_expression(egraph, root, choices, &mut expr, &mut FxHashMap::default());
                    Arc::new(expr)
                })))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut root_indices = FxHashMap::default();
        let mut unique = Vec::new();
        let mut counts = Vec::new();
        let groups: Vec<_> = roots.iter().map(|&root| {
            let group = *root_indices.entry(root).or_insert_with(|| {
                let i = unique.len();
                unique.push(root);
                counts.push(0);
                i
            });
            counts[group] += 1;
            group
        }).collect();
        let repeated_unit_cost = self.cost.mixing_unit_cost == 1.0
            && self.cost.reactant_cost == 0.0 && unique.len() < roots.len()
            && (roots.len() as u128 + graph.classes.len() as u128)
                * (graph.classes.len() as u128) < (1u128 << 53);
        let rotations = distinct_rotation_count(&roots);
        let workers = batch_worker_limit(rotations).min(rotations);
        let next = AtomicUsize::new(0);
        let best_rotation = || -> Result<Option<Rotation>, ()> {
            let mut best: Option<Rotation> = None;
            let mut recent = VecDeque::new();
            loop {
                let start = next.fetch_add(1, Ordering::Relaxed);
                if start >= rotations {
                    break;
                }
                let candidate = if repeated_unit_cost {
                    self.counted_rotation(&graph, &groups, &unique, &counts, &standalone, start, &mut recent)
                } else {
                    self.rotation(&graph, &roots, &standalone, start, &mut recent)
                }.ok_or(())?;
                if best
                    .as_ref()
                    .map_or(true, |best| candidate.is_better_than(best))
                {
                    best = Some(candidate);
                }
            }
            Ok(best)
        };
        let best = if workers == 1 {
            best_rotation().ok()??
        } else {
            std::thread::scope(|scope| {
                let handles: Vec<_> = (1..workers).map(|_| scope.spawn(best_rotation)).collect();
                let own = best_rotation();
                let candidates = handles
                    .into_iter()
                    .map(|worker| worker.join().expect("extraction worker panicked"))
                    .chain(std::iter::once(own))
                    .collect::<Result<Vec<_>, ()>>()
                    .ok()?;
                candidates.into_iter().flatten().reduce(|best, candidate| {
                    if candidate.is_better_than(&best) {
                        candidate
                    } else {
                        best
                    }
                })
            })?
        };
        let Rotation {
            choices: per_target,
            total,
            mixes,
            ..
        } = best;
        let mut joint_cache = FxHashMap::default();
        let exprs = roots
            .iter()
            .map(|&root| Arc::clone(joint_cache.entry(root).or_insert_with(|| {
                let mut expr = RecExpr::default();
                build_expression(egraph, root, &per_target, &mut expr, &mut FxHashMap::default());
                Arc::new(expr)
            })))
            .collect();
        Some(MultiDesign {
            exprs,
            solo_exprs,
            total,
            mixes,
        })
    }

    fn rotation(
        &self,
        graph: &PricingGraph,
        roots: &[Id],
        standalone: &Solutions,
        start: usize,
        recent: &mut VecDeque<PinnedSearch>,
    ) -> Option<Rotation> {
        let order: Vec<usize> = (0..roots.len())
            .map(|k| (start + k) % roots.len())
            .collect();
        // per_target[i]: the closed choice map that builds roots[i]. All of them agree on
        // shared e-classes, because each is extracted with the others pinned.
        let mut per_target: Vec<Option<FxHashMap<Id, usize>>> = vec![None; roots.len()];
        per_target[start] = Some(standalone.get(&roots[start])?.choices.clone());
        for &i in &order[1..] {
            let base = self.base_from(graph, roots, per_target.iter().map(Option::as_ref), i);
            let found = self.search_pinned(graph, roots[i], base, recent)?;
            per_target[i] = Some(found.choices);
        }
        let mut per_target: Vec<FxHashMap<Id, usize>> =
            per_target.into_iter().map(Option::unwrap).collect();
        let (mut total, mut mixes) = self.price_joint(graph, roots, &per_target);

        // Re-extract each target on top of the others until nothing improves. Each accepted
        // change strictly improves (total, mixes), so this terminates.
        let mut improved = true;
        while improved {
            improved = false;
            for &i in &order {
                let base = self.base_from(graph, roots, per_target.iter().map(Some), i);
                let base_score = (base.total, base.mixes);
                let Some(found) = self.search_pinned(graph, roots[i], base, recent) else {
                    continue;
                };
                let (new_total, new_mixes) =
                    (base_score.0 + found.total, base_score.1 + found.mixes);
                if new_total < total || (new_total == total && new_mixes < mixes) {
                    per_target[i] = found.choices;
                    (total, mixes) = (new_total, new_mixes);
                    improved = true;
                }
            }
        }

        Some(Rotation {
            start,
            choices: per_target.into_iter().flatten().collect(),
            total,
            mixes,
        })
    }

    /// For exact unit costs, a second copy of an active root cannot change its pinned
    /// closure. Process every physical occurrence but keep one plan per active root.
    /// In refinement, a repeated root remains pinned even when one use is removed.
    fn counted_rotation(
        &self,
        graph: &PricingGraph,
        groups: &[usize],
        roots: &[Id],
        counts: &[u64],
        standalone: &Solutions,
        start: usize,
        recent: &mut VecDeque<PinnedSearch>,
    ) -> Option<Rotation> {
        let first = groups[start];
        let mut plans = vec![None; roots.len()];
        plans[first] = Some(standalone.get(&roots[first])?.choices.clone());
        let mut active = vec![(0u64, 0usize); roots.len()];
        active[first] = (1, start);
        let base = |plans: &[Option<FxHashMap<Id, usize>>], active: &[(u64, usize)], skip: usize| {
            let mut base = Base::default();
            let mut order: Vec<_> = (0..roots.len()).filter(|&i| active[i].0 != 0 && i != skip).collect();
            order.sort_unstable_by_key(|&i| active[i].1);
            for i in order {
                base.roots.push((roots[i], active[i].0));
                base.choices.extend(plans[i].as_ref().unwrap().iter().map(|(&c, &n)| (c, n)));
            }
            (base.total, base.mixes) = self.price(graph, &base.roots, &base.choices, &FxHashMap::default());
            base
        };
        for k in 1..groups.len() {
            let position = (start + k) % groups.len();
            let group = groups[position];
            if plans[group].is_none() {
                plans[group] = Some(self.search_pinned(graph, roots[group],
                    base(&plans, &active, group), recent)?.choices);
            }
            active[group].0 += 1;
            active[group].1 = active[group].1.max(position);
        }
        let initial = base(&plans, &active, roots.len());
        let (mut total, mut mixes) = (initial.total, initial.mixes);
        loop {
            let mut improved = false;
            for k in 0..groups.len() {
                let group = groups[(start + k) % groups.len()];
                if counts[group] != 1 {
                    continue;
                }
                let pinned = base(&plans, &active, group);
                let score = (pinned.total, pinned.mixes);
                let Some(found) = self.search_pinned(graph, roots[group], pinned, recent) else {
                    continue;
                };
                let next = (score.0 + found.total, score.1 + found.mixes);
                if next < (total, mixes) {
                    plans[group] = Some(found.choices);
                    (total, mixes) = next;
                    improved = true;
                }
            }
            if !improved {
                break;
            }
        }
        Some(Rotation { start, total, mixes, choices: plans.into_iter().flatten().flatten().collect() })
    }

    fn search_pinned(
        &self,
        graph: &PricingGraph,
        root: Id,
        base: Base,
        recent: &mut VecDeque<PinnedSearch>,
    ) -> Option<Solution> {
        if base.choices.contains_key(&root) {
            // A pinned root's entire selected sub-DAG is fixed. Price one more physical
            // request and return its closure. Re-solving unrelated classes cannot change it.
            let mut roots = base.roots.clone();
            push_root(&mut roots, root, 1);
            let mut scratch = PricingScratch::default();
            let empty = FxHashMap::default();
            let (total, mixes) =
                self.price_with_scratch(graph, &roots, &base.choices, &empty, &mut scratch);
            scratch.visit(graph, &[(root, 1)], &base.choices, &empty);
            let choices = scratch.order.into_iter().collect();
            return Some(Solution {
                choices,
                total: total - base.total,
                mixes: mixes - base.mixes,
            });
        }
        // Keep root occurrences and their order, since both can affect physical demand
        // and the order of floating-point sums. Match the entire choice map.
        if let Some(hit) = recent.iter().find(|entry| {
            entry.root == root
                && entry.base.roots == base.roots
                && entry.base.choices == base.choices
        }) {
            return Some(hit.solution.clone());
        }
        let solution = self.search(graph, &base).remove(&root)?;
        if fluido_types::resource::PINNED_ENTRIES != 0
            && base.roots.len() + base.choices.len() + solution.choices.len()
                <= fluido_types::resource::PINNED_MAX_TERMS
        {
            if recent.len() == fluido_types::resource::PINNED_ENTRIES {
                recent.pop_front();
            }
            recent.push_back(PinnedSearch {
                root,
                base,
                solution: solution.clone(),
            });
        }
        Some(solution)
    }

    /// The base for re-extracting `roots[skip]`: every other target that has a design so far.
    fn base_from<'a>(
        &self,
        graph: &PricingGraph,
        roots: &[Id],
        per_target: impl Iterator<Item = Option<&'a FxHashMap<Id, usize>>>,
        skip: usize,
    ) -> Base {
        let mut base = Base::default();
        for (i, choices) in per_target.enumerate() {
            if let (true, Some(choices)) = (i != skip, choices) {
                push_root(&mut base.roots, roots[i], 1);
                for (&class, &node) in choices {
                    base.choices.insert(class, node);
                }
            }
        }
        let empty = FxHashMap::default();
        let (total, mixes) = self.price(graph, &base.roots, &base.choices, &empty);
        base.total = total;
        base.mixes = mixes;
        base
    }

    fn price_joint(
        &self,
        graph: &PricingGraph,
        roots: &[Id],
        per_target: &[FxHashMap<Id, usize>],
    ) -> (f64, u64) {
        let mut choices = FxHashMap::default();
        for target in per_target {
            choices.extend(target.iter().map(|(&class, &node)| (class, node)));
        }
        let mut demand = Vec::new();
        for &root in roots {
            push_root(&mut demand, root, 1);
        }
        let (total, mixes) = self.price(graph, &demand, &choices, &FxHashMap::default());
        (total, mixes)
    }

    /// Bottom-up fixpoint: the best solution, on top of `base`, for every e-class. Every update
    /// strictly improves a class's (total, mixes) and there are finitely many acyclic choice
    /// sets, so this terminates.
    fn search(&self, graph: &PricingGraph, base: &Base) -> Solutions {
        let mut search = Search {
            best: Solutions(vec![None; graph.nodes.len()]),
            version: vec![0; graph.nodes.len()],
            priced: PriceMemo::new(graph),
            scratch: PricingScratch::default(),
            candidate: FxHashMap::default(),
        };
        let mut queue: VecDeque<Id> = graph.classes.iter().copied().collect();
        let mut queued: FxHashSet<Id> = queue.iter().copied().collect();
        while let Some(class) = queue.pop_front() {
            queued.remove(&class);
            if self.improve(graph, class, base, &mut search) {
                for &parent in graph.parents.get(&class).into_iter().flatten() {
                    if queued.insert(parent) {
                        queue.push_back(parent);
                    }
                }
            }
        }
        search.best
    }

    /// Prices every e-node of `class` against its children's current best solutions and keeps the
    /// best one. Returns whether `class`'s best solution changed.
    fn improve(&self, graph: &PricingGraph, class: Id, base: &Base, search: &mut Search) -> bool {
        let Search {
            best,
            version,
            priced,
            scratch,
            candidate: choices,
        } = search;
        let pinned = base.choices.get(&class).copied();
        let mut changed = false;
        let mut roots = base.roots.clone();
        if pinned.is_some() {
            push_root(&mut roots, class, 1);
        } else {
            roots.push((class, 1));
        }
        for (index, node) in graph.nodes[usize::from(class)].iter().enumerate() {
            // A class the base already builds keeps the base's e-node: the design is one DAG.
            if pinned.map_or(false, |pinned| pinned != index) {
                continue;
            }
            let node_cost = graph.costs[node.kind as usize];
            // Costs are non-negative, so a node whose own cost already exceeds the best can't win.
            // On top of a base this still holds for an unpinned class: the base never uses it, so
            // it runs at least once, and the extra uses it puts on base classes never lower their
            // cost.
            if !node_cost.is_finite() || best.get(&class).map_or(false, |cur| node_cost > cur.total)
            {
                continue;
            }
            if let (None, true, Some([left, _]), Some(current)) =
                (pinned, node.kind == PricingKind::Mix, node.children, best.get(&class))
            {
                if self.cost.mixing_unit_cost == 1.0
                    && self.cost.reactant_cost == 0.0
                    && best.get(&left).is_some_and(|first| {
                        // The merge keeps every choice in the first child's plan. The parent
                        // adds at least one mix and at least one use of that child. With unit
                        // costs, compare exact integer scores before building the candidate.
                        let lower = first.total + 1.0;
                        lower > current.total
                            || (lower == current.total && first.mixes + 1 >= current.mixes)
                    })
                {
                    continue;
                }
            }
            // A node's price depends only on its children's solutions. If none changed since it
            // was last priced, it would come out the same, and the best only ever improves.
            let mut child_versions = [0; 2];
            for (slot, &child) in node.children().iter().enumerate() {
                child_versions[slot] = version[usize::from(child)];
            }
            // A missing child cannot produce a candidate. Skip it before touching the memo.
            if child_versions[..node.children().len()].contains(&0)
                || priced.unchanged(
                    graph,
                    PriceTag {
                        class,
                        index,
                        versions: child_versions,
                    },
                )
            {
                continue;
            }

            // Combine the children's solutions. A child whose solution contains `class` would close
            // a cycle. If two children chose differently for the same e-class, the first child's
            // choice is kept for both: they realize the same value, and one shared choice is what
            // lets their uses share physical instances.
            choices.clear();
            let mut valid = true;
            for &child in node.children() {
                match best.get(&child) {
                    Some(solution) if !solution.choices.contains_key(&class) => {
                        for (&c, &n) in &solution.choices {
                            choices.entry(c).or_insert(n);
                        }
                    }
                    _ => {
                        valid = false;
                        break;
                    }
                }
            }
            if !valid {
                continue;
            }
            choices.insert(class, index);

            // Price the base's roots plus this class over the base and the candidate together
            // (they agree on every class they share: the base's classes are pinned), and charge
            // the candidate only what it adds.
            let (total, mixes) =
                self.price_with_scratch(graph, &roots, &base.choices, choices, scratch);
            let total = total - base.total;
            let mixes = mixes - base.mixes;
            if !best.get(&class).map_or(true, |cur| {
                total < cur.total || (total == cur.total && mixes < cur.mixes)
            }) {
                continue;
            }
            // Two children may have chosen differently for one class; the first child's choice was
            // kept, which can leave the other's descendants unreachable. Keep only the closure.
            if !base.roots.is_empty() {
                scratch.visit(graph, &[(class, 1)], &base.choices, choices);
            }
            choices.retain(|&class, _| scratch.seen(class));
            let candidate = Solution {
                choices: std::mem::take(choices),
                total,
                mixes,
            };
            best.0[usize::from(class)] = Some(candidate);
            changed = true;
        }
        if changed {
            version[usize::from(class)] += 1;
        }
        changed
    }

    /// Exact cost and physical mix count of building each of `roots` once (a root listed twice
    /// is built twice) from the sub-DAG that `pinned` and `extra` select (`pinned` wins where
    /// both choose), and the e-classes that sub-DAG contains.
    fn price(
        &self,
        graph: &PricingGraph,
        roots: &[(Id, u64)],
        pinned: &FxHashMap<Id, usize>,
        extra: &FxHashMap<Id, usize>,
    ) -> (f64, u64) {
        self.price_with_scratch(graph, roots, pinned, extra, &mut PricingScratch::default())
    }

    fn price_with_scratch(
        &self,
        graph: &PricingGraph,
        roots: &[(Id, u64)],
        pinned: &FxHashMap<Id, usize>,
        extra: &FxHashMap<Id, usize>,
        scratch: &mut PricingScratch,
    ) -> (f64, u64) {
        scratch.visit(graph, roots, pinned, extra);
        let PricingScratch { order, visits, .. } = scratch;

        // Parents before children: a class's uses are final once all its parents are counted.
        for &(root, uses) in roots {
            visits[usize::from(root)].uses += uses;
        }
        let mut total = 0.0;
        let mut mixes = 0;
        for &(class, index) in order.iter().rev() {
            let node = &graph.nodes[usize::from(class)][index];
            let used = visits[usize::from(class)].uses;
            let instances = if node.kind == PricingKind::Mix {
                let instances = used.div_ceil(2);
                mixes += instances;
                instances
            } else {
                used
            };
            total += graph.costs[node.kind as usize] * instances as f64;
            // Each physical instance draws its inputs once.
            for &child in node.children() {
                visits[usize::from(child)].uses += instances;
            }
        }

        (total, mixes)
    }

    fn pricing_graph(&self, egraph: &EGraph) -> PricingGraph {
        let classes: Vec<_> = egraph.classes().map(|class| class.id).collect();
        let len = classes
            .iter()
            .map(|&id| usize::from(id) + 1)
            .max()
            .unwrap_or(0);
        let mut nodes = Vec::with_capacity(len);
        nodes.resize_with(len, Vec::new);
        let mut parents: FxHashMap<Id, Vec<Id>> = FxHashMap::default();
        let mut seen = FxHashSet::default();
        for &class in &classes {
            seen.clear();
            nodes[usize::from(class)] = egraph[class]
                .nodes
                .iter()
                .map(|node| {
                    let children = match node.children() {
                        [] => None,
                        &[left, right] => Some([egraph.find(left), egraph.find(right)]),
                        _ => unreachable!("MixLang arity"),
                    };
                    for child in children.into_iter().flatten() {
                        if seen.insert(child) {
                            parents.entry(child).or_default().push(class);
                        }
                    }
                    PricingNode {
                        children,
                        kind: self.pricing_kind(egraph, node),
                    }
                })
                .collect();
        }
        let mut node_count = 0;
        let offsets = nodes
            .iter()
            .map(|nodes| {
                let offset = node_count;
                node_count += nodes.len();
                offset
            })
            .collect();
        PricingGraph {
            classes,
            nodes,
            offsets,
            node_count,
            parents,
            costs: [0.0, self.cost.mixing_unit_cost, self.cost.reactant_cost,
                100.0, f64::INFINITY],
        }
    }

    fn pricing_kind(&self, egraph: &EGraph, enode: &MixLang) -> PricingKind {
        match enode {
            MixLang::LimitedFloat(_) => PricingKind::Free,
            MixLang::Add(_) | MixLang::Sub(_) | MixLang::Div(_) | MixLang::Mult(_) => PricingKind::Arithmetic,
            MixLang::Mix(_) => PricingKind::Mix,
            MixLang::Fluid(fl) => {
                let conc_id = egraph.find(fl[0]);
                let vol_id = egraph.find(fl[1]);
                match (
                    egraph[conc_id].data.clone().expect_limited_float(),
                    egraph[vol_id].data.clone().expect_limited_float(),
                ) {
                    (Some(conc), Some(_vol)) => {
                        if !self.input_space.contains(&conc) {
                            PricingKind::Unavailable
                        } else if conc == Concentration::from(1.0) {
                            // reactant_cost prices the pure reactant (100%) specifically — the
                            // precious stock solution — not every dispense. A diluent/buffer
                            // (0% or any other concentration on hand) is free.
                            PricingKind::Reactant
                        } else {
                            PricingKind::Free
                        }
                    }
                    _ => PricingKind::Unavailable,
                }
            }
        }
    }
}

impl PricingScratch {
    fn seen(&self, class: Id) -> bool {
        self.visits
            .get(usize::from(class))
            .is_some_and(|visit| visit.epoch == self.epoch)
    }

    fn visit(
        &mut self,
        graph: &PricingGraph,
        roots: &[(Id, u64)],
        pinned: &FxHashMap<Id, usize>,
        extra: &FxHashMap<Id, usize>,
    ) {
        self.order.clear();
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.visits.fill(Visit::default());
            self.epoch = 1;
        }
        self.stack.extend(roots.iter().map(|&(root, _)| (root, None)));
        while let Some((class, expanded)) = self.stack.pop() {
            if let Some(index) = expanded {
                self.order.push((class, index));
                continue;
            }
            if self.seen(class) {
                continue;
            }
            let id = usize::from(class);
            if id >= self.visits.len() {
                self.visits
                    .resize((id + 1).next_power_of_two(), Visit::default());
            }
            self.visits[id] = Visit {
                epoch: self.epoch,
                uses: 0,
            };
            let index = pinned
                .get(&class)
                .or_else(|| extra.get(&class))
                .copied()
                .unwrap();
            self.stack.push((class, Some(index)));
            for &child in graph.nodes[usize::from(class)][index].children() {
                if !self.seen(child) {
                    self.stack.push((child, None));
                }
            }
        }
    }
}

/// Writes the sub-DAG selected by `choices` into `expr`, one node per e-class, so a value used in
/// several places stays a single shared subexpression.
fn build_expression(
    egraph: &EGraph,
    class: Id,
    choices: &FxHashMap<Id, usize>,
    expr: &mut RecExpr<MixLang>,
    memo: &mut FxHashMap<Id, Id>,
) -> Id {
    let class = egraph.find(class);
    if let Some(&position) = memo.get(&class) {
        return position;
    }
    let node = egraph[class].nodes[choices[&class]]
        .clone()
        .map_children(|child| build_expression(egraph, child, choices, expr, memo));
    let position = expr.add(node);
    memo.insert(class, position);
    position
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periodic_requests_keep_every_distinct_cyclic_order() {
        for roots in [
            vec![],
            vec![0],
            vec![0, 0, 0],
            vec![0, 1, 0, 1, 0, 1],
            vec![0, 0, 1, 0, 0, 1],
            vec![0, 1, 0, 0, 1],
        ] {
            let roots: Vec<_> = roots.into_iter().map(Id::from).collect();
            let rotation = |start| [&roots[start..], &roots[..start]].concat();
            let all: FxHashSet<_> = (0..roots.len()).map(rotation).collect();
            let kept: FxHashSet<_> = (0..distinct_rotation_count(&roots)).map(rotation).collect();
            assert_eq!(kept, all);
            assert_eq!(kept.len(), distinct_rotation_count(&roots));
        }
    }

    #[test]
    fn counted_and_occurrence_rotations_choose_the_same_plans() {
        let (egraph, half, quarter, three_quarters) = halves_and_quarters();
        let extractor = GreedyDAGExtractor::new(
            [0.0, 1.0].map(Concentration::from).into_iter().collect(),
            CostConfig::default(),
        );
        let roots = [half, quarter, three_quarters].map(|r| egraph.find(r));
        let graph = extractor.pricing_graph(&egraph);
        let standalone = extractor.search(&graph, &Base::default());
        let groups = [0, 1, 0, 2, 2, 0];
        let occurrences: Vec<_> = groups.iter().map(|&index| roots[index]).collect();
        for start in 0..groups.len() {
            let original = extractor.rotation(&graph, &occurrences, &standalone, start,
                &mut VecDeque::new()).unwrap();
            let counted = extractor.counted_rotation(&graph, &groups, &roots, &[3, 1, 2],
                &standalone, start, &mut VecDeque::new()).unwrap();
            assert_eq!((counted.total, counted.mixes), (original.total, original.mixes));
            assert_eq!(counted.choices, original.choices);
        }
    }

    #[test]
    fn grid_extracts_every_tick_from_stock_and_buffer() {
        use fluido_types::fluid::LimitedFloat;

        let targets: Vec<_> = (0..=(1.0 / Concentration::EPSILON) as i64)
            .map(|wrapped| LimitedFloat { wrapped })
            .collect();
        let (graph, roots) = crate::grid::build(&targets);
        let max = targets.last().unwrap().wrapped;
        let extractor = GreedyDAGExtractor::new(
            [0.0, 1.0].map(Concentration::from).into_iter().collect(),
            CostConfig::default(),
        );
        let pricing = extractor.pricing_graph(&graph);
        let solutions = extractor.search(&pricing, &Base::default());
        for (target, root) in targets.iter().zip(roots) {
            let solution = solutions.get(&root).unwrap();
            let optimal_mixes = max.trailing_zeros().saturating_sub(target.wrapped.trailing_zeros());
            assert_eq!(solution.mixes, u64::from(optimal_mixes), "tick {}", target.wrapped);
            let mut expr = RecExpr::default();
            build_expression(
                &graph,
                root,
                &solutions.get(&root).unwrap().choices,
                &mut expr,
                &mut FxHashMap::default(),
            );
            let mut ticks = Vec::new();
            for node in expr.as_ref() {
                let tick = match node {
                    MixLang::LimitedFloat(value) => value.wrapped,
                    MixLang::Fluid([concentration, volume]) => {
                        assert_eq!(ticks[usize::from(*volume)], max);
                        let tick = ticks[usize::from(*concentration)];
                        assert!(tick == 0 || tick == max);
                        tick
                    }
                    MixLang::Mix([left, right]) => {
                        let sum = ticks[usize::from(*left)] + ticks[usize::from(*right)];
                        assert_eq!(sum % 2, 0);
                        sum / 2
                    }
                    other => panic!("unexpected node in extracted mixer: {other:?}"),
                };
                ticks.push(tick);
            }
            assert_eq!(ticks.last(), Some(&target.wrapped));
        }
    }

    /// Physical reactant dispenses in `expr`, using the same pairing as
    /// `fluido_ir::graph::Graph::add_expr` (a mix serves two uses; leaves serve one).
    fn reactant_dispenses(expr: &RecExpr<MixLang>) -> u64 {
        fn visit(expr: &RecExpr<MixLang>, id: Id, uses: &mut FxHashMap<Id, u64>) -> u64 {
            let count = uses.entry(id).or_insert(0);
            *count += 1;
            let starts_new_instance = *count % 2 == 1;
            match &expr[id] {
                MixLang::Mix(mix) if starts_new_instance => {
                    visit(expr, mix[0], uses) + visit(expr, mix[1], uses)
                }
                MixLang::Fluid(fluid) => match &expr[fluid[0]] {
                    MixLang::LimitedFloat(conc) if *conc == Concentration::from(1.0) => 1,
                    _ => 0,
                },
                _ => 0,
            }
        }
        visit(
            expr,
            Id::from(expr.as_ref().len() - 1),
            &mut FxHashMap::default(),
        )
    }

    /// 3/8 can be made as mix(1/2, 1/4) where 1/4 = mix(1/2, 0): one mix(0, 1) instance feeds both
    /// uses of 1/2, so it needs one reactant dispense. The bit-scanning tree mix(mix(1, 1/2), 0)
    /// needs two. Counting uses instead of physical instances prices both at two.
    #[test]
    fn shared_mix_is_priced_by_physical_instances() {
        let mut egraph = EGraph::default();
        let shared = egraph.add_expr(
            &"(mix (mix (fluid 0.0 1.0) (fluid 1.0 1.0)) (mix (mix (fluid 0.0 1.0) (fluid 1.0 1.0)) (fluid 0.0 1.0)))"
                .parse()
                .unwrap(),
        );
        let bit_scanning = egraph.add_expr(
            &"(mix (mix (fluid 1.0 1.0) (mix (fluid 1.0 1.0) (fluid 0.0 1.0))) (fluid 0.0 1.0))"
                .parse()
                .unwrap(),
        );
        // A self-loop like the ones saturation adds everywhere: mix(x, x) = x.
        let half = egraph.add_expr(&"(mix (fluid 0.0 1.0) (fluid 1.0 1.0))".parse().unwrap());
        let half_from_itself = egraph.add(MixLang::Mix([half, half]));
        egraph.union(half, half_from_itself);
        egraph.union(shared, bit_scanning);
        egraph.rebuild();

        let input_space = [0.0, 1.0].map(Concentration::from).into_iter().collect();
        let extractor = GreedyDAGExtractor::new(input_space, CostConfig::new(0.0, 1.0, 0.0));
        let (expr, cost) = extractor.find_best(&egraph, shared).unwrap();

        assert_eq!(cost, 1.0, "extracted {expr}");
        assert_eq!(reactant_dispenses(&expr), 1, "extracted {expr}");
    }

    fn halves_and_quarters() -> (EGraph, Id, Id, Id) {
        let mut egraph = EGraph::default();
        let half = egraph.add_expr(&"(mix (fluid 0.0 1.0) (fluid 1.0 1.0))".parse().unwrap());
        let water = egraph.add_expr(&"(fluid 0.0 1.0)".parse().unwrap());
        let reactant = egraph.add_expr(&"(fluid 1.0 1.0)".parse().unwrap());
        let quarter = egraph.add(MixLang::Mix([half, water]));
        let three_quarters = egraph.add(MixLang::Mix([half, reactant]));
        egraph.rebuild();
        (egraph, half, quarter, three_quarters)
    }

    /// 1/2 and 1/4 = mix(1/2, 0) together need one mix(0, 1): its two droplets go one to the 1/2
    /// output and one into the 1/4 mix. Built separately they need two, so two reactants.
    #[test]
    fn one_target_feeds_another() {
        let (egraph, half, quarter, _) = halves_and_quarters();
        let input_space = [0.0, 1.0].map(Concentration::from).into_iter().collect();
        let extractor = GreedyDAGExtractor::new(input_space, CostConfig::new(1.0, 1.0, 0.0));

        let design = extractor
            .find_best_multi(&egraph, &[quarter, half])
            .unwrap();
        assert_eq!(design.mixes, 2);
        assert_eq!(design.total, 3.0, "2 mixes + 1 reactant");
        assert_eq!(
            format!("{}", design.exprs[1]),
            "(mix (fluid 0.0 1.0) (fluid 1.0 1.0))"
        );
    }

    /// 1/4 and 3/4 each use 1/2 once: one mix(0, 1) feeds both.
    #[test]
    fn targets_share_an_intermediate() {
        let (egraph, _, quarter, three_quarters) = halves_and_quarters();
        let input_space = [0.0, 1.0].map(Concentration::from).into_iter().collect();
        let extractor = GreedyDAGExtractor::new(input_space, CostConfig::new(1.0, 1.0, 0.0));

        let (_, alone_q) = extractor.find_best(&egraph, quarter).unwrap();
        let (_, alone_t) = extractor.find_best(&egraph, three_quarters).unwrap();
        assert_eq!(
            alone_q + alone_t,
            7.0,
            "2 mixes + 1 reactant, then 2 mixes + 2 reactants"
        );

        let design = extractor
            .find_best_multi(&egraph, &[quarter, three_quarters])
            .unwrap();
        assert_eq!(design.mixes, 3);
        assert_eq!(design.total, 5.0, "3 mixes + 2 reactants");
    }

    /// The same target twice is built twice: one mix run yields both droplets.
    #[test]
    fn repeated_target_uses_both_droplets() {
        let (egraph, half, _, _) = halves_and_quarters();
        let input_space = [0.0, 1.0].map(Concentration::from).into_iter().collect();
        let extractor = GreedyDAGExtractor::new(input_space, CostConfig::new(1.0, 1.0, 0.0));

        let design = extractor.find_best_multi(&egraph, &[half, half]).unwrap();
        assert_eq!(design.total, 2.0, "1 mix + 1 reactant");
    }

    #[test]
    fn unreachable_target_has_no_design() {
        let (egraph, half, quarter, _) = halves_and_quarters();
        // Without reactant, nothing above 0 can be made.
        let input_space = [0.0].map(Concentration::from).into_iter().collect();
        let extractor = GreedyDAGExtractor::new(input_space, CostConfig::default());
        assert!(extractor
            .find_best_multi(&egraph, &[half, quarter])
            .is_none());
    }
}
