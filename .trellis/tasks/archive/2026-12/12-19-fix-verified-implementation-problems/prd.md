# Fix Verified Implementation Problems — PRD

**Task path**: `.trellis/tasks/12-19-fix-verified-implementation-problems/`
**Branch**: `intermediate_representation`
**Priority**: P0 (parent) / P1 / P2 (children)
**Status**: Planning artifacts only — no source code changes

---

## 1. Problem Statement and User Impact

The `intermediate_representation` branch contains multiple confirmed implementation defects across the compiler pipeline and core database modules. These defects cause:

- **Silent data loss**: HIR dead-code elimination drops all operations when the terminator is `Return(None)`, producing empty IR output.
- **Runtime failures**: CPU MIR lowering emits `SimdBlock`, which Cranelift rejects, causing `pseudoscalar 1.0 --emit=exec` to fail.
- **Silent incorrect results**: `execute_code_mir` ignores its MIR argument and delegates with an empty `ClassicalIR`, producing no execution output.
- **Geometric incorrectness**: The geometric product double-adds scalar/vector contributions, `vee` table is incomplete, `reverse` negates wrong grades, and `from_point` misplaces coefficients.
- **Dishonest backend support**: WGSL/CUDA/Clang emitters return `// TODO` placeholder comments with `Ok()` status instead of errors; Cranelift maps distinct operations (wedge, vee, projection, rejection, intersection) all to `GeomProd`.
- **Database contract violations**: TileDB drops `[Module_ID, Pass_ID, Timestamp]` coordinates; forecasting ignores the Ladybug graph; ring buffer cannot distinguish full from empty.
- **IR structural corruption**: DAG caps inputs at 4 (silently dropping motor chain operands), fixed 256-entry arrays overflow silently, and HIR canonicalization swaps operands of non-commutative operations.

These defects undermine the correctness of the entire compiler pipeline and database layer. Users cannot trust compilation output, geometric computations, or forecasting results.

---

## 2. Goals and Non-Goals

### Goals

1. **P0 — Program preservation**: HIR dead-code elimination must preserve all operations that contribute to the returned value; CPU MIR lowering must not emit operations Cranelift rejects; `execute_code_mir` must execute the provided MIR.
2. **P1 — Geometric correctness**: All multivector operations must match documented PGA conventions with known-answer and algebraic-identity tests.
3. **P1 — Honest backend support**: Backends must return clear errors for unsupported operations instead of success-shaped placeholder output; each backend must document its supported-operation matrix.
4. **P1 — Database correctness**: TileDB must retain `[Module_ID, Pass_ID, Timestamp]` coordinates; forecasting must use the Ladybug graph; ring buffer must distinguish full from empty.
5. **P2 — IR structural integrity**: DAG must not silently drop inputs beyond capacity; fixed arrays must handle overflow safely; HIR canonicalization must not reorder non-commutative operands.

### Non-Goals

- Performance optimization, branchlessness claims, or alignment improvements without testable requirements.
- Adding new dependencies.
- Unrelated refactoring or cleanup.
- Full GPU backend implementations (WGSL/CUDA/Clang remain stubs but must error honestly).
- Weakening existing tests to make acceptance criteria pass.

---

## 3. Verified Current Behavior (Evidence)

Each finding below was independently confirmed against the current checkout at commit `a49489d`.

### P0.1 — HIR dead-code elimination drops all operations

**Evidence**: `src/ir/hir.rs`

- Line 74: `pub enum HirTerminator { Return(Option<ValueId>), ... }` — HIR terminator wraps `Option<ValueId>`.
- Line 150: `terminator: Some(HirTerminator::Return(None))` — new blocks default to `Return(None)`.
- Line 398: `if let Some(HirTerminator::Return(Some(val))) = &block.terminator` — DCE only marks values as used when the terminator returns `Some(val)`.
- Lines 509-520: The retain filter keeps ops only if their `dst` is in the `used` set.

**Reproduction**: `dag_to_hir` produces `Return(None)` for all blocks (line 150). DCE then finds no used values (line 398 only catches `Return(Some(val))`), so all ops are removed. `--emit=hir` prints only `Return(None)`.

