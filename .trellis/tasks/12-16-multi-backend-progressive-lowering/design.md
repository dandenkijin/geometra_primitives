# Multi-Backend Progressive Lowering — Technical Design

## Architecture Overview

```
┌─────────────────────────────────────────────────────────────────────────────┐
│                           PGA Source (.pga)                                  │
└────────────────────────────────┬────────────────────────────────────────────┘
                                 ▼
┌─────────────────────────────────────────────────────────────────────────────┐
│                           HIR (hir.rs)                                       │
│  Pure SSA DAG: GeomProd, Wedge, Vee, Sandwich, Rotor, Motor, Intersect...  │
│  Zero hardware awareness. Algebraic simplification only.                    │
│  → Reuses/extends GeomDag/GeomOp from dag.rs                                │
└────────────────────────────────┬────────────────────────────────────────────┘
                                 ▼
                    ┌─────────────────────────────┐
                    │ TargetMachineDescriptor     │
                    │ (injected at lowering time) │
                    └─────────────────────────────┘
                                 ▼
┌─────────────────────────────────────────────────────────────────────────────┐
│                           MIR (mir.rs)                                       │
│  Explicitly tiled, predicated, layout-aware vector/buffer IR                │
│  Memory spaces: Global | SharedWorkgroup | StackLocal | RegisterTile       │
│  Parallel constructs: ParallelFor | WarpTile | SimdBlock                   │
│  Parameterized by TargetMachineDescriptor                                   │
└────────────────────────────────┬────────────────────────────────────────────┘
                                 ▼
              ┌──────────────────┼──────────────────┐
              ▼                  ▼                  ▼
      ┌───────────────┐  ┌───────────────┐  ┌───────────────┐
      │ codegen::     │  │ codegen::     │  │ codegen::     │
      │ cranelift     │  │ wgsl/cuda     │  │ clang         │
      │ (CpuSimd)     │  │ (GpuSimt)     │  │ (CpuSimd)     │
      └───────────────┘  └───────────────┘  └───────────────┘
```

## Actual Module Structure (Aligned with Existing Codebase)

```
src/
├── ir/
│   ├── mod.rs           # Re-exports: hir, mir, target, codegen, classical, dag, etc.
│   ├── hir.rs           # NEW: High-Level Domain IR (pure algebraic, extends GeomDag concepts)
│   ├── mir.rs           # NEW: Mid-Level Target-Parameterized IR
│   ├── classical.rs     # EXISTING: ClassicalIR (legacy, kept for compat during migration)
│   ├── dag.rs           # EXISTING: GeomDag, GeomOp, NodeAttrs (HIR foundation)
│   ├── lower_classical.rs  # EXISTING: DAG → ClassicalIR
│   ├── multivector.rs   # EXISTING: 16-coefficient Multivector
│   └── ...
├── target/
│   ├── mod.rs           # NEW
│   └── descriptor.rs    # NEW: TargetMachineDescriptor + presets
└── codegen/
    ├── mod.rs           # NEW: BackendEmitter trait + registry
    ├── cranelift.rs     # NEW: Moved from ir/backend/x86_64/implementation.rs
    ├── wgsl.rs          # NEW: WGSL backend (stub → impl)
    ├── cuda.rs          # NEW: CUDA backend (stub → impl)
    └── clang.rs         # NEW: Clang/LLVM backend (stub → impl)
```

## HIR Design (`src/ir/hir.rs`)

The HIR builds directly on the existing `GeomDag`/`GeomOp` from `dag.rs` but provides a cleaner SSA interface for the MIR lowering pipeline.

### Core Data Structures

