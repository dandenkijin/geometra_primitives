# Parser/IR Pipeline Guidelines

> Conventions for the `.pga` parser, symbol table, operand context, and IR lowering.

---

## Overview

The parser pipeline converts `.pga` syntax into geometric operations through these stages:

1. **Tokenizer** (`token.rs`) — Manual tokenizer producing `PgaToken` with line/col
2. **Symbol Table** (`symbol_table.rs`) — Maps identifiers to dense scalar labels + concrete values
3. **Parser** (`mod.rs`) — Recursive descent with identifier resolution via symbol table
4. **Operand Context** (`ir.rs`) — Grade-aware slot management for IR lowering
5. **IR Lowering** (`ir.rs`) — Converts AST to flat `Op` sequence with grade validation

---

## Symbol Table Conventions

### Contract
- `SymbolTable` stores `identifier -> (SymbolLabel, SymbolValue)`
- `SymbolLabel` is a dense `usize` index (0, 1, 2, ...)
- `SymbolValue` enum: `Plane`, `Point`, `Line`, `Motor`, `Scalar`
- Pipeline-level `HashMap` allowed; NOT in arithmetic loops

### Methods
```rust
// Insert with concrete value
sym_table.insert(ident: String, value: SymbolValue) -> SymbolLabel

// Resolve to concrete typed value (returns None if type mismatch)
sym_table.resolve_plane(&str) -> Option<Plane>
sym_table.resolve_point(&str) -> Option<Point>
sym_table.resolve_line(&str) -> Option<Line>
sym_table.resolve_motor(&str) -> Option<Motor>
sym_table.resolve_scalar(&str) -> Option<f32>

// Lookup label only
sym_table.lookup(&str) -> Option<SymbolLabel>
```

### Parser Integration
- `parse(tokens, &sym_table)` threads symbol table through all parse functions
- Identifiers resolved at parse time: `parse_plane`, `parse_point`, etc. call `sym_table.resolve_*()`
- Missing identifiers produce errors with line/col: `"identifier 'x' not defined as plane at line N, column M"`

---

## Operand Context (Grade-Aware Slot Management)

### Contract
- `OperandContext` holds `Vec<OperandSlot>` where each slot has `grade: Grade` and optional `value: OperandValue`
- Slots are appended in AST traversal order
- Grade enum: `Scalar`, `Vector`, `Bivector`, `Trivector`, `Pseudoscalar`, `Motor`

### Key Methods
```rust
// Find first slot matching grade
ctx.find_first_of_grade(Grade) -> Option<usize>

// Find next slot at or after start index matching grade
ctx.find_next_of_grade(start: usize, Grade) -> Option<usize>

// Find sequence of slots matching grades in order
ctx.find_slots_by_grade(&[Grade]) -> Result<Vec<usize>, String>
```

### Usage in IR Lowering
```rust
// CORRECT: Use grade-based slot finding
let indices = ctx.find_slots_by_grade(&[Grade::Vector, Grade::Trivector])?;
let p_idx = indices[0];
let pt_idx = indices[1];

// WRONG: Hardcoded indices (breaks when operand order changes)
let p_idx = 0;
let pt_idx = 1;
```

---

## IR Lowering (`lower_ast_to_ir_with_context`)

### Signature
```rust
pub fn lower_ast_to_ir_with_context(ast: &PgaAst, ctx: &OperandContext) -> Result<Vec<Op>, String>
```

### Op Variants (Grade-Agnostic Dense Labels)
```rust
enum Op {
    WedgePlanes { out_idx: usize, p_idx: usize, q_idx: usize },
    VeePoints { out_idx: usize, p_idx: usize, q_idx: usize },
    SandwichPt { out_idx: usize, m_idx: usize, pt_idx: usize },
    SandwichPl { out_idx: usize, m_idx: usize, pl_idx: usize },
    Intersect { out_idx: usize, pl_idx: usize, pt_idx: usize },
    ChainMotors { out_idx: usize, motors: Vec<usize> },
    GeomProduct { out_idx: usize, p_idx: usize, pt_idx: usize },  // Plane * Point
}
```

### Lowering Pattern (Required for All Variants)
```rust
PgaAst::GeomProduct(_, _) => {
    // 1. Find operand slots by REQUIRED grade sequence
    let indices = ctx.find_slots_by_grade(&[Grade::Vector, Grade::Trivector])?;
    // 2. Allocate output slot
    let out_idx = ctx.slots.len();
    // 3. Construct Op with found indices
    ops.push(Op::GeomProduct { out_idx, p_idx: indices[0], pt_idx: indices[1] });
}
```

### Special Cases (No Op Produced)
- `PgaAst::Pseudoscalar` — adds scalar operand, no op
- `PgaAst::Line` — adds line operand, no op
- `PgaAst::Rotor` — treated as single-motor `ChainMotors`

---

## Grade Validation (`validate_op_grade`)

### Contract
- Validates each `Op` against operand context grades
- Returns `bool` (not `Result`) — caller decides error handling
- Branchless: uses `matches!` on `Grade` enum

