# Fix Correctness Blockers — Implementation Plan

## Execution Order
Phases can be done in parallel where noted. Each phase has validation commands.

---

## Phase 1: DAG Indexing Fix (Independent — Can Start First)

### 1.1 Replace Fixed Arrays with HashMap in `topological_order`
- [ ] Change `id_to_idx = [0u32; 256]` → `HashMap<u32, usize>`
- [ ] Add bounds checking for unknown node IDs
- [ ] Return `Result<Vec<NodeId>, DagError>` instead of panicking on cycles

### 1.2 Fix `rewire_dead` — Complete Rewire
- [ ] Change `id_map = [None; 256]` → `HashMap<u32, NodeId>`
- [ ] Update `node.inputs` for all remaining nodes
- [ ] Update `node.outputs` for all remaining nodes
- [ ] Update `entry_nodes` and `exit_nodes`
- [ ] Return `Result<(), DagError>`

### 1.3 Fix `replace_contracted` — Complete Rewire
- [ ] Update `node.inputs` for all nodes
- [ ] Update `node.outputs` for all nodes
- [ ] Update `entry_nodes` and `exit_nodes`
- [ ] Return `Result<(), DagError>`

### 1.4 Add `DagError` Enum
- [ ] `CycleDetected`
- [ ] `UnknownNodeId(u32)`
- [ ] `InvalidRewire(String)`

### 1.5 Add Regression Tests for DAG
- [ ] Test: DAG with 300 nodes, IDs 1000-1299 (non-contiguous, >256)
- [ ] Test: DAG with sparse IDs (0, 100, 1000, 10000)
- [ ] Test: `rewire_dead` preserves all input/output/entry/exit references
- [ ] Test: `replace_contracted` preserves all references
- [ ] Test: Cycle detection returns error (not panic)
- [ ] Test: Unknown edge IDs return error

**Validation:**
```bash
cargo test dag 2>&1 | grep "test result: ok"
cargo test --lib topological 2>&1 | grep "test result: ok"
cargo test --lib rewire 2>&1 | grep "test result: ok"
```

---

## Phase 2: HIR-to-MIR Lowering Fix (Independent — Can Start First)

### 2.1 Add Missing MirOps
- [ ] Add `RedundancyMetric { dst: ValueId, motor: ValueId }` to `MirOp`
- [ ] Add `MotorReverse { dst: ValueId, motor: ValueId }` to `MirOp`
- [ ] Update `has_register_tiling`/`has_workgroup_tiling` if needed

### 2.2 Implement `get_scalar_value`
- [ ] Build `const_scalars: HashMap<ValueId, f32>` during lowering
- [ ] Populate from `HirOp::ConstMultivector` (component[0]) and `HirOp::ConstScalar`
- [ ] Return scalar or `LoweringError::ValueAllocation`

### 2.3 Fix `RedundancyMetric` Lowering
- [ ] Lower to `MirOp::RedundancyMetric` (not `GeomProd`)
- [ ] Add proper MirOp handling in Cranelift backend

### 2.4 Fix `MakePlane/Point/Line/Motor` Lowering
- [ ] Use `get_scalar_value` for component extraction
- [ ] Emit `ConstVector` with correct components

### 2.5 Fix `ConstMultivector` Lowering
- [ ] Ensure 16 components preserved (not truncated)
- [ ] Verify `multivector_to_components` produces 16 f32s

### 2.6 Add LoweringError Variants
- [ ] `UnsupportedOperation(String)`
- [ ] `MalformedHIR(String)`

### 2.7 Add Regression Tests for HIR-to-MIR
- [ ] Test: Each HIR op lowers to correct MirOp
- [ ] Test: `RedundancyMetric` → `MirOp::RedundancyMetric`
- [ ] Test: `get_scalar_value` works for const operands
- [ ] Test: Unsupported HIR ops return `LoweringError`
- [ ] Test: ConstMultivector preserves 16 components

**Validation:**
```bash
cargo test hir_to_mir 2>&1 | grep "test result: ok"
cargo test lower 2>&1 | grep "test result: ok"
```

---

## Phase 3: Cranelift Backend — Representation & Core Ops

### 3.1 Change Value Mapping to 4×F32X4 per Multivector
- [ ] Define `MultivectorValue { s_v, v0_b, b2_t, t_ps: Value }`
- [ ] Change `value_map: HashMap<ValueId, Value>` → `HashMap<ValueId, MultivectorValue>`
- [ ] Update `get_or_load_value` / `get_or_create_zero` to return `MultivectorValue`

### 3.2 Implement Full GeomProd (40+ FMA)
- [ ] Port `multivector.rs::geom_prod_table` coefficient table
- [ ] For each output lane (s_v, v0_b, b2_t, t_ps), emit FMA sequence
- [ ] Use `builder.ins().fma(a, b, c)` for each term
- [ ] Handle 16×16 = 256 coefficient products

### 3.3 Implement Correct Sandwich
- [ ] Add `MotorReverse` MirOp lowering (negate dual/translation parts)
- [ ] Sandwich = `GeomProd(GeomProd(M, X), M_reverse)`

