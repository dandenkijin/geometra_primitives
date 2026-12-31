// GeomDag: Pure dataflow DAG topology for geometric operations
// Nodes = GeomOp, Edges = multivector flow
// Branchless topological sort, zero allocations in hot paths

use std::collections::{HashMap, HashSet};
use std::simd::f32x4;
use crate::{Plane, Point, Line, Motor};
use crate::parser::ast::PgaAst;
use crate::parser::symbol_table::SymbolTable;
use crate::ir::multivector::Multivector;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

/// Errors that can occur during DAG operations
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DagError {
    /// Topological sort found a cycle in the graph
    CycleDetected,
    /// Referenced node ID does not exist in the DAG
    UnknownNodeId(u32),
    /// Invalid rewire operation (e.g., dead_mask size mismatch)
    InvalidRewire(String),
}

impl std::fmt::Display for DagError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DagError::CycleDetected => write!(f, "DAG contains a cycle"),
            DagError::UnknownNodeId(id) => write!(f, "Unknown node ID: {}", id),
            DagError::InvalidRewire(msg) => write!(f, "Invalid rewire: {}", msg),
        }
    }
}

impl std::error::Error for DagError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeomOp {
    GeomProd,      // a * b (full geometric product)
    Wedge,         // a ∧ b (outer product)
    Vee,           // a ∨ b (regressive product)
    Sandwich,      // m * x * m† (motor action)
    Project,       // a ⌋ b (projection)
    Reject,        // a ⌞ b (rejection)
    Chain,         // m₁ * m₂ * ... (motor chain)
    Rotor,         // exp(B/2) (rotor from bivector)
    Motor,         // construct motor from dir/mom
    Line,          // construct line from components
    Pseudoscalar,  // pseudoscalar normalization
    Intersect,     // incidence scalar
    RedundancyMetric,
    SphereIntersect,
    Const,         // constant multivector (embedded)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invariance { Invariant, Transient }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatencyClass { SingleCycle, MultiCycle, Async }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendHint { Classical, Neuromorphic, Both }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeAttrs {
    pub invariance: Invariance,
    pub latency: LatencyClass,
    pub backend: BackendHint,
    pub grade_mask: u16,  // 16-bit mask for output grades present
}