### Required Cases for Each Op
```rust
Op::WedgePlanes { p_idx, q_idx, .. } => {
    matches!(ctx.get_grade(*p_idx), Some(Grade::Vector)) &&
    matches!(ctx.get_grade(*q_idx), Some(Grade::Vector))
}
Op::GeomProduct { p_idx, pt_idx, .. } => {
    matches!(ctx.get_grade(*p_idx), Some(Grade::Vector)) &&
    matches!(ctx.get_grade(*pt_idx), Some(Grade::Trivector))
}
Op::Intersect { pl_idx, pt_idx, .. } => {
    // Accepts Plane+Point (Vector+Trivector) OR Line+Point (Bivector+Trivector)
    let pl_ok = matches!(ctx.get_grade(*pl_idx), Some(Grade::Vector) | Some(Grade::Bivector));
    let pt_ok = matches!(ctx.get_grade(*pt_idx), Some(Grade::Trivector));
    pl_ok && pt_ok
}
```

---

## Common Mistakes (Anti-Patterns)

### ❌ Missing `else { i += 1; }` in Token Filtering Loop
```rust
// BUG: Infinite loop when no Let token
while i < token_refs.len() {
    if matches!(token_refs[i], PgaToken::Let) {
        // ... handles Let, increments i
    }
    // Missing else! i never increments for non-Let tokens
}

// FIX: Always increment
while i < token_refs.len() {
    if matches!(token_refs[i], PgaToken::Let) {
        // ...
    } else {
        i += 1;
    }
}
```

### ❌ Underflow in `search_start - 1`
```rust
// BUG: When search_start = 0, underflows to usize::MAX
let idx = ctx.find_next_of_grade(search_start - 1, grade);

// FIX: Pass search_start directly, use inclusive skip in method
let idx = ctx.find_next_of_grade(search_start, grade);
```

### ❌ Hardcoded Operand Indices in Lowering
```rust
// BUG: Assumes fixed operand positions
let p_idx = 0;
let q_idx = 1;

// FIX: Use grade-based finding
let indices = ctx.find_slots_by_grade(&[Grade::Vector, Grade::Vector])?;
```

### ❌ Forgetting `Op::GeomProduct` in `validate_op_grade`
```rust
// BUG: Missing case causes validation to silently fail (returns false)
// FIX: Add explicit match arm for every Op variant
```

---

## Design Decisions

### Decision: Grade-Based Slot Finding Over Positional Indices

**Context**: IR lowering originally used hardcoded indices (0, 1, 2...) assuming fixed operand order from AST.

**Problem**: When symbol table resolution changes operand insertion order, or when new operand types are added, hardcoded indices break silently.

**Decision**: Use `OperandContext::find_slots_by_grade(&[Grade])` to find operands by their geometric grade, not position.

**Why**: Grade is intrinsic to the geometric type (Plane=Vector, Point=Trivector, etc.) and invariant to parsing order changes.

### Decision: `Result<Vec<Op>, String>` for Lowering

**Context**: `lower_ast_to_ir_with_context` previously returned `Vec<Op>` directly.

**Problem**: Grade-finding can fail (missing operands), but there was no way to signal this.

**Decision**: Return `Result<Vec<Op>, String>` so callers handle missing operands explicitly.

### Decision: Inclusive `find_next_of_grade`

**Context**: Original `find_next_of_grade(start, grade)` skipped `start + 1` (exclusive).

**Problem**: Required caller to pass `search_start - 1` which underflows at 0.

**Decision**: Make it inclusive — `skip(start)` searches at or after `start`. Caller passes current `search_start` directly.

---

## Tests Required

| Test | Assertion |
|------|-----------|
| Named operands parse | `parse_and_lower("let p = Plane 1 2 3 4; wedge p p")` succeeds |
| Missing identifier error | `parse_and_lower("wedge p q")` returns error with line/col |
| Grade validation rejects bad operands | Context with Point operands for Wedge → `validate_op_grade` returns false |
| `GeomProduct` lowering finds Plane then Point | `lower_ast_to_ir_with_context` returns `Op::GeomProduct` with correct grades |
| Token filtering doesn't loop infinitely | `parse_and_lower("wedge p q")` returns in <100ms |

---

## HIR Dead-Code Elimination

### Contract

`dead_code_elimination` must preserve all operations whose values contribute to the block's terminator return value. When the terminator is `Return(None)`, all operations in the block are conservatively kept — there is no explicit return value to trace backward from.

### Implementation

```rust
// CORRECT: Return(None) conservatively keeps all ops
Some(HirTerminator::Return(None)) => {
    for op in &block.ops {
        let dst = match op {
            HirOp::GeomProd { dst, .. } => *dst,
            HirOp::Wedge { dst, .. } => *dst,
            // ... all other op variants
            HirOp::If { cond: dst, .. } => *dst,
        };
        used.insert(dst);
    }
}
```

### Common Mistake

**Don't:**
```rust
// Only marks Return(Some(val)) as used — Return(None) drops everything
if let Some(HirTerminator::Return(Some(val))) = &block.terminator {
    used.insert(*val);
}
// Return(None) terminators → all ops in block removed as dead code
```

