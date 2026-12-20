# P2: Prevent structural IR corruption — Implementation Plan

## Execution Order

### M1: DAG input cap → dynamic Vec

#### 1.1 Change `GeomNode.inputs` from `[Option<NodeId>; 4]` to `Vec<Option<NodeId>>`

**File**: `src/ir/dag.rs`

```rust
// Before:
pub inputs: [Option<NodeId>; 4],  // max 4 direct inputs

// After:
pub inputs: Vec<Option<NodeId>>,
```

#### 1.2 Update `GeomNode::new`

**File**: `src/ir/dag.rs`

```rust
// Before:
inputs: [None; 4],

// After:
inputs: Vec::new(),
```

#### 1.3 Update `add_input` to use `push`

**File**: `src/ir/dag.rs`

```rust
// Before:
pub fn add_input(&mut self, input: NodeId) {
    if self.input_count < 4 {
        self.inputs[self.input_count] = Some(input);
        self.input_count += 1;
    }
}

// After:
pub fn add_input(&mut self, input: NodeId) {
    self.inputs.push(Some(input));
    self.input_count = self.inputs.len();
}
```

#### 1.4 Update all `inputs[..4]` indexing and iteration

**File**: `src/ir/dag.rs`

Search for all usages of `node.inputs` and `self.inputs` and update:
- `inputs[..node.input_count]` → `inputs.iter().flatten()` or `inputs.iter().take(self.input_count)`
- Any direct index access `inputs[i]` → `inputs.get(i).copied().flatten()`

#### Validation
```bash
cargo test --lib dag 2>&1 | tail -5
```

---

### M2: Neuromorphic array overflow safety

#### 2.1 Change `node_to_neuron` from `[NeuronId(0); 256]` to `Vec<NodeId>`

**File**: `src/ir/lower_neuromorphic.rs`

```rust
// Before:
let mut node_to_neuron = [NeuronId(0); 256];

// After:
let mut node_to_neuron = Vec::new();

// Growth helper:
fn ensure_node_capacity(map: &mut Vec<NodeId>, id: usize) {
    if id >= map.len() {
        map.resize(id + 1, NeuronId(0));
    }
}
```

Replace `node_to_neuron[nid.0 as usize]` with `ensure_node_capacity(&mut node_to_neuron, nid.0 as usize); node_to_neuron[nid.0 as usize]`.

#### 2.2 Change `level` from `[0u32; 256]` to `Vec<u32>`

**File**: `src/ir/lower_neuromorphic.rs`

```rust
// Before:
let mut level = [0u32; 256];

// After:
let mut level = Vec::new();

// Growth helper:
fn ensure_level_capacity(map: &mut Vec<u32>, id: usize) {
    if id >= map.len() {
        map.resize(id + 1, 0);
    }
}
```

Replace `level[pred.0 as usize]` with `ensure_level_capacity(&mut level, pred.0 as usize); level[pred.0 as usize]`.

#### Validation
```bash
cargo test --lib neuromorphic 2>&1 | tail -5
```

---

### M3: Canonicalization restricted to commutative ops

#### 3.1 Remove non-commutative ops from canonicalization match arm

**File**: `src/ir/hir.rs`

```rust
// Before:
HirOp::GeomProd { lhs, rhs, .. }
| HirOp::Wedge { lhs, rhs, .. }
| HirOp::Vee { lhs, rhs, .. }
| HirOp::IntersectPlanes { lhs, rhs, .. }
| HirOp::IntersectSphereSphere { lhs, rhs, .. } => {
    if lhs.0 > rhs.0 {
        std::mem::swap(lhs, rhs);
        changed = true;
    }
}

// After:
HirOp::IntersectPlanes { lhs, rhs, .. }
| HirOp::IntersectSphereSphere { lhs, rhs, .. } => {
    if lhs.0 > rhs.0 {
        std::mem::swap(lhs, rhs);
        changed = true;
    }
}
```

Add comment:
```rust
// Commutative operations in PGA R(3,0,1):
// - IntersectPlanes: meet of two planes is symmetric
// - IntersectSphereSphere: sphere-sphere intersection is symmetric
//
// NOT commutative (do NOT canonicalize):
// - GeomProd: a*b ≠ b*a
// - Wedge: a∧b = -b∧a (anti-commutative)
// - Vee: regressive product, not commutative
```

#### Validation
```bash
cargo test --lib hir 2>&1 | tail -5
```

---

## Validation commands

### All acceptance tests
```bash
cargo test --lib dag_input_cap_error 2>&1 | tail -5
cargo test --lib neuromorphic_overflow_safe 2>&1 | tail -5
cargo test --lib canonicalization_preserves_semantics 2>&1 | tail -5
cargo test --lib 2>&1 | tail -20
cargo test 2>&1 | tail -30
```

### Build
```bash
cargo build --release 2>&1 | tail -5
```

---

## Rollback points

If any milestone fails validation:
- **M1**: Revert `src/ir/dag.rs` changes — `inputs` returns to `[Option<NodeId>; 4]`
- **M2**: Revert `src/ir/lower_neuromorphic.rs` changes — arrays return to fixed size
- **M3**: Revert `src/ir/hir.rs` changes — canonicalization returns to swapping all ops

Each change is localized to a single file, so rollback is surgical.

---

## Notes

- No new dependencies required
- All changes use existing Rust std library (`Vec`)
- Outputs field (`Vec<NodeId>`) already uses Vec, making `inputs` consistent
- No changes to public API signatures except internal storage types
- `GeomNode::add_input` signature unchanged
