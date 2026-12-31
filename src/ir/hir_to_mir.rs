// HIR -> MIR Lowering - Entry point and high-level orchestration
// Detailed phase implementations are in mir.rs (LoweringContext methods)

use crate::ir::hir::HirModule;
use crate::ir::mir::{MirModule, LoweringContext, LoweringError};
use crate::target::TargetMachineDescriptor;

/// Lower HIR to MIR with target parameterization
pub fn lower_hir_to_mir(hir: &HirModule, target: TargetMachineDescriptor) -> Result<MirModule, LoweringError> {
    let mut ctx = LoweringContext::new(target);

    // Phase 1: Type & value mapping
    ctx.map_hir_types(hir)?;
    ctx.allocate_value_ids(hir)?;

    // Phase 2: Block lowering with execution-model tiling
    for block in hir.blocks_in_order() {
        ctx.lower_block(block)?;
    }

    // Phase 3: Layout normalization (AoS -> SoA/AoSoA)
    ctx.normalize_layouts()?;

    // Phase 4: Predication lowering (If -> Select)
    ctx.lower_predication()?;

    // Phase 5: Memory space assignment
    ctx.assign_memory_spaces()?;

    // Phase 6: Validation
    let mir = ctx.build_module();
    mir.validate()?;
    Ok(mir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::hir::{HirModule, HirBlock, HirOp, ValueId, BlockId, HirType, HirTerminator};
    use crate::target::TargetMachineDescriptor;
    use std::collections::HashMap;

    fn build_test_hir() -> HirModule {
        let mut hir = HirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
        };

        let mut block = HirBlock {
            id: BlockId(0),
            ops: vec![],
            terminator: Some(HirTerminator::Return(None)),
        };

        // Create a simple GeomProd: dst = lhs * rhs
        // dst = Reg(0), lhs = Reg(1), rhs = Reg(2)
        block.ops.push(HirOp::GeomProd {
            dst: ValueId(0),
            lhs: ValueId(1),
            rhs: ValueId(2),
        });

        // Const operands
        block.ops.push(HirOp::ConstMultivector {
            dst: ValueId(1),
            value: crate::ir::multivector::Multivector::default(),
        });
        block.ops.push(HirOp::ConstMultivector {
            dst: ValueId(2),
            value: crate::ir::multivector::Multivector::default(),
        });

        hir.blocks.push(block);

        // Register types
        hir.value_types.insert(ValueId(0), HirType::Multivector);
        hir.value_types.insert(ValueId(1), HirType::Multivector);
        hir.value_types.insert(ValueId(2), HirType::Multivector);

        hir
    }

    #[test]
    fn test_lower_hir_to_mir_basic() {
        let hir = HirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
        };
        let target = TargetMachineDescriptor::x86_64_avx2();
        let result = lower_hir_to_mir(&hir, target);
        assert!(result.is_ok());
    }

    #[test]
    fn test_hir_mir_target_tiling() {
        let hir = build_test_hir();

        // Lower to AVX-512 (CPU SIMD)
        let mir_avx512 = lower_hir_to_mir(&hir, TargetMachineDescriptor::x86_64_avx512()).unwrap();
        
        // Lower to CUDA SM89 (GPU SIMT)
        let mir_cuda = lower_hir_to_mir(&hir, TargetMachineDescriptor::gpu_cuda_sm89()).unwrap();
        
        // Verify distinct MIR modules (different target descriptors embedded)
        assert_ne!(mir_avx512.pretty_print(), mir_cuda.pretty_print());
        
        // Verify target descriptor is embedded
        assert_eq!(mir_avx512.target.execution_model, crate::target::ExecutionModel::CpuSimd);
        assert_eq!(mir_cuda.target.execution_model, crate::target::ExecutionModel::GpuSimt);
        
        // Verify execution-model tiling (SimdBlock for CPU, WarpTile for GPU)
        assert!(mir_avx512.has_register_tiling(), "AVX-512 should have register tiling (SimdBlock)");
        assert!(mir_cuda.has_workgroup_tiling(), "CUDA should have workgroup tiling (WarpTile)");
        
        // Verify memory space assignment differs
        // AVX-512: all Global
        for space in mir_avx512.value_spaces.values() {
            assert_eq!(*space, crate::ir::mir::MemorySpace::Global);
        }
        // CUDA: should have Global (placeholder for now)
        for space in mir_cuda.value_spaces.values() {
            assert_eq!(*space, crate::ir::mir::MemorySpace::Global);
        }
    }

    #[test]
    fn test_mir_validation() {
        use crate::ir::mir::{MirModule, MirBlock, MirTerminator, ValueId, BlockId, MirType, MemorySpace};
        use crate::target::TargetMachineDescriptor;
        
        let mut mir = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: std::collections::HashMap::new(),
            value_spaces: std::collections::HashMap::new(),
            target: TargetMachineDescriptor::x86_64_avx2(),
        };
        
        // Add a value with SharedWorkgroup on CPU - should fail validation
        mir.value_spaces.insert(ValueId(0), MemorySpace::SharedWorkgroup);
        let result = mir.validate();
        assert!(result.is_err());
        assert!(matches!(result.unwrap_err(), crate::ir::mir::MirValidationError::UnsupportedMemorySpace { .. }));
        
        // Same on GPU - should pass
        let mut mir_gpu = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: std::collections::HashMap::new(),
            value_spaces: std::collections::HashMap::new(),
            target: TargetMachineDescriptor::gpu_cuda_sm89(),
        };
        mir_gpu.value_spaces.insert(ValueId(0), MemorySpace::SharedWorkgroup);
        let result = mir_gpu.validate();
        assert!(result.is_ok());
    }
}
