# P2: Prevent structural IR corruption

**Parent task**: `.trellis/tasks/12-19-fix-verified-implementation-problems/`
**Child task**: `.trellis/tasks/12-19-p2-ir-integrity/`
**Priority**: P2
**Status**: Planning

## Problem Statement

Three structural defects risk silent data corruption in the IR:

1. **DAG input cap at 4** — `GeomNode.inputs` is `[Option<NodeId>; 4]` (`src/ir/dag.rs:65`). `connect` silently skips inputs beyond index 3 (`src/ir/dag.rs:86: if self.input_count < 4`). Motor chains with >4 operands lose inputs.

2. **Fixed 256-entry ID arrays** — `node_to_neuron: [NeuronId(0); 256]` and `level: [0u32; 256]` in neuromorphic lowering (`src/ir/lower_neuromorphic.rs:86,281`). Graphs with >256 nodes cause silent overflow or incorrect mapping.

3. **HIR canonicalization reorders non-commutative operands** — `canonicalization` swaps `lhs`/`rhs` for `GeomProd`, `Wedge`, `Vee` (`src/ir/hir.rs:525-531`). In PGA R(3,0,1): `GeomProd` is NOT commutative, `Wedge` is ANTI-commutative (swapping negates), `Vee` is NOT commutative.

## Goals

- DAG `connect` must return `Err` for >4 inputs, or input array must be dynamically sized.
- Fixed arrays must handle >256 nodes safely (no silent overflow, no incorrect mapping).
- HIR canonicalization must only swap operands for provably commutative operations.

## Acceptance Criteria

| Criterion | Verification |
|-----------|--------------|
| DAG: connecting 5 inputs returns `Err` | `cargo test dag_input_cap_error` |
| Motor chain with 5+ motors retains all operands | `cargo test dag_input_cap_error` |
| Graph with 300 nodes maps correctly | `cargo test neuromorphic_overflow_safe` |
| Node ID 256 maps correctly (not wrap to 0) | `cargo test neuromorphic_overflow_safe` |
| Canonicalization does NOT swap `GeomProd(a,b)` where `a.0 > b.0` | `cargo test canonicalization_preserves_semantics` |
| Canonicalization does NOT swap `Wedge(a,b)` | `cargo test canonicalization_preserves_semantics` |
| `GeomProd(a,b) != GeomProd(b,a)` for non-scalar multivectors | `cargo test canonicalization_preserves_semantics` |

## Verified Current Behavior

| Issue | File:Line | Evidence |
|-------|-----------|----------|
| DAG inputs capped at 4 | `src/ir/dag.rs:65` | `pub inputs: [Option<NodeId>; 4]` |
| DAG silently skips >4 inputs | `src/ir/dag.rs:86` | `if self.input_count < 4` |
| Fixed 256-entry arrays | `src/ir/lower_neuromorphic.rs:86,281` | `[NeuronId(0); 256]`, `[0u32; 256]` |
| Canonicalization swaps GeomProd operands | `src/ir/hir.rs:525-531` | `if lhs.0 > rhs.0 { std::mem::swap(lhs, rhs); }` |

## Tests Required

- `test_dag_input_cap_error` — `src/ir/dag.rs`
- `test_neuromorphic_overflow_safe` — `src/ir/lower_neuromorphic.rs`
- `test_canonicalization_preserves_semantics` — `src/ir/hir.rs`

## Dependencies

None — independent child task.

## Milestones

| Milestone | Deliverable |
|-----------|-------------|
| M1 | DAG input cap error handling |
| M2 | Neuromorphic array overflow safety |
| M3 | Canonicalization preserves non-commutative semantics |

---

## Definition of Done

- [ ] All P2 acceptance criteria pass
- [ ] `cargo test --lib` passes with 0 failures
- [ ] No existing tests weakened
- [ ] PRD reviewed and approved