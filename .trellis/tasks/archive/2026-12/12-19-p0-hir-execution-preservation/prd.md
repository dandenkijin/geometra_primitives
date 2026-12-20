# P0: Preserve programs through HIR optimization and execution

**Parent task**: `.trellis/tasks/12-19-fix-verified-implementation-problems/`
**Child task**: `.trellis/tasks/12-19-p0-hir-execution-preservation/`
**Priority**: P0
**Status**: Planning

## Problem Statement

Three defects cause programs to be silently lost or fail during HIR optimization and execution:

1. **HIR dead-code elimination drops all operations** when the terminator is `Return(None)`. The DCE pass only marks values as used when the terminator is `Return(Some(val))` (`src/ir/hir.rs:398`), but HIR construction defaults to `Return(None)` (`src/ir/hir.rs:150`). Result: `--emit=hir` prints only `Return(None)`.

2. **CPU MIR lowering emits `SimdBlock`, which Cranelift rejects**. The `apply_tiling` function wraps CPU output in `MirOp::SimdBlock` (`src/ir/mir.rs`), but `emit_mir_op` returns `Err("Operation ... not supported")` for `SimdBlock` (`src/codegen/cranelift.rs:313-314`). Result: `pseudoscalar 1.0 --emit=exec --target avx2` fails.

3. **`execute_code_mir` ignores its MIR argument**. It delegates to `execute_code` with an empty dummy `ClassicalIR` (`src/codegen/cranelift.rs`), producing no meaningful output regardless of input MIR.

## Goals

- HIR DCE must preserve all operations contributing to the returned value, regardless of `Return(Some)` vs `Return(None)`.
- CPU MIR lowering must not emit operations Cranelift cannot handle, or Cranelift must handle them.
- `execute_code_mir(code, mir)` must use `mir` to drive execution, not an empty `ClassicalIR`.

## Acceptance Criteria

| Criterion | Verification |
|-----------|--------------|
| `--emit=hir` prints all ops, not just `Return(None)` | `echo "geometric_product ..." | cargo run -- --emit hir` shows ops |
| DCE unit test: HIR with `Return(None)` retains all ops | `cargo test hir_dce` passes |
| CPU MIR lowering does not emit unrejectable `SimdBlock` | `cargo test cranelift_rejects_simdblock` passes |
| `pseudoscalar 1.0 --emit=exec --target avx2` succeeds | `cargo run -- --target avx2 --emit exec` exits 0 |
| `execute_code_mir` output differs between empty and non-empty MIR | `cargo test execute_code_mir_uses_mir` passes |

## Verified Current Behavior

| Issue | File:Line | Evidence |
|-------|-----------|----------|
| HIR terminator defaults to `Return(None)` | `src/ir/hir.rs:150` | `terminator: Some(HirTerminator::Return(None))` |
| DCE only marks `Return(Some(val))` as used | `src/ir/hir.rs:398` | `if let Some(HirTerminator::Return(Some(val)))` |
| Cranelift rejects `SimdBlock` | `src/codegen/cranelift.rs:313-314` | `MirOp::SimdBlock { .. } => return Err(...)` |
| `execute_code_mir` uses dummy `ClassicalIR` | `src/codegen/cranelift.rs` | `let dummy_classical_ir = ClassicalIR::new()` |

## Tests Required

- `test_hir_dce_preserves_return_none` — `src/ir/hir.rs`
- `test_cranelift_rejects_simdblock` — `src/codegen/cranelift.rs`
- `test_execute_code_mir_uses_mir` — `src/codegen/cranelift.rs`
- `test_cli_exec_avx2` — `tests/` (E2E)

## Dependencies

None — independent child task. No cross-child dependencies.

## Milestones

| Milestone | Deliverable |
|-----------|-------------|
| M1 | HIR DCE preserves `Return(None)` ops |
| M2 | CPU MIR lowering compatible with Cranelift |
| M3 | `execute_code_mir` uses MIR argument |
| M4 | E2E execution test passes |

---

## Definition of Done

- [ ] All P0 acceptance criteria pass
- [ ] `cargo test --lib` passes with 0 failures
- [ ] No existing tests weakened
- [ ] PRD reviewed and approved