# Multi-Backend Progressive Lowering — Implementation Plan

## Execution Order

This plan must be executed in sequence. Each phase has validation commands that must pass before proceeding.

---

## Phase 1: Scaffolding & Type Definitions

### 1.1 Create Target Descriptor Module
- [ ] Create `src/target/mod.rs`
- [ ] Create `src/target/descriptor.rs` with:
  - `ExecutionModel` enum (CpuSimd, GpuSimt)
  - `TargetMachineDescriptor` struct
  - Preset constructors: `x86_64_avx2()`, `x86_64_avx512()`, `aarch64_neon()`, `gpu_wgsl_default()`, `gpu_cuda_sm89()`
  - Derived property methods: `vector_bytes()`, `register_file_bytes()`, `max_tiling_working_set()`

**Validation:**
```bash
cargo build --lib 2>&1 | grep -E "^error" || echo "BUILD OK"
cargo test target_presets 2>&1 | grep "test result: ok" || echo "TESTS PENDING"
```

### 1.2 Create Codegen Module & BackendEmitter Trait
- [ ] Create `src/codegen/mod.rs` with:
  - `BackendEmitter` trait
  - `TargetFeatures` struct
  - Error types for each backend
- [ ] Create stub backends: `cranelift.rs`, `wgsl.rs`, `cuda.rs`, `clang.rs` (each with `unimplemented!()`)

**Validation:**
```bash
cargo build --lib 2>&1 | grep -E "^error" || echo "BUILD OK"
```

### 1.3 Create HIR Module
- [ ] Create `src/ir/hir.rs` with:
  - `HirOp` enum (all PGA ops from GeomOp + control flow)
  - `ValueId`, `BlockId` types
  - `HirBlock`, `HirModule` structs
  - `HirType` enum
  - `build_hir_from_ast()` function (delegates to existing pipeline + `dag_to_hir`)
- [ ] Create `src/ir/hir_passes.rs` with pass infrastructure

**Validation:**
```bash
cargo build --lib 2>&1 | grep -E "^error" || echo "BUILD OK"
```

### 1.4 Create MIR Module
- [ ] Create `src/ir/mir.rs` with:
  - `MemorySpace` enum
  - `MirOp` enum
  - `ParallelismKind`, `BarrierScope`
  - `MirType` enum
  - `MirBlock`, `MirModule` structs with `validate()`
  - `MirValidationError` types

**Validation:**
```bash
cargo build --lib 2>&1 | grep -E "^error" || echo "BUILD OK"
```

### 1.5 Create HIR→MIR Lowering Skeleton
- [ ] Create `src/ir/hir_to_mir.rs` with:
  - `LoweringContext` struct
  - `lower_hir_to_mir()` entry point
  - Phase stubs: type mapping, block lowering, layout normalization, predication, memory spaces

**Validation:**
```bash
cargo build --lib 2>&1 | grep -E "^error" || echo "BUILD OK"
```

### 1.6 Update IR Module Exports
- [ ] Update `src/ir/mod.rs` to re-export new modules:
  ```rust
  pub mod hir;
  pub mod mir;
  pub mod hir_to_mir;
  pub mod target;
  pub mod codegen;
  ```

**Validation:**
```bash
cargo build --lib 2>&1 | grep -E "^error" || echo "BUILD OK"
cargo test 2>&1 | tail -20
```

---

## Phase 2: Cranelift Backend Migration

### 2.1 Move Existing Implementation
- [ ] Copy `src/ir/backend/x86_64/implementation.rs` → `src/codegen/cranelift.rs`
- [ ] Update imports to use new MIR types
- [ ] Implement `BackendEmitter` for `CraneliftEmitter`
- [ ] Map `MirOp` → Cranelift IR (Fma→vfmadd231ps, Load/Store→vmovups, etc.)

### 2.2 Adapt Emission Functions
- [ ] Update `emit_module(&MirModule, &TargetMachineDescriptor) -> Result<Vec<u8>, Error>`
- [ ] Keep `emit_x86_64(ClassicalIR)` as deprecated wrapper for compat
- [ ] Update `emit_x86_64_asm` and `execute_code` similarly

### 2.3 Register Class Selection by SIMD Width
- [ ] Use `target.simd_width_bits` to select YMM (256) vs ZMM (512) registers
- [ ] Configure Cranelift `flags` for `enable_simd`, `enable_fma`, `opt_level`

**Validation:**
```bash
cargo build --lib 2>&1 | grep -E "^error" || echo "BUILD OK"
cargo test --lib cranelift 2>&1 | grep "test result: ok"
cargo test --lib 2>&1 | grep "test result: ok"
```

---

## Phase 3: HIR/MIR Implementation

### 3.1 Implement DAG → HIR Conversion
- [ ] Create `dag_to_hir(dag: &GeomDag) -> HirModule` in `hir.rs`
- [ ] Convert `GeomNode` → `HirOp` with SSA value IDs
- [ ] Preserve `NodeAttrs.invariance` as HIR metadata
- [ ] Handle constant nodes (`const_value`) → `ConstMultivector`

### 3.2 Implement HIR Passes
- [ ] `ConstantFolding`: Evaluate known constants
- [ ] `AlgebraicSimplification`: PGA identities (GeomProd(a,1)→a, Wedge(a,a)→0, etc.)
- [ ] `DeadCodeElimination`: Remove unused values, unreachable blocks
- [ ] `Canonicalization`: Sort commutative operands
- [ ] `GradeValidation`: Type-check grades