---

## MIR Emission — No SimdBlock on CPU

### Contract

Cranelift handles f32x4 SIMD natively through its type system. `MirOp::SimdBlock` must NOT be emitted for CPU (CpuSimd) targets. Cranelift will reject it with `"Operation SimdBlock not supported in Cranelift backend"`.

### Implementation

```rust
fn apply_tiling(&mut self, ops: Vec<MirOp>) -> Result<Vec<MirOp>, LoweringError> {
    match self.target.execution_model {
        ExecutionModel::CpuSimd => {
            // Cranelift handles f32x4 SIMD natively — no SimdBlock wrapper needed
            Ok(ops)
        }
        ExecutionModel::GpuSimt => {
            // GPU: Wrap in WarpTile
            // ...
        }
    }
}
```

### Common Mistake

**Don't:**
```rust
// Wrapping CPU ops in SimdBlock — Cranelift rejects it
MirOp::SimdBlock { .. } => return Err("Operation SimdBlock not supported")
```

**Do:**
```rust
// Return ops as-is for CPU — Cranelift handles SIMD types natively
ExecutionModel::CpuSimd => Ok(ops)
```

---

## DAG — Dynamic Input Storage

### Contract

`GeomNode.inputs` is `Vec<Option<NodeId>>`, not `[Option<NodeId>; 4]`. Motor chains with more than 4 operands must not lose inputs.

### Implementation

```rust
pub struct GeomNode {
    pub inputs: Vec<Option<NodeId>>,  // Dynamic — no cap
    pub input_count: usize,
    // ...
}

impl GeomNode {
    pub fn add_input(&mut self, input: NodeId) {
        self.inputs.push(Some(input));
        self.input_count = self.inputs.len();
    }
}
```

### Common Mistake

**Don't:**
```rust
pub inputs: [Option<NodeId>; 4],  // max 4 direct inputs
pub fn add_input(&mut self, input: NodeId) {
    if self.input_count < 4 {  // Silent truncation!
        self.inputs[self.input_count] = Some(input);
        self.input_count += 1;
    }
}
```

**Do:**
```rust
pub inputs: Vec<Option<NodeId>>,
pub fn add_input(&mut self, input: NodeId) {
    self.inputs.push(Some(input));
    self.input_count = self.inputs.len();
}
```

---

## Neuromorphic IR — Dynamic Arrays

### Contract

`node_to_neuron` and `level` arrays must be `Vec` with dynamic growth, not fixed-size arrays. Graphs with >256 nodes must not overflow.

### Implementation

```rust
let mut node_to_neuron: Vec<NeuronId> = Vec::new();
// Ensure capacity before index access
while node_to_neuron.len() <= nid.0 as usize {
    node_to_neuron.push(NeuronId(0));
}
node_to_neuron[nid.0 as usize] = base_id;
```

### Common Mistake

**Don't:**
```rust
let mut node_to_neuron = [NeuronId(0); 256];  // Fixed size — overflows at 256 nodes
let mut level = [0u32; 256];                   // Same issue
```

---

## HIR Canonicalization — Commutative Ops Only

### Contract

`canonicalization` must only swap operands for provably commutative operations. In PGA R(3,0,1):

**Commutative:**
- `IntersectPlanes` — meet of two planes is symmetric
- `IntersectSphereSphere` — sphere-sphere intersection is symmetric

**NOT Commutative (do NOT swap):**
- `GeomProd` — geometric product: a*b ≠ b*a
- `Wedge` — anti-commutative: a∧b = -b∧a (swapping negates!)
- `Vee` — regressive product: not commutative

### Implementation

```rust
pub fn canonicalization(hir: &mut HirModule) -> bool {
    let mut changed = false;
    for block in &mut hir.blocks {
        for op in &mut block.ops {
            match op {
                HirOp::IntersectPlanes { lhs, rhs, .. }
                | HirOp::IntersectSphereSphere { lhs, rhs, .. } => {
                    if lhs.0 > rhs.0 {
                        std::mem::swap(lhs, rhs);
                        changed = true;
                    }
                }
                _ => {}
            }
        }
    }
    changed
}
```

### Common Mistake

**Don't:**
```rust
// Swapping Wedge operands negates the result! a∧b = -b∧a
HirOp::Wedge { lhs, rhs, .. } => {
    if lhs.0 > rhs.0 {
        std::mem::swap(lhs, rhs);  // BUG: negates wedge result
        changed = true;
    }
}
```

**Do:**
```rust
// Only swap provably commutative operations
HirOp::IntersectPlanes { lhs, rhs, .. }
| HirOp::IntersectSphereSphere { lhs, rhs, .. } => {
    if lhs.0 > rhs.0 {
        std::mem::swap(lhs, rhs);
        changed = true;
    }
}
```

---

## Related Specs

- [Error Handling](./error-handling.md) — Error format conventions
- [Quality Guidelines](./quality-guidelines.md) — Forbidden patterns