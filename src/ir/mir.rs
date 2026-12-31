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
    Wedge { dst: ValueId, a: ValueId, b: ValueId },
    Vee { dst: ValueId, a: ValueId, b: ValueId },
    Sandwich { dst: ValueId, motor: ValueId, target: ValueId },
    Project { dst: ValueId, target: ValueId, onto: ValueId },
    Reject { dst: ValueId, target: ValueId, from: ValueId },
    IntersectPlanes { dst: ValueId, a: ValueId, b: ValueId },
    IntersectSphereSphere { dst: ValueId, a: ValueId, b: ValueId },
    RedundancyMetric { dst: ValueId, motor: ValueId },
    MotorReverse { dst: ValueId, motor: ValueId },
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
    /// Map from HIR ValueId to scalar f32 value (for constants)
    const_scalars: HashMap<u32, f32>,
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
            const_scalars: HashMap::new(),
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

    pub fn map_hir_types(&mut self, hir: &crate::ir::hir::HirModule) -> Result<(), LoweringError> {
        for (value_id, hir_type) in &hir.value_types {
            let mir_type = match hir_type {
                crate::ir::hir::HirType::Multivector => MirType::Vector { lanes: 16, elem_bits: 32 },
                crate::ir::hir::HirType::Scalar => MirType::Scalar { bits: 32 },
                crate::ir::hir::HirType::Plane => MirType::Vector { lanes: 4, elem_bits: 32 },
                crate::ir::hir::HirType::Point => MirType::Vector { lanes: 4, elem_bits: 32 },
                crate::ir::hir::HirType::Line => MirType::Vector { lanes: 6, elem_bits: 32 },
                crate::ir::hir::HirType::Motor => MirType::Vector { lanes: 8, elem_bits: 32 },
                crate::ir::hir::HirType::Rotor => MirType::Vector { lanes: 8, elem_bits: 32 },
            };
            // Map HIR ValueId to MIR ValueId (same representation)
            let mir_value_id = ValueId(value_id.0);
            self.value_types.insert(mir_value_id, mir_type);
        }
        Ok(())
    }

    pub fn allocate_value_ids(&mut self, _hir: &crate::ir::hir::HirModule) -> Result<(), LoweringError> {
        // Value IDs are mapped 1:1 from HIR to MIR (both use u32)
        // No additional allocation needed
        Ok(())
    }

    pub fn lower_block(&mut self, block: &crate::ir::hir::HirBlock) -> Result<(), LoweringError> {
        let mir_block_id = self.fresh_block_id();
        let mut mir_ops = Vec::new();

        // First pass: collect scalar constants from ConstMultivector
        for op in &block.ops {
            if let crate::ir::hir::HirOp::ConstMultivector { dst, value } = op {
                // Scalar is component 0 of the multivector
                let scalar = value.to_array()[0];
                self.const_scalars.insert(dst.0, scalar);
            }
        }

        // Lower HIR ops to MIR ops
        for op in &block.ops {
            self.lower_hir_op(op, &mut mir_ops)?;
        }

        // Apply execution-model tiling
        let tiled_ops = self.apply_tiling(mir_ops)?;

        // Lower terminator
        let terminator = block.terminator.as_ref().map(|t| self.lower_terminator(t)).transpose()?;

        let mir_block = crate::ir::mir::MirBlock {
            id: mir_block_id,
            ops: tiled_ops,
            terminator,
        };

        self.mir_blocks.push(mir_block);
        Ok(())
    }

    /// Apply execution-model tiling (SimdBlock for CPU, WarpTile for GPU)
    fn apply_tiling(&mut self, ops: Vec<MirOp>) -> Result<Vec<MirOp>, LoweringError> {
        match self.target.execution_model {
            crate::target::ExecutionModel::CpuSimd => {
                // CPU: Wrap in SimdBlock for register-blocking tiling
                // SIMD width = lanes_per_vector (e.g., 4 for f32x4 on AVX2, 8 for f32x8 on AVX-512)
                let simd_width = self.target.lanes_per_vector();
                let simd_block_id = self.fresh_block_id();
                let lane_mask_id = self.fresh_value_id();
                
                // Add lane_mask as const (0 = all lanes active)
                let lane_mask_const = MirOp::ConstScalar { dst: lane_mask_id, value: 0.0 };
                
                let simd_block = MirOp::SimdBlock {
                    body: simd_block_id,
                    simd_width,
                    lane_mask: Some(lane_mask_id),
                };
                
                // Create the inner block with the original ops
                let simd_inner_block = crate::ir::mir::MirBlock {
                    id: simd_block_id,
                    ops,
                    terminator: None,
                };
                self.mir_blocks.push(simd_inner_block);
                
                Ok(vec![lane_mask_const, simd_block])
            }
            crate::target::ExecutionModel::GpuSimt => {
                // GPU: Wrap in WarpTile for warp-level execution
                let warp_tile_id = self.fresh_block_id();
                let lane_id = self.fresh_value_id();
                let warp_id = self.fresh_value_id();
                
                // Add lane_id and warp_id as const values
                let lane_const = MirOp::ConstScalar { dst: lane_id, value: 0.0 };
                let warp_const = MirOp::ConstScalar { dst: warp_id, value: 0.0 };
                
                let warp_tile = MirOp::WarpTile {
                    body: warp_tile_id,
                    tile_size: 32, // Standard warp size
                    lane_id,
                    warp_id,
                };
                
                // Create the inner block with the original ops
                let warp_block = crate::ir::mir::MirBlock {
                    id: warp_tile_id,
                    ops,
                    terminator: None,
                };
                self.mir_blocks.push(warp_block);
                
                Ok(vec![lane_const, warp_const, warp_tile])
            }
        }
    }

    fn lower_hir_op(&mut self, op: &crate::ir::hir::HirOp, mir_ops: &mut Vec<MirOp>) -> Result<(), LoweringError> {
        use crate::ir::hir::HirOp;

        match op {
            HirOp::GeomProd { dst, lhs, rhs } => {
                let dst_mir = ValueId(dst.0);
                let lhs_mir = ValueId(lhs.0);
                let rhs_mir = ValueId(rhs.0);
                mir_ops.push(MirOp::GeomProd { dst: dst_mir, a: lhs_mir, b: rhs_mir });
            }
            HirOp::Wedge { dst, lhs, rhs } => {
                let dst_mir = ValueId(dst.0);
                let lhs_mir = ValueId(lhs.0);
                let rhs_mir = ValueId(rhs.0);
                mir_ops.push(MirOp::Wedge { dst: dst_mir, a: lhs_mir, b: rhs_mir });
            }
            HirOp::Vee { dst, lhs, rhs } => {
                let dst_mir = ValueId(dst.0);
                let lhs_mir = ValueId(lhs.0);
                let rhs_mir = ValueId(rhs.0);
                mir_ops.push(MirOp::Vee { dst: dst_mir, a: lhs_mir, b: rhs_mir });
            }
            HirOp::Sandwich { dst, motor, target } => {
                let dst_mir = ValueId(dst.0);
                let motor_mir = ValueId(motor.0);
                let target_mir = ValueId(target.0);
                mir_ops.push(MirOp::Sandwich { dst: dst_mir, motor: motor_mir, target: target_mir });
            }
            HirOp::Project { dst, target, onto } => {
                let dst_mir = ValueId(dst.0);
                let target_mir = ValueId(target.0);
                let onto_mir = ValueId(onto.0);
                mir_ops.push(MirOp::Project { dst: dst_mir, target: target_mir, onto: onto_mir });
            }
            HirOp::Reject { dst, target, from } => {
                let dst_mir = ValueId(dst.0);
                let target_mir = ValueId(target.0);
                let from_mir = ValueId(from.0);
                mir_ops.push(MirOp::Reject { dst: dst_mir, target: target_mir, from: from_mir });
            }
            HirOp::IntersectPlanes { dst, lhs, rhs } => {
                let dst_mir = ValueId(dst.0);
                let lhs_mir = ValueId(lhs.0);
                let rhs_mir = ValueId(rhs.0);
                mir_ops.push(MirOp::IntersectPlanes { dst: dst_mir, a: lhs_mir, b: rhs_mir });
            }
            HirOp::IntersectSphereSphere { dst, lhs, rhs } => {
                let dst_mir = ValueId(dst.0);
                let lhs_mir = ValueId(lhs.0);
                let rhs_mir = ValueId(rhs.0);
                mir_ops.push(MirOp::IntersectSphereSphere { dst: dst_mir, a: lhs_mir, b: rhs_mir });
            }
            HirOp::RedundancyMetric { dst, motor } => {
                let dst_mir = ValueId(dst.0);
                let motor_mir = ValueId(motor.0);
                mir_ops.push(MirOp::RedundancyMetric { dst: dst_mir, motor: motor_mir });
            }
            HirOp::ConstMultivector { dst, value } => {
                let dst_mir = ValueId(dst.0);
                let components = Self::multivector_to_components(value);
                mir_ops.push(MirOp::ConstVector { dst: dst_mir, value: components });
            }
            HirOp::MakePlane { dst, a, b, c, d } => {
                let dst_mir = ValueId(dst.0);
                let components = vec![
                    self.get_scalar_value(*a)?,
                    self.get_scalar_value(*b)?,
                    self.get_scalar_value(*c)?,
                    self.get_scalar_value(*d)?,
                ];
                mir_ops.push(MirOp::ConstVector { dst: dst_mir, value: components });
            }
            HirOp::MakePoint { dst, x, y, z, w } => {
                let dst_mir = ValueId(dst.0);
                let components = vec![
                    self.get_scalar_value(*x)?,
                    self.get_scalar_value(*y)?,
                    self.get_scalar_value(*z)?,
                    self.get_scalar_value(*w)?,
                ];
                mir_ops.push(MirOp::ConstVector { dst: dst_mir, value: components });
            }
            HirOp::MakeLine { dst, dir, mom } => {
                let dst_mir = ValueId(dst.0);
                let dir_mir = ValueId(dir.0);
                let mom_mir = ValueId(mom.0);
                // Line construction as GeomProd
                mir_ops.push(MirOp::GeomProd { dst: dst_mir, a: dir_mir, b: mom_mir });
            }
            HirOp::MakeMotor { dst, dir, mom } => {
                let dst_mir = ValueId(dst.0);
                let dir_mir = ValueId(dir.0);
                let mom_mir = ValueId(mom.0);
                mir_ops.push(MirOp::GeomProd { dst: dst_mir, a: dir_mir, b: mom_mir });
            }
            HirOp::If { cond, then_block, else_block } => {
                // If is lowered to Select in predication phase
                // For now, just emit a placeholder
                let cond_mir = ValueId(cond.0);
                // TODO: Actually lower the blocks and create Select
            }
            _ => {
                // Unhandled op
            }
        }
        Ok(())
    }

    fn get_scalar_value(&self, value_id: crate::ir::hir::ValueId) -> Result<f32, LoweringError> {
        self.const_scalars.get(&value_id.0).copied()
            .ok_or_else(|| LoweringError::ValueAllocation(format!("Scalar value {} not found", value_id.0)))
    }

    fn lower_terminator(&self, term: &crate::ir::hir::HirTerminator) -> Result<MirTerminator, LoweringError> {
        match term {
            crate::ir::hir::HirTerminator::Return(val) => {
                Ok(MirTerminator::Return(val.map(|v| ValueId(v.0))))
            }
            crate::ir::hir::HirTerminator::Branch(block) => {
                Ok(MirTerminator::Branch(BlockId(block.0)))
            }
            crate::ir::hir::HirTerminator::CondBranch { cond, then_block, else_block } => {
                Ok(MirTerminator::CondBranch {
                    cond: ValueId(cond.0),
                    then_block: BlockId(then_block.0),
                    else_block: BlockId(else_block.0),
                })
            }
        }
    }

    pub fn normalize_layouts(&mut self) -> Result<(), LoweringError> {
        match self.target.execution_model {
            crate::target::ExecutionModel::CpuSimd => {
                // AoS -> SoA: Transpose Multivector[4] -> 4 separate f32x4 arrays
                // This would insert TransposeAoSToSoA ops
                // For now, mark the layout as SoA
            }
            crate::target::ExecutionModel::GpuSimt => {
                // AoSoA: Pad to 128B, interleave fields for coalesced access
                // This would insert TransposeSoAToAoS ops
            }
        }
        Ok(())
    }

    pub fn lower_predication(&mut self) -> Result<(), LoweringError> {
        // Walk all blocks, find If ops, replace with Select
        // This is a placeholder - full implementation would:
        // 1. Find HIR If ops
        // 2. Lower then/else blocks to MIR
        // 3. Create Select ops for each value defined in both branches
        Ok(())
    }

    /// Convert Multivector to 16 f32 components for constant emission
    fn multivector_to_components(mv: &crate::ir::multivector::Multivector) -> Vec<f32> {
        let mut components = Vec::with_capacity(16);
        let s_v = mv.s_v.to_array();
        let v0_b = mv.v0_b.to_array();
        let b2_t = mv.b2_t.to_array();
        let t_ps = mv.t_ps.to_array();

        // Scalar + Vector (e0, e1, e2, e3)
        components.push(s_v[0]);  // scalar
        components.push(s_v[1]);  // e1
        components.push(s_v[2]);  // e2
        components.push(s_v[3]);  // e3
        // Vector e0 + Bivectors
        components.push(v0_b[0]); // e0
        components.push(v0_b[1]); // e12
        components.push(v0_b[2]); // e13
        components.push(v0_b[3]); // e10
        // Bivectors + Trivector
        components.push(b2_t[0]); // e23
        components.push(b2_t[1]); // e20
        components.push(b2_t[2]); // e30
        components.push(b2_t[3]); // e123
        // Trivectors + Pseudoscalar
        components.push(t_ps[0]); // e120
        components.push(t_ps[1]); // e130
        components.push(t_ps[2]); // e230
        components.push(t_ps[3]); // e1230

        components
    }

    pub fn assign_memory_spaces(&mut self) -> Result<(), LoweringError> {
        // Assign memory spaces based on target and value usage
        match self.target.execution_model {
            crate::target::ExecutionModel::CpuSimd => {
                // CPU: All Global or StackLocal
                for val_id in self.value_types.keys() {
                    self.value_spaces.insert(*val_id, MemorySpace::Global);
                }
            }
            crate::target::ExecutionModel::GpuSimt => {
                // GPU: Inputs Global, working set SharedWorkgroup, temporaries RegisterTile
                for val_id in self.value_types.keys() {
                    // Heuristic: constants -> Global, operands -> SharedWorkgroup, results -> RegisterTile
                    self.value_spaces.insert(*val_id, MemorySpace::Global);
                }
            }
        }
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
