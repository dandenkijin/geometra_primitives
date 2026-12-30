# Multi-Backend Progressive Lowering & Target-Parameterized IR

## Goal

Refactor the single Cranelift pipeline into a three-tier progressive lowering architecture inspired by MLIR:
1. **HIR** — High-Level Domain IR (pure algebraic, zero hardware awareness)
2. **MIR** — Mid-Level Target-Parameterized IR (unified multi-target hub with layout/tiling/predication)
3. **BackendEmitters** — Thin, stateless translators from MIR to target code (Cranelift, WGSL, CUDA, Clang/LLVM)

## Background

The geometra_pg compiler currently lowers PGA (Projective Geometric Algebra) operations directly to Cranelift IR via ClassicalIR. To support heterogeneous execution — fast native CPU compilation (Cranelift), GPU compute kernels (WGSL/CUDA), and deep C/C++ ABI interop with maximum optimization (Clang/LLVM) — we need a target-parameterized intermediate representation that separates domain logic from target-specific transformations.

## Requirements

### Tier 1: High-Level Domain IR (`hir`)

- **Representation**: Pure SSA dataflow DAG representing domain math (PGA multivectors, geometric products, rotors, motors), structured types, and algebraic primitives.
- **Location**: `src/ir/hir.rs`
- **Responsibilities**:
  - Domain-specific algebraic simplification (e.g., geometric product identities, rotor normalization)
  - Constant folding and propagation
  - Dead-code elimination
  - Canonicalization of PGA operations
- **Constraints**: Zero backend or target imports. Zero dependencies on `cranelift_*`, `wgpu`, `nvptx`, or any codegen crate.
- **Operations**: GeomProd, Wedge, Vee, Sandwich, Project, Reject, Chain, Rotor, Motor, Line, Pseudoscalar, Intersect, RedundancyMetric, SphereIntersect
- **Types**: Multivector (16-coefficient R³,⁰,¹ PGA), scalar, plane, point, line, motor, rotor

### Tier 2: Mid-Level Target-Parameterized IR (`mir`)

- **Representation**: Explicitly tiled, predicated, layout-aware vector/buffer IR with explicit memory spaces and parallel iteration constructs (`ParallelFor`, `WarpTile`, `SimdBlock`).
- **Location**: `src/ir/mir.rs`
- **Target Descriptor Injection**: All Tier 2 passes parameterized via `TargetMachineDescriptor`:
  ```rust
  pub enum ExecutionModel { CpuSimd, GpuSimt }
  
  pub struct TargetMachineDescriptor {
      pub execution_model: ExecutionModel,
      pub simd_width_bits: usize,        // CPU: 128/256/512 | GPU: warp_width * 32
      pub num_vector_regs: usize,        // CPU: 16 (AVX2), 32 (AVX-512) | GPU: reg budget/thread
      pub cache_line_bytes: usize,       // CPU: 64 | GPU: 128 (coalesced transaction)
      pub shared_mem_bytes: usize,       // CPU: 0 | GPU: e.g., 49152 (48 KB)
      pub has_hardware_opmasks: bool,    // true for AVX-512/SVE/SIMT lane masks
      pub native_f32x4_ops: bool,        // true for WGSL vec4<f32>, NEON, SSE/AVX
  }
  ```
- **Responsibilities**:
  - **Memory Layout & Coalescing**: Convert AoS → SoA/AoSoA padded to `cache_line_bytes` (64B CPU, 128B GPU)
  - **Execution-Model Tiling**:
    - `CpuSimd`: Tile loops to fit `num_vector_regs * (simd_width_bits / 8)` to avoid L1 spills
    - `GpuSimt`: Map outer axes to workgroup/thread indices; stage shared tiles into `shared_mem_bytes`
  - **Branch Elimination**: Lower conditionals → predicated `select` / lane-mask operations
  - **Explicit Memory Spaces**: `Global`, `SharedWorkgroup`, `StackLocal`, `RegisterTile`
- **Constraints**: Zero dependencies on backend crates. All hot-path data structures enforce deterministic, zero-allocation execution.

### Tier 3: Pluggable Backend Emitters (`codegen::*`)

- **Trait**: `BackendEmitter` consuming validated MIR:
  ```rust
  pub trait BackendEmitter {
      type Output;
      type Error;
      fn emit_module(&mut self, module: &MirModule, target: &TargetMachineDescriptor) -> Result<Self::Output, Self::Error>;
  }
  ```