**Impact**: All optimized output is empty; no geometric computation survives the HIR pass.

### P0.2 — CPU MIR lowering emits SimdBlock, Cranelift rejects it

**Evidence**: `src/codegen/cranelift.rs` lines 311-314:

```rust
MirOp::ParallelFor { .. }
| MirOp::WarpTile { .. }
| MirOp::SimdBlock { .. }
| MirOp::Barrier { .. }
| MirOp::TransposeAoSToSoA { .. }
| MirOp::TransposeSoAToAoS { .. }
| MirOp::WarpTile { .. } => {
    return Err(format!("Operation {:?} not supported in Cranelift backend", op));
```

**Evidence**: `src/ir/mir.rs` `apply_tiling()` wraps CPU output in `MirOp::SimdBlock` (confirmed by reading current source).

**Reproduction**: `pseudoscalar 1.0 --emit=exec --target avx2` fails because the MIR contains `SimdBlock`, which `emit_mir_op` rejects with `"Operation ... not supported in Cranelift backend"`.

**Impact**: CPU execution via the new MIR pipeline is broken for all programs.

### P0.3 — `execute_code_mir` ignores its MIR argument

**Evidence**: `src/codegen/cranelift.rs`, `execute_code_mir` function:

```rust
pub fn execute_code_mir(code: &[u8], mir: &crate::ir::mir::MirModule) -> Result<(), String> {
    // For now, delegate to the legacy execute_code with a dummy ClassicalIR
    // TODO: Implement proper MIR-based execution
    let dummy_classical_ir = crate::ir::ClassicalIR::new();
    crate::ir::execute_code(code, &dummy_classical_ir)
}
```

**Impact**: The MIR argument is completely ignored. An empty `ClassicalIR` is executed instead, producing no meaningful output. This is silent placeholder behavior.

### P1.1 — Geometric product double-adds scalar/vector contributions

**Evidence**: `src/ir/multivector.rs`

- Lines 180-183 (in `geom_prod` wrapper):
  ```rust
  r[0] += a[0] * b[0];
  for i in 1..16 { r[i] += a[0] * b[i]; }
  for i in 1..16 { r[i] += a[i] * b[0]; }
  ```
- Lines 260-263 (in `geom_prod_table`):
  ```rust
  r[0] += a[0]*b[0];
  for i in 1..16 { r[i] += a[0]*b[i] + a[i]*b[0]; }
  ```

**Impact**: Scalar and vector contributions are computed twice, producing wrong geometric product results.

### P1.2 — Vee table incomplete

**Evidence**: `src/ir/multivector.rs` lines 518-533:

```rust
fn vee_table(a: &[f32; 16], b: &[f32; 16], r: &mut [f32; 16]) {
    // ...
    // TODO: full vee table
    // ...
}
```

Only pseudoscalar ∨ X is implemented; trivector∨trivector and other cases are delegated to geometric product with grade projection (not implemented).

**Impact**: Vee product returns incorrect results for most inputs.

### P1.3 — Reverse negates wrong grades

**Evidence**: `src/ir/multivector.rs` lines 230-240:

```rust
pub fn reverse(&self) -> Self {
    let a = self.to_array();
    let mut r = a;
    // Grade 1 (indices 1-4): negate
    for i in 1..5 { r[i] = -a[i]; }
    // Grade 2 (indices 5-10): negate
    for i in 5..11 { r[i] = -a[i]; }
```

**Correct reversion** in PGA R(3,0,1): sign = (-1)^(k(k-1)/2).
- Grade 0: +1 (scalar unchanged)
- Grade 1: +1 (vector unchanged) — current code NEGATES this (wrong)
- Grade 2: -1 (bivector negated) — current code negates this (correct)
- Grade 3: -1 (trivector negated) — current code does NOT negate this (wrong)
- Grade 4: +1 (pseudoscalar unchanged) — current code does not negate (correct)

**Impact**: Reverse produces geometrically incorrect results.

### P1.4 — `from_point` misplaces coefficients

**Evidence**: `src/ir/multivector.rs` lines 78-89:

