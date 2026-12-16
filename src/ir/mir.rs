// MIR — Mid-Level Target-Parameterized IR
// Explicitly tiled, predicated, layout-aware vector/buffer IR
// Parameterized by TargetMachineDescriptor

use crate::target::{ExecutionModel, TargetMachineDescriptor};
use std::collections::HashMap;
use std::fmt;

/// Memory spaces for explicit data placement
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemorySpace {
    Global,           // Device/global memory (CPU: heap, GPU: VRAM)
    SharedWorkgroup,  // GPU: __shared__ / workgroup memory; CPU: invalid
    StackLocal,       // Per-thread stack allocation
    RegisterTile,     // Explicitly register-resident tile (no spill)
}

impl fmt::Display for MemorySpace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MemorySpace::Global => write!(f, "Global"),
            MemorySpace::SharedWorkgroup => write!(f, "SharedWorkgroup"),
            MemorySpace::StackLocal => write!(f, "StackLocal"),
            MemorySpace::RegisterTile => write!(f, "RegisterTile"),
        }
    }
}

/// SSA value identifier (shared with HIR)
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

/// MIR operation — explicitly typed, predicated, memory-space-aware
#[derive(Debug, Clone, PartialEq)]
pub enum MirOp {
    // Vector arithmetic (explicitly typed, predicated)
    Fma { dst: ValueId, a: ValueId, b: ValueId, c: ValueId, pred: Option<ValueId> },
    Add { dst: ValueId, a: ValueId, b: ValueId, pred: Option<ValueId> },
    Sub { dst: ValueId, a: ValueId, b: ValueId, pred: Option<ValueId> },
    Mul { dst: ValueId, a: ValueId, b: ValueId, pred: Option<ValueId> },

    // Data movement with explicit memory spaces
    Load { dst: ValueId, src: ValueId, offset: u32, space: MemorySpace, align: usize },
    Store { src: ValueId, dst: ValueId, offset: u32, space: MemorySpace, align: usize },

    // Layout transformations (AoS ↔ SoA/AoSoA)
    TransposeAoSToSoA { dst: Vec<ValueId>, src: ValueId, num_fields: usize, field_stride: usize },
    TransposeSoAToAoS { dst: ValueId, src: Vec<ValueId>, num_fields: usize, field_stride: usize },

    // Parallel iteration constructs
    ParallelFor {
        body: BlockId,
        range: (ValueId, ValueId, ValueId), // start, end, step
        parallelism: ParallelismKind,
    },
    WarpTile {
        body: BlockId,
        tile_size: u32,  // Warp/subgroup size (e.g., 32)
        lane_id: ValueId,
        warp_id: ValueId,
    },
    SimdBlock {
        body: BlockId,
        simd_width: usize,  // Lanes per SIMD vector (e.g., 4 for f32x4)
        lane_mask: Option<ValueId>,
    },

    // Synchronization
    Barrier { scope: BarrierScope },

    // Predication (lowered from HIR If)
    Select { dst: ValueId, cond: ValueId, then_val: ValueId, else_val: ValueId },

    // Constants
    ConstVector { dst: ValueId, value: Vec<f32> }, // Length = simd_width / 32
    ConstScalar { dst: ValueId, value: f32 },

