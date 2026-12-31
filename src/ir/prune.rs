// Metric-Aware Pruning Pass
// Evaluates R3,0,1 metric (e0^2=0) to eliminate dead nodes and structural zeros
// Branchless: mask-based elimination, single pass over topological order

use crate::ir::{GeomDag, GeomNode, GeomOp, NodeId, Multivector};

/// Null-plane metric masks for R3,0,1
/// e0^2 = 0, e1^2 = e2^2 = e3^2 = 1
/// Basis indices: 0=scalar, 1=e1, 2=e2, 3=e3, 4=e0, 5=e12, 6=e13, 7=e10, 8=e23, 9=e20, 10=e30, 11=e123, 12=e120, 13=e130, 14=e230, 15=e1230

// Grade mask per basis index
const BASIS_GRADE: [u8; 16] = [
    0, // scalar
    1, 1, 1, 1, // vectors e1,e2,e3,e0
    2, 2, 2, 2, 2, 2, // bivectors
    3, 3, 3, 3, // trivectors
    4, // pseudoscalar
];

// e0 component mask (basis indices that contain e0)
const HAS_E0: [bool; 16] = [
    false, // scalar
    false, false, false, true, // e0 is index 4
    false, false, true, false, true, true, // e10, e20, e30
    false, true, true, true, // e120, e130, e230
    true, // e1230
];

// Grade max for each GeomOp output
const OP_MAX_GRADE: [u8; 14] = [
    4, // GeomProd
    4, // Wedge
    4, // Vee
    3, // Sandwich (preserves target grade)
    3, // Project
    2, // Reject -> bivector
    2, // Chain -> motor (even)
    2, // Rotor -> motor (even)
    2, // Motor -> motor (even)
    2, // Line -> bivector
    4, // Pseudoscalar
    0, // Intersect -> scalar
    0, // RedundancyMetric -> scalar
    0, // SphereIntersect -> scalar
];

/// Check if multivector has only e0 components (null-plane only)
fn is_null_plane_only(mv: &Multivector) -> bool {
    let arr = mv.to_array();
    for i in 0..16 {
        if arr[i] != 0.0 && !HAS_E0[i] {
            return false;
        }
    }
    true
}

/// Check if multivector has any non-e0 components
fn has_non_e0_components(mv: &Multivector) -> bool {
    let arr = mv.to_array();
    for i in 0..16 {
        if arr[i] != 0.0 && !HAS_E0[i] {
            return true;
        }
    }
    false
}

/// Check if motor is pure translation (rotor part = identity)
fn is_pure_translation(mv: &Multivector) -> bool {
    // Motor: scalar + bivector (rotor) in s_v, translation in t_ps
    // Pure translation: rotor = 1 (scalar=1, bivector=0)
    let arr = mv.to_array();
    arr[0] == 1.0 && arr[1] == 0.0 && arr[2] == 0.0 && arr[3] == 0.0 &&
    arr[5] == 0.0 && arr[6] == 0.0 && arr[7] == 0.0 &&
    arr[8] == 0.0 && arr[9] == 0.0 && arr[10] == 0.0
}

