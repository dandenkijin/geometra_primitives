// HIR — High-Level Domain IR (pure algebraic, zero hardware awareness)
// Builds on existing GeomDag/GeomOp from dag.rs, provides SSA interface for MIR lowering

use crate::ir::dag::{GeomDag, GeomNode, GeomOp, NodeId, NodeAttrs};
use crate::ir::multivector::Multivector;
use crate::parser::ast::PgaAst;
use crate::parser::symbol_table::SymbolTable;
use std::collections::HashMap;

/// SSA value identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ValueId(pub u32);

impl ValueId {
    pub fn new(id: u32) -> Self { Self(id) }
}

/// Basic block identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockId(pub u32);

impl BlockId {
    pub fn new(id: u32) -> Self { Self(id) }
}

/// HIR operation — pure algebraic, mirrors GeomOp but with explicit SSA values
#[derive(Debug, Clone, PartialEq)]
pub enum HirOp {
    // Multivector arithmetic
    GeomProd { dst: ValueId, lhs: ValueId, rhs: ValueId },
    Wedge { dst: ValueId, lhs: ValueId, rhs: ValueId },
    Vee { dst: ValueId, lhs: ValueId, rhs: ValueId },

    // Motor/Rotor operations
    Sandwich { dst: ValueId, motor: ValueId, target: ValueId },
    RotorFromBivector { dst: ValueId, bivector: ValueId, angle: ValueId },
    MotorFromLineAngle { dst: ValueId, line: ValueId, angle: ValueId, translation: ValueId },
    MotorChain { dst: ValueId, motors: Vec<ValueId> },

    // Projection/Rejection
    Project { dst: ValueId, target: ValueId, onto: ValueId },
    Reject { dst: ValueId, target: ValueId, from: ValueId },

    // Intersection/Meet
    IntersectPlanes { dst: ValueId, lhs: ValueId, rhs: ValueId },
    IntersectSpherePlane { dst: ValueId, sphere: ValueId, plane: ValueId },
    IntersectSphereSphere { dst: ValueId, lhs: ValueId, rhs: ValueId },

    // Metrics
    RedundancyMetric { dst: ValueId, motor: ValueId },

    // Constants & construction
    ConstMultivector { dst: ValueId, value: Multivector },
    MakePlane { dst: ValueId, a: ValueId, b: ValueId, c: ValueId, d: ValueId },
    MakePoint { dst: ValueId, x: ValueId, y: ValueId, z: ValueId, w: ValueId },
    MakeLine { dst: ValueId, dir: ValueId, mom: ValueId },
    MakeMotor { dst: ValueId, dir: ValueId, mom: ValueId },

    // Control flow (lowered to predication in MIR)
    If { cond: ValueId, then_block: BlockId, else_block: BlockId },
}

/// HIR block
#[derive(Debug, Clone)]
pub struct HirBlock {
    pub id: BlockId,
    pub ops: Vec<HirOp>,
    pub terminator: Option<HirTerminator>,
}

/// HIR terminator (branch, return)
#[derive(Debug, Clone, PartialEq)]
pub enum HirTerminator {
    Return(Option<ValueId>),
    Branch(BlockId),
    CondBranch { cond: ValueId, then_block: BlockId, else_block: BlockId },
}

/// HIR types — purely algebraic
#[derive(Debug, Clone, PartialEq)]
pub enum HirType {
    Multivector,  // 16-coefficient R³,⁰,¹ PGA
    Scalar,       // f32
    Plane,        // Grade-1 (4 components)
    Point,        // Grade-3 (4 components)
    Line,         // Grade-2 (6 components)
    Motor,        // Even subalgebra (8 components)
    Rotor,        // Even subalgebra, pure rotation (8 components)
}

/// HIR module
#[derive(Debug, Clone)]
pub struct HirModule {
    pub blocks: Vec<HirBlock>,
    pub entry: BlockId,
    pub value_types: HashMap<ValueId, HirType>,
}

impl HirModule {
    /// Get blocks in topological order
    pub fn blocks_in_order(&self) -> &[HirBlock] {
        &self.blocks
    }

    /// Pretty-print for debugging/snapshot tests
    pub fn pretty_print(&self) -> String {
        let mut out = String::new();
        out.push_str("HirModule {\n");
        out.push_str(&format!("  entry: {:?}\n", self.entry));
        for block in &self.blocks {
            out.push_str(&format!("  Block {:?}:\n", block.id));
            for op in &block.ops {
                out.push_str(&format!("    {:?}\n", op));
            }
            if let Some(term) = &block.terminator {
                out.push_str(&format!("    terminator: {:?}\n", term));
            }
        }
        out.push_str("}\n");
        out
    }
}