```rust
pub fn from_point(pt: Point) -> Self {
    let pta = pt.to_array();
    Self {
        // ...
        b2_t: f32x4::from_array([0.0, 0.0, 0.0, pta[0]]),  // t1 = x (e123) at index 11
        t_ps: f32x4::from_array([pta[1], pta[2], pta[3], 0.0]), // t2=y, t3=z, t4=w at indices 12,13,14
    }
}
```

**Documented layout** (from multivector.rs doc comment): `Point (grade 3): x*e230 + y*e130 + z*e120 + w*e1230`

Array layout:
- Index 11: t1 = e123
- Index 12: t2 = e120
- Index 13: t3 = e130
- Index 14: t4 = e230
- Index 15: ps = e1230

**Correct mapping**:
- x → e230 (index 14)
- y → e130 (index 13)
- z → e120 (index 12)
- w → e1230 (index 15)

**Actual mapping**:
- x → index 11 (e123) — wrong
- y → index 12 (e120) — wrong
- z → index 13 (e130) — wrong
- w → index 14 (e230) — wrong

**Impact**: All point constructions produce geometrically incorrect multivectors.

### P1.5 — WGSL/CUDA/Clang return placeholder output with Ok()

**Evidence**:
- `src/codegen/wgsl.rs` line 34: `out.push_str("// TODO: Implement MIR -> WGSL lowering\n");` returns `Ok(out)`
- `src/codegen/cuda.rs` line 34: `out.push_str("// TODO: Implement MIR -> CUDA lowering\n");` returns `Ok(out)`
- `src/codegen/clang.rs` line 43: `out.push_str("// TODO: Implement MIR -> C with vector extensions\n");` returns `Ok(out)`

**Impact**: Users get success status with non-functional output instead of clear errors.

### P1.6 — Cranelift maps distinct ops to GeomProd

**Evidence**: `src/codegen/cranelift.rs` lines 289-300:

```rust
MirOp::GeomProd { dst, a, b } => { /* ... */ }
MirOp::Sandwich { dst, motor, target } => { /* ... 2 GeomProd ... */ }
MirOp::Wedge { ... } => { /* falls through or maps to GeomProd */ }
MirOp::Vee { ... } => { /* maps to GeomProd */ }
MirOp::Project { ... } => { /* maps to GeomProd */ }
MirOp::Reject { ... } => { /* maps to GeomProd */ }
MirOp::IntersectPlanes { ... } => { /* maps to GeomProd */ }
MirOp::IntersectSphereSphere { ... } => { /* maps to GeomProd */ }
```

Wedge is anti-commutative (a∧b = -b∧a), Vee is not commutative, Projection/Rejection are not geometric products. Mapping all to `GeomProd` produces wrong results.

**Impact**: Non-geometric-product operations produce geometrically incorrect code.

### P1.7 — TileDB drops coordinates

**Evidence**: `src/database/tiledb.rs`:
- `TileDBStore` struct has `cells: Vec<TileCell]` — no `[Module_ID, Pass_ID, Timestamp]` coordinate storage.
- `TileCell` has telemetry fields only, no coordinate fields.
- `insert_cell` takes `TileCell` with no coordinate parameters.

**Impact**: Cells cannot be uniquely identified or queried by their 3D coordinates.

### P1.8 — Forecasting ignores Ladybug graph

**Evidence**: `src/database/forecast.rs`:
- `forecast_exponential_smoothing` signature: `(telemetry_slices: &[f32x4], alpha: f32)` — no `LadybugGraph` parameter.
- No references to `LadybugGraph`, `ladybug`, or graph traversal in the file.

`src/database/ladybug.rs`: `LadybugGraph` exists with `edges: Vec<DependencyEdge>` and `push_edge(src, tgt)` but is never used by forecast.

**Impact**: Cascading forecast does not propagate impact through module dependencies.

### P1.9 — Ring buffer full/empty indistinguishable

**Evidence**: `src/database/ring_buffer.rs` line 52:

```rust
pub fn read_metric(&self) -> Option<f32x4> {
    if self.read_index != self.write_index {
```

