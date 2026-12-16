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
    use crate::ir::hir::{HirModule, HirBlock, ValueId, BlockId, HirType};
    use crate::target::TargetMachineDescriptor;
    use std::collections::HashMap;

    #[test]
    fn test_lower_hir_to_mir_basic() {
        let hir = HirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
        };
        let target = TargetMachineDescriptor::x86_64_avx2();
        let result = lower_hir_to_mir(&hir, target);
        // Should succeed even with empty HIR
        assert!(result.is_ok());
    }
}