/// Build HIR from existing AST/DAG pipeline
pub fn build_hir_from_ast(ast: &PgaAst, sym_table: &SymbolTable) -> HirModule {
    // Reuse existing: build_dag_from_ast -> prune_metric -> annotate_full
    let mut dag = crate::ir::dag::build_dag_from_ast(ast, sym_table);
    crate::ir::prune::prune_metric(&mut dag);
    crate::ir::invariance::annotate_full(&mut dag);

    // Convert GeomDag -> HirModule (SSA form)
    dag_to_hir(&dag)
}

/// Convert GeomDag to HirModule in SSA form
fn dag_to_hir(dag: &GeomDag) -> HirModule {
    let mut hir = HirModule {
        blocks: Vec::new(),
        entry: BlockId(0),
        value_types: HashMap::new(),
    };

    let mut value_id_counter = 0u32;
    let mut node_to_value = HashMap::new();

    // Single block for now (DAG is acyclic)
    let mut block = HirBlock {
        id: BlockId(0),
        ops: Vec::new(),
        terminator: Some(HirTerminator::Return(None)),
    };

    // Topological order traversal
    let ordered = dag.topological_order().unwrap_or_else(|e| {
        eprintln!("Warning: DAG topological sort failed: {}", e);
        Vec::new()
    });
    for node_id in ordered {
        if let Some(node) = dag.get_node(node_id) {
            let dst = ValueId(value_id_counter);
            value_id_counter += 1;

            // Map GeomOp to HirOp
            let hir_op = match node.op {
                GeomOp::GeomProd => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::GeomProd { dst, lhs: inputs[0], rhs: inputs[1] }
                    } else {
                        continue; // Skip malformed
                    }
                }
                GeomOp::Wedge => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::Wedge { dst, lhs: inputs[0], rhs: inputs[1] }
                    } else {
                        continue;
                    }
                }
                GeomOp::Vee => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::Vee { dst, lhs: inputs[0], rhs: inputs[1] }
                    } else {
                        continue;
                    }
                }
                GeomOp::Sandwich => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::Sandwich { dst, motor: inputs[0], target: inputs[1] }
                    } else {
                        continue;
                    }
                }
                GeomOp::Project => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::Project { dst, target: inputs[0], onto: inputs[1] }
                    } else {
                        continue;
                    }
                }
                GeomOp::Reject => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::Reject { dst, target: inputs[0], from: inputs[1] }
                    } else {
                        continue;
                    }
                }
                GeomOp::Chain => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    HirOp::MotorChain { dst, motors: inputs }
                }
                GeomOp::Rotor => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::RotorFromBivector { dst, bivector: inputs[0], angle: inputs[1] }
                    } else {
                        continue;
                    }
                }
                GeomOp::Motor => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::MotorFromLineAngle { dst, line: inputs[0], angle: inputs[1], translation: inputs.get(2).copied().unwrap_or(ValueId(0)) }
                    } else {
                        continue;
                    }
                }
                GeomOp::Line => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::MakeLine { dst, dir: inputs[0], mom: inputs[1] }
                    } else {
                        continue;
                    }
                }
                GeomOp::Intersect => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::IntersectPlanes { dst, lhs: inputs[0], rhs: inputs[1] }
                    } else {
                        continue;
                    }
                }
                GeomOp::RedundancyMetric => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 1 {
                        HirOp::RedundancyMetric { dst, motor: inputs[0] }
                    } else {
                        continue;
                    }
                }
                GeomOp::SphereIntersect => {
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 2 {
                        HirOp::IntersectSphereSphere { dst, lhs: inputs[0], rhs: inputs[1] }
                    } else {
                        continue;
                    }
                }
                GeomOp::Const => {
                    if let Some(mv) = node.const_value {
                        hir.value_types.insert(dst, HirType::Multivector);
                        block.ops.push(HirOp::ConstMultivector { dst, value: mv });
                        node_to_value.insert(node_id, dst);
                        continue;
                    } else {
                        continue;
                    }
                }
                GeomOp::Pseudoscalar => {
                    // Pseudoscalar normalization - treat as unary op
                    let inputs = get_inputs(node, &node_to_value, &dag);
                    if inputs.len() >= 1 {
                        // For now, treat as identity
                        HirOp::ConstMultivector { dst, value: Multivector::default() }
                    } else {
                        continue;
                    }
                }
                GeomOp::Wedge | GeomOp::Vee | GeomOp::Sandwich | GeomOp::Project
                | GeomOp::Reject | GeomOp::Chain | GeomOp::Rotor | GeomOp::Motor
                | GeomOp::Line | GeomOp::Intersect | GeomOp::RedundancyMetric
                | GeomOp::SphereIntersect | GeomOp::Const | GeomOp::Pseudoscalar
                | GeomOp::GeomProd => {
                    // Already handled above
                    continue;
                }
            };

            // Record value type based on operation
            hir.value_types.insert(dst, infer_hir_type(&hir_op));
            block.ops.push(hir_op);
            node_to_value.insert(node_id, dst);
        }
    }

    hir.blocks.push(block);
    hir
}