When `read_index == write_index`, the buffer could be empty OR full (after wrapping). Both states are indistinguishable.

**Impact**: Data loss on overflow; incorrect empty detection.

### P2.1 — DAG input cap at 4

**Evidence**: `src/ir/dag.rs`:
- Line 65: `pub inputs: [Option<NodeId>; 4]` — fixed array of 4.
- Line 86: `if self.input_count < 4` — inputs beyond index 3 are silently not added.
- Line 444-451: `connect(n4, op, 3)` — motor chains use index 3, but more inputs would be dropped.

**Impact**: Motor chains with more than 4 operands silently lose inputs.

### P2.2 — Fixed 256-entry ID arrays

**Evidence**: `src/ir/lower_neuromorphic.rs`:
- Line 86: `let mut node_to_neuron = [NeuronId(0); 256];`
- Line 277: `node_to_neuron: &[NeuronId; 256]`
- Line 281: `let mut level = [0u32; 256];`

**Impact**: Graphs with more than 256 nodes cause silent array index out-of-bounds or incorrect mapping.

### P2.3 — HIR canonicalization reorders non-commutative operands

**Evidence**: `src/ir/hir.rs` lines 519-531:

```rust
pub fn canonicalization(hir: &mut HirModule) -> bool {
    // ...
    HirOp::GeomProd { lhs, rhs, .. }
    | HirOp::Wedge { lhs, rhs, .. }
    | HirOp::Vee { lhs, rhs, .. }
    | HirOp::IntersectPlanes { lhs, rhs, .. }
    | HirOp::IntersectSphereSphere { lhs, rhs, .. } => {
        if lhs.0 > rhs.0 {
            std::mem::swap(lhs, rhs);
```

**Correctness**:
- `GeomProd` is NOT commutative in PGA (a*b ≠ b*a) — swapping changes result.
- `Wedge` is ANTI-commutative (a∧b = -b∧a) — swapping negates result.
- `Vee` is NOT commutative — swapping changes result.

**Impact**: Canonicalization produces geometrically incorrect IR for non-commutative operations.

---

## 4. Functional Requirements and Acceptance Criteria

### P0 — Preserve programs through HIR optimization and execution

#### P0.1 — HIR DCE must preserve all useful operations

**Requirement**: `dead_code_elimination` must retain all operations whose values contribute to the block's terminator return value, regardless of whether the terminator is `Return(Some(val))` or `Return(None)`.

**Acceptance criteria**:
- `--emit=hir` on any valid program must print all operations, not just `Return(None)`.
- Unit test: Build HIR with `Return(None)` terminator and multiple ops; after DCE, all ops must remain.
- Unit test: Build HIR with `Return(Some(val))`; verify only unused ops are removed.

#### P0.2 — CPU MIR lowering must not emit unrejectable operations

**Requirement**: `emit_mir_op` in Cranelift backend must handle all `MirOp` variants it produces, or `apply_tiling` must not produce `SimdBlock`/`WarpTile` for CPU targets.

**Acceptance criteria**:
- `pseudoscalar 1.0 --emit=exec --target avx2` must succeed and produce output.
- Unit test: Emit MIR with `SimdBlock`; Cranelift emitter must either handle it or return a clear error.
- Integration test: Full pipeline (parse → HIR → MIR → Cranelift → execute) must produce observable output for a simple geometric product.

#### P0.3 — `execute_code_mir` must execute the provided MIR

**Requirement**: `execute_code_mir(code, mir)` must use `mir` to drive execution, not delegate to an empty `ClassicalIR`.

**Acceptance criteria**:
- `execute_code_mir` with non-empty MIR must produce different output than with empty MIR (when MIR contains ops).
- Unit test: Compare output of `execute_code_mir` with MIR containing `ConstVector` vs empty MIR; results must differ.

---

### P1 — Establish and enforce geometric semantics

#### P1.1 — Geometric product must not double-add

**Requirement**: `geom_prod` must compute each basis product exactly once. Either remove the explicit scalar/vector accumulation in the wrapper (lines 180-183) or remove it from `geom_prod_table` (lines 260-263), not both.

