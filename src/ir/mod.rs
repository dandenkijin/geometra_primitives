// Core IR Layer: Atomic Multivector Tokens, DAG Topology, Metric-Aware Pruning, Dual Lowering
// 
// This module provides the unified intermediate representation for Geometra,
// abstracting geometric operations as 16-coefficient Multivector tokens
// flowing through a pure dataflow DAG, with metric-aware pruning and
// signal invariance annotation for dual backend targeting.

pub mod multivector;
pub mod dag;
pub mod prune;
pub mod invariance;
pub mod lower_classical;
pub mod lower_neuromorphic;
pub mod backend;

pub use multivector::Multivector;
pub use dag::{GeomDag, GeomNode, GeomEdge, GeomOp, NodeId, Invariance, LatencyClass, BackendHint, NodeAttrs, build_dag_from_ast};
pub use prune::prune_metric;
pub use invariance::{annotate_invariance, annotate_full, infer_backend_hint, infer_latency_class};
pub use lower_classical::{lower_dag_to_classical, ClassicalIR, ClassicalOp, Reg, TcMemoryLayout};
pub use lower_neuromorphic::{lower_dag_to_neuromorphic, NeuromorphicIR, LifParams, SpikeWindow, SynapticWeight, NeuronId, RoutingPattern};
pub use backend::x86_64::{emit_x86_64, emit_x86_64_asm, execute_code};

/// Main IR pipeline entry point
/// Builds DAG from AST, runs pruning and invariance passes, returns both lowered IRs
pub fn build_ir_pipeline(ast: &crate::parser::ast::PgaAst, sym_table: &crate::parser::symbol_table::SymbolTable) -> (crate::ir::ClassicalIR, crate::ir::NeuromorphicIR) {
    let mut dag = build_dag_from_ast(ast, sym_table);
    prune_metric(&mut dag);
    annotate_full(&mut dag);
    
    let classical = lower_dag_to_classical(&dag);
    let neuromorphic = lower_dag_to_neuromorphic(&dag);
    
    (classical, neuromorphic)
}