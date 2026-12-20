# P2: Prevent structural IR corruption — Technical Design

## Overview

Three structural defects in the IR layer risk silent data corruption. Each is independent and can be fixed separately.

## Issue 1: DAG input cap at 4

### Current behavior
- `GeomNode.inputs` is `[Option<NodeId>; 4]` (fixed array of 4) — `src/ir/dag.rs:65`
- `GeomNode::add_input` silently skips inputs beyond index 3 — `src/ir/dag.rs:86-89`
- Motor chains with >4 operands silently lose inputs

### Design decision
**Change `inputs` from `[Option<NodeId>; 4]` to `Vec<Option<NodeId>>`.**

Rationale:
- Motor chains can have arbitrary length (sequential motor multiplication)
- A fixed cap of 4 is arbitrary and causes silent data loss
- `Vec<Option<NodeId>>` is the idiomatic Rust approach for variable-length collections
- `outputs` is already `Vec<NodeId>`, so this makes `inputs` consistent

### Changes
1. `src/ir/dag.rs`:
   - Change `inputs: [Option<NodeId>; 4]` to `inputs: Vec<Option<NodeId>>`
   - Update `GeomNode::new` to initialize with empty `Vec`
   - Update `add_input` to `push` instead of bounds-checked assignment
   - Update `get_input_reg` and any other code that indexes `inputs[..4]`
   - Update any pattern matching or iteration over `inputs`

### Acceptance criteria
- Connecting 5 inputs to one node returns success (all 5 stored) or explicit `Err`
- Motor chain with 5+ motors retains all operands in `inputs`

---

## Issue 2: Fixed 256-entry ID arrays

### Current behavior
- `node_to_neuron: [NeuronId(0); 256]` — `src/ir/lower_neuromorphic.rs:86`
- `level: [0u32; 256]` — `src/ir/lower_neuromorphic.rs:281`
- Graphs with >256 nodes cause silent array index out-of-bounds or incorrect mapping

### Design decision
**Replace fixed-size arrays with `Vec` or `HashMap` keyed by `NodeId`.**

Options:
- `Vec<NodeId>` indexed by `nid.0 as usize` — simple, dense, but wastes space for sparse IDs
- `HashMap<NodeId, NeuronId>` — sparse-friendly, no size limit
- `PrimaryMap<NodeId, NeuronId>` (from cranelift-entity) — already a dependency, entity-indexed map

**Selected: `Vec<NodeId>` indexed by `nid.0 as usize`** — matches existing usage pattern (`node_to_neuron[nid.0 as usize]`), simple to grow dynamically.

### Changes
1. `src/ir/lower_neuromorphic.rs`:
   - Change `node_to_neuron: [NeuronId(0); 256]` to `node_to_neuron: Vec<NodeId>` with dynamic growth
   - Change `level: [0u32; 256]` to `level: Vec<u32>` with dynamic growth
   - Update all indexing to use `vec.get_mut(nid.0 as usize)` with growth as needed

### Acceptance criteria
- Graph with 300 nodes maps correctly (no silent overflow)
- Node ID 256 maps correctly (not wrap to 0)

---

## Issue 3: HIR canonicalization reorders non-commutative operands

### Current behavior
- `canonicalization` swaps `lhs`/`rhs` for `GeomProd`, `Wedge`, `Vee`, `IntersectPlanes`, `IntersectSphereSphere` — `src/ir/hir.rs:525-531`
- In PGA R(3,0,1): `GeomProd` is NOT commutative (a*b ≠ b*a)
- `Wedge` is ANTI-commutative (a∧b = -b∧a) — swapping negates the result
- `Vee` is NOT commutative — swapping changes result
- `IntersectPlanes` is commutative (meet of planes is symmetric)
- `IntersectSphereSphere` is commutative (sphere-sphere intersection is symmetric)

### Design decision
**Restrict canonicalization to only provably commutative operations.**

Operations that ARE commutative in PGA R(3,0,1):
- `IntersectPlanes` (meet of two planes is symmetric)
- `IntersectSphereSphere` (sphere-sphere intersection is symmetric)
- Scalar-scalar operations (not represented as HirOp directly)
- `Add` (if it existed as a binary op) — not currently a binary HirOp

Operations that are NOT commutative:
- `GeomProd` (geometric product: a*b ≠ b*a)
- `Wedge` (anti-commutative: a∧b = -b∧a)
- `Vee` (regressive product: not commutative)

### Changes
1. `src/ir/hir.rs` `canonicalization`:
   - Remove `GeomProd`, `Wedge`, `Vee` from the commutative match arm
   - Keep only `IntersectPlanes`, `IntersectSphereSphere`
   - Add comment explaining which operations are commutative and why

### Acceptance criteria
- `canonicalization` does NOT swap `GeomProd(a,b)` where `a.0 > b.0`
- `canonicalization` does NOT swap `Wedge(a,b)`
- `GeomProd(a,b) != GeomProd(b,a)` for non-scalar multivectors (proven by test)

---

## Cross-cutting considerations

### No new dependencies
All fixes use existing Rust std library (`Vec`, `HashMap`) or already-available crates.

### Backward compatibility
- DAG `add_input` signature unchanged (still takes `&mut self, input: NodeId`)
- HIR `HirOp` variants unchanged
- Neuromorphic IR unchanged (only internal storage grows)

### Rollback
All changes are localized to single files. Revert individual files if issues arise.

---

## Test plan

| Test | Location | Verifies |
|------|----------|----------|
| `test_dag_input_cap_error` | `src/ir/dag.rs` | 5 inputs stored, not silently dropped |
| `test_neuromorphic_overflow_safe` | `src/ir/lower_neuromorphic.rs` | 300 nodes map correctly, ID 256 works |
| `test_canonicalization_preserves_semantics` | `src/ir/hir.rs` | Non-commutative ops not swapped; GeomProd non-commutativity proven |

---

## Milestones

| Milestone | Deliverable |
|-----------|-------------|
| M1 | DAG `inputs` changed to `Vec<Option<NodeId>>`, `add_input` uses `push` |
| M2 | Neuromorphic arrays changed to `Vec` with dynamic growth |
| M3 | Canonicalization restricted to commutative ops only |
| M4 | All acceptance tests pass |
