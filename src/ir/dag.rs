// GeomDag: Pure dataflow DAG topology for geometric operations
// Nodes = GeomOp, Edges = multivector flow
// Branchless topological sort, zero allocations in hot paths

use core::simd::f32x4;
use crate::{Plane, Point, Line, Motor};
use crate::parser::ast::PgaAst;
use crate::parser::symbol_table::SymbolTable;
use crate::ir::multivector::Multivector;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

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
    pub inputs: [Option<NodeId>; 4],  // max 4 direct inputs
    pub input_count: usize,
    pub outputs: Vec<NodeId>,
    pub attrs: NodeAttrs,
    pub const_value: Option<Multivector>,  // for constant-folded nodes
}

impl GeomNode {
    pub fn new(id: NodeId, op: GeomOp) -> Self {
        Self {
            id,
            op,
            inputs: [None; 4],
            input_count: 0,
            outputs: Vec::new(),
            attrs: NodeAttrs::default(),
            const_value: None,
        }
    }

    pub fn add_input(&mut self, input: NodeId) {
        if self.input_count < 4 {
            self.inputs[self.input_count] = Some(input);
            self.input_count += 1;
        }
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
    /// Branchless: uses fixed-size arrays for in-degree counting
    pub fn topological_order(&self) -> Vec<NodeId> {
        let n = self.nodes.len();
        if n == 0 { return Vec::new(); }
        
        // In-degree array (dense, stack-allocated for small DAGs)
        let mut in_degree = vec![0u32; n];
        let mut id_to_idx = [0u32; 256]; // assume <= 256 nodes for now
        
        for (idx, node) in self.nodes.iter().enumerate() {
            id_to_idx[node.id.0 as usize] = idx as u32;
        }
        
        for edge in &self.edges {
            let dst_idx = id_to_idx[edge.dst.0 as usize] as usize;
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
            let node_idx = id_to_idx[nid.0 as usize] as usize;
            
            // Decrement in-degree of outputs
            for &out_id in &self.nodes[node_idx].outputs {
                let out_idx = id_to_idx[out_id.0 as usize] as usize;
                in_degree[out_idx] -= 1;
                if in_degree[out_idx] == 0 {
                    queue.push(out_id);
                }
            }
        }
        
        // Verify no cycles
        assert_eq!(result.len(), n, "DAG has cycles!");
        
        result
    }

    /// Rewire dead nodes (marked in dead_mask) out of the DAG
    pub fn rewire_dead(&mut self, dead_mask: &[bool]) {
        // Build mapping from old NodeId -> new NodeId (or None if dead)
        let mut id_map = [None; 256];
        let mut new_nodes = Vec::with_capacity(self.nodes.len());
        
        for node in self.nodes.drain(..) {
            if !dead_mask[node.id.0 as usize] {
                let new_id = NodeId(new_nodes.len() as u32);
                id_map[node.id.0 as usize] = Some(new_id);
                let mut new_node = node;
                new_node.id = new_id;
                new_nodes.push(new_node);
            } else {
                id_map[node.id.0 as usize] = None;
            }
        }
        
        // Rewire edges
        let mut new_edges = Vec::with_capacity(self.edges.len());
        for edge in self.edges.drain(..) {
            if let (Some(new_src), Some(new_dst)) = (id_map[edge.src.0 as usize], id_map[edge.dst.0 as usize]) {
                new_edges.push(GeomEdge {
                    src: new_src,
                    dst: new_dst,
                    src_output_idx: edge.src_output_idx,
                    dst_input_idx: edge.dst_input_idx,
                });
            }
        }
        
        // Update entry/exit nodes
        self.entry_nodes = self.entry_nodes.iter()
            .filter_map(|&id| id_map[id.0 as usize])
            .collect();
        self.exit_nodes = self.exit_nodes.iter()
            .filter_map(|&id| id_map[id.0 as usize])
            .collect();
        
        self.nodes = new_nodes;
        self.edges = new_edges;
    }

    /// Replace a contracted node pair with a new node
    pub fn replace_contracted(&mut self, old_a: NodeId, old_b: NodeId, new_node: GeomNode) {
        let new_id = new_node.id;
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
        self.edges = new_edges;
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

// #[cfg(test)]
// mod tests {
//     #![feature(portable_simd)]
//     use super::*;
//     use crate::parser::ast::PgaAst;
//     use crate::parser::symbol_table::SymbolTable;
//     use crate::{Plane, Point, Line, Motor, F32x4};

    fn empty_sym_table() -> SymbolTable {
        SymbolTable::new()
    }

    #[test]
    fn dag_build_wedge() {
        let ast = PgaAst::Wedge(
            Plane(F32x4::from_array([1.,0.,0.,0.])),
            Plane(F32x4::from_array([0.,1.,0.,0.])),
        );
        let dag = build_dag_from_ast(&ast, &empty_sym_table());
        assert_eq!(dag.nodes.len(), 3); // 2 planes + 1 wedge
        assert_eq!(dag.edges.len(), 2);
    }

    #[test]
    fn dag_build_vee() {
        let ast = PgaAst::Vee(
            Point(F32x4::from_array([1.,0.,0.,1.])),
            Point(F32x4::from_array([0.,1.,0.,1.])),
        );
        let dag = build_dag_from_ast(&ast, &empty_sym_table());
        assert_eq!(dag.nodes.len(), 3);
    }

    #[test]
    fn dag_build_sandwich_point() {
        let ast = PgaAst::SandwichPoint(
            Motor { dir: F32x4::from_array([1.,0.,0.,0.]), mom: F32x4::from_array([0.,0.,0.,0.]) },
            Point(F32x4::from_array([1.,2.,3.,1.])),
        );
        let dag = build_dag_from_ast(&ast, &empty_sym_table());
        assert_eq!(dag.nodes.len(), 3);
    }

    #[test]
    fn dag_topological_sort() {
        let ast = PgaAst::Wedge(
            Plane(F32x4::from_array([1.,0.,0.,0.])),
            Plane(F32x4::from_array([0.,1.,0.,0.])),
        );
        let dag = build_dag_from_ast(&ast, &empty_sym_table());
        let order = dag.topological_order();
        assert_eq!(order.len(), 3);
        // First two should be planes (no inputs), last should be wedge
        let wedge_idx = order.iter().position(|&id| {
            dag.get_node(id).map(|n| n.op == GeomOp::Wedge).unwrap_or(false)
        }).unwrap();
        assert_eq!(wedge_idx, 2); // wedge last
    }

    #[test]
    fn dag_build_all_variants() {
        let variants = vec![
            PgaAst::Wedge(Plane(F32x4::from_array([1.,0.,0.,0.])), Plane(F32x4::from_array([0.,1.,0.,0.]))),
            PgaAst::Vee(Point(F32x4::from_array([1.,0.,0.,1.])), Point(F32x4::from_array([0.,1.,0.,1.]))),
            PgaAst::SandwichPoint(Motor { dir: F32x4::from_array([1.,0.,0.,0.]), mom: F32x4::from_array([0.,0.,0.,0.]) }, Point(F32x4::from_array([0.,0.,0.,1.]))),
            PgaAst::SandwichPlane(Motor { dir: F32x4::from_array([1.,0.,0.,0.]), mom: F32x4::from_array([0.,0.,0.,0.]) }, Plane(F32x4::from_array([1.,0.,0.,0.]))),
            PgaAst::IntersectPlanePoint(Plane(F32x4::from_array([1.,0.,0.,0.])), Point(F32x4::from_array([0.,0.,0.,1.]))),
            PgaAst::PointLineIntersect(Point(F32x4::from_array([0.,0.,0.,1.])), Line { dir: F32x4::from_array([1.,0.,0.,0.]), mom: F32x4::from_array([0.,1.,0.,0.]) }),
            PgaAst::GeomProduct(Plane(F32x4::from_array([1.,0.,0.,0.])), Point(F32x4::from_array([0.,0.,0.,1.]))),
            PgaAst::Chain(vec![Motor { dir: F32x4::from_array([1.,0.,0.,0.]), mom: F32x4::from_array([0.,0.,0.,0.]) }]),
            PgaAst::MotorChain(vec![Motor { dir: F32x4::from_array([1.,0.,0.,0.]), mom: F32x4::from_array([0.,0.,0.,0.]) }]),
            PgaAst::Rotor(Motor { dir: F32x4::from_array([1.,0.,0.,0.]), mom: F32x4::from_array([0.,0.,0.,0.]) }),
            PgaAst::RedundancyMetric(Motor { dir: F32x4::from_array([1.,0.,0.,0.]), mom: F32x4::from_array([0.,0.,0.,0.]) }),
            PgaAst::SphereIntersectPlane(Point(F32x4::from_array([0.,0.,0.,1.])), 1.0, Plane(F32x4::from_array([0.,0.,1.,0.]))),
            PgaAst::SphereIntersectSphere(Point(F32x4::from_array([0.,0.,0.,1.])), 1.0, Point(F32x4::from_array([3.,0.,0.,1.])), 1.0),
            PgaAst::Projection(Plane(F32x4::from_array([1.,0.,0.,0.])), Plane(F32x4::from_array([0.,1.,0.,0.]))),
            PgaAst::Rejection(Plane(F32x4::from_array([1.,0.,0.,0.])), Plane(F32x4::from_array([0.,1.,0.,0.]))),
            PgaAst::Pseudoscalar(1.0),
            PgaAst::Line(Line { dir: F32x4::from_array([1.,0.,0.,0.]), mom: F32x4::from_array([0.,1.,0.,0.]) }),
        ];

        for ast in variants {
            let dag = build_dag_from_ast(&ast, &empty_sym_table());
            assert!(dag.nodes.len() >= 2, "AST variant should produce at least 2 nodes");
            let order = dag.topological_order();
            assert_eq!(order.len(), dag.nodes.len(), "Topological sort must include all nodes");
        }
    }
// }