```rust
// Pure algebraic operation — no target info
// Mirrors GeomOp from dag.rs but with explicit SSA value IDs
#[derive(Debug, Clone, PartialEq)]
pub enum HirOp {
    // Multivector arithmetic
    GeomProd { dst: ValueId, lhs: ValueId, rhs: ValueId },
    Wedge { dst: ValueId, lhs: ValueId, rhs: ValueId },
    Vee { dst: ValueId, lhs: ValueId, rhs: ValueId },
    
    // Motor/Rotor operations
    Sandwich { dst: ValueId, motor: ValueId, target: ValueId },
    RotorFromBivector { dst: ValueId, bivector: ValueId, angle: ValueId },
    MotorFromLineAngle { dst: ValueId, line: ValueId, angle: ValueId, translation: ValueId },
    MotorChain { dst: ValueId, motors: Vec<ValueId> },
    
    // Projection/Rejection
    Project { dst: ValueId, target: ValueId, onto: ValueId },
    Reject { dst: ValueId, target: ValueId, from: ValueId },
    
    // Intersection/Meet
    IntersectPlanes { dst: ValueId, lhs: ValueId, rhs: ValueId },
    IntersectSpherePlane { dst: ValueId, sphere: ValueId, plane: ValueId },
    IntersectSphereSphere { dst: ValueId, lhs: ValueId, rhs: ValueId },
    
    // Metrics
    RedundancyMetric { dst: ValueId, motor: ValueId },
    
    // Constants & construction
    ConstMultivector { dst: ValueId, value: Multivector },
    MakePlane { dst: ValueId, a: ValueId, b: ValueId, c: ValueId, d: ValueId },
    MakePoint { dst: ValueId, x: ValueId, y: ValueId, z: ValueId, w: ValueId },
    MakeLine { dst: ValueId, dir: ValueId, mom: ValueId },
    MakeMotor { dst: ValueId, dir: ValueId, mom: ValueId },
    
    // Control flow (lowered to predication in MIR)
    If { cond: ValueId, then_block: BlockId, else_block: BlockId },
}

// SSA value identifier
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ValueId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockId(pub u32);

// HIR block
#[derive(Debug, Clone)]
pub struct HirBlock {
    pub id: BlockId,
    pub ops: Vec<HirOp>,
    pub terminator: Option<HirTerminator>,
}

// HIR module
#[derive(Debug, Clone)]
pub struct HirModule {
    pub blocks: Vec<HirBlock>,
    pub entry: BlockId,
    pub value_types: HashMap<ValueId, HirType>,
}

// HIR types — purely algebraic
#[derive(Debug, Clone, PartialEq)]
pub enum HirType {
    Multivector,  // 16-coefficient R³,⁰,¹ PGA
    Scalar,       // f32
    Plane,        // Grade-1 (4 components)
    Point,        // Grade-3 (4 components)
    Line,         // Grade-2 (6 components)
    Motor,        // Even subalgebra (8 components)
    Rotor,        // Even subalgebra, pure rotation (8 components)
}
```

### HIR Construction from Existing Pipeline

```rust
// Build HIR from existing AST/DAG pipeline
pub fn build_hir_from_ast(ast: &PgaAst, sym_table: &SymbolTable) -> HirModule {
    // Reuse existing: build_dag_from_ast -> prune_metric -> annotate_full
    let mut dag = build_dag_from_ast(ast, sym_table);
    prune_metric(&mut dag);
    annotate_full(&mut dag);
    
    // Convert GeomDag → HirModule (SSA form)
    dag_to_hir(&dag)
}
```

### HIR Passes (in order, all pure algebraic)

1. **ConstantFolding** — Evaluate `ConstMultivector` ops with known inputs
2. **AlgebraicSimplification** — Apply PGA identities:
   - `GeomProd(a, 1) → a`
   - `Wedge(a, a) → 0`
   - `Sandwich(Rotor(0), x) → x`
   - `MotorChain([m]) → m`
   - `RedundancyMetric(Motor{dir: [1,0,0,0], mom: 0}) → 1.0`
3. **DeadCodeElimination** — Remove unreachable blocks, unused values
4. **Canonicalization** — Normalize operand order for commutative ops
5. **GradeValidation** — Verify type consistency (e.g., Wedge expects vectors → bivector)

## TargetMachineDescriptor (`src/target/descriptor.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExecutionModel {
    CpuSimd,
    GpuSimt,
}

#[derive(Debug, Clone)]
pub struct TargetMachineDescriptor {
    pub execution_model: ExecutionModel,
    pub simd_width_bits: usize,        // CPU: 128/256/512 | GPU: warp_width * 32
    pub num_vector_regs: usize,        // CPU: 16 (AVX2), 32 (AVX-512) | GPU: reg budget/thread
    pub cache_line_bytes: usize,       // CPU: 64 | GPU: 128 (coalesced transaction)
    pub shared_mem_bytes: usize,       // CPU: 0 | GPU: e.g., 49152 (48 KB)
    pub has_hardware_opmasks: bool,    // true for AVX-512/SVE/SIMT lane masks
    pub native_f32x4_ops: bool,        // true for WGSL vec4<f32>, NEON, SSE/AVX
}

impl TargetMachineDescriptor {
    // CPU presets
    pub fn x86_64_avx2() -> Self { Self {
        execution_model: ExecutionModel::CpuSimd,
        simd_width_bits: 256,
        num_vector_regs: 16,
        cache_line_bytes: 64,
        shared_mem_bytes: 0,
        has_hardware_opmasks: false,
        native_f32x4_ops: true,
    }}
    