### 3.4 Implement ConstVector (16 Components)
- [ ] Split 16 f32s into 4×F32X4 constants
- [ ] Store all 4 in `MultivectorValue`

### 3.5 Implement Missing Operations
- [ ] `Wedge` — antisymmetric product (~12 FMA)
- [ ] `Vee` — regressive product via duality
- [ ] `Project` — `a ⌋ b = (a * b.reverse()).grade(0..3)`
- [ ] `Reject` — `a - Project(a, b)`
- [ ] `IntersectPlanes` — meet of two planes
- [ ] `IntersectSphereSphere` — scalar distance test
- [ ] `RedundancyMetric` — `dir·dir + mom·mom`

### 3.6 Fix Execution — Use Input/Output Buffers
- [ ] Load inputs from `input_ptr` at MIR offsets
- [ ] Store outputs to `output_ptr` at MIR offsets
- [ ] Update `execute_code_mir` to prepare buffers from MIR `value_spaces`

### 3.7 Add Cranelift Regression Tests
- [ ] Test: GeomProd with known multivectors → verify 16 output components
- [ ] Test: Sandwich with known rotor + point → verify rotated point
- [ ] Test: ConstVector preserves all 16 components
- [ ] Test: Each implemented op produces correct output
- [ ] Test: Unsupported ops return clear error in `emit_mir_op`
- [ ] Test: End-to-end execution with nontrivial inputs

**Validation:**
```bash
cargo test cranelift 2>&1 | grep "test result: ok"
cargo run -- examples/wedge.pga --emit=exec 2>&1  # wedge test
cargo run -- examples/sandwich.pga --emit=exec 2>&1  # sandwich test
```

---

## Phase 4: Target Selection Fix

### 4.1 Make `create_module` Target-Aware
- [ ] Map `ExecutionModel::CpuSimd` + `simd_width_bits` to Triple/ISA features
- [ ] AVX2 (256) → x86_64 +avx2,+fma
- [ ] AVX-512 (512) → x86_64 +avx512,+fma
- [ ] NEON (128) → aarch64 +neon
- [ ] GPU targets → return explicit unsupported error

### 4.2 Update `vector_type_for_target`
- [ ] 128 → F32X4 (NEON/SSE)
- [ ] 256 → F32X4 (AVX2 YMM = 4xf32)
- [ ] 512 → F32X8 (AVX-512 ZMM = 8xf32)

### 4.3 CLI Target Validation
- [ ] Add `is_executable_on_host()` to `TargetMachineDescriptor`
- [ ] In `main.rs`, for `--emit exec`, check target executability
- [ ] Exit with clear error if not executable on host

### 4.4 Add Target Tests
- [ ] Test: `--target=avx2` emits AVX2 instructions
- [ ] Test: `--target=avx512` emits AVX-512 (or errors on non-AVX512 host)
- [ ] Test: `--target=neon` errors on x86 host for exec
- [ ] Test: GPU targets error for Cranelift backend

**Validation:**
```bash
cargo run -- --target=avx2 examples/simple.pga --emit=asm 2>&1 | grep vfmadd
cargo run -- --target=avx512 examples/simple.pga --emit=asm 2>&1  # should work or clear error
cargo run -- --target=neon examples/simple.pga --emit=exec 2>&1  # should error on x86
```

---

## Phase 5: Integration & E2E Tests

### 5.1 Wedge E2E Test
- [ ] Create `examples/wedge.pga` with wedge operation
- [ ] Test: `--emit=hir` shows Wedge
- [ ] Test: `--emit=mir` shows Wedge MirOp
- [ ] Test: `--emit=exec` produces correct output

### 5.2 Sandwich E2E Test
- [ ] Create `examples/sandwich.pga` with motor sandwich
- [ ] Test full pipeline

### 5.3 Full Test Suite
- [ ] `cargo test` — all tests pass
- [ ] `cargo build --release` — clean build
- [ ] `cargo clippy` — no new warnings

**Validation:**
```bash
cargo test 2>&1 | tail -30
cargo build --release 2>&1 | tail -5
```

---

## Rollback Points

| Phase | Files | Rollback Command |
|-------|-------|------------------|
| 1 | `src/ir/dag.rs` | `git checkout HEAD -- src/ir/dag.rs` |
| 2 | `src/ir/mir.rs`, `src/ir/hir_to_mir.rs` | `git checkout HEAD -- src/ir/mir.rs src/ir/hir_to_mir.rs` |
| 3 | `src/codegen/cranelift.rs` | `git checkout HEAD -- src/codegen/cranelift.rs` |
| 4 | `src/codegen/cranelift.rs`, `src/main.rs` | `git checkout HEAD -- src/codegen/cranelift.rs src/main.rs` |

---

## Notes

- **Parallelism**: Phases 1 and 2 are independent — can be done in parallel
- **Dependencies**: Phase 3 depends on Phase 2 (MirOp changes); Phase 4 independent; Phase 5 depends on 3,4
- **Compat**: Keep ClassicalIR pipeline functional during migration
- **Nightly**: Required for `std::simd` — use `rustup run nightly cargo test`