- **Backends**:
  1. `codegen::cranelift` — Maps MIR SIMD vectors (`f32x4`, `f32x8`) and aligned `MemFlags` to `cranelift_codegen::ir`
  2. `codegen::wgsl` — Maps MIR `GpuSimt` indexing, shared memory tiles, `f32x4` ops → WGSL (`vec4<f32>`, `@workgroup_size`)
  3. `codegen::cuda` — Maps to CUDA C++/PTX (`float4`, `__shared__`)
  4. `codegen::clang` — Emits LLVM IR or C/C++ with vector intrinsics/attributes (`__attribute__((aligned(64)))`, `#pragma clang loop vectorize(enable)`)

### TargetMachineDescriptor Presets

| Preset | ExecutionModel | simd_width_bits | num_vector_regs | cache_line_bytes | shared_mem_bytes | has_hardware_opmasks | native_f32x4_ops |
|--------|----------------|-----------------|-----------------|------------------|------------------|----------------------|------------------|
| `x86_64_avx2()` | CpuSimd | 256 | 16 | 64 | 0 | false | true |
| `x86_64_avx512()` | CpuSimd | 512 | 32 | 64 | 0 | true | true |
| `aarch64_neon()` | CpuSimd | 128 | 32 | 64 | 0 | false | true |
| `gpu_wgsl_default()` | GpuSimt | 1024 (32-wide warp) | 255 | 128 | 49152 | true | true |
| `gpu_cuda_sm89()` | GpuSimt | 1024 | 255 | 128 | 49152 | true | true |

### HIR → MIR Progressive Lowering

- **Layout Normalization**: AoS → SoA/AoSoA with `cache_line_bytes` alignment
- **Execution-Model Tiling**:
  - CPU: Register blocking to fit vector register file
  - GPU: Workgroup tiling with shared memory staging
- **Memory Space Annotation**: Explicit address spaces on all buffers
- **Predication**: Branch → select/lane-mask lowering

### Verification & Snapshot Tests

- Deterministic text pretty-printers for HIR and MIR
- Unit tests: Same HIR module → distinct MIR tiling/memory layouts under `x86_64_avx512()` vs `gpu_cuda_sm89()`
- Cranelift backend: `cranelift_codegen::verify_function` passes
- MIR validation: Reject backend-unsupported constructs (e.g., `SharedWorkgroup` on `CpuSimd`) before emitter

## Acceptance Criteria

| Criterion | Verification |
|-----------|--------------|
| HIR module with PGA ops compiles and prints deterministically | `cargo test hir_pretty_print` |
| Identical HIR lowers to different MIR under AVX-512 vs CUDA SM89 | `cargo test mir_target_tiling` |
| MIR validation rejects `SharedWorkgroup` on `CpuSimd` target | `cargo test mir_validation` |
| Cranelift emitter produces verified `cranelift_codegen::ir::Function` | `cargo test cranelift_verify` |
| WGSL emitter produces syntactically valid WGSL for a simple kernel | `cargo test wgsl_emit` |
| CUDA emitter produces syntactically valid CUDA C++ for a simple kernel | `cargo test cuda_emit` |
| Clang emitter produces valid C with vector attributes | `cargo test clang_emit` |
| All presets construct without panic | `cargo test target_presets` |
| Zero backend crate dependencies in `hir` and `mir` modules | `cargo tree -p geometra_pg | grep -E "cranelift|wgpu|nvptx" \|\| true` returns nothing for hir/mir |
| Hot-path MIR structures use zero-allocation patterns | Manual review + `cargo test --release` benchmarks |

## Out of Scope

- NeuromorphicIR backend (separate target)
- Auto-vectorization of scalar fallback paths
- Register allocation beyond MIR's explicit tiling (handled by MIR)
- Debug info / DWARF emission
- Incremental compilation / caching (handled by dual-db-cascade task)
- Full WGSL/CUDA/Clang backend implementations (stubs/scaffolds only in this task)

## Notes

- This is a complex task requiring `design.md` and `implement.md` before `task.py start`.
- The PRD captures requirements only; technical design goes in `design.md`.
- Implementation plan with ordered checklist and validation commands goes in `implement.md`.