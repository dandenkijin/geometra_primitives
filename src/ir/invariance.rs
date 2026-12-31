// Signal Invariance & Transient Annotation Pass
// Propagates stability classification through DAG for backend targeting
// Invariant = steady-state (static synaptic weights), Transient = dynamic (spike generation)

use crate::ir::dag::{GeomDag, GeomNode, GeomOp, Invariance};

/// Invariance propagation rules:
/// - Const nodes → Invariant
/// - Constructor ops (Rotor, Motor, Line) → Invariant
/// - Chain → Invariant iff ALL inputs Invariant
/// - GeomProd, Wedge, Vee, Sandwich, Intersect, SphereIntersect, Project, Reject
///   → Transient if ANY input Transient, else Invariant
/// - Pseudoscalar → Invariant (normalization of constant)
/// - RedundancyMetric → Invariant (motor metric)

pub fn annotate_invariance(dag: &mut GeomDag) {
    let order = dag.topological_order().unwrap_or_else(|e| {
        eprintln!("Warning: DAG topological sort failed: {}", e);
        Vec::new()
    });
    
    // First pass: compute invariance (immutable access)
    let mut invariances = Vec::new();
    for &nid in &order {
        let inv = if let Some(node) = dag.get_node(nid) {
            compute_invariance(node, dag)
        } else {
            Invariance::Transient // conservative default
        };
        invariances.push((nid, inv));
    }
    
    // Second pass: apply invariance (mutable access)
    for (nid, inv) in invariances {
        if let Some(node) = dag.get_node_mut(nid) {
            node.attrs.invariance = inv;
        }
    }
}

fn compute_invariance(node: &GeomNode, dag: &GeomDag) -> Invariance {
    match node.op {
        // Constant values are always invariant
        GeomOp::Const => Invariance::Invariant,
        
        // Constructors produce invariant structure from invariant inputs
        GeomOp::Rotor | GeomOp::Motor | GeomOp::Line => {
            all_inputs_invariant(node, dag)
        }
        
        // Chain of motors: invariant only if all motors invariant
        GeomOp::Chain => all_inputs_invariant(node, dag),
        
        // Binary geometric ops: transient propagates
        GeomOp::GeomProd | GeomOp::Wedge | GeomOp::Vee 
        | GeomOp::Sandwich | GeomOp::Intersect | GeomOp::SphereIntersect
        | GeomOp::Project | GeomOp::Reject => {
            any_input_transient(node, dag)
        }
        
        // Pseudoscalar normalization of invariant = invariant
        GeomOp::Pseudoscalar => all_inputs_invariant(node, dag),
        
        // Redundancy metric of motor
        GeomOp::RedundancyMetric => all_inputs_invariant(node, dag),
    }
}

fn all_inputs_invariant(node: &GeomNode, dag: &GeomDag) -> Invariance {
    for i in 0..node.inputs.len() {
        if let Some(in_id) = node.inputs[i] {
            if let Some(in_node) = dag.get_node(in_id) {
                if in_node.attrs.invariance == Invariance::Transient {
                    return Invariance::Transient;
                }
            } else {
                // Missing input = conservative transient
                return Invariance::Transient;
            }
        }
    }
    Invariance::Invariant
}

fn any_input_transient(node: &GeomNode, dag: &GeomDag) -> Invariance {
    for i in 0..node.inputs.len() {
        if let Some(in_id) = node.inputs[i] {
            if let Some(in_node) = dag.get_node(in_id) {
                if in_node.attrs.invariance == Invariance::Transient {
                    return Invariance::Transient;
                }
            } else {
                return Invariance::Transient;
            }
        }
    }
    Invariance::Invariant
}

/// Backend hint inference from invariance and op type
pub fn infer_backend_hint(node: &GeomNode) -> crate::ir::BackendHint {
    match (node.attrs.invariance, node.op) {
        (Invariance::Invariant, _) => crate::ir::BackendHint::Both,
        (Invariance::Transient, GeomOp::Chain | GeomOp::Sandwich) => crate::ir::BackendHint::Neuromorphic,
        (Invariance::Transient, _) => crate::ir::BackendHint::Classical,
    }
}

/// Latency class inference
pub fn infer_latency_class(node: &GeomNode) -> crate::ir::LatencyClass {
    match node.op {
        GeomOp::Const | GeomOp::Rotor | GeomOp::Motor | GeomOp::Line 
        | GeomOp::Pseudoscalar => crate::ir::LatencyClass::SingleCycle,
        GeomOp::GeomProd | GeomOp::Wedge | GeomOp::Vee 
        | GeomOp::Project | GeomOp::Reject | GeomOp::Intersect
        | GeomOp::RedundancyMetric | GeomOp::SphereIntersect => crate::ir::LatencyClass::SingleCycle,
        GeomOp::Chain => crate::ir::LatencyClass::MultiCycle,
        GeomOp::Sandwich => crate::ir::LatencyClass::MultiCycle,
    }
}

/// Enhanced annotation with backend hints and latency
pub fn annotate_full(dag: &mut GeomDag) {
    let order = dag.topological_order().unwrap_or_else(|e| {
        eprintln!("Warning: DAG topological sort failed: {}", e);
        Vec::new()
    });
    
    // First pass: compute all attributes (immutable access)
    let mut attrs = Vec::new();
    for &nid in &order {
        let (inv, backend, latency) = if let Some(node) = dag.get_node(nid) {
            let inv = compute_invariance(node, dag);
            let backend = infer_backend_hint(node);
            let latency = infer_latency_class(node);
            (inv, backend, latency)
        } else {
            (Invariance::Transient, crate::ir::BackendHint::Both, crate::ir::LatencyClass::SingleCycle)
        };
        attrs.push((nid, inv, backend, latency));
    }
    
    // Second pass: apply attributes (mutable access)
    for (nid, inv, backend, latency) in attrs {
        if let Some(node) = dag.get_node_mut(nid) {
            node.attrs.invariance = inv;
            node.attrs.backend = backend;
            node.attrs.latency = latency;
        }
    }
}