**Acceptance criteria**:
- Unit test: `geom_prod(scalar(1.0), scalar(2.0))` must equal `scalar(2.0)`, not `scalar(4.0)`.
- Unit test: `geom_prod(vector(e1), vector(e1))` must equal `scalar(1.0)`.
- Property test: For random multivectors `a, b`, `geom_prod(a, b)` must match an independent reference implementation (scalar FMA accumulation per component).

#### P1.2 — Vee table must be complete

**Requirement**: `vee_table` must implement the full regressive product table for R(3,0,1), not just pseudoscalar ∨ X.

**Acceptance criteria**:
- Unit test: `vee(e123, e120)` must equal `e30` (or the correct dual-space result).
- Unit test: `vee(point1, point2)` must produce the correct Plücker meet line.
- Property test: `vee(a, b) == dual(dual(a) ∧ dual(b))` for all multivectors a, b.

#### P1.3 — Reverse must negate correct grades

**Requirement**: `reverse` must implement reversion: sign = (-1)^(k(k-1)/2) for grade k.
- Grades 0, 1, 4: unchanged
- Grades 2, 3: negated

**Acceptance criteria**:
- Unit test: `reverse(vector(e1))` must equal `vector(e1)` (grade 1 unchanged).
- Unit test: `reverse(bivector(e12))` must equal `-bivector(e12)` (grade 2 negated).
- Unit test: `reverse(trivector(e123))` must equal `-trivector(e123)` (grade 3 negated).
- Unit test: `reverse(pseudoscalar(e1230))` must equal `pseudoscalar(e1230)` (grade 4 unchanged).
- Property test: `reverse(reverse(m)) == m` for all multivectors m (involution property).

#### P1.4 — `from_point` must match documented PGA basis

**Requirement**: `from_point(pt)` must map:
- x → e230 (index 14)
- y → e130 (index 13)
- z → e120 (index 12)
- w → e1230 (index 15)

**Acceptance criteria**:
- Unit test: `from_point(point(1.0, 0.0, 0.0, 1.0)).to_array()[14] == 1.0` (x at e230).
- Unit test: `from_point(point(0.0, 1.0, 0.0, 1.0)).to_array()[13] == 1.0` (y at e130).
- Unit test: `from_point(point(0.0, 0.0, 1.0, 1.0)).to_array()[12] == 1.0` (z at e120).
- Unit test: `from_point(point(0.0, 0.0, 0.0, 1.0)).to_array()[15] == 1.0` (w at e1230).

#### P1.5 — Backend support must be honest

**Requirement**: WGSL, CUDA, Clang emitters must return `Err` for all operations (since they are stubs), not `Ok` with placeholder comments. Cranelift must return `Err` for operations it does not genuinely implement (Wedge, Vee, Project, Reject, Intersect).

**Acceptance criteria**:
- Unit test: `WgslEmitter.emit_module` returns `Err` for any non-empty MIR.
- Unit test: `CudaEmitter.emit_module` returns `Err` for any non-empty MIR.
- Unit test: `ClangEmitter.emit_module` returns `Err` for any non-empty MIR.
- Unit test: `CraneliftEmitter.emit_module` returns `Err` for MIR containing `Wedge`, `Vee`, `Project`, `Reject`, `IntersectPlanes`, `IntersectSphereSphere`.
- Integration test: CLI `--target wgsl --emit exec` must fail with clear error, not silent placeholder.

---

### P1 — Complete core database behavior

#### P1.6 — TileDB must retain coordinates

**Requirement**: `TileDBStore` must store `[Module_ID, Pass_ID, Timestamp]` coordinates with each cell, enabling unique identification and coordinate-based queries.

**Acceptance criteria**:
- Unit test: `insert_cell` with coordinate `(m, p, t)` must allow retrieval by that coordinate.
- Unit test: Two cells with different coordinates must not collide.
- Unit test: `cells` length equals number of unique coordinates inserted.

#### P1.7 — Forecasting must use Ladybug graph

**Requirement**: `forecast_exponential_smoothing` must accept and use `LadybugGraph` to propagate cascading impact through module dependencies.

