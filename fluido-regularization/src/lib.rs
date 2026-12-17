#![allow(dead_code)]

mod dot_parser;
mod duplication;
mod graph_transform;
mod interference;
mod optimizer;
mod split_error;
mod storage;

use dot_parser::{build_petgraph, parse_dot};
use fluido_types::{
    cost::CostConfig,
    parallelism::{worker_limit, WorkerBudget},
};
use graph_transform::{apply_optimizations, export_dot_graph};
use optimizer::analyze_graph;

pub use interference::StorageModel;
pub use duplication::{Duplication, DuplicationConfig, DuplicationOrder};
pub use split_error::{ExpectedSplitError, SplitError, MEASURED_SPLIT_BIAS};
pub use storage::{StorageBounds, StorageBudget};
use petgraph::graph::{DiGraph, NodeIndex};
use dot_parser::Node;
pub type CostParams = CostConfig;

/// Lower and upper bounds (and, when cheap, the exact minimum) on the storage modules a mixer
/// graph needs when its mixes run one at a time. See `storage`.
pub fn storage_bounds_dot(dot: &str) -> Result<StorageBounds, String> {
    Ok(storage::storage_bounds(&build_petgraph(&parse_dot(dot)?)))
}

/// How far splits unbalanced by at most `epsilon` can push each target of a mixer graph off its
/// concentration. See `split_error`.
pub fn split_errors_dot(dot: &str, epsilon: f64) -> Result<Vec<SplitError>, String> {
    split_error::split_errors(&build_petgraph(&parse_dot(dot)?), epsilon)
}

/// Mean error under random split errors drawn from `bias` (see `split_error`).
pub fn expected_split_errors_dot(
    dot: &str,
    bias: &[(f64, u32)],
    samples: usize,
    tolerance: f64,
    seed: u64,
) -> Result<Vec<ExpectedSplitError>, String> {
    split_error::expected_split_errors(&build_petgraph(&parse_dot(dot)?), bias, samples, tolerance, seed)
}

/// Duplicates mixes of a mixer graph against unbalanced splits. See `duplication`.
pub fn duplicate_for_split_errors_dot(dot: &str, config: DuplicationConfig) -> Result<Duplication, String> {
    duplication::duplicate_for_split_errors(dot, config)
}

#[derive(Debug, Clone)]
pub struct RegularizationConfig {
    pub cost_params: CostParams,
    pub storage_model: StorageModel,
    pub match_paper: bool,
}

impl Default for RegularizationConfig {
    fn default() -> Self {
        Self {
            cost_params: CostConfig::default(),
            storage_model: StorageModel::Dfs,
            match_paper: false,
        }
    }
}

pub fn regularize_dot(dot: &str) -> Result<String, String> {
    regularize_dot_with_config(dot, RegularizationConfig::default())
}

pub fn regularize_dot_with_config(
    dot: &str,
    config: RegularizationConfig,
) -> Result<String, String> {
    regularize_dot_with_budget(dot, config, &WorkerBudget::new(worker_limit(1)))
}

/// Regularize using spare slots in the caller's thread budget.
pub fn regularize_dot_with_budget(
    dot: &str,
    config: RegularizationConfig,
    budget: &WorkerBudget,
) -> Result<String, String> {
    let graph = build_petgraph(&parse_dot(dot)?);
    let (optimized, _) = regularize_graph(graph, &config, budget, &StorageBudget::default(), false);
    Ok(export_dot_graph(&optimized))
}

/// The regularized graph and its physical operation counts for a generated mixer.
pub struct RegularizedMixer {
    pub dot: String,
    pub mixes: usize,
    pub reactants: usize,
    pub storage: usize,
}

/// Accept an ordered mixer graph directly. Each edge represents one physical droplet.
pub fn regularize_mixer(
    labels: impl IntoIterator<Item = String>,
    edges: impl IntoIterator<Item = (usize, usize)>,
    config: RegularizationConfig,
    budget: &WorkerBudget,
    memory: &StorageBudget,
) -> RegularizedMixer {
    let mut graph = DiGraph::new();
    for (id, label) in labels.into_iter().enumerate() {
        graph.add_node(Node { id, label });
    }
    for (from, to) in edges {
        graph.add_edge(NodeIndex::new(from), NodeIndex::new(to), "()".into());
    }
    let (optimized, storage) = regularize_graph(graph, &config, budget, memory, true);
    let storage = storage.unwrap_or_else(|| storage::storage_bounds_with_budget(&optimized, memory).measure());
    let mixes = optimized.node_weights().filter(|n| n.label == "mix").count();
    let reactants = optimized.node_weights().filter(|n| n.label.starts_with("(fluid 1.0 ")).count();
    RegularizedMixer { dot: export_dot_graph(&optimized), mixes, reactants, storage }
}

fn regularize_graph(
    graph: DiGraph<Node, String>,
    config: &RegularizationConfig,
    budget: &WorkerBudget,
    memory: &StorageBudget,
    generated: bool,
) -> (DiGraph<Node, String>, Option<usize>) {
    let decisions = if generated && !config.match_paper {
        optimizer::generated_duplication_order(&graph, &config.cost_params, config.storage_model)
    } else {
        analyze_graph(
        &graph,
        Some(config.cost_params),
        config.storage_model,
        config.match_paper,
        ).decisions.into_iter().filter(|d| d.should_duplicate).map(|d| d.bottleneck.node).collect()
    };
    let mut optimized_graph = apply_optimizations(graph, &decisions);
    let storage = if config.match_paper {
        None
    } else {
        storage::unshare_for_storage(&mut optimized_graph, &config.cost_params, budget, memory)
    };
    (optimized_graph, storage)
}
