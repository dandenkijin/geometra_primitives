# Implementation Plan: Core IR Layer

## Phase 1: Multivector Foundation

### 1.1 Create `src/ir/multivector.rs`
- [ ] Define `Multivector` with `#[repr(C, align(64))]` and 4×`f32x4` layout
- [ ] Implement `Default`, `Clone`, `Copy`, `PartialEq`, `Debug`
- [ ] Implement grade projection methods (`scalar_part`, `vector_part`, etc.)
- [ ] Implement grade embedding constructors (`from_plane`, `from_point`, `from_line`, `from_motor`)
- [ ] Add `is_zero()` method (mask-based, branchless)
- [ ] Add geometric product, wedge, vee, sandwich as `const fn` where possible
- [ ] Unit tests: layout, projections, embeddings, zero-check

### 1.2 Update `src/ir/mod.rs`
- [ ] Re-export `Multivector`
- [ ] Add `GeomOp`, `Invariance`, `LatencyClass`, `BackendHint`, `NodeAttrs`, `GeomNode`, `GeomEdge`, `GeomDag`

---

## Phase 2: DAG Construction

### 2.1 Create `src/ir/dag.rs`
- [ ] Implement `GeomDag` with `nodes`, `edges`, `entry_nodes`, `exit_nodes`
- [ ] Implement `topological_order()` using Kahn's algorithm (fixed arrays)
- [ ] Implement `build_dag_from_ast(ast: &PgaAst, sym_table: &SymbolTable) -> GeomDag`
- [ ] Map all 15 `PgaAst` variants to `GeomOp` + operands
- [ ] Resolve identifiers via symbol table, embed constants as `Multivector`
- [ ] Set initial `NodeAttrs` (grade_mask from `GeomOp`, invariance=Unknown, latency=SingleCycle, backend=Both)
- [ ] Unit tests: all variants build, topological sort valid

---

## Phase 3: Metric-Aware Pruning

### 3.1 Create `src/ir/prune.rs`
- [ ] Implement `prune_metric(dag: &mut GeomDag)`
- [ ] Null-plane metric tables (precomputed constants)
- [ ] Rule 1: Grade overflow (mask check on `grade_mask`)
- [ ] Rule 2: Null-plane zero (e₀²=0) — detect e₀-only operands
- [ ] Rule 3: Pure translation sandwich optimization
- [ ] Rule 4: Constant zero elimination
- [ ] Rule 5: Wedge+Vee → GeomProd contraction
- [ ] Rewrite phase: `rewire_dead`, `replace_contracted`
- [ ] Branchless implementation: `u16` masks, `Vec<u8>` dead flags
- [ ] Unit tests: each rule triggers correctly

---

## Phase 4: Invariance Annotation

### 4.1 Create `src/ir/invariance.rs`
- [ ] Implement `annotate_invariance(dag: &mut GeomDag)`
- [ ] Propagation rules per design
- [ ] Topological order traversal
- [ ] Unit tests: constant → Invariant, Transient propagation

---

## Phase 5: Classical Lowering

### 5.1 Create `src/ir/lower_classical.rs`
- [ ] Define `ClassicalOp`, `ClassicalIR`, `Reg`, `TcMemoryLayout`
- [ ] Implement `lower_dag_to_classical(dag: &GeomDag) -> ClassicalIR`
- [ ] SSA register allocation (linear scan, 32 f32x4 regs)
- [ ] Map each `GeomOp` to 1-4 `ClassicalOp` (unrolled FMA sequences)
- [ ] `Invariant` nodes → precomputed constants in TCM layout
- [ ] `Transient` nodes → runtime FMA sequence
- [ ] Unit tests: output matches current `emit_wgsl` for all variants

### 5.2 Refactor `src/parser/emit.rs`
- [ ] Add `emit_wgsl_from_classical(ir: &ClassicalIR) -> String`
- [ ] Add `emit_cuda_from_classical(ir: &ClassicalIR) -> String`
- [ ] Keep old `emit_wgsl(ast: &PgaAst)` as deprecated wrapper (calls build+lower+emit)
- [ ] Update tests to use new path

---

## Phase 6: Neuromorphic Lowering

### 6.1 Create `src/ir/lower_neuromorphic.rs`
- [ ] Define `NeuromorphicIR`, `LifParams`
- [ ] Implement `lower_dag_to_neuromorphic(dag: &GeomDag) -> NeuromorphicIR`
- [ ] `Invariant` → static synaptic weights
- [ ] `Transient` → LIF neurons + spike windows
- [ ] `GeomOp` → routing pattern
- [ ] Unit tests: valid adjacency, weights, spike windows

---

## Phase 7: Integration & Verification

### 7.1 Update `src/parser/mod.rs`
- [ ] In `parse_and_lower`: call `build_dag_from_ast` → `prune_metric` → `annotate_invariance` → `lower_dag_to_classical`
- [ ] Return `ClassicalIR` (or compatible `Vec<Op>` for backward compat)
- [ ] Update `parse_and_lower` signature if needed

### 7.2 Run Full Test Suite
- [ ] `cargo +nightly test` — all 25 existing tests pass
- [ ] Add new unit tests for IR layer (multivector, dag, prune, invariance, lowering)
- [ ] Verify zero allocations in hot paths (manual inspection + `--bench` if available)
- [ ] Verify branchless arithmetic in prune/invariance loops

### 7.3 Performance Validation
- [ ] Compare emission output size vs. baseline
- [ ] Verify TCM/DTCM layout for `Invariant` constants
- [ ] Check register pressure in classical lowering

---

## Phase 8: Documentation & Spec Update

### 8.1 Update `.trellis/spec/backend/`
- [ ] Add `ir-layer.md` spec documenting contracts
- [ ] Update `parser-ir-pipeline.md` to reference new IR layer

### 8.2 Archive Task
- [ ] `task.py archive 11-28-core-ir-layer`

---

## File Edit Order

1. `src/ir/multivector.rs` (new)
2. `src/ir/dag.rs` (new)
3. `src/ir/prune.rs` (new)
4. `src/ir/invariance.rs` (new)
5. `src/ir/lower_classical.rs` (new)
6. `src/ir/lower_neuromorphic.rs` (new)
7. `src/ir/mod.rs` (new)
8. `src/parser/mod.rs` (modify: integrate DAG pipeline)
9. `src/parser/emit.rs` (modify: ClassicalIR emission)
10. `src/parser/emit_cuda.rs` (modify: ClassicalIR emission)
11. `tests/test_ir_layer.rs` (new: comprehensive IR tests)
12. `.trellis/spec/backend/ir-layer.md` (new)

---

## Validation Commands

```bash
# After each phase
cargo +nightly check --all-targets

# After Phase 7
cargo +nightly test
cargo +nightly test --test test_ir_layer

# Final
cargo +nightly test --all
```

---

## Rollback Points

- After Phase 1: Multivector compiles, layout verified
- After Phase 2: DAG builds from all AST variants
- After Phase 3: Pruning removes test cases correctly
- After Phase 4: Invariance annotations correct
- After Phase 5: Classical emission matches baseline
- After Phase 6: Neuromorphic IR structure valid

Each phase can be validated independently; if issues arise, revert to previous phase's commit.