impl Default for NodeAttrs {
    fn default() -> Self {
        Self {
            invariance: Invariance::Transient, // conservative default
            latency: LatencyClass::SingleCycle,
            backend: BackendHint::Both,
            grade_mask: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeomNode {
    pub id: NodeId,
    pub op: GeomOp,
    pub inputs: Vec<Option<NodeId>>,
    pub outputs: Vec<NodeId>,
    pub attrs: NodeAttrs,
    pub const_value: Option<Multivector>,  // for constant-folded nodes
}

impl GeomNode {
    pub fn new(id: NodeId, op: GeomOp) -> Self {
        Self {
            id,
            op,
            inputs: Vec::new(),
            outputs: Vec::new(),
            attrs: NodeAttrs::default(),
            const_value: None,
        }
    }

    pub fn add_input(&mut self, input: NodeId) {
        self.inputs.push(Some(input));
    }

    pub fn grade_mask_for_op(op: GeomOp) -> u16 {
        match op {
            GeomOp::GeomProd => 0xFFFF,      // all grades possible
            GeomOp::Wedge => 0x07F0,         // grades 1-4 (bivector+trivector+ps)
            GeomOp::Vee => 0x07F0,           // grades 1-4
            GeomOp::Sandwich => 0x08F0,      // preserves input grade
            GeomOp::Project => 0x000F,       // grade 0-3
            GeomOp::Reject => 0x07F0,        // grades 1-4
            GeomOp::Chain => 0x0800,         // motor (even)
            GeomOp::Rotor => 0x0800,         // motor (even)
            GeomOp::Motor => 0x0800,         // motor (even)
            GeomOp::Line => 0x0030,          // bivector
            GeomOp::Pseudoscalar => 0x8000,  // pseudoscalar
            GeomOp::Intersect => 0x0001,     // scalar
            GeomOp::RedundancyMetric => 0x0001, // scalar
            GeomOp::SphereIntersect => 0x0001,  // scalar
            GeomOp::Const => 0xFFFF,         // depends on value
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeomEdge {
    pub src: NodeId,
    pub dst: NodeId,
    pub src_output_idx: usize,  // always 0 for single-output nodes
    pub dst_input_idx: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeomDag {
    pub nodes: Vec<GeomNode>,      // stored in topological order after build
    pub edges: Vec<GeomEdge>,
    pub entry_nodes: Vec<NodeId>,  // roots (no inputs)
    pub exit_nodes: Vec<NodeId>,   // leaves (no outputs)
}

impl GeomDag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_node(&mut self, node: GeomNode) -> NodeId {
        let id = node.id;
        self.nodes.push(node);
        id
    }

    pub fn add_edge(&mut self, src: NodeId, dst: NodeId, dst_input_idx: usize) {
        let edge = GeomEdge {
            src,
            dst,
            src_output_idx: 0,
            dst_input_idx,
        };
        self.edges.push(edge);
        
        // Update node connections
        if let Some(src_node) = self.nodes.iter_mut().find(|n| n.id == src) {
            src_node.outputs.push(dst);
        }
        if let Some(dst_node) = self.nodes.iter_mut().find(|n| n.id == dst) {
            dst_node.add_input(src);
        }
    }

    pub fn get_node(&self, id: NodeId) -> Option<&GeomNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn get_node_mut(&mut self, id: NodeId) -> Option<&mut GeomNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// Kahn's algorithm for topological sort
    /// Returns nodes in valid execution order (inputs before outputs)
    /// Uses HashMap for unbounded node IDs
    pub fn topological_order(&self) -> Result<Vec<NodeId>, DagError> {
        let n = self.nodes.len();
        if n == 0 { return Ok(Vec::new()); }
        
        // Build ID to index mapping (supports arbitrary u32 NodeIds)
        let mut id_to_idx: HashMap<u32, usize> = HashMap::with_capacity(n);
        for (idx, node) in self.nodes.iter().enumerate() {
            id_to_idx.insert(node.id.0, idx);
        }
        
        // In-degree array
        let mut in_degree = vec![0u32; n];
        
        for edge in &self.edges {
            let dst_idx = *id_to_idx.get(&edge.dst.0)
                .ok_or(DagError::UnknownNodeId(edge.dst.0))?;
            in_degree[dst_idx] += 1;
        }
        
        // Queue for nodes with in-degree 0
        let mut queue: Vec<NodeId> = Vec::with_capacity(n);
        for (idx, &deg) in in_degree.iter().enumerate() {
            if deg == 0 {
                queue.push(self.nodes[idx].id);
            }
        }
        
        let mut result = Vec::with_capacity(n);
        let mut q_head = 0;
        
        while q_head < queue.len() {
            let nid = queue[q_head];
            q_head += 1;
            result.push(nid);
            
            // Find node index
            let node_idx = *id_to_idx.get(&nid.0)
                .ok_or(DagError::UnknownNodeId(nid.0))?;
            
            // Decrement in-degree of outputs
            for &out_id in &self.nodes[node_idx].outputs {
                let out_idx = *id_to_idx.get(&out_id.0)
                    .ok_or(DagError::UnknownNodeId(out_id.0))?;
                in_degree[out_idx] -= 1;
                if in_degree[out_idx] == 0 {
                    queue.push(out_id);
                }
            }
        }
        
        // Verify no cycles
        if result.len() != n {
            return Err(DagError::CycleDetected);
        }
        
        Ok(result)
    }

    /// Rewire dead nodes (marked in dead_mask) out of the DAG
    /// Removes dead nodes and rewires edges to skip them (inputs of dead -> outputs of dead)
    /// Updates all node references: inputs, outputs, edges, entry_nodes, exit_nodes
    pub fn rewire_dead(&mut self, dead_mask: &[bool]) -> Result<(), DagError> {
        if dead_mask.len() < self.nodes.iter().map(|n| n.id.0 as usize + 1).max().unwrap_or(0) {
            return Err(DagError::InvalidRewire("dead_mask too small for node IDs".into()));
        }
        
        // Identify dead nodes
        let is_dead = |id: u32| dead_mask.get(id as usize).copied().unwrap_or(false);
        
        // FIRST: Collect dead node adjacency info BEFORE draining nodes
        let mut dead_inputs: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut dead_outputs: HashMap<u32, Vec<u32>> = HashMap::new();
        
        for node in &self.nodes {
            if is_dead(node.id.0) {
                let inputs: Vec<u32> = node.inputs.iter().filter_map(|opt| opt.map(|n| n.0)).collect();
                let outputs: Vec<u32> = node.outputs.iter().map(|n| n.0).collect();
                dead_inputs.insert(node.id.0, inputs);
                dead_outputs.insert(node.id.0, outputs);
            }
        }
        
        // Build mapping from old NodeId -> new NodeId for alive nodes
        let mut id_map: HashMap<u32, NodeId> = HashMap::new();
        let mut new_nodes = Vec::with_capacity(self.nodes.len());
        
        for node in self.nodes.drain(..) {
            if !is_dead(node.id.0) {
                let new_id = NodeId(new_nodes.len() as u32);
                id_map.insert(node.id.0, new_id);
                let mut new_node = node;
                new_node.id = new_id;
                new_nodes.push(new_node);
            }
            // Dead nodes are not added to id_map
        }
        
        // Rewire edges: for each edge, if it connects to dead node, rewire around it
        let mut new_edges = Vec::with_capacity(self.edges.len());
        let mut seen_edges: HashSet<(u32, u32, usize)> = HashSet::new();
        for edge in self.edges.drain(..) {
            let src_dead = is_dead(edge.src.0);
            let dst_dead = is_dead(edge.dst.0);
            
            match (src_dead, dst_dead) {
                (false, false) => {
                    // Both alive: keep edge with remapped IDs
                    if let (Some(&new_src), Some(&new_dst)) = (id_map.get(&edge.src.0), id_map.get(&edge.dst.0)) {
                        let key = (new_src.0, new_dst.0, edge.dst_input_idx);
                        if seen_edges.insert(key) {
                            new_edges.push(GeomEdge {
                                src: new_src,
                                dst: new_dst,
                                src_output_idx: edge.src_output_idx,
                                dst_input_idx: edge.dst_input_idx,
                            });
                        }
                    }
                }
                (true, false) => {
                    // Src dead, dst alive: rewire from dead's inputs to dst
                    if let Some(inputs) = dead_inputs.get(&edge.src.0) {
                        for &input_id in inputs {
                            if let Some(&new_src) = id_map.get(&input_id) {
                                if let Some(&new_dst) = id_map.get(&edge.dst.0) {
                                    let key = (new_src.0, new_dst.0, edge.dst_input_idx);
                                    if seen_edges.insert(key) {
                                        new_edges.push(GeomEdge {
                                            src: new_src,
                                            dst: new_dst,
                                            src_output_idx: 0,
                                            dst_input_idx: edge.dst_input_idx,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                (false, true) => {
                    // Src alive, dst dead: rewire from src to dead's outputs
                    if let Some(outputs) = dead_outputs.get(&edge.dst.0) {
                        if let Some(&new_src) = id_map.get(&edge.src.0) {
                            for &output_id in outputs {
                                if let Some(&new_dst) = id_map.get(&output_id) {
                                    let key = (new_src.0, new_dst.0, 0);
                                    if seen_edges.insert(key) {
                                        new_edges.push(GeomEdge {
                                            src: new_src,
                                            dst: new_dst,
                                            src_output_idx: edge.src_output_idx,
                                            dst_input_idx: 0,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                (true, true) => {
                    // Both dead: rewire from dead's inputs to dead's outputs
                    if let (Some(inputs), Some(outputs)) = (dead_inputs.get(&edge.src.0), dead_outputs.get(&edge.dst.0)) {
                        for &input_id in inputs {
                            for &output_id in outputs {
                                if let (Some(&new_src), Some(&new_dst)) = (id_map.get(&input_id), id_map.get(&output_id)) {
                                    let key = (new_src.0, new_dst.0, 0);
                                    if seen_edges.insert(key) {
                                        new_edges.push(GeomEdge {
                                            src: new_src,
                                            dst: new_dst,
                                            src_output_idx: 0,
                                            dst_input_idx: 0,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        
        // CRITICAL: Rebuild node.inputs and node.outputs from the rewired edges
        // First, clear existing inputs/outputs
        for node in &mut new_nodes {
            node.inputs.clear();
            node.outputs.clear();
        }
        
        // Rebuild from new_edges
        for edge in &new_edges {
            // Find source and destination nodes in new_nodes
            if let Some(src_node) = new_nodes.iter_mut().find(|n| n.id == edge.src) {
                src_node.outputs.push(edge.dst);
            }
            if let Some(dst_node) = new_nodes.iter_mut().find(|n| n.id == edge.dst) {
                // Ensure inputs vector is large enough
                while dst_node.inputs.len() <= edge.dst_input_idx {
                    dst_node.inputs.push(None);
                }
                dst_node.inputs[edge.dst_input_idx] = Some(edge.src);
            }
        }
        
        // Update entry/exit nodes
        self.entry_nodes = self.entry_nodes.iter()
            .filter_map(|&id| id_map.get(&id.0).copied())
            .collect();
        self.exit_nodes = self.exit_nodes.iter()
            .filter_map(|&id| id_map.get(&id.0).copied())
            .collect();
        
        self.nodes = new_nodes;
        self.edges = new_edges;
        Ok(())
    }

    /// Replace a contracted node pair with a new node
    /// Removes old_a and old_b, adds new_node, and rewires all references
    /// Updates all node references: inputs, outputs, edges, entry_nodes, exit_nodes
    pub fn replace_contracted(&mut self, old_a: NodeId, old_b: NodeId, new_node: GeomNode) -> Result<(), DagError> {
        let new_id = new_node.id;
        
        // Add new node
        self.nodes.push(new_node);
        
        // Rewire edges from old_a/old_b inputs to new_node
        // Rewire edges from old_a/old_b outputs from new_node
        let mut new_edges = Vec::new();
        for edge in self.edges.drain(..) {
            let src = if edge.src == old_a || edge.src == old_b { new_id } else { edge.src };
            let dst = if edge.dst == old_a || edge.dst == old_b { new_id } else { edge.dst };
            if src != dst { // avoid self-loops
                new_edges.push(GeomEdge { src, dst, ..edge });
            }
        }
        
        // CRITICAL: Update all node inputs/outputs
        for node in &mut self.nodes {
            node.inputs = node.inputs.iter()
                .map(|opt| opt.map(|id| if id == old_a || id == old_b { new_id } else { id }))
                .collect();
            node.outputs = node.outputs.iter()
                .map(|&id| if id == old_a || id == old_b { new_id } else { id })
                .collect();
        }
        
        // Update entry/exit nodes
        for id in &mut self.entry_nodes {
            if *id == old_a || *id == old_b { *id = new_id; }
        }
        for id in &mut self.exit_nodes {
            if *id == old_a || *id == old_b { *id = new_id; }
        }
        
        // REMOVE old_a and old_b from nodes
        self.nodes.retain(|n| n.id != old_a && n.id != old_b);
        
        self.edges = new_edges;
        Ok(())
    }
}

// ────────────────────────────────────────────────────────────────────────────
// DAG Construction from AST
// ────────────────────────────────────────────────────────────────────────────

struct DagBuilder {
    dag: GeomDag,
    next_id: u32,
    sym_table: SymbolTable,
}

impl DagBuilder {
    fn new(sym_table: SymbolTable) -> Self {
        Self {
            dag: GeomDag::new(),
            next_id: 0,
            sym_table,
        }
    }

    fn fresh_id(&mut self) -> NodeId {
        let id = NodeId(self.next_id);
        self.next_id += 1;
        id
    }

    fn add_node(&mut self, op: GeomOp) -> NodeId {
        let id = self.fresh_id();
        let mut node = GeomNode::new(id, op);
        node.attrs.grade_mask = GeomNode::grade_mask_for_op(op);
        self.dag.add_node(node);
        id
    }

    fn add_const(&mut self, mv: Multivector) -> NodeId {
        let id = self.fresh_id();
        let mut node = GeomNode::new(id, GeomOp::Const);
        node.const_value = Some(mv);
        node.attrs.grade_mask = 0xFFFF;
        node.attrs.invariance = Invariance::Invariant;
        self.dag.add_node(node);
        id
    }

    fn connect(&mut self, src: NodeId, dst: NodeId, dst_input_idx: usize) {
        self.dag.add_edge(src, dst, dst_input_idx);
    }

    // Better approach: map each PgaAst variant to a subgraph
}

pub fn build_dag_from_ast(ast: &PgaAst, sym_table: &SymbolTable) -> GeomDag {
    let mut builder = DagBuilder::new(sym_table.clone());
    let _output = builder.build_ast(ast);
    builder.dag
}

impl DagBuilder {
    fn build_ast(&mut self, ast: &PgaAst) -> NodeId {
        match ast {
            PgaAst::Wedge(p, q) => {
                let n1 = self.build_plane(p);
                let n2 = self.build_plane(q);
                let op = self.add_node(GeomOp::Wedge);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                op
            }
            PgaAst::Vee(p, q) => {
                let n1 = self.build_point(p);
                let n2 = self.build_point(q);
                let op = self.add_node(GeomOp::Vee);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                op
            }
            PgaAst::SandwichPoint(m, pt) => {
                let n1 = self.build_motor(m);
                let n2 = self.build_point(pt);
                let op = self.add_node(GeomOp::Sandwich);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                op
            }
            PgaAst::SandwichPlane(m, pl) => {
                let n1 = self.build_motor(m);
                let n2 = self.build_plane(pl);
                let op = self.add_node(GeomOp::Sandwich);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                op
            }
            PgaAst::IntersectPlanePoint(p, pt) => {
                let n1 = self.build_plane(p);
                let n2 = self.build_point(pt);
                let op = self.add_node(GeomOp::Intersect);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                op
            }
            PgaAst::PointLineIntersect(pt, ln) => {
                let n1 = self.build_point(pt);
                let n2 = self.build_line(ln);
                let op = self.add_node(GeomOp::Intersect);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                op
            }
            PgaAst::GeomProduct(p, pt) => {
                let n1 = self.build_plane(p);
                let n2 = self.build_point(pt);
                let op = self.add_node(GeomOp::GeomProd);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                op
            }
            PgaAst::Chain(motors) => {
                let op = self.add_node(GeomOp::Chain);
                for (i, m) in motors.iter().enumerate() {
                    let n = self.build_motor(m);
                    self.connect(n, op, i);
                }
                op
            }
            PgaAst::MotorChain(motors) => {
                let op = self.add_node(GeomOp::Chain);
                for (i, m) in motors.iter().enumerate() {
                    let n = self.build_motor(m);
                    self.connect(n, op, i);
                }
                op
            }
            PgaAst::Rotor(m) => {
                let n = self.build_motor(m);
                let op = self.add_node(GeomOp::Rotor);
                self.connect(n, op, 0);
                op
            }
            PgaAst::RedundancyMetric(m) => {
                let n = self.build_motor(m);
                let op = self.add_node(GeomOp::RedundancyMetric);
                self.connect(n, op, 0);
                op
            }
            PgaAst::SphereIntersectPlane(center, radius, plane) => {
                let n1 = self.build_point(center);
                let n2 = self.add_const(Multivector::from_array([
                    *radius, 0.,0.,0., 0.,0.,0.,0., 0.,0.,0.,0., 0.,0.,0.,0.
                ]));
                let n3 = self.build_plane(plane);
                let op = self.add_node(GeomOp::SphereIntersect);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                self.connect(n3, op, 2);
                op
            }
            PgaAst::SphereIntersectSphere(c1, r1, c2, r2) => {
                let n1 = self.build_point(c1);
                let n2 = self.add_const(Multivector::from_array([
                    *r1, 0.,0.,0., 0.,0.,0.,0., 0.,0.,0.,0., 0.,0.,0.,0.
                ]));
                let n3 = self.build_point(c2);
                let n4 = self.add_const(Multivector::from_array([
                    *r2, 0.,0.,0., 0.,0.,0.,0., 0.,0.,0.,0., 0.,0.,0.,0.
                ]));
                let op = self.add_node(GeomOp::SphereIntersect);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                self.connect(n3, op, 2);
                self.connect(n4, op, 3);
                op
            }
            PgaAst::Projection(a, b) => {
                let n1 = self.build_plane(a);
                let n2 = self.build_plane(b);
                let op = self.add_node(GeomOp::Project);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                op
            }
            PgaAst::Rejection(a, b) => {
                let n1 = self.build_plane(a);
                let n2 = self.build_plane(b);
                let op = self.add_node(GeomOp::Reject);
                self.connect(n1, op, 0);
                self.connect(n2, op, 1);
                op
            }
            PgaAst::Pseudoscalar(p) => {
                let n = self.add_const(Multivector::from_array([
                    *p, 0.,0.,0., 0.,0.,0.,0., 0.,0.,0.,0., 0.,0.,0.,0.
                ]));
                let op = self.add_node(GeomOp::Pseudoscalar);
                self.connect(n, op, 0);
                op
            }
            PgaAst::Line(ln) => {
                let n = self.build_line(ln);
                let op = self.add_node(GeomOp::Line);
                self.connect(n, op, 0);
                op
            }
        }
    }

    fn build_plane(&mut self, p: &Plane) -> NodeId {
        self.add_const(Multivector::from_plane(*p))
    }

    fn build_point(&mut self, pt: &Point) -> NodeId {
        self.add_const(Multivector::from_point(*pt))
    }

    fn build_line(&mut self, ln: &Line) -> NodeId {
        self.add_const(Multivector::from_line(*ln))
    }

    fn build_motor(&mut self, m: &Motor) -> NodeId {
        self.add_const(Multivector::from_motor(*m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::multivector::Multivector;

    /// Helper to create a simple chain DAG
    fn create_chain_dag(num_nodes: usize, start_id: u32) -> GeomDag {
        let mut dag = GeomDag::new();
        let mut prev_id = None;
        
        for i in 0..num_nodes {
            let id = NodeId(start_id + i as u32);
            let mut node = GeomNode::new(id, GeomOp::GeomProd);
            if let Some(prev) = prev_id {
                node.add_input(prev);
                dag.add_edge(prev, id, 0);
            }
            dag.add_node(node);
            prev_id = Some(id);
        }
        dag
    }

    #[test]
    fn test_topological_order_large_dag() {
        // Test DAG with >256 nodes (300 nodes with IDs 1000-1299)
        let dag = create_chain_dag(300, 1000);
        let order = dag.topological_order().expect("Topological sort should succeed");
        assert_eq!(order.len(), 300);
        // Verify order is correct (each node before its outputs)
        for i in 0..299 {
            let pos_i = order.iter().position(|&n| n == NodeId(1000 + i)).unwrap();
            let pos_next = order.iter().position(|&n| n == NodeId(1001 + i)).unwrap();
            assert!(pos_i < pos_next, "Node {} should come before {}", 1000 + i, 1001 + i);
        }
    }

    #[test]
    fn test_topological_order_sparse_ids() {
        // Test DAG with sparse, non-contiguous IDs
        let dag = create_chain_dag(10, 10000);
        let order = dag.topological_order().expect("Topological sort should succeed");
        assert_eq!(order.len(), 10);
        for i in 0..9 {
            let pos_i = order.iter().position(|&n| n == NodeId(10000 + i)).unwrap();
            let pos_next = order.iter().position(|&n| n == NodeId(10001 + i)).unwrap();
            assert!(pos_i < pos_next);
        }
    }

    #[test]
    fn test_topological_order_cycle_detection() {
        let mut dag = GeomDag::new();
        let n1 = NodeId(1);
        let n2 = NodeId(2);
        let n3 = NodeId(3);
        
        dag.add_node(GeomNode::new(n1, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n2, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n3, GeomOp::GeomProd));
        
        // Create cycle: 1 -> 2 -> 3 -> 1
        dag.add_edge(n1, n2, 0);
        dag.add_edge(n2, n3, 0);
        dag.add_edge(n3, n1, 0);
        
        let result = dag.topological_order();
        assert!(matches!(result, Err(DagError::CycleDetected)));
    }

    #[test]
    fn test_topological_order_unknown_node_id() {
        let mut dag = GeomDag::new();
        let n1 = NodeId(1);
        let n2 = NodeId(2);
        
        dag.add_node(GeomNode::new(n1, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n2, GeomOp::GeomProd));
        
        // Add edge to non-existent node
        dag.add_edge(n1, NodeId(999), 0);
        
        let result = dag.topological_order();
        assert!(matches!(result, Err(DagError::UnknownNodeId(999))));
    }

    #[test]
    fn test_rewire_dead_preserves_all_references() {
        let mut dag = GeomDag::new();
        
        // Create: n1 -> n2 -> n3 -> n4
        let n1 = NodeId(10);
        let n2 = NodeId(20);
        let n3 = NodeId(30);
        let n4 = NodeId(40);
        
        dag.add_node(GeomNode::new(n1, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n2, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n3, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n4, GeomOp::GeomProd));
        
        dag.add_edge(n1, n2, 0);
        dag.add_edge(n2, n3, 0);
        dag.add_edge(n3, n4, 0);
        
        dag.entry_nodes.push(n1);
        dag.exit_nodes.push(n4);
        
        // Dead mask: mark n2 as dead (size must accommodate max ID = 40)
        let mut dead_mask = vec![false; 41];
        dead_mask[20] = true; // n2 is dead
        
        dag.rewire_dead(&dead_mask).expect("Rewire should succeed");
        
        // Verify n2 is removed
        assert!(dag.get_node(n2).is_none());
        
        // After rewire, nodes get new sequential IDs based on original order (minus dead)
        // Original order: n1(10), n2(20), n3(30), n4(40) -> n1 becomes 0, n3 becomes 1, n4 becomes 2
        // Find nodes by their new sequential IDs
        let n1_new = dag.nodes.iter().find(|n| n.inputs.is_empty() && !n.outputs.is_empty())
            .expect("n1 should exist as entry node with no inputs");
        let n1_new_id = n1_new.id;
        
        // n1 should now connect directly to n3 (skipping dead n2)
        assert_eq!(n1_new.outputs.len(), 1, "n1 should have one output (to n3)");
        let n3_new_id = n1_new.outputs[0];
        
        let n3_new = dag.get_node(n3_new_id).expect("n3 should exist");
        assert_eq!(n3_new.inputs, vec![Some(n1_new_id)]);
        assert_eq!(n3_new.outputs.len(), 1, "n3 should have one output (to n4)");
        let n4_new_id = n3_new.outputs[0];
        
        let n4_new = dag.get_node(n4_new_id).expect("n4 should exist");
        assert_eq!(n4_new.inputs, vec![Some(n3_new_id)]);
        
        // Verify entry/exit nodes updated
        assert_eq!(dag.entry_nodes, vec![n1_new_id]);
        assert_eq!(dag.exit_nodes, vec![n4_new_id]);
    }

    #[test]
    fn test_replace_contracted_preserves_all_references() {
        let mut dag = GeomDag::new();
        
        // Create: n1 -> n2, n3 -> n4 (two parallel chains) -> n5
        let n1 = NodeId(100);
        let n2 = NodeId(200);
        let n3 = NodeId(300);
        let n4 = NodeId(400);
        let n5 = NodeId(500); // output node
        
        dag.add_node(GeomNode::new(n1, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n2, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n3, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n4, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n5, GeomOp::GeomProd));
        
        dag.add_edge(n1, n2, 0);
        dag.add_edge(n2, n5, 0);
        dag.add_edge(n3, n4, 0);
        dag.add_edge(n4, n5, 1);
        
        dag.entry_nodes.extend([n1, n3]);
        dag.exit_nodes.push(n5);
        
        // Contract n2 and n4 into new node
        let mut new_node = GeomNode::new(NodeId(999), GeomOp::GeomProd);
        new_node.add_input(n1);
        new_node.add_input(n3);
        
        dag.replace_contracted(n2, n4, new_node).expect("Replace should succeed");
        
        // Verify n2 and n4 are gone
        assert!(dag.get_node(n2).is_none());
        assert!(dag.get_node(n4).is_none());
        
        // Verify new node exists
        let new_node_ref = dag.get_node(NodeId(999)).expect("New node should exist");
        assert_eq!(new_node_ref.inputs, vec![Some(n1), Some(n3)]);
        
        // Verify n1 and n3 outputs updated to new node
        let n1_node = dag.get_node(n1).expect("n1 should exist");
        assert!(n1_node.outputs.contains(&NodeId(999)));
        
        let n3_node = dag.get_node(n3).expect("n3 should exist");
        assert!(n3_node.outputs.contains(&NodeId(999)));
        
        // Verify n5 inputs updated
        let n5_node = dag.get_node(n5).expect("n5 should exist");
        assert!(n5_node.inputs.contains(&Some(NodeId(999))));
        
        // Verify entry/exit nodes (should be unchanged since we didn't contract entry/exit)
        assert!(dag.entry_nodes.contains(&n1));
        assert!(dag.entry_nodes.contains(&n3));
        assert!(dag.exit_nodes.contains(&n5));
    }

    #[test]
    fn test_replace_contracted_entry_exit_nodes() {
        let mut dag = GeomDag::new();
        
        let n1 = NodeId(10);
        let n2 = NodeId(20);
        let n3 = NodeId(30);
        
        dag.add_node(GeomNode::new(n1, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n2, GeomOp::GeomProd));
        dag.add_node(GeomNode::new(n3, GeomOp::GeomProd));
        
        dag.add_edge(n1, n2, 0);
        dag.add_edge(n2, n3, 0);
        
        dag.entry_nodes.push(n1);
        dag.exit_nodes.push(n3);
        
        // Contract n1 (entry) and n2 into new node
        let mut new_node = GeomNode::new(NodeId(999), GeomOp::GeomProd);
        
        dag.replace_contracted(n1, n2, new_node).expect("Replace should succeed");
        
        // Verify entry node updated
        assert!(dag.entry_nodes.contains(&NodeId(999)));
        assert!(!dag.entry_nodes.contains(&n1));
        
        // Verify exit node unchanged
        assert!(dag.exit_nodes.contains(&n3));
    }
}