    pub fn x86_64_avx512() -> Self { Self {
        execution_model: ExecutionModel::CpuSimd,
        simd_width_bits: 512,
        num_vector_regs: 32,
        cache_line_bytes: 64,
        shared_mem_bytes: 0,
        has_hardware_opmasks: true,
        native_f32x4_ops: true,
    }}
    
    pub fn aarch64_neon() -> Self { Self {
        execution_model: ExecutionModel::CpuSimd,
        simd_width_bits: 128,
        num_vector_regs: 32,
        cache_line_bytes: 64,
        shared_mem_bytes: 0,
        has_hardware_opmasks: false,
        native_f32x4_ops: true,
    }}
    
    // GPU presets
    pub fn gpu_wgsl_default() -> Self { Self {
        execution_model: ExecutionModel::GpuSimt,
        simd_width_bits: 1024,  // 32 lanes * 32 bits
        num_vector_regs: 255,   // Register budget per thread
        cache_line_bytes: 128,  // Coalesced 128B transaction
        shared_mem_bytes: 49152, // 48 KB workgroup shared memory
        has_hardware_opmasks: true,
        native_f32x4_ops: true,
    }}
    
    pub fn gpu_cuda_sm89() -> Self { Self {
        execution_model: ExecutionModel::GpuSimt,
        simd_width_bits: 1024,
        num_vector_regs: 255,
        cache_line_bytes: 128,
        shared_mem_bytes: 49152,
        has_hardware_opmasks: true,
        native_f32x4_ops: true,
    }}
    
    // Derived properties
    pub fn vector_bytes(&self) -> usize { self.simd_width_bits / 8 }
    pub fn register_file_bytes(&self) -> usize { self.num_vector_regs * self.vector_bytes() }
    pub fn max_tiling_working_set(&self) -> usize { self.register_file_bytes() / 2 }
}
```

## MIR Design (`src/ir/mir.rs`)

### Memory Spaces

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemorySpace {
    Global,           // Device/global memory (CPU: heap, GPU: VRAM)
    SharedWorkgroup,  // GPU: __shared__ / workgroup memory; CPU: invalid
    StackLocal,       // Per-thread stack allocation
    RegisterTile,     // Explicitly register-resident tile (no spill)
}
```

### MIR Operations

```rust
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
```

### MIR Module & Validation

```rust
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
                    target: self.target.execution_model 
                });
            }
            if *space == MemorySpace::RegisterTile {
                let ty = self.value_types.get(val_id).ok_or(...)?;
                let tile_bytes = ty.size_bytes();
                if tile_bytes > self.target.max_tiling_working_set() {
                    return Err(MirValidationError::TileTooLarge { value: *val_id, size: tile_bytes, max: self.target.max_tiling_working_set() });
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirType {
    Vector { lanes: usize, elem_bits: u8 },  // e.g., f32x4 = lanes=4, elem_bits=32
    Scalar { bits: u8 },
    Buffer { elem_type: Box<MirType>, space: MemorySpace, alignment: usize },
}
```

## HIR → MIR Lowering (`src/ir/hir_to_mir.rs`)

### Lowering Pipeline

```rust
pub fn lower_hir_to_mir(hir: &HirModule, target: TargetMachineDescriptor) -> Result<MirModule, LoweringError> {
    let mut ctx = LoweringContext::new(target);
    
    // Phase 1: Type & value mapping
    ctx.map_hir_types(hir)?;
    ctx.allocate_value_ids(hir)?;
    
    // Phase 2: Block lowering with execution-model tiling
    for block in hir.blocks_in_order() {
        ctx.lower_block(block)?;
    }
    
    // Phase 3: Layout normalization (AoS → SoA/AoSoA)
    ctx.normalize_layouts()?;
    
    // Phase 4: Predication lowering (If → Select)
    ctx.lower_predication()?;
    
    // Phase 5: Memory space assignment
    ctx.assign_memory_spaces()?;
    
    // Phase 6: Validation
    let mir = ctx.build_module();
    mir.validate()?;
    Ok(mir)
}
```

### Key Lowering Strategies

#### CPU SIMD (CpuSimd)
- **Register Blocking**: Tile outer loops so working set ≤ `target.max_tiling_working_set()`
- **Vector Width**: Map PGA multivector (4×f32x4) to `target.simd_width_bits` vectors
  - AVX2 (256-bit): 4×f32x4 = 4 YMM regs
  - AVX-512 (512-bit): 4×f32x4 = 4 ZMM regs (or 2×f32x8)
- **AoS → SoA**: Transpose `Multivector[4]` (AoS) → 4 separate `f32x4` arrays (SoA) for unit-stride loads
- **No Shared Memory**: All data in Global (heap) or StackLocal