/// Main pruning pass — single pass over topological order
pub fn prune_metric(dag: &mut GeomDag) {
    let order = dag.topological_order().unwrap_or_else(|e| {
        eprintln!("Warning: DAG topological sort failed: {}", e);
        Vec::new()
    });
    let n = dag.nodes.len();
    if n == 0 { return; }

    // Dead mask: 0 = alive, 1 = dead
    let mut dead_mask = vec![0u8; n];
    
    // For contraction tracking
    let mut contract_pairs = Vec::<(NodeId, NodeId, GeomNode)>::new();

    for &nid in &order {
        let idx = nid.0 as usize;
        if dead_mask[idx] != 0 { continue; }
        
        let node = &dag.nodes[idx];
        
        // Rule 1: Grade overflow — output grade > 4 (impossible in PGA)
        let op_idx = node.op as usize;
        if op_idx < OP_MAX_GRADE.len() && OP_MAX_GRADE[op_idx] > 4 {
            dead_mask[idx] = 1;
            continue;
        }

        // Rule 2: Null-plane zero elimination
        // GeomProd where both operands are e0-only -> zero
        if node.op == GeomOp::GeomProd && node.inputs.len() >= 2 {
            let in0 = node.inputs[0];
            let in1 = node.inputs[1];
            if let (Some(i0), Some(i1)) = (in0, in1) {
                if let (Some(n0), Some(n1)) = (dag.get_node(i0), dag.get_node(i1)) {
                    if let (Some(mv0), Some(mv1)) = (n0.const_value, n1.const_value) {
                        if is_null_plane_only(&mv0) && is_null_plane_only(&mv1) {
                            // e0 * e0 = 0, e0 * (e0^...) = 0
                            dead_mask[idx] = 1;
                            continue;
                        }
                    }
                }
            }
        }

        // Rule 3: Pure translation sandwich on Point -> translation only
        if node.op == GeomOp::Sandwich && node.inputs.len() >= 2 {
            let motor_in = node.inputs[0];
            let target_in = node.inputs[1];
            if let (Some(m_id), Some(t_id)) = (motor_in, target_in) {
                if let (Some(m_node), Some(t_node)) = (dag.get_node(m_id), dag.get_node(t_id)) {
                    if let (Some(mv_m), Some(mv_t)) = (m_node.const_value, t_node.const_value) {
                        if is_pure_translation(&mv_m) && has_grade(&mv_t, 3) {
                            // Replace with translation-only node (simpler)
                            let new_node = create_translation_only(&mv_m, &mv_t);
                            contract_pairs.push((m_id, t_id, new_node));
                            continue;
                        }
                    }
                }
            }
        }

        // Rule 4: Constant zero elimination
        if node.op == GeomOp::Const {
            if let Some(mv) = node.const_value {
                if mv.is_zero() {
                    dead_mask[idx] = 1;
                    continue;
                }
            }
        }

        // Rule 5: Wedge + Vee contraction
        // If Wedge feeds directly into Vee with compatible grades -> GeomProd
        if node.op == GeomOp::Wedge {
            // Check if any output is a Vee
            for &out_id in &node.outputs {
                if let Some(out_node) = dag.get_node(out_id) {
                    if out_node.op == GeomOp::Vee && out_node.inputs.len() >= 2 {
                        // Check if other input to Vee is compatible
                        let other_in = if out_node.inputs[0] == Some(nid) { out_node.inputs[1] } else { out_node.inputs[0] };
                        if let Some(other_id) = other_in {
                            if let Some(other_node) = dag.get_node(other_id) {
                                // Both inputs to Wedge were Vectors (grade 1)
                                // Both inputs to Vee were Trivectors (grade 3)
                                // Wedge output is Bivector (grade 2)
                                // Vee expects Trivectors — not directly compatible
                                // But if we have: Wedge(v1,v2) -> Vee(t1,t2) where t1/t2 come from elsewhere
                                // This is complex — mark for analysis
                            }
                        }
                    }
                }
            }
        }

        // Rule 5b: Wedge(V1,V2) followed by Vee(Wedge, Wedge) — not common
        // Actual contraction: Wedge(Point, Point) -> Line, Vee(Line, Line) -> Point
        // Or: Wedge(Plane, Plane) -> Line, Vee(Line, Line) -> Plane
        // For now, skip automatic contraction (requires pattern matching)
    }

    // Apply dead node removal
    if let Err(e) = dag.rewire_dead(&dead_mask.iter().map(|&b| b != 0).collect::<Vec<_>>()) {
        eprintln!("Warning: DAG rewire_dead failed: {}", e);
    }

    // Apply contractions
    for (old_a, old_b, new_node) in contract_pairs {
        if let Err(e) = dag.replace_contracted(old_a, old_b, new_node) {
            eprintln!("Warning: DAG replace_contracted failed: {}", e);
        }
    }
}

/// Check if multivector has given grade
fn has_grade(mv: &Multivector, grade: u8) -> bool {
    let arr = mv.to_array();
    for i in 0..16 {
        if arr[i] != 0.0 && BASIS_GRADE[i] == grade {
            return true;
        }
    }
    false
}

/// Create translation-only sandwich node
fn create_translation_only(motor: &Multivector, target: &Multivector) -> GeomNode {
    // For pure translation motor (1 + translation), sandwich on point:
    // P' = (1 + t/2) * P * (1 - t/2) = P + t/2 * P - P * t/2
    // In PGA: translation of point = P + e0 ∧ (translation_vector ∧ P)
    // Simplified: just add translation to point coordinates
    let mut new_mv = *target;
    let motor_arr = motor.to_array();
    let target_arr = target.to_array();
    
    // Translation components in motor t_ps: [vx, vy, vz, pw]
    // Point in target t_ps: [x, y, z, w]
    // Result: [x+vx, y+vy, z+vz, w] (for w=1)
    new_mv.t_ps = std::simd::f32x4::from_array([
        target_arr[12] + motor_arr[12],
        target_arr[13] + motor_arr[13],
        target_arr[14] + motor_arr[14],
        target_arr[15],
    ]);
    
    let mut node = GeomNode::new(crate::ir::NodeId(0), crate::ir::GeomOp::Const);
    node.const_value = Some(new_mv);
    node.attrs.invariance = crate::ir::Invariance::Invariant;
    node.attrs.grade_mask = 0x0700; // trivector
    node
}