    // PGA-specific intrinsics (lowered from HIR ops)
    GeomProd { dst: ValueId, a: ValueId, b: ValueId },
    Sandwich { dst: ValueId, motor: ValueId, target: ValueId },
    // ... other PGA ops as explicit MIR intrinsics
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelismKind {
    CpuVectorLanes,   // Iterate over SIMD lanes within a register
    CpuThreads,       // Iterate over CPU threads (OpenMP/rayon)
    GpuWorkgroups,    // Iterate over GPU workgroups
    GpuWarps,         // Iterate over warps within workgroup
    GpuThreads,       // Iterate over threads within warp
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarrierScope {
    Workgroup,
    Device,
}

/// MIR block
#[derive(Debug, Clone)]
pub struct MirBlock {
    pub id: BlockId,
    pub ops: Vec<MirOp>,
    pub terminator: Option<MirTerminator>,
}

/// MIR terminator
#[derive(Debug, Clone, PartialEq)]
pub enum MirTerminator {
    Return(Option<ValueId>),
    Branch(BlockId),
    CondBranch { cond: ValueId, then_block: BlockId, else_block: BlockId },
}

/// MIR types
#[derive(Debug, Clone, PartialEq)]
pub enum MirType {
    Vector { lanes: usize, elem_bits: u8 },  // e.g., f32x4 = lanes=4, elem_bits=32
    Scalar { bits: u8 },
    Buffer { elem_type: Box<MirType>, space: MemorySpace, alignment: usize },
}

impl MirType {
    pub fn size_bytes(&self) -> usize {
        match self {
            MirType::Vector { lanes, elem_bits } => (lanes * *elem_bits as usize) / 8,
            MirType::Scalar { bits } => (*bits as usize) / 8,
            MirType::Buffer { elem_type, .. } => elem_type.size_bytes(),
        }
    }

    pub fn lanes(&self) -> usize {
        match self {
            MirType::Vector { lanes, .. } => *lanes,
            _ => 1,
        }
    }
}

/// MIR module
#[derive(Debug, Clone)]
pub struct MirModule {
    pub blocks: Vec<MirBlock>,
    pub entry: BlockId,
    pub value_types: HashMap<ValueId, MirType>,
    pub value_spaces: HashMap<ValueId, MemorySpace>,
    pub target: TargetMachineDescriptor,  // Frozen at lowering time
}

impl MirModule {
    /// Validate MIR against target descriptor
    pub fn validate(&self) -> Result<(), MirValidationError> {
        for (val_id, space) in &self.value_spaces {
            if *space == MemorySpace::SharedWorkgroup && self.target.execution_model == ExecutionModel::CpuSimd {
                return Err(MirValidationError::UnsupportedMemorySpace {
                    value: *val_id,
                    space: *space,
                    target: self.target.execution_model,
                });
            }
            if *space == MemorySpace::RegisterTile {
                let ty = self.value_types.get(val_id).ok_or_else(|| MirValidationError::MissingType(*val_id))?;
                let tile_bytes = ty.size_bytes();
                if tile_bytes > self.target.max_tiling_working_set() {
                    return Err(MirValidationError::TileTooLarge {
                        value: *val_id,
                        size: tile_bytes,
                        max: self.target.max_tiling_working_set(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Pretty-print for debugging/snapshot tests
    pub fn pretty_print(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("MirModule (target: {}) {{\n", self.target));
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

    /// Check if MIR uses register tiling (CPU)
    pub fn has_register_tiling(&self) -> bool {
        self.blocks.iter().any(|b| b.ops.iter().any(|op| matches!(op, MirOp::SimdBlock { .. })))
    }

    /// Check if MIR uses workgroup tiling (GPU)
    pub fn has_workgroup_tiling(&self) -> bool {
        self.blocks.iter().any(|b| b.ops.iter().any(|op| matches!(op, MirOp::WarpTile { .. } | MirOp::ParallelFor { parallelism: ParallelismKind::GpuWorkgroups, .. })))
    }
}

/// MIR validation errors
#[derive(Debug, Clone, PartialEq)]
pub enum MirValidationError {
    UnsupportedMemorySpace {
        value: ValueId,
        space: MemorySpace,
        target: ExecutionModel,
    },
    TileTooLarge {
        value: ValueId,
        size: usize,
        max: usize,
    },
    MissingType(ValueId),
    InvalidParallelism(String),
}

impl fmt::Display for MirValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MirValidationError::UnsupportedMemorySpace { value, space, target } => {
                write!(f, "Value {value:?} uses memory space {space:?} unsupported on {target:?}")
            }
            MirValidationError::TileTooLarge { value, size, max } => {
                write!(f, "Register tile {value:?} size {size}B exceeds max {max}B")
            }
            MirValidationError::MissingType(v) => write!(f, "Missing type for value {v:?}"),
            MirValidationError::InvalidParallelism(msg) => write!(f, "Invalid parallelism: {msg}"),
        }
    }
}

impl std::error::Error for MirValidationError {}

/// Lowering context for HIR -> MIR
pub struct LoweringContext {
    target: TargetMachineDescriptor,
    mir_blocks: Vec<MirBlock>,
    value_types: HashMap<ValueId, MirType>,
    value_spaces: HashMap<ValueId, MemorySpace>,
    value_id_counter: u32,
    block_id_counter: u32,
}

impl LoweringContext {
    pub fn new(target: TargetMachineDescriptor) -> Self {
        Self {
            target,
            mir_blocks: Vec::new(),
            value_types: HashMap::new(),
            value_spaces: HashMap::new(),
            value_id_counter: 0,
            block_id_counter: 0,
        }
    }

    pub fn fresh_value_id(&mut self) -> ValueId {
        let id = ValueId(self.value_id_counter);
        self.value_id_counter += 1;
        id
    }

    pub fn fresh_block_id(&mut self) -> BlockId {
        let id = BlockId(self.block_id_counter);
        self.block_id_counter += 1;
        id
    }

    pub fn map_hir_types(&mut self, _hir: &crate::ir::hir::HirModule) -> Result<(), LoweringError> {
        // TODO: Map HIR types to MIR types
        Ok(())
    }

    pub fn allocate_value_ids(&mut self, _hir: &crate::ir::hir::HirModule) -> Result<(), LoweringError> {
        // TODO: Pre-allocate value IDs
        Ok(())
    }

    pub fn lower_block(&mut self, _block: &crate::ir::hir::HirBlock) -> Result<(), LoweringError> {
        // TODO: Lower HIR block to MIR with execution-model tiling
        Ok(())
    }

    pub fn normalize_layouts(&mut self) -> Result<(), LoweringError> {
        // TODO: AoS -> SoA for CPU, AoSoA for GPU
        Ok(())
    }

    pub fn lower_predication(&mut self) -> Result<(), LoweringError> {
        // TODO: HIR If -> MIR Select
        Ok(())
    }

    pub fn assign_memory_spaces(&mut self) -> Result<(), LoweringError> {
        // TODO: Assign memory spaces based on target
        Ok(())
    }

    pub fn build_module(mut self) -> MirModule {
        let entry = self.mir_blocks.first().map(|b| b.id).unwrap_or(BlockId(0));
        MirModule {
            blocks: self.mir_blocks,
            entry,
            value_types: self.value_types,
            value_spaces: self.value_spaces,
            target: self.target,
        }
    }
}

/// Lower HIR to MIR with target parameterization
pub fn lower_hir_to_mir(hir: &crate::ir::hir::HirModule, target: TargetMachineDescriptor) -> Result<MirModule, LoweringError> {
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

/// Lowering errors
#[derive(Debug, Clone, PartialEq)]
pub enum LoweringError {
    TypeMapping(String),
    ValueAllocation(String),
    BlockLowering(String),
    LayoutNormalization(String),
    Predication(String),
    MemorySpace(String),
    Validation(MirValidationError),
}

impl fmt::Display for LoweringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoweringError::TypeMapping(msg) => write!(f, "Type mapping failed: {msg}"),
            LoweringError::ValueAllocation(msg) => write!(f, "Value allocation failed: {msg}"),
            LoweringError::BlockLowering(msg) => write!(f, "Block lowering failed: {msg}"),
            LoweringError::LayoutNormalization(msg) => write!(f, "Layout normalization failed: {msg}"),
            LoweringError::Predication(msg) => write!(f, "Predication lowering failed: {msg}"),
            LoweringError::MemorySpace(msg) => write!(f, "Memory space assignment failed: {msg}"),
            LoweringError::Validation(err) => write!(f, "Validation failed: {err}"),
        }
    }
}

impl std::error::Error for LoweringError {}

impl From<MirValidationError> for LoweringError {
    fn from(err: MirValidationError) -> Self {
        LoweringError::Validation(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::TargetMachineDescriptor;

    #[test]
    fn test_mir_types() {
        let _ = MirType::Vector { lanes: 4, elem_bits: 32 };
        let _ = MirType::Scalar { bits: 32 };
        let _ = MirType::Buffer { elem_type: Box::new(MirType::Scalar { bits: 32 }), space: MemorySpace::Global, alignment: 64 };
    }

    #[test]
    fn test_memory_space_display() {
        assert_eq!(MemorySpace::Global.to_string(), "Global");
        assert_eq!(MemorySpace::SharedWorkgroup.to_string(), "SharedWorkgroup");
        assert_eq!(MemorySpace::StackLocal.to_string(), "StackLocal");
        assert_eq!(MemorySpace::RegisterTile.to_string(), "RegisterTile");
    }

    #[test]
    fn test_mir_module_creation() {
        let target = TargetMachineDescriptor::x86_64_avx2();
        let mir = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
            value_spaces: HashMap::new(),
            target,
        };
        let out = mir.pretty_print();
        assert!(out.contains("MirModule"));
    }

    #[test]
    fn test_mir_validation_cpu_rejects_shared() {
        let mut mir = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
            value_spaces: HashMap::new(),
            target: TargetMachineDescriptor::x86_64_avx2(),
        };
        mir.value_spaces.insert(ValueId(0), MemorySpace::SharedWorkgroup);
        let result = mir.validate();
        assert!(result.is_err());
        assert!(matches!(result.unwrap_err(), MirValidationError::UnsupportedMemorySpace { .. }));
    }

    #[test]
    fn test_mir_validation_gpu_allows_shared() {
        let mut mir = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
            value_spaces: HashMap::new(),
            target: TargetMachineDescriptor::gpu_cuda_sm89(),
        };
        mir.value_spaces.insert(ValueId(0), MemorySpace::SharedWorkgroup);
        let result = mir.validate();
        assert!(result.is_ok());
    }

    #[test]
    fn test_tiling_detection() {
        let target = TargetMachineDescriptor::x86_64_avx2();
        let mut mir = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
            value_spaces: HashMap::new(),
            target,
        };

        assert!(!mir.has_register_tiling());
        assert!(!mir.has_workgroup_tiling());
    }
}