#### GPU SIMT (GpuSimt)
- **Workgroup Mapping**: Outer parallel axes → workgroup IDs (`ParallelFor` with `GpuWorkgroups`)
- **Warp Mapping**: Inner axes → warp/thread IDs (`WarpTile` with 32 lanes)
- **Shared Memory Staging**: 
  - Load tiles from Global → SharedWorkgroup via coalesced 128B transactions
  - Compute from SharedWorkgroup → RegisterTile
  - Store RegisterTile → SharedWorkgroup → Global
- **AoSoA Layout**: Pad to 128B cache lines; interleave fields for coalesced access
- **Lane Masks**: Use `has_hardware_opmasks` for divergent control flow

### PGA Operation Lowering Examples

| HIR Op | CPU SIMD MIR | GPU SIMT MIR |
|--------|--------------|--------------|
| `GeomProd` | `SimdBlock` with 4×f32x4 FMA sequence | `WarpTile` with lane-parallel FMA; shared mem for operands |
| `Sandwich` | 2×`GeomProd` in `SimdBlock` | 2×`GeomProd` in `WarpTile`; motor in shared mem |
| `MotorChain` | Sequential `GeomProd` in `SimdBlock` | Parallel prefix in `WarpTile` using warp shuffles |
| `IntersectSphereSphere` | Scalar FMA in `SimdBlock` (1 lane) | `WarpTile` with lane-mask for active spheres |

## BackendEmitter Trait (`src/codegen/mod.rs`)

```rust
pub trait BackendEmitter {
    type Output;
    type Error: std::error::Error + Send + Sync + 'static;
    
    fn emit_module(&mut self, module: &MirModule, target: &TargetMachineDescriptor) -> Result<Self::Output, Self::Error>;
    
    fn target_features(&self) -> TargetFeatures {
        TargetFeatures::default()
    }
}

pub struct TargetFeatures {
    pub supports_fma: bool,
    pub supports_vpermilps: bool,
    pub supports_shared_memory: bool,
    pub max_workgroup_size: u32,
}

impl Default for TargetFeatures {
    fn default() -> Self { Self {
        supports_fma: true,
        supports_vpermilps: true,
        supports_shared_memory: false,
        max_workgroup_size: 1024,
    }}
}
```

### Cranelift Backend (`src/codegen/cranelift.rs`)

- **Moves existing logic** from `src/ir/backend/x86_64/implementation.rs`
- Maps `MirOp::Fma` → `vfmadd231ps`, `MirOp::Load/Store` → `vmovups` with `MemFlags::aligned()`
- Uses `target.simd_width_bits` to select YMM/ZMM register class
- Implements `emit_module` → returns `Vec<u8>` (ELF object)
- Reuses existing `emit_x86_64`, `emit_x86_64_asm`, `execute_code` signatures

### WGSL Backend (`src/codegen/wgsl.rs`) — Stub First

```rust
pub struct WgslEmitter;

impl BackendEmitter for WgslEmitter {
    type Output = String;  // WGSL source
    type Error = WgslError;
    
    fn emit_module(&mut self, module: &MirModule, target: &TargetMachineDescriptor) -> Result<String, WgslError> {
        // TODO: Implement
        // - Map MirOp::Fma → fma(a, b, c) (native WGSL)
        // - Map Load/Store Global → var<storage> / var<uniform>
        // - Map SharedWorkgroup → var<workgroup>
        // - Map WarpTile → @workgroup_size(32) + subgroup ops
        // - Map ParallelFor (GpuWorkgroups) → dispatch grid
        unimplemented!("WGSL emitter not yet implemented")
    }
}
```

### CUDA Backend (`src/codegen/cuda.rs`) — Stub First

```rust
pub struct CudaEmitter;

impl BackendEmitter for CudaEmitter {
    type Output = String;  // CUDA C++ source
    type Error = CudaError;
    
    fn emit_module(&mut self, module: &MirModule, target: &TargetMachineDescriptor) -> Result<String, CudaError> {
        // TODO: Implement
        // - Map Fma → __fmaf_rn or PTX fma.rn.f32
        // - Map SharedWorkgroup → __shared__
        // - Map WarpTile → __syncwarp() + __shfl_sync()
        // - Map ParallelFor → <<<grid, block>>>
        unimplemented!("CUDA emitter not yet implemented")
    }
}
```

### Clang Backend (`src/codegen/clang.rs`) — Stub First