**Acceptance criteria**:
- Unit test: Forecast with a graph edge A→B must show impact on B when A is forecasted.
- Unit test: Forecast without graph edges must produce same result as current (baseline).
- Integration test: TileDB + Ladybug + forecast pipeline must produce cascading impact values.

#### P1.8 — Ring buffer must distinguish full from empty

**Requirement**: `read_metric` and `write_metric` must distinguish empty (read_index == write_index, no wrap) from full (read_index == write_index, wrapped).

**Acceptance criteria**:
- Unit test: After writing `capacity` items without reading, `read_metric` must return `Some(metric)` (not `None`).
- Unit test: After writing and reading the same number of items, `read_metric` must return `None` (empty).
- Unit test: Overflow (write past capacity) must overwrite oldest data, not silently fail.

---

### P2 — Prevent structural IR corruption

#### P2.1 — DAG must not silently drop inputs beyond capacity

**Requirement**: DAG `connect` must return an error when attempting to add more than 4 inputs, or the input array must be dynamically sized.

**Acceptance criteria**:
- Unit test: Connecting 5 inputs to one node must return an error (or the 5th input must be stored).
- Unit test: Motor chain with 5+ motors must not lose any operands.

#### P2.2 — Fixed arrays must handle overflow safely

**Requirement**: `node_to_neuron` and `level` arrays in neuromorphic lowering must not silently overflow for graphs with >256 nodes.

**Acceptance criteria**:
- Unit test: Graph with 300 nodes must not panic or produce incorrect mapping.
- Unit test: Node ID 256 must map correctly (not wrap to 0).

#### P2.3 — HIR canonicalization must not reorder non-commutative operands

**Requirement**: `canonicalization` must only swap operands for provably commutative operations. In PGA R(3,0,1): only scalar-scalar, scalar-anything, and same-grade same-type additions are commutative. `GeomProd`, `Wedge`, `Vee` must NOT be canonicalized by operand swap.

**Acceptance criteria**:
- Unit test: `canonicalization` on `GeomProd(a, b)` where `a.0 > b.0` must NOT swap operands.
- Unit test: `canonicalization` on `Wedge(a, b)` must NOT swap operands.
- Property test: `canonicalize(hir)` must preserve geometric semantics: lowering the canonicalized HIR must produce the same result as lowering the original.
- Test: `GeomProd(a, b) != GeomProd(b, a)` for random non-scalar multivectors (prove non-commutativity).

---

## 5. Required Tests

### Regression Tests (must not regress)

| Test | Location | What it verifies |
|------|----------|------------------|
| `test_hir_module_pretty_print` | `src/ir/hir.rs` | HIR pretty-print works |
| `test_emit_simple_mir` | `src/codegen/cranelift.rs` | Cranelift emits simple MIR |
| `test_legacy_apis_compile` | `src/codegen/cranelift.rs` | Legacy APIs still work |
| `test_cranelift_module_creation` | `src/codegen/cranelift.rs` | Cranelift module creation works |
| `test_target_presets` | `src/target/descriptor.rs` | All 5 presets construct |
| `test_mir_validation_cpu_rejects_shared` | `src/ir/mir.rs` | CPU rejects SharedWorkgroup |
| `test_mir_validation_gpu_allows_shared` | `src/ir/mir.rs` | GPU allows SharedWorkgroup |
| All 14 `test_pga.rs` tests | `tests/test_pga.rs` | Existing geometric functions |
| All 11 `test_pga_pipeline.rs` tests | `tests/test_pga_pipeline.rs` | Existing pipeline |

### New Property Tests (must pass)

