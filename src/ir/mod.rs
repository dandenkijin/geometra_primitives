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

pub use multivector::Multivector;
pub use dag::{GeomDag, GeomNode, GeomEdge, GeomOp, NodeId, Invariance, LatencyClass, BackendHint, NodeAttrs, build_dag_from_ast};
pub use prune::prune_metric;
pub use invariance::{annotate_invariance, annotate_full, infer_backend_hint, infer_latency_class};
pub use lower_classical::{lower_dag_to_classical, ClassicalIR, ClassicalOp, Reg, TcMemoryLayout};
pub use lower_neuromorphic::{lower_dag_to_neuromorphic, NeuromorphicIR, LifParams, SpikeWindow, SynapticWeight, NeuronId, RoutingPattern};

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

// #[cfg(test)]
// mod tests {
//     use super::*;
//     use crate::parser::ast::PgaAst;
//     use crate::parser::symbol_table::SymbolTable;
//     use crate::{Plane, Point, F32x4};
//
//     fn empty_sym_table() -> SymbolTable {
//         SymbolTable::new()
//     }

    #[test]
    fn ir_pipeline_wedge() {
        let ast = PgaAst::Wedge(
            Plane(F32x4::from_array([1.,0.,0.,0.])),
            Plane(F32x4::from_array([0.,1.,0.,0.])),
        );
        let (classical, neuromorphic) = build_ir_pipeline(&ast, &empty_sym_table());
        
        assert!(!classical.ops.is_empty());
        assert!(!neuromorphic.neurons.is_empty());
    }

    #[test]
    fn ir_pipeline_all_variants() {
        let variants = vec![
            PgaAst::Wedge(Plane(F32x4::from_array([1.,0.,0.,0.])), Plane(F32x4::from_array([0.,1.,0.,0.]))),
            PgaAst::Vee(Point(F32x4::from_array([1.,0.,0.,1.])), Point(F32x4::from_array([0.,1.,0.,1.]))),
            PgaAst::GeomProduct(Plane(F32x4::from_array([1.,0.,0.,0.])), Point(F32x4::from_array([0.,0.,0.,1.]))),
        ];
        
        for ast in variants {
            let (classical, neuromorphic) = build_ir_pipeline(&ast, &empty_sym_table());
            assert!(!classical.ops.is_empty(), "Classical IR should have ops for {:?}", ast);
            assert!(!neuromorphic.neurons.is_empty(), "Neuromorphic IR should have neurons for {:?}", ast);
        }
    }
// }