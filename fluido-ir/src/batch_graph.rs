use fluido_generation::MixLang;
use fluido_types::{
    cost::CostConfig,
    error::IRGenerationError,
    fluid::{Concentration, Fluid},
};
use petgraph::{
    graph::{DiGraph, NodeIndex},
    visit::EdgeRef,
    Direction,
};
use std::{collections::HashMap, fmt::Write};

#[derive(Clone, PartialEq, Eq, Hash)]
enum Expression {
    Mix([usize; 2]),
    Fluid(Fluid),
    Number(Concentration),
}

/// A mixer graph whose physical nodes refer to interned expressions. Visit order, paired
/// output capacity and repeated edges match the expression-tree graph.
pub struct BatchGraph {
    graph: DiGraph<usize, ()>,
    expressions: Vec<Expression>,
    outputs: Vec<(NodeIndex, Concentration)>,
}

impl BatchGraph {
    pub fn from_sequences<'a>(
        targets: &[Concentration],
        sequences: impl IntoIterator<Item = &'a [MixLang]>,
    ) -> Result<Self, IRGenerationError> {
        let mut batch = Self {
            graph: DiGraph::new(),
            expressions: Vec::new(),
            outputs: Vec::with_capacity(targets.len()),
        };
        let mut interned = HashMap::new();
        let mut pending = Vec::new();
        let mut local = Vec::new();
        for (target, nodes) in targets.iter().zip(sequences) {
            local.clear();
            for node in nodes {
                let number = |index: usize| match &nodes[index] {
                    MixLang::LimitedFloat(value) => Ok(value.clone()),
                    _ => Err(IRGenerationError::ParseError(
                        "Expected a fluid number".into(),
                    )),
                };
                let expression = match node {
                    MixLang::LimitedFloat(number) => Expression::Number(number.clone()),
                    MixLang::Fluid([conc, volume]) => Expression::Fluid(Fluid::new(
                        number((*conc).into())?,
                        number((*volume).into())?,
                    )),
                    MixLang::Mix([a, b]) => {
                        Expression::Mix([local[usize::from(*a)], local[usize::from(*b)]])
                    }
                    _ => {
                        return Err(IRGenerationError::ParseError(
                            "Expected a mixer expression".into(),
                        ))
                    }
                };
                local.push(*interned.entry(expression.clone()).or_insert_with(|| {
                    let index = batch.expressions.len();
                    batch.expressions.push(expression);
                    pending.push(None);
                    index
                }));
            }
            let root = *local.last().ok_or_else(|| {
                IRGenerationError::ParseError("Expected a nonempty mixer expression".into())
            })?;
            let producer = batch.add_instance(root, &mut pending);
            batch.outputs.push((producer, target.clone()));
        }
        Ok(batch)
    }

    fn add_instance(&mut self, expression: usize, pending: &mut [Option<NodeIndex>]) -> NodeIndex {
        match self.expressions[expression] {
            Expression::Mix([a, b]) => {
                if let Some(index) = pending[expression].take() {
                    return index;
                }
                let index = self.graph.add_node(expression);
                pending[expression] = Some(index);
                let left = self.add_instance(a, pending);
                let right = self.add_instance(b, pending);
                self.graph.add_edge(left, index, ());
                self.graph.add_edge(right, index, ());
                index
            }
            _ => *pending[expression].get_or_insert_with(|| self.graph.add_node(expression)),
        }
    }

    pub fn price(&self, cost: &CostConfig) -> (f64, u64) {
        let reactant = Concentration::from(1.0);
        let mut mixes = 0;
        let mut dispenses = 0;
        let pure = |id| {
            matches!(&self.expressions[id], Expression::Fluid(fluid)
            if *fluid.concentration() == reactant)
        };
        for node in self.graph.node_indices() {
            match &self.expressions[self.graph[node]] {
                Expression::Mix(_) => mixes += 1,
                _ if pure(self.graph[node]) => {
                    dispenses += self.graph.edges_directed(node, Direction::Outgoing).count();
                }
                _ => {}
            }
        }
        dispenses += self
            .outputs
            .iter()
            .filter(|(node, _)| pure(self.graph[*node]))
            .count();
        let total = mixes as f64 * cost.mixing_unit_cost + dispenses as f64 * cost.reactant_cost;
        (total, mixes)
    }

    pub fn labels(&self) -> impl Iterator<Item = String> + '_ {
        self.graph
            .node_weights()
            .map(|&expression| match &self.expressions[expression] {
                Expression::Mix(_) => "mix".into(),
                Expression::Fluid(fluid) => fluid.to_string(),
                Expression::Number(number) => number.to_string(),
            })
            .chain(
                self.outputs
                    .iter()
                    .map(|(_, target)| format!("output {target}")),
            )
    }

    pub fn edges(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let first = self.graph.node_count();
        self.graph
            .edge_references()
            .map(|e| (e.source().index(), e.target().index()))
            .chain(
                self.outputs
                    .iter()
                    .enumerate()
                    .map(move |(i, (node, _))| (node.index(), first + i)),
            )
    }

    pub fn dot(&self) -> String {
        let mut dot = String::from("digraph {\n");
        for (i, label) in self.labels().enumerate() {
            writeln!(dot, "    {i} [ label = {label}]").unwrap();
        }
        for (from, to) in self.edges() {
            writeln!(dot, "    {from} -> {to} [ label = \"()\"]").unwrap();
        }
        dot.push_str("}\n");
        dot
    }
}