fn get_inputs(node: &GeomNode, node_to_value: &HashMap<NodeId, ValueId>, dag: &GeomDag) -> Vec<ValueId> {
    node.inputs
        .iter()
        .flatten()
        .filter_map(|&input_id| node_to_value.get(&input_id).copied())
        .collect()
}

fn infer_hir_type(op: &HirOp) -> HirType {
    match op {
        HirOp::ConstMultivector { .. }
        | HirOp::GeomProd { .. }
        | HirOp::Wedge { .. }
        | HirOp::Vee { .. }
        | HirOp::Sandwich { .. }
        | HirOp::MotorChain { .. }
        | HirOp::MakeMotor { .. } => HirType::Multivector,
        HirOp::RotorFromBivector { .. } => HirType::Rotor,
        HirOp::MotorFromLineAngle { .. } => HirType::Motor,
        HirOp::MakePlane { .. } => HirType::Plane,
        HirOp::MakePoint { .. } => HirType::Point,
        HirOp::MakeLine { .. } => HirType::Line,
        HirOp::Project { .. } | HirOp::Reject { .. } => HirType::Multivector,
        HirOp::IntersectPlanes { .. } => HirType::Line,
        HirOp::IntersectSpherePlane { .. } | HirOp::IntersectSphereSphere { .. } => HirType::Scalar,
        HirOp::RedundancyMetric { .. } => HirType::Scalar,
        HirOp::If { .. } => HirType::Scalar,
    }
}

/// HIR passes — all pure algebraic, zero target awareness
pub mod passes {
    use super::*;
    use std::collections::HashSet;

    /// Constant folding — evaluate known constants
    pub fn constant_folding(hir: &mut HirModule) -> bool {
        let mut changed = false;
        let mut const_values = HashMap::new();

        // First pass: collect constant values
        for block in &hir.blocks {
            for op in &block.ops {
                if let HirOp::ConstMultivector { dst, value } = op {
                    const_values.insert(*dst, *value);
                }
            }
        }

        // Second pass: substitute constants
        for block in &mut hir.blocks {
            for op in &mut block.ops {
                match op {
                    HirOp::GeomProd { lhs, rhs, .. }
                    | HirOp::Wedge { lhs, rhs, .. }
                    | HirOp::Vee { lhs, rhs, .. }
                    | HirOp::IntersectPlanes { lhs, rhs, .. }
                    | HirOp::IntersectSphereSphere { lhs, rhs, .. } => {
                        // If both operands are constants, could fold
                        // For now, just track
                        let _ = (lhs, rhs);
                    }
                    HirOp::Sandwich { motor, target, .. } => {
                        let _ = (motor, target);
                    }
                    HirOp::Project { target, onto, .. } => {
                        let _ = (target, onto);
                    }
                    HirOp::Reject { target, from, .. } => {
                        let _ = (target, from);
                    }
                    _ => {}
                }
            }
        }
        changed
    }

    /// Algebraic simplification — apply PGA identities
    pub fn algebraic_simplification(hir: &mut HirModule) -> bool {
        // TODO: Implement PGA identities:
        // - GeomProd(a, 1) -> a
        // - Wedge(a, a) -> 0
        // - Sandwich(Rotor(0), x) -> x
        // - MotorChain([m]) -> m
        // - RedundancyMetric(Motor{dir: [1,0,0,0], mom: 0}) -> 1.0
        false
    }

