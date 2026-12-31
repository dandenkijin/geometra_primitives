# Fix Confirmed Correctness Blockers

## Goal

Fix four confirmed correctness blockers in the geometra_primitives compiler:
1. Cranelift emits incorrect/incomplete PGA behavior
2. Target selection is misleading (always uses host triple)
3. DAG indexing is unsafe (fixed 256-element arrays)
4. HIR-to-MIR silently loses/miscompiles operations

## Requirements

### Blocker 1: Cranelift PGA Behavior
- **GeomProd**: Currently implements as one lane-wise FMA. Must implement full 16×16 geometric product (40+ FMA ops) matching `multivector.rs` reference table
- **Sandwich**: Currently uses motor itself instead of its reverse (`M * X * M~`). Must implement correct sandwich: `M * X * M.reverse()`
- **ConstVector**: Truncates 16-component multivectors to 4 f32s. Must preserve all 16 components through proper `F32X4` × 4 representation
- **Missing operations**: Wedge, Vee, Project, Reject, IntersectPlanes, IntersectSphereSphere are rejected at emission. Must implement or explicitly reject before execution with clear error
- **Execution**: Generated entry point ignores input/output buffers. Must consume inputs, write results to outputs, make observable

### Blocker 2: Target Selection
- `create_module()` always uses `Triple::host()`. Must use target descriptor to configure ISA/features
- CLI accepts AVX2, AVX-512, NEON but emits for host. Must emit for requested target or return explicit unsupported-target error
- For `--emit exec`, reject non-executable code on current host before attempting to run

### Blocker 3: DAG Indexing
- Fixed 256-element arrays in topological sorting and dead-node rewiring. Must replace with dynamic ID-to-index mapping
- Validate unknown IDs/edges. `rewire_dead` must update all representations: node IDs, inputs/outputs, edges, entry/exit nodes
- Review `replace_contracted` for same consistency problem
- Malformed graphs/cycles must produce clear error, not panic/corrupt state

### Blocker 4: HIR-to-MIR Lowering
- Several HIR ops ignored by catch-all or lowered incorrectly (e.g., `RedundancyMetric` → `GeomProd`)
- `get_scalar_value` always errors. Must implement correct scalar extraction
- Control flow and GPU tiling are placeholders (lane/warp IDs hardcoded to 0)
- Unsupported/malformed HIR must return descriptive `LoweringError`, not silently disappear

## Acceptance Criteria

| Criterion | Verification |
|-----------|--------------|
| DAGs >256 nodes and non-contiguous IDs work | Regression test: create DAG with 300+ sparse IDs, verify topology and all refs after pruning/rewiring |
| Real Cranelift execution test with nontrivial inputs | Test: emit → execute → inspect output components against trusted expected result (not just ELF existence) |
| Each claimed-supported operation tested | Tests for GeomProd, Sandwich, Wedge, Vee, Project, Reject, IntersectPlanes, IntersectSphereSphere, ConstVector |
| Unsupported ops/targets fail explicitly | Tests proving unsupported operations/targets return clear errors, not success-shaped output |
| HIR-to-MIR lowering correct for supported ops | Tests for each HIR op lowering; clear `LoweringError` for unsupported/malformed |
| MIR type/width consistent (16 components) | Verify 16-component multivectors preserved HIR→MIR→Cranelift |
| CLI behavior honest about support | Update `--help`/docs if support status changes |
| Full test suite passes (nightly) | `cargo test` with `#![feature(portable_simd)]` |
| CLI regression: wedge through MIR + execution | End-to-end test: .pga with wedge → MIR → Cranelift → execute → verify output |

## Out of Scope

- Full WGSL/CUDA/Clang backend implementations (stubs remain)
- Incremental compilation/caching
- Debug info/DWARF emission
- Auto-vectorization of scalar fallback paths

## Notes

- Do not weaken tests or convert correctness failures into skipped tests
- Keep changes scoped to these issues and directly dependent code
- Avoid unrelated cleanup
- For operations that remain unsupported, reject explicitly before execution
- Never substitute placeholder arithmetic or silently drop operations