// Neuromorphic Mesh Backend Lowering
// Event-driven SNN / memristor substrate code generation
// Invariant → static synaptic weights, Transient → LIF neurons with spike timing

use crate::ir::dag::{GeomDag, GeomNode, GeomOp, NodeId, Invariance, LatencyClass, BackendHint};
use crate::ir::multivector::Multivector;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NeuronId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LifParams {
    pub tau_m: f32,      // Membrane time constant (ms)
    pub v_th: f32,       // Spike threshold
    pub v_reset: f32,    // Reset potential
    pub v_rest: f32,     // Resting potential
    pub r_mem: f32,      // Membrane resistance
}

impl Default for LifParams {
    fn default() -> Self {
        Self {
            tau_m: 20.0,    // 20ms
            v_th: 1.0,
            v_reset: 0.0,
            v_rest: 0.0,
            r_mem: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpikeWindow {
    pub neuron: NeuronId,
    pub t_start: u32,   // Simulation timesteps
    pub t_end: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SynapticWeight {
    pub src: NeuronId,
    pub dst: NeuronId,
    pub weight: f32,      // Static weight (for Invariant)
    pub delay: u32,       // Synaptic delay (timesteps)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NeuromorphicIR {
    pub neurons: Vec<(NeuronId, LifParams)>,
    pub static_weights: Vec<SynapticWeight>,      // Invariant connections
    pub dynamic_weights: Vec<SynapticWeight>,     // Transient connections (plastic)
    pub spike_windows: Vec<SpikeWindow>,
    pub input_neurons: Vec<NeuronId>,              // External inputs
    pub output_neurons: Vec<NeuronId>,             // Readout
    pub adjacency: Vec<(NeuronId, NeuronId)>,      // src -> dst
}

/// Routing pattern for each GeomOp in neuromorphic substrate
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutingPattern {
    Convergent,   // Multiple inputs → single output (Sandwich, Intersect)
    Divergent,    // Single input → multiple outputs (Rotor, Motor)
    Pairwise,     // Two inputs → one output (GeomProd, Wedge, Vee)
    Chain,        // Sequential (Chain)
    Broadcast,    // Const → many (Const)
    Identity,     // Pass-through
}

fn routing_pattern(op: GeomOp) -> RoutingPattern {
    match op {
        GeomOp::Sandwich | GeomOp::Intersect | GeomOp::SphereIntersect
        | GeomOp::Project | GeomOp::Reject => RoutingPattern::Convergent,
        GeomOp::Rotor | GeomOp::Motor | GeomOp::Line => RoutingPattern::Divergent,
        GeomOp::GeomProd | GeomOp::Wedge | GeomOp::Vee
        | GeomOp::RedundancyMetric => RoutingPattern::Pairwise,
        GeomOp::Chain => RoutingPattern::Chain,
        GeomOp::Const => RoutingPattern::Broadcast,
        GeomOp::Pseudoscalar => RoutingPattern::Identity,
    }
}

/// Lower GeomDag to NeuromorphicIR
pub fn lower_dag_to_neuromorphic(dag: &GeomDag) -> NeuromorphicIR {
    let mut ir = NeuromorphicIR::default();
    let order = dag.topological_order().unwrap_or_else(|e| {
        eprintln!("Warning: DAG topological sort failed: {}", e);
        Vec::new()
    });
    let mut node_to_neuron: Vec<NeuronId> = Vec::new();
    let mut next_neuron_id = 0u32;

    // Phase 1: Allocate neurons for each node
    for &nid in &order {
        if let Some(node) = dag.get_node(nid) {
            let pattern = routing_pattern(node.op);
            let neuron_count = match pattern {
                RoutingPattern::Convergent => 1,      // One output neuron
                RoutingPattern::Divergent => 4,       // 4 output lanes (f32x4 lanes)
                RoutingPattern::Pairwise => 1,        // One output neuron
                RoutingPattern::Chain => node.inputs.len(), // One per motor
                RoutingPattern::Broadcast => 4,       // 4 lanes of constant
                RoutingPattern::Identity => 1,
            };
            
            let base_id = NeuronId(next_neuron_id);
            // Ensure capacity for this node index
            while node_to_neuron.len() <= nid.0 as usize {
                node_to_neuron.push(NeuronId(0));
            }
            node_to_neuron[nid.0 as usize] = base_id;
            next_neuron_id += neuron_count as u32;
            
            // Create LIF parameters based on invariance and op
            for i in 0..neuron_count {
                let params = lif_params_for(node, i);
                ir.neurons.push((NeuronId(base_id.0 + i as u32), params));
            }
            
            // Track I/O
            if node.inputs.len() == 0 {
                for i in 0..neuron_count {
                    ir.input_neurons.push(NeuronId(base_id.0 + i as u32));
                }
            }
            if dag.get_node(nid).map(|n| n.outputs.is_empty()).unwrap_or(false) {
                for i in 0..neuron_count {
                    ir.output_neurons.push(NeuronId(base_id.0 + i as u32));
                }
            }
        }
    }

    // Phase 2: Create synaptic connections (edges → weights)
    for &nid in &order {
        if let Some(node) = dag.get_node(nid) {
            let dst_base = node_to_neuron[nid.0 as usize];
            let pattern = routing_pattern(node.op);
            
            for (input_idx, &src_id) in node.inputs.iter().enumerate() {
                if input_idx >= node.inputs.len() { break; }
                if let Some(src_id) = src_id {
                    if let Some(src_node) = dag.get_node(src_id) {
                        let src_base = node_to_neuron[src_id.0 as usize];
                        let weight = compute_synaptic_weight(src_node, node, input_idx);
                        let is_static = src_node.attrs.invariance == Invariance::Invariant 
                                     && node.attrs.invariance == Invariance::Invariant;
                        
                        // Create connections based on routing pattern
                        match pattern {
                            RoutingPattern::Pairwise => {
                                // Both inputs connect to single output
                                ir.adjacency.push((src_base, dst_base));
                                if is_static {
                                    ir.static_weights.push(SynapticWeight {
                                        src: src_base, dst: dst_base, weight, delay: 1
                                    });
                                } else {
                                    ir.dynamic_weights.push(SynapticWeight {
                                        src: src_base, dst: dst_base, weight, delay: 1
                                    });
                                }
                            }
                            RoutingPattern::Convergent => {
                                // Multiple inputs converge
                                ir.adjacency.push((src_base, dst_base));
                                if is_static {
                                    ir.static_weights.push(SynapticWeight {
                                        src: src_base, dst: dst_base, weight, delay: 1
                                    });
                                } else {
                                    ir.dynamic_weights.push(SynapticWeight {
                                        src: src_base, dst: dst_base, weight, delay: 1
                                    });
                                }
                            }
                            RoutingPattern::Divergent => {
                                // Source fans out to 4 output lanes
                                for i in 0..4 {
                                    ir.adjacency.push((src_base, NeuronId(dst_base.0 + i)));
                                    if is_static {
                                        ir.static_weights.push(SynapticWeight {
                                            src: src_base, 
                                            dst: NeuronId(dst_base.0 + i), 
                                            weight, 
                                            delay: 1
                                        });
                                    }
                                }
                            }
                            RoutingPattern::Chain => {
                                // Sequential chain connections
                                ir.adjacency.push((src_base, dst_base));
                                if is_static {
                                    ir.static_weights.push(SynapticWeight {
                                        src: src_base, dst: dst_base, weight, delay: 1
                                    });
                                }
                            }
                            RoutingPattern::Broadcast => {
                                // Const fans out to all dependents
                                ir.adjacency.push((src_base, dst_base));
                                if is_static {
                                    ir.static_weights.push(SynapticWeight {
                                        src: src_base, dst: dst_base, weight, delay: 0
                                    });
                                }
                            }
                            RoutingPattern::Identity => {
                                ir.adjacency.push((src_base, dst_base));
                            }
                        }
                    }
                }
            }
        }
    }

    // Phase 3: Assign spike windows for transient neurons
    assign_spike_windows(&mut ir, &dag, &node_to_neuron[..], &order);

    ir
}

fn lif_params_for(node: &GeomNode, lane: usize) -> LifParams {
    let mut params = LifParams::default();
    
    match (node.attrs.invariance, node.op) {
        (Invariance::Invariant, _) => {
            // Invariant: infinite tau (no leak), threshold never reached
            // Implemented as static weight — no neuron needed
            // But we still allocate for uniformity
            params.tau_m = f32::INFINITY;
            params.v_th = f32::INFINITY;
        }
        (Invariance::Transient, GeomOp::Chain | GeomOp::Sandwich) => {
            // Multi-cycle ops: slower dynamics
            params.tau_m = 50.0;
            params.v_th = 0.5;
        }
        (Invariance::Transient, _) => {
            // Single-cycle ops: fast
            params.tau_m = 10.0;
            params.v_th = 1.0;
        }
    }
    
    params
}

fn compute_synaptic_weight(src: &GeomNode, dst: &GeomNode, input_idx: usize) -> f32 {
    // Weight based on geometric operation semantics
    match (src.op, dst.op) {
        (GeomOp::Const, GeomOp::GeomProd) => 1.0,
        (GeomOp::Const, GeomOp::Wedge) => 1.0,
        (GeomOp::Const, GeomOp::Vee) => 1.0,
        (GeomOp::Const, GeomOp::Sandwich) => 1.0,
        (GeomOp::Const, GeomOp::Intersect) => 1.0,
        (GeomOp::Const, GeomOp::Chain) => 1.0,
        (GeomOp::Const, _) => 1.0,
        
        (_, GeomOp::Sandwich) => 1.0,
        (_, GeomOp::Chain) => 1.0,
        (_, GeomOp::GeomProd) => 1.0,
        (_, GeomOp::Wedge) => 1.0,
        (_, GeomOp::Vee) => 1.0,
        (_, GeomOp::Intersect) => 1.0,
        (_, GeomOp::SphereIntersect) => 1.0,
        (_, GeomOp::Project) => 1.0,
        (_, GeomOp::Reject) => 1.0,
        (_, GeomOp::RedundancyMetric) => 1.0,
        (_, GeomOp::Rotor) => 1.0,
        (_, GeomOp::Motor) => 1.0,
        (_, GeomOp::Line) => 1.0,
        (_, GeomOp::Pseudoscalar) => 1.0,
        
        // Catch-all for any unhandled combination
        _ => 1.0,
    }
}

fn assign_spike_windows(
    ir: &mut NeuromorphicIR, 
    dag: &GeomDag, 
    node_to_neuron: &[NeuronId], 
    order: &[NodeId]
) {
    // Topological level = spike window start time
    let mut level = Vec::new();
    
    for &nid in order {
        if let Some(node) = dag.get_node(nid) {
            // Ensure level vector has capacity for this node index
            while level.len() <= nid.0 as usize {
                level.push(0);
            }
            let max_pred_level = node.inputs.iter()
                .filter_map(|&id| id)
                .map(|pred| level[pred.0 as usize])
                .max()
                .unwrap_or(0);
            
            let this_level = max_pred_level + latency_cycles(node.op);
            level[nid.0 as usize] = this_level;
            
            let base = node_to_neuron[nid.0 as usize];
            let neuron_count = match routing_pattern(node.op) {
                RoutingPattern::Divergent => 4,
                RoutingPattern::Broadcast => 4,
                _ => 1,
            };
            
            for i in 0..neuron_count {
                ir.spike_windows.push(SpikeWindow {
                    neuron: NeuronId(base.0 + i),
                    t_start: this_level,
                    t_end: this_level + duration_cycles(node.op),
                });
            }
        }
    }
}

fn latency_cycles(op: GeomOp) -> u32 {
    match op {
        GeomOp::Const => 0,
        GeomOp::Rotor | GeomOp::Motor | GeomOp::Line 
        | GeomOp::Pseudoscalar => 1,
        GeomOp::GeomProd | GeomOp::Wedge | GeomOp::Vee
        | GeomOp::Intersect | GeomOp::RedundancyMetric
        | GeomOp::SphereIntersect | GeomOp::Project | GeomOp::Reject => 1,
        GeomOp::Sandwich => 2,
        GeomOp::Chain => 4, // sequential
    }
}

fn duration_cycles(op: GeomOp) -> u32 {
    match op {
        GeomOp::Chain => 4,
        GeomOp::Sandwich => 2,
        _ => 1,
    }
}