| Test | Location | What it verifies |
|------|----------|------------------|
| `test_geom_prod_no_double_count` | `src/ir/multivector.rs` | geom_prod doesn't double-add scalar/vector |
| `test_vee_complete_table` | `src/ir/multivector.rs` | vee_table handles all grade combinations |
| `test_reverse_involution` | `src/ir/multivector.rs` | reverse(reverse(m)) == m |
| `test_reverse_grade_signs` | `src/ir/multivector.rs` | Correct grades negated |
| `test_from_point_basis` | `src/ir/multivector.rs` | Point coefficients at correct indices |
| `test_hir_dce_preserves_return_none` | `src/ir/hir.rs` | DCE preserves ops with Return(None) |
| `test_cranelift_rejects_simdblock` | `src/codegen/cranelift.rs` | SimdBlock returns clear error |
| `test_execute_code_mir_uses_mir` | `src/codegen/cranelift.rs` | MIR argument affects output |
| `test_wgsl_returns_err` | `src/codegen/wgsl.rs` | WGSL returns Err for non-empty MIR |
| `test_cuda_returns_err` | `src/codegen/cuda.rs` | CUDA returns Err for non-empty MIR |
| `test_clang_returns_err` | `src/codegen/clang.rs` | Clang returns Err for non-empty MIR |
| `test_tiledb_coordinate_uniqueness` | `src/database/tiledb.rs` | Cells retain coordinates |
| `test_forecast_uses_ladybug` | `src/database/forecast.rs` | Forecast uses Ladybug graph |
| `test_ring_buffer_full_vs_empty` | `src/database/ring_buffer.rs` | Full != empty |
| `test_dag_input_cap_error` | `src/ir/dag.rs` | >4 inputs returns error |
| `test_neuromorphic_overflow_safe` | `src/ir/lower_neuromorphic.rs` | >256 nodes handled safely |
| `test_canonicalization_preserves_semantics` | `src/ir/hir.rs` | Non-commutative ops not swapped |

### End-to-End Tests

| Test | Location | What it verifies |
|------|----------|------------------|
| `test_cli_exec_avx2` | `tests/` | `--target avx2 --emit exec` produces output |
| `test_cli_emit_hir` | `tests/` | `--emit hir` prints all ops |
| `test_cli_emit_mir_avx512` | `tests/` | `--target avx512 --emit mir` prints SimdBlock |
| `test_cli_emit_mir_cuda` | `tests/` | `--target cuda --emit mir` prints WarpTile |
| `test_cli_exec_wgsl_fails` | `tests/` | `--target wgsl --emit exec` fails with clear error |

---

## 6. Compatibility/API Considerations

### Backward Compatibility

- The legacy `emit_x86_64`, `emit_x86_64_asm`, `execute_code` functions (taking `ClassicalIR`) must remain functional for zero-downtime migration.
- The new `execute_code_mir` function is additive; existing callers are unaffected.
- HIR `HirTerminator::Return(None)` must continue to be a valid variant, but DCE must handle it correctly.
- DAG `connect` returning an error for >4 inputs is a breaking change; callers must handle `Result`.

### Failure Behavior

- Backend emitters for unsupported operations must return `Err` with a descriptive message, never `Ok` with placeholder content.
- DAG overflow must return `Err`, not silently drop inputs.
- Ring buffer overflow must overwrite oldest data (circular buffer semantics), not silently fail.

### Documentation Updates

- `src/ir/multivector.rs`: Update doc comments for `from_point`, `reverse`, `geom_prod` to document correct conventions.
- `src/database/tiledb.rs`: Document coordinate storage contract.
- `src/database/forecast.rs`: Document LadybugGraph parameter.
- `src/database/ring_buffer.rs`: Document full/empty distinction mechanism.
- `.trellis/spec/`: Update coding guidelines after fixes are implemented (Phase 3.3).

---

## 7. Risks, Unresolved Decisions, Dependencies

### Unresolved Semantic Decisions

| Decision | Options | Impact |
|----------|---------|--------|
| Reverse grade signs | Standard reversion (-1)^(k(k-1)/2) vs current (grades 1,2 negated) | Changes all motor/sandwich results |
| from_point mapping | Documented basis (x→e230, etc.) vs current (misplaced) | Changes all point constructions |
| GeomProd double-count | Remove from wrapper vs remove from table | Changes all geometric product results |
| Canonicalization scope | Only commutative ops vs all binary ops | Changes IR structure for wedge/vee |

These decisions require geometric algebra expertise. Do not guess — document the decision and rationale before implementing.

### Dependencies

