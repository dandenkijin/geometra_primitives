# P1: Make backend support honest and correct

**Parent task**: `.trellis/tasks/12-19-fix-verified-implementation-problems/`
**Child task**: `.trellis/tasks/12-19-p1-backend-honesty/`
**Priority**: P1
**Status**: Planning

## Problem Statement

Three backends return `Ok` with placeholder comments instead of code or errors:

1. **WGSL emitter** returns `// TODO: Implement MIR -> WGSL lowering\n` with `Ok()` (`src/codegen/wgsl.rs:34`).
2. **CUDA emitter** returns `// TODO: Implement MIR -> CUDA lowering\n` with `Ok()` (`src/codegen/cuda.rs:34`).
3. **Clang emitter** returns `// TODO: Implement MIR -> C with vector extensions\n` with `Ok()` (`src/codegen/clang.rs:43`).

Additionally, **Cranelift maps distinct operations to `GeomProd`**:
- `Wedge` (anti-commutative: a∧b = -b∧a) → `GeomProd`
- `Vee` (not commutative) → `GeomProd`
- `Project`, `Reject`, `IntersectPlanes`, `IntersectSphereSphere` → `GeomProd`

This produces geometrically incorrect results for non-geometric-product operations.

## Goals

- WGSL/CUDA/Clang emitters must return `Err` for all operations (stubs must be honest).
- Cranelift must return `Err` for operations it does not genuinely implement.
- Each backend must document its supported-operation matrix.

## Acceptance Criteria

| Criterion | Verification |
|-----------|--------------|
| WGSL returns `Err` for non-empty MIR | `cargo test wgsl_returns_err` |
| CUDA returns `Err` for non-empty MIR | `cargo test cuda_returns_err` |
| Clang returns `Err` for non-empty MIR | `cargo test clang_returns_err` |
| Cranelift returns `Err` for Wedge/Vee/Project/Reject/Intersect | `cargo test cranelift_rejects_unsupported_ops` |
| `--target wgsl --emit exec` fails with clear error | `cargo run -- --target wgsl --emit exec` exits non-zero |

## Verified Current Behavior

| Issue | File:Line | Evidence |
|-------|-----------|----------|
| WGSL placeholder `Ok()` | `src/codegen/wgsl.rs:34` | `out.push_str("// TODO: ..."); Ok(out)` |
| CUDA placeholder `Ok()` | `src/codegen/cuda.rs:34` | `out.push_str("// TODO: ..."); Ok(out)` |
| Clang placeholder `Ok()` | `src/codegen/clang.rs:43` | `out.push_str("// TODO: ..."); Ok(out)` |
| Cranelift maps Wedge to GeomProd | `src/codegen/cranelift.rs:289-300` | Wedge falls through to GeomProd handling |

## Tests Required

- `test_wgsl_returns_err` — `src/codegen/wgsl.rs`
- `test_cuda_returns_err` — `src/codegen/cuda.rs`
- `test_clang_returns_err` — `src/codegen/clang.rs`
- `test_cranelift_rejects_unsupported_ops` — `src/codegen/cranelift.rs`
- `test_cli_exec_wgsl_fails` — `tests/` (E2E)

## Dependencies

None — independent child task.

## Milestones

| Milestone | Deliverable |
|-----------|-------------|
| M1 | WGSL emitter returns Err |
| M2 | CUDA emitter returns Err |
| M3 | Clang emitter returns Err |
| M4 | Cranelift rejects unsupported ops |

---

## Definition of Done

- [ ] All P1 backend acceptance criteria pass
- [ ] `cargo test --lib` passes with 0 failures
- [ ] No existing tests weakened
- [ ] PRD reviewed and approved