```rust
pub struct ClangEmitter;

impl BackendEmitter for ClangEmitter {
    type Output = String;  // C source with vector extensions
    type Error = ClangError;
    
    fn emit_module(&mut self, module: &MirModule, target: &TargetMachineDescriptor) -> Result<String, ClangError> {
        // TODO: Implement
        // - Emit C with vector extensions:
        //   typedef float f32x4 __attribute__((ext_vector_type(4), aligned(16)));
        //   __attribute__((aligned(64))) on buffers
        //   #pragma clang loop vectorize(enable) interleave(count=4)
        // - Reject SharedWorkgroup for CPU targets (validated in MIR)
        unimplemented!("Clang emitter not yet implemented")
    }
}
```

## Migration Plan (from Existing Codebase)

### Phase 1: Scaffolding (Week 1)
1. Create `src/target/descriptor.rs` with `TargetMachineDescriptor` + presets
2. Create `src/codegen/mod.rs` with `BackendEmitter` trait
3. Create stub backends: `cranelift.rs` (empty), `wgsl.rs`, `cuda.rs`, `clang.rs`
4. Create `src/ir/hir.rs` with `HirModule`, `HirOp`, `HirType` (adapting from `GeomDag`/`GeomOp`)
5. Create `src/ir/mir.rs` with `MirModule`, `MirOp`, `MemorySpace`, `MirType`
6. Create `src/ir/hir_to_mir.rs` with lowering skeleton

### Phase 2: Cranelift Backend Migration (Week 2)
1. Move `src/ir/backend/x86_64/implementation.rs` → `src/codegen/cranelift.rs`
2. Adapt to consume `MirModule` instead of `ClassicalIR`
3. Update `emit_x86_64`, `emit_x86_64_asm`, `execute_code` signatures
4. Keep existing `ir/backend/x86_64/mod.rs` as thin re-export for compat

### Phase 3: HIR/MIR Implementation (Week 3)
1. Implement `dag_to_hir`: Convert `GeomDag` → `HirModule` (SSA form)
2. Implement HIR passes: ConstantFolding, AlgebraicSimplification, DCE
3. Implement HIR→MIR lowering with target-parameterized tiling
4. Implement layout normalization (AoS→SoA for CPU, AoSoA for GPU)
5. Implement MIR validation against `TargetMachineDescriptor`

### Phase 4: Testing & Integration (Week 4)
1. Add snapshot tests: same HIR → different MIR under AVX-512 vs CUDA SM89
2. Cranelift verification: `cranelift_codegen::verify_function` passes
3. CLI integration: Add `--target` flag to select preset
4. Deprecate path: Keep `ClassicalIR` functional during migration

## Verification Strategy

### Snapshot Testing

```rust
#[test]
fn test_hir_mir_target_tiling() {
    let hir = build_test_hir();
    let mir_avx512 = lower_hir_to_mir(&hir, TargetMachineDescriptor::x86_64_avx512()).unwrap();
    let mir_cuda = lower_hir_to_mir(&hir, TargetMachineDescriptor::gpu_cuda_sm89()).unwrap();
    
    // Verify distinct tiling strategies
    assert_ne!(mir_avx512.pretty_print(), mir_cuda.pretty_print());
    
    // Verify AVX-512 uses register tiling, CUDA uses workgroup tiling
    assert!(mir_avx512.has_register_tiling());
    assert!(mir_cuda.has_workgroup_tiling());
}
```

### Cranelift Verification

```rust
#[test]
fn test_cranelift_emitter_verification() {
    let mir = lower_test_mir(TargetMachineDescriptor::x86_64_avx2());
    let mut emitter = CraneliftEmitter::new();
    let obj = emitter.emit_module(&mir, &TargetMachineDescriptor::x86_64_avx2()).unwrap();
    
    // Verify with cranelift_codegen::verify_function
    // ... parse obj and verify each function
}
```

## Risks & Mitigations

| Risk | Mitigation |
|------|------------|
| MIR complexity explosion | Start with minimal op set (GeomProd, Sandwich, Load/Store); add incrementally |
| TargetMachineDescriptor missing knobs | Design as extensible struct with `#[non_exhaustive]`; add fields as needed |
| BackendEmitter trait too rigid | Keep trait minimal; use `TargetFeatures` for optional capabilities |
| HIR/MIR boundary unclear | Define HIR as "algebraic only", MIR as "layout+tiling+predication" |
| Existing ClassicalIR dependency | Keep ClassicalIR functional during migration; parallel pipelines |

## Performance Targets

- **Lowering latency**: HIR → MIR < 1ms for typical kernel (< 100 ops)
- **MIR validation**: < 0.5ms
- **Cranelift emission**: < 10ms for typical kernel
- **WGSL/CUDA emission**: < 5ms (string generation)
- **Generated code quality**: Within 10% of hand-tuned for GeomProd/Sandwich