### 3.3 Implement HIR→MIR Lowering — Core Phases
- [ ] Phase 1: Type & value ID mapping
- [ ] Phase 2: Block lowering with execution-model tiling
  - CPU: Register blocking to `max_tiling_working_set()`
  - GPU: Workgroup/warp mapping via `ParallelFor`/`WarpTile`
- [ ] Phase 3: Layout normalization (AoS→SoA for CPU, AoSoA for GPU)
- [ ] Phase 4: Predication lowering (If → Select)
- [ ] Phase 5: Memory space assignment (Global/SharedWorkgroup/StackLocal/RegisterTile)
- [ ] Phase 6: MIR validation

### 3.4 Implement PGA Op Lowering
- [ ] `GeomProd` → 4×f32x4 FMA sequence (CPU) / WarpTile FMA (GPU)
- [ ] `Sandwich` → 2×GeomProd
- [ ] `MotorChain` → Sequential (CPU) / Parallel prefix (GPU)
- [ ] `IntersectSphereSphere` → Scalar FMA
- [ ] Load/Store with correct `MemorySpace` and alignment

**Validation:**
```bash
cargo build --lib 2>&1 | grep -E "^error" || echo "BUILD OK"
cargo test --lib hir_mir 2>&1 | grep "test result: ok"
cargo test --lib 2>&1 | grep "test result: ok"
```

---

## Phase 4: Testing & Verification

### 4.1 Snapshot Tests
- [ ] Create `tests/mir_target_tiling.rs`:
  - Build test HIR
  - Lower to MIR under AVX-512 and CUDA SM89
  - Assert distinct pretty-printed MIR
  - Assert CPU has register tiling, GPU has workgroup tiling

### 4.2 MIR Validation Tests
- [ ] Test `SharedWorkgroup` on `CpuSimd` → validation error
- [ ] Test oversized `RegisterTile` → validation error
- [ ] Test valid MIR passes validation

### 4.3 Cranelift Verification Tests
- [ ] Emit Cranelift module from MIR
- [ ] Parse ELF object, extract functions
- [ ] Run `cranelift_codegen::verify_function` on each

### 4.4 Target Preset Tests
- [ ] All 5 presets construct without panic
- [ ] Derived properties compute correctly

### 4.5 CLI Integration
- [ ] Add `--target` flag to `main.rs` (values: avx2, avx512, neon, wgsl, cuda)
- [ ] Map flag to `TargetMachineDescriptor` preset
- [ ] Use new pipeline when `--target` specified, fallback to ClassicalIR for default

**Validation:**
```bash
cargo test 2>&1 | grep "test result: ok"
cargo test --lib 2>&1 | grep "test result: ok"
cargo run -- --help 2>&1 | grep "target"
```

---

## Phase 5: GPU Backend Stubs (Optional — Can Be Follow-up Tasks)

### 5.1 WGSL Backend Scaffold
- [ ] Implement `WgslEmitter.emit_module` for basic ops
- [ ] Generate valid WGSL syntax for GeomProd/Sandwich

### 5.2 CUDA Backend Scaffold
- [ ] Implement `CudaEmitter.emit_module` for basic ops
- [ ] Generate valid CUDA C++ syntax

### 5.3 Clang Backend Scaffold
- [ ] Implement `ClangEmitter.emit_module` for basic ops
- [ ] Generate valid C with vector extensions

**Validation:**
```bash
cargo test wgsl_emit 2>&1 | grep "test result: ok" || echo "STUB TESTS"
cargo test cuda_emit 2>&1 | grep "test result: ok" || echo "STUB TESTS"
cargo test clang_emit 2>&1 | grep "test result: ok" || echo "STUB TESTS"
```

---

## Acceptance Checklist (All Must Pass)

| Criterion | Command | Expected |
|-----------|---------|----------|
| All tests pass | `cargo test` | `test result: ok` |
| No backend deps in hir/mir | `cargo tree -p geometra_pg | grep -E "cranelift|wgpu|nvptx" \|\| true` | No hir/mir deps |
| Cranelift verifies | `cargo test cranelift_verify` | `test result: ok` |
| Target tiling differs | `cargo test mir_target_tiling` | `test result: ok` |
| MIR validation works | `cargo test mir_validation` | `test result: ok` |
| Presets construct | `cargo test target_presets` | `test result: ok` |
| CLI has --target | `cargo run -- --help` | Shows target flag |
| Clean build | `cargo build --release` | Success |

---

## Rollback Points

If any phase fails validation:
1. **Phase 1-2**: Revert `src/codegen/` and `src/target/` — existing Cranelift backend untouched
2. **Phase 3**: Revert `src/ir/hir.rs`, `src/ir/mir.rs`, `src/ir/hir_to_mir.rs` — ClassicalIR pipeline intact
3. **Phase 4**: Tests only — no production code changes

---

## Notes

- **Parallelism**: Phases 1.1-1.5 can be done in parallel (independent files)
- **Dependencies**: Phase 2 depends on Phase 1.2; Phase 3 depends on Phase 1.3-1.5; Phase 4 depends on Phase 3
- **Compat**: Keep `ClassicalIR` and `ir/backend/x86_64/` functional throughout for zero-downtime migration
- **Nightly**: Requires nightly Rust for `std::simd` (already in use)