    /// Dead code elimination — remove unused values, unreachable blocks
    pub fn dead_code_elimination(hir: &mut HirModule) -> bool {
        let mut used = HashSet::new();

        // Mark terminator returns as used.
        // Return(None) means "no explicit return value" — conservatively keep
        // all operations since we cannot determine which values are needed.
        for block in &hir.blocks {
            match &block.terminator {
                Some(HirTerminator::Return(Some(val))) => {
                    used.insert(*val);
                }
                Some(HirTerminator::Return(None)) => {
                    // Conservatively mark all destination values in this block as used
                    for op in &block.ops {
                        let dst = match op {
                            HirOp::GeomProd { dst, .. }
                            | HirOp::Wedge { dst, .. }
                            | HirOp::Vee { dst, .. }
                            | HirOp::Sandwich { dst, .. }
                            | HirOp::RotorFromBivector { dst, .. }
                            | HirOp::MotorFromLineAngle { dst, .. }
                            | HirOp::MotorChain { dst, .. }
                            | HirOp::Project { dst, .. }
                            | HirOp::Reject { dst, .. }
                            | HirOp::IntersectPlanes { dst, .. }
                            | HirOp::IntersectSpherePlane { dst, .. }
                            | HirOp::IntersectSphereSphere { dst, .. }
                            | HirOp::RedundancyMetric { dst, .. }
                            | HirOp::ConstMultivector { dst, .. }
                            | HirOp::MakePlane { dst, .. }
                            | HirOp::MakePoint { dst, .. }
                            | HirOp::MakeLine { dst, .. }
                            | HirOp::MakeMotor { dst, .. }
                            | HirOp::If { cond: dst, .. } => *dst,
                        };
                        used.insert(dst);
                    }
                }
                Some(HirTerminator::Branch(_)) | Some(HirTerminator::CondBranch { .. }) | None => {
                    // Branches and missing terminators: mark all destinations as used
                    // since control flow may reach any of them
                    for op in &block.ops {
                        let dst = match op {
                            HirOp::GeomProd { dst, .. }
                            | HirOp::Wedge { dst, .. }
                            | HirOp::Vee { dst, .. }
                            | HirOp::Sandwich { dst, .. }
                            | HirOp::RotorFromBivector { dst, .. }
                            | HirOp::MotorFromLineAngle { dst, .. }
                            | HirOp::MotorChain { dst, .. }
                            | HirOp::Project { dst, .. }
                            | HirOp::Reject { dst, .. }
                            | HirOp::IntersectPlanes { dst, .. }
                            | HirOp::IntersectSpherePlane { dst, .. }
                            | HirOp::IntersectSphereSphere { dst, .. }
                            | HirOp::RedundancyMetric { dst, .. }
                            | HirOp::ConstMultivector { dst, .. }
                            | HirOp::MakePlane { dst, .. }
                            | HirOp::MakePoint { dst, .. }
                            | HirOp::MakeLine { dst, .. }
                            | HirOp::MakeMotor { dst, .. }
                            | HirOp::If { cond: dst, .. } => *dst,
                        };
                        used.insert(dst);
                    }
                }
            }
        }

        // Backward pass: mark operands of used ops as used
        let mut changed = true;
        while changed {
            changed = false;
            for block in &hir.blocks {
                for op in &block.ops {
                    let dst = match op {
                        HirOp::GeomProd { dst, .. }
                        | HirOp::Wedge { dst, .. }
                        | HirOp::Vee { dst, .. }
                        | HirOp::Sandwich { dst, .. }
                        | HirOp::RotorFromBivector { dst, .. }
                        | HirOp::MotorFromLineAngle { dst, .. }
                        | HirOp::MotorChain { dst, .. }
                        | HirOp::Project { dst, .. }
                        | HirOp::Reject { dst, .. }
                        | HirOp::IntersectPlanes { dst, .. }
                        | HirOp::IntersectSpherePlane { dst, .. }
                        | HirOp::IntersectSphereSphere { dst, .. }
                        | HirOp::RedundancyMetric { dst, .. }
                        | HirOp::ConstMultivector { dst, .. }
                        | HirOp::MakePlane { dst, .. }
                        | HirOp::MakePoint { dst, .. }
                        | HirOp::MakeLine { dst, .. }
                        | HirOp::MakeMotor { dst, .. }
                        | HirOp::ConstMultivector { dst, .. }
                        | HirOp::If { cond: dst, .. } => *dst,
                    };

                    if used.contains(&dst) {
                        // Mark operands as used
                        match op {
                            HirOp::GeomProd { lhs, rhs, .. }
                            | HirOp::Wedge { lhs, rhs, .. }
                            | HirOp::Vee { lhs, rhs, .. }
                            | HirOp::IntersectPlanes { lhs, rhs, .. }
                            | HirOp::IntersectSphereSphere { lhs, rhs, .. } => {
                                if used.insert(*lhs) || used.insert(*rhs) {
                                    changed = true;
                                }
                            }
                            HirOp::Sandwich { motor, target, .. } => {
                                if used.insert(*motor) || used.insert(*target) {
                                    changed = true;
                                }
                            }
                            HirOp::Project { target, onto, .. } => {
                                if used.insert(*target) || used.insert(*onto) {
                                    changed = true;
                                }
                            }
                            HirOp::Reject { target, from, .. } => {
                                if used.insert(*target) || used.insert(*from) {
                                    changed = true;
                                }
                            }
                            HirOp::RotorFromBivector { bivector, angle, .. } => {
                                if used.insert(*bivector) || used.insert(*angle) {
                                    changed = true;
                                }
                            }
                            HirOp::MotorFromLineAngle { line, angle, translation, .. } => {
                                if used.insert(*line) || used.insert(*angle) || used.insert(*translation) {
                                    changed = true;
                                }
                            }
                            HirOp::MotorChain { motors, .. } => {
                                for m in motors {
                                    if used.insert(*m) { changed = true; }
                                }
                            }
                            HirOp::If { cond, .. } => {
                                if used.insert(*cond) { changed = true; }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        // Remove unused ops
        for block in &mut hir.blocks {
            let initial_len = block.ops.len();
            block.ops.retain(|op| {
                let dst = match op {
                    HirOp::GeomProd { dst, .. }
                    | HirOp::Wedge { dst, .. }
                    | HirOp::Vee { dst, .. }
                    | HirOp::Sandwich { dst, .. }
                    | HirOp::RotorFromBivector { dst, .. }
                    | HirOp::MotorFromLineAngle { dst, .. }
                    | HirOp::MotorChain { dst, .. }
                    | HirOp::Project { dst, .. }
                    | HirOp::Reject { dst, .. }
                    | HirOp::IntersectPlanes { dst, .. }
                    | HirOp::IntersectSpherePlane { dst, .. }
                    | HirOp::IntersectSphereSphere { dst, .. }
                    | HirOp::RedundancyMetric { dst, .. }
                    | HirOp::ConstMultivector { dst, .. }
                    | HirOp::MakePlane { dst, .. }
                    | HirOp::MakePoint { dst, .. }
                    | HirOp::MakeLine { dst, .. }
                    | HirOp::MakeMotor { dst, .. }
                    | HirOp::If { cond: dst, .. } => *dst,
                };
                used.contains(&dst)
            });
            if block.ops.len() != initial_len {
                changed = true;
            }
        }

        changed
    }

    /// Canonicalization — sort commutative operands only.
    ///
    /// In PGA R(3,0,1), only IntersectPlanes and IntersectSphereSphere are commutative.
    /// GeomProd is NOT commutative (a*b ≠ b*a), Wedge is anti-commutative (a∧b = -b∧a),
    /// and Vee is not commutative. Swapping operands for these ops would change semantics.
    pub fn canonicalization(hir: &mut HirModule) -> bool {
        let mut changed = false;
        for block in &mut hir.blocks {
            for op in &mut block.ops {
                match op {
                    HirOp::IntersectPlanes { lhs, rhs, .. }
                    | HirOp::IntersectSphereSphere { lhs, rhs, .. } => {
                        if lhs.0 > rhs.0 {
                            std::mem::swap(lhs, rhs);
                            changed = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        changed
    }

    /// Grade validation — verify type consistency
    pub fn grade_validation(hir: &HirModule) -> Result<(), String> {
        // TODO: Implement grade checking
        // e.g., Wedge expects vectors -> bivector
        // GeomProd accepts any multivectors
        Ok(())
    }

    /// Run all HIR passes in order
    pub fn run_all_passes(hir: &mut HirModule) {
        constant_folding(hir);
        algebraic_simplification(hir);
        dead_code_elimination(hir);
        canonicalization(hir);
        let _ = grade_validation(hir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hir_types() {
        let _ = HirType::Multivector;
        let _ = HirType::Scalar;
        let _ = HirType::Plane;
        let _ = HirType::Point;
        let _ = HirType::Line;
        let _ = HirType::Motor;
        let _ = HirType::Rotor;
    }

    #[test]
    fn test_hir_module_pretty_print() {
        let hir = HirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
        };
        let out = hir.pretty_print();
        assert!(out.contains("HirModule"));
    }
}