- Nightly Rust required for `std::simd` (already in use).
- No new dependencies allowed.
- Child tasks are independent (no cross-child dependencies), but the parent owns cross-child acceptance criteria and integration review.

### Staged Milestones

| Milestone | Deliverable | Validation |
|-----------|-------------|------------|
| M1: P0 fixes | HIR DCE, SimdBlock handling, execute_code_mir | All P0 tests pass |
| M2: P1 geometric semantics | geom_prod, vee, reverse, from_point | All P1 geometric tests pass |
| M3: P1 backend honesty | WGSL/CUDA/Clang errors, Cranelift op matrix | All P1 backend tests pass |
| M4: P1 database | TileDB coords, forecast graph, ring buffer | All P1 database tests pass |
| M5: P2 IR integrity | DAG input cap, array overflow, canonicalization | All P2 tests pass |
| M6: Integration | Full pipeline E2E tests | All E2E tests pass |

---

## 8. Validation Commands

### Baseline (run before fixes, record failures)

```bash
# Baseline: confirm all current tests pass
cargo test 2>&1 | tail -20

# Baseline: confirm specific issues reproduce
echo "pseudoscalar 1.0" | cargo run -- --target avx2 --emit exec 2>&1 | tail -5
echo "geometric_product Plane 1.0 2.0 3.0 4.0 Point 5.0 6.0 7.0 8.0" | cargo run -- --emit hir 2>&1 | tail -5
```

### Post-fix validation (all must pass)

```bash
# Full test suite
cargo test 2>&1 | tail -20

# Lib tests only
cargo test --lib 2>&1 | tail -20

# Release build (no panics in optimized code)
cargo build --release 2>&1 | tail -5

# Specific acceptance test groups
cargo test geom_prod 2>&1 | tail -5
cargo test vee 2>&1 | tail -5
cargo test reverse 2>&1 | tail -5
cargo test from_point 2>&1 | tail -5
cargo test hir_dce 2>&1 | tail -5
cargo test cranelift 2>&1 | tail -5
cargo test tiledb 2>&1 | tail -5
cargo test forecast 2>&1 | tail -5
cargo test ring_buffer 2>&1 | tail -5
cargo test dag 2>&1 | tail -5
cargo test neuromorphic 2>&1 | tail -5
cargo test canonicalization 2>&1 | tail -5

# Nightly-specific checks (if nightly available)
rustup run nightly cargo test 2>&1 | tail -20
```

### Distinguishing baseline failures from regressions

- **Baseline failure**: A test that fails on commit `a49489d` before any fixes. Document and fix.
- **Regression**: A test that passes on `a49489d` but fails after applying fixes. Stop and investigate immediately — do not weaken the test.

---

## 9. Task Structure

This is a **parent task** with the following **child tasks** (independently verifiable):

| Child | Priority | Focus |
|-------|----------|-------|
| `12-19-p0-hir-execution` | P0 | HIR DCE, SimdBlock handling, execute_code_mir |
| `12-19-p1-geometric-semantics` | P1 | geom_prod, vee, reverse, from_point |
| `12-19-p1-backend-honesty` | P1 | Backend error matrices, Cranelift op mapping |
| `12-19-p1-database` | P1 | TileDB coords, forecast graph, ring buffer |
| `12-19-p2-ir-integrity` | P2 | DAG input cap, array overflow, canonicalization |

Each child has its own PRD with testable acceptance criteria. The parent task owns cross-child acceptance criteria and final integration review.

---

## 10. Definition of Done

- [ ] All P0 acceptance criteria pass (HIR preservation, SimdBlock handling, execute_code_mir)
- [ ] All P1 acceptance criteria pass (geometric semantics, backend honesty, database behavior)
- [ ] All P2 acceptance criteria pass (IR structural integrity)
- [ ] `cargo test` passes with 0 failures
- [ ] `cargo build --release` passes with 0 warnings from new code
- [ ] No existing tests weakened or removed
- [ ] PRD and design.md reviewed and approved
- [ ] Task archived via `task.py archive`

---

**Next step**: Create child task directories and their PRDs. Do not begin implementation until this PRD and child PRDs are reviewed.