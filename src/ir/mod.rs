// Core IR Layer: Atomic Multivector Tokens, DAG Topology, Metric-Aware Pruning, Dual Lowering
// 
// This module provides the unified intermediate representation for Geometra,
// abstracting geometric operations as 16-coefficient Multivector tokens
// flowing through a pure dataflow DAG, with metric-aware pruning and
// signal invariance annotation for dual backend targeting.
//
// Three-tier progressive lowering:
//   HIR (hir.rs)  ->  MIR (mir.rs)  ->  BackendEmitters (codegen/*)
//   Pure algebraic    Target-parameterized    Thin translators
//   (HIR passes)      (layout/tiling/pred)    (Cranelift, WGSL, CUDA, Clang)

pub mod multivector;
pub mod dag;
pub mod prune;
pub mod invariance;
pub mod lower_classical;
pub mod lower_neuromorphic;
pub mod backend;  // Legacy Cranelift backend (kept for compat)
pub mod hir;      // NEW: High-Level Domain IR
pub mod mir;      // NEW: Mid-Level Target-Parameterized IR
pub mod hir_to_mir; // NEW: HIR -> MIR lowering

pub use multivector::Multivector;
pub use dag::{GeomDag, GeomNode, GeomEdge, GeomOp, NodeId, Invariance, LatencyClass, BackendHint, NodeAttrs, DagError, build_dag_from_ast};
pub use prune::prune_metric;
pub use invariance::{annotate_invariance, annotate_full, infer_backend_hint, infer_latency_class};
pub use lower_classical::{lower_dag_to_classical, ClassicalIR, ClassicalOp, Reg, TcMemoryLayout};
pub use lower_neuromorphic::{lower_dag_to_neuromorphic, NeuromorphicIR, LifParams, SpikeWindow, SynapticWeight, NeuronId, RoutingPattern};
pub use backend::x86_64::{emit_x86_64, emit_x86_64_asm, execute_code};

// NEW: Re-export three-tier pipeline (target and codegen are at crate root)
pub use hir::{HirModule, HirOp, ValueId, BlockId, HirType, build_hir_from_ast, passes as hir_passes};
pub use mir::{MirModule, MirOp, MirType, MemorySpace, ParallelismKind, ValueId as MirValueId, BlockId as MirBlockId, lower_hir_to_mir, LoweringError, LoweringContext};
pub use crate::target::{ExecutionModel, TargetMachineDescriptor};
pub use crate::codegen::{BackendEmitter, TargetFeatures, CraneliftEmitter, WgslEmitter, CudaEmitter, ClangEmitter};

/// Main IR pipeline entry point (legacy: ClassicalIR + NeuromorphicIR)
/// Builds DAG from AST, runs pruning and invariance passes, returns both lowered IRs
pub fn build_ir_pipeline(ast: &crate::parser::ast::PgaAst, sym_table: &crate::parser::symbol_table::SymbolTable) -> (crate::ir::ClassicalIR, crate::ir::NeuromorphicIR) {
    let mut dag = build_dag_from_ast(ast, sym_table);
    prune_metric(&mut dag);
    annotate_full(&mut dag);
    
    let classical = lower_dag_to_classical(&dag);
    let neuromorphic = lower_dag_to_neuromorphic(&dag);
    
    (classical, neuromorphic)
}

/// NEW: Three-tier pipeline entry point
/// Builds HIR from AST, runs HIR passes, lowers to target-parameterized MIR
pub fn build_mir_pipeline(
    ast: &crate::parser::ast::PgaAst, 
    sym_table: &crate::parser::symbol_table::SymbolTable,
    target: TargetMachineDescriptor
) -> Result<MirModule, crate::ir::mir::LoweringError> {
    let mut hir = hir::build_hir_from_ast(ast, sym_table);
    hir::passes::run_all_passes(&mut hir);
    lower_hir_to_mir(&hir, target)
}