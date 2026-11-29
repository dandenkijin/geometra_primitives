# Design: Core IR Layer

## Overview

This design specifies the Core IR Layer implementing:
1. **Multivector** — 16-coefficient R₃,₀,₁ PGA token (64-byte aligned)
2. **GeomDag** — Pure dataflow DAG with GeomOp nodes
3. **Metric Pruning** — Null-plane constraint (e₀²=0) elimination pass
4. **Invariance Annotation** — Signal stability classification pass
5. **Dual Lowering** — Classical (branchless SIMD) + Neuromorphic (wire routing)

---

## 1. Multivector Token Design

### 1.1 Basis Ordering (R₃,₀,₁ PGA)

```
Index  Basis    Grade  Coeff  SIMD Lane
─────────────────────────────────────────
0      1        0      s      scalar[0]
1      e₁       1      v₁     vector[0]
2      e₂       1      v₂     vector[1]
3      e₃       1      v₃     vector[2]
4      e₀       1      v₀     vector[3]
5      e₁₂      2      b₁     bivector[0]
6      e₁₃      2      b₂     bivector[1]
7      e₁₀      2      b₃     bivector[2]
8      e₂₃      2      b₄     bivector[3]
9      e₂₀      2      b₅     bivector[4]
10     e₃₀      2      b₆     bivector[5]
11     e₁₂₃     3      t₁     trivector[0]
12     e₁₂₀     3      t₂     trivector[1]
13     e₁₃₀     3      t₃     trivector[2]
14     e₂₃₀     3      t₄     trivector[3]
15     e₁₂₃₀    4      ps     pseudoscalar[0]
```

### 1.2 Memory Layout

```rust
#[repr(C, align(64))]
pub struct Multivector {
    // Lane 0: Scalar + Pseudoscalar
    pub scalar: f32x4,       // [s, 0, 0, ps]
    // Lane 1: Vector (e₁,e₂,e₃,e₀)
    pub vector: f32x4,       // [v₁, v₂, v₃, v₀]
    // Lane 2: Bivector (e₁₂,e₁₃,e₁₀,e₂₃)
    pub bivector: f32x4,     // [b₁, b₂, b₃, b₄]
    // Lane 3: Bivector continued + Trivector start
    pub bivector2: f32x4,    // [b₅, b₆, t₁, t₂]
    // Lane 4: Trivector continued
    pub trivector: f32x4,    // [t₃, t₄, 0, 0]
}
// Total: 5 × f32x4 = 80 bytes → need 64-byte alignment
// Optimize: pack into 4 × f32x4 = 64 bytes exactly
```

**Optimized 64-byte layout:**
```rust
#[repr(C, align(64))]
pub struct Multivector {
    // f32x4[0]: scalar + 3×vector
    pub s_v: f32x4,          // [s, v₁, v₂, v₃]
    // f32x4[1]: v₀ + 3×bivector
    pub v0_b: f32x4,         // [v₀, b₁, b₂, b₃]
    // f32x4[2]: 3×bivector + 1×trivector
    pub b2_t: f32x4,         // [b₄, b₅, b₆, t₁]
    // f32x4[3]: 3×trivector + pseudoscalar
    pub t_ps: f32x4,         // [t₂, t₃, t₄, ps]
}
```

### 1.3 Grade Projection Methods

```rust
impl Multivector {
    pub fn scalar_part(&self) -> f32x4 { f32x4::from_array([self.s_v[0], 0., 0., 0.]) }
    pub fn vector_part(&self) -> f32x4 { f32x4::from_array([self.s_v[1], self.s_v[2], self.s_v[3], self.v0_b[0]]) }
    pub fn bivector_part(&self) -> [f32x4; 2] {
        [f32x4::from_array([self.v0_b[1], self.v0_b[2], self.v0_b[3], self.b2_t[0]]),
         f32x4::from_array([self.b2_t[1], self.b2_t[2], 0., 0.])]
    }
    pub fn trivector_part(&self) -> f32x4 { f32x4::from_array([self.b2_t[3], self.t_ps[0], self.t_ps[1], self.t_ps[2]]) }
    pub fn pseudoscalar_part(&self) -> f32x4 { f32x4::from_array([self.t_ps[3], 0., 0., 0.]) }
}
```

### 1.4 Grade Embedding Constructors

```rust
impl Multivector {
    pub fn from_plane(p: Plane) -> Self {
        // Plane = e₀ + v₁e₁ + v₂e₂ + v₃e₃ (grade 1)
        let pa = p.to_array();
        Self { s_v: f32x4::from_array([0., pa[0], pa[1], pa[2]]), v0_b: f32x4::from_array([pa[3], 0., 0., 0.]), ..Default::default() }
    }
    pub fn from_point(pt: Point) -> Self {
        // Point = e₁₂₃ + x·e₂₃₀ + y·e₁₃₀ + z·e₁₂₀ + w·e₁₂₃₀ (grade 3)
        let pta = pt.to_array();
        Self { s_v: f32x4::from_array([0., 0., 0., 0.]), v0_b: f32x4::from_array([0., 0., 0., 0.]),
               b2_t: f32x4::from_array([0., 0., 0., pta[0]]), t_ps: f32x4::from_array([pta[1], pta[2], pta[3], 0.]) }
    }
    pub fn from_line(l: Line) -> Self { /* grade 2 embedding */ }
    pub fn from_motor(m: Motor) -> Self { /* even subalgebra embedding */ }
}
```

---

## 2. GeomDag Topology

### 2.1 Core Types

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeomOp {
    GeomProd,      // a * b (full geometric product)
    Wedge,         // a ∧ b (outer product)
    Vee,           // a ∨ b (regressive product)
    Sandwich,      // m * x * m† (motor action)
    Project,       // a ⌋ b (projection)
    Reject,        // a ⌞ b (rejection)
    Chain,         // m₁ * m₂ * ... (motor chain)
    Rotor,         // exp(B/2) (rotor from bivector)
    Motor,         // construct motor from dir/mom
    Line,          // construct line from components
    Pseudoscalar,  // pseudoscalar normalization
    Intersect,     // incidence scalar
    RedundancyMetric,
    SphereIntersect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invariance { Invariant, Transient }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatencyClass { SingleCycle, MultiCycle, Async }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendHint { Classical, Neuromorphic, Both }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeAttrs {
    pub invariance: Invariance,
    pub latency: LatencyClass,
    pub backend: BackendHint,
    pub grade_mask: u16,  // 16-bit mask for output grades
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeomNode {
    pub id: NodeId,
    pub op: GeomOp,
    pub inputs: [Option<NodeId>; 4],  // max 4 inputs (Chain can have more via indirection)
    pub outputs: Vec<NodeId>,
    pub attrs: NodeAttrs,
    pub const_value: Option<Multivector>,  // for constant-folded nodes
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeomEdge {
    pub src: NodeId,
    pub dst: NodeId,
    pub src_output_idx: usize,
    pub dst_input_idx: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeomDag {
    pub nodes: Vec<GeomNode>,  // topological order
    pub edges: Vec<GeomEdge>,
    pub entry_nodes: Vec<NodeId>,   // roots (no inputs)
    pub exit_nodes: Vec<NodeId>,    // leaves (no outputs)
}
```

### 2.2 Building from AST

```rust
fn build_dag_from_ast(ast: &PgaAst, sym_table: &SymbolTable) -> GeomDag {
    let mut dag = GeomDag::default();
    let mut node_id_counter = 0u32;
    
    fn fresh_id(counter: &mut u32) -> NodeId { let id = NodeId(*counter); *counter += 1; id }
    
    // Recursive builder returns (output_node_id, dag)
    // Each AST variant maps to specific GeomOp + operands
    // Symbol table resolution happens here for identifiers
    // Constant operands embedded as Multivector in node.const_value
}
```

### 2.3 Topological Sort

```rust
impl GeomDag {
    pub fn topological_order(&self) -> Vec<NodeId> {
        // Kahn's algorithm: O(V+E), deterministic for reproducible emission
        // Uses fixed-size arrays for in-degree counting (no allocations)
    }
}
```

---

## 3. Metric-Aware Pruning Pass

### 3.1 Null-Plane Metric (R₃,₀,₁)

Basis squares: `e₁²=1, e₂²=1, e₃²=1, e₀²=0`

Cross terms from geometric product table:
- `e_i * e_j = e_i ∧ e_j` for i≠j
- `e_i * e₀ = e_i ∧ e₀` (since e₀²=0)

### 3.2 Pruning Rules (Mask-Based, Branchless)

```rust
fn prune_metric(dag: &mut GeomDag) {
    let order = dag.topological_order();
    let mut dead_mask = vec![false; dag.nodes.len()];  // pipeline-level Vec
    
    for &nid in &order {
        let node = &dag.nodes[nid.0 as usize];
        if dead_mask[nid.0 as usize] { continue; }
        
        // Rule 1: Grade overflow
        let out_grade = max_grade(node.op);
        if out_grade > 4 { dead_mask[nid.0 as usize] = true; continue; }
        
        // Rule 2: Null-plane zero (e₀²=0)
        if node.op == GeomOp::GeomProd {
            let (a_null, b_null) = operands_have_only_e0(node, &dag);
            // mask = a_null & b_null; if mask { dead }
            if a_null & b_null { dead_mask[nid.0 as usize] = true; continue; }
        }
        
        // Rule 3: Pure translation sandwich on Point
        if node.op == GeomOp::Sandwich && is_pure_translation(node, &dag) {
            // Replace with translation-only node (lower grade)
        }
        
        // Rule 4: Zero coefficients (const propagation)
        if let Some(mv) = node.const_value {
            if mv.is_zero() { dead_mask[nid.0 as usize] = true; continue; }
        }
        
        // Rule 5: Wedge + Vee contraction
        if node.op == GeomOp::Wedge {
            if let Some(vee_node) = find_consumer_vee(node, &dag) {
                // Contract to GeomProd, mark both for replacement
            }
        }
    }
    
    // Rewrite phase: remove dead, rewire edges, replace contracted pairs
    dag.rewire_dead(&dead_mask);
}
```

### 3.3 Branchless Implementation

- Use `u16` grade masks per node for bitwise checks
- `dead_mask` as `Vec<u8>` (0/1) for vectorized `any()` check
- No `if`/`else` in arithmetic loop — only index arithmetic and mask ops

---

## 4. Invariance Annotation Pass

### 4.1 Propagation Rules

```
Invariance(n) = 
  if n.const_value.is_some()           → Invariant
  else if n.op ∈ {Rotor, Motor, Line}  → Invariant  (constructors)
  else if n.op == Chain                → all(inputs.Invariant) ? Invariant : Transient
  else if n.op ∈ {GeomProd, Wedge, Vee, Sandwich, Intersect, SphereIntersect}
        → any(inputs.Transient) ? Transient : Invariant
  else                                   Invariant
```

### 4.2 Implementation

```rust
fn annotate_invariance(dag: &mut GeomDag) {
    let order = dag.topological_order();
    for &nid in &order {
        let node = &mut dag.nodes[nid.0 as usize];
        node.attrs.invariance = compute_invariance(node, &dag);
    }
}
```

---

## 5. Dual Lowering

### 5.1 Classical IR (Branchless SIMD)

```rust
#[derive(Debug, Clone, PartialEq)]
pub enum ClassicalOp {
    Fma { dst: Reg, a: Reg, b: Reg, c: Reg },  // dst = a*b + c
    Load { dst: Reg, src: MemAddr },
    Store { dst: MemAddr, src: Reg },
    Shuffle { dst: Reg, src: Reg, mask: u8 },
    // ... only ops that map to ARM Cortex-M7 SIMD
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassicalIR {
    pub ops: Vec<ClassicalOp>,
    pub reg_allocation: Vec<(NodeId, Reg)>,  // SSA-style
    pub tc_layout: TcMemoryLayout,           // TCM/DTCM placement
}
```

Lowering strategy:
1. Topological order → SSA register allocation (linear scan, 32 SIMD regs)
2. Each `GeomOp` → 1-4 `ClassicalOp` (unrolled, no loops)
3. `Invariant` nodes → precomputed constants in `.data` section (TCM)
4. `Transient` nodes → runtime FMA sequence in `.text`

### 5.2 Neuromorphic IR (Wire Routing)

```rust
#[derive(Debug, Clone, PartialEq)]
pub struct NeuromorphicIR {
    pub adjacency: Vec<(u32, u32)>,          // src → dst neuron IDs
    pub synaptic_weights: Vec<f32>,           // static weights (Invariant nodes)
    pub spike_windows: Vec<(u32, u32, u32)>, // (neuron, t_start, t_end)
    pub lif_params: Vec<LifParams>,           // per-neuron τₘ, Vₜₕ, Vᵣₑₛₜ
}
```

Lowering strategy:
1. `Invariant` nodes → static synaptic weights (no spikes)
2. `Transient` nodes → LIF neurons with spike-timing windows
3. `GeomOp` type → routing pattern (Wedge=divergent, Sandwich=convergent, etc.)
4. `LatencyClass.Async` → event-driven; others → clocked

---

## 6. Integration Points

### 6.1 Parser Pipeline

```rust
// In parser/mod.rs parse_and_lower():
let ast = parse(filtered, &sym_table)?;
let dag = ir::build_dag_from_ast(&ast, &sym_table);
ir::prune_metric(&mut dag);
ir::annotate_invariance(&mut dag);
let classical_ir = ir::lower_dag_to_classical(&dag);
let ops = classical_ir.to_op_sequence();  // for backward compat with emit
```

### 6.2 Emission Refactor

```rust
// emit.rs: accept ClassicalIR instead of PgaAst
pub fn emit_wgsl_from_classical(ir: &ClassicalIR) -> String { ... }
pub fn emit_cuda_from_classical(ir: &ClassicalIR) -> String { ... }
```

---

## 7. Test Strategy

| Test | Verification |
|------|--------------|
| `test_multivector_layout` | `size_of::<Multivector>() == 64`, `align_of == 64` |
| `test_grade_projection` | Each part extracts correct coefficients |
| `test_dag_build_all_variants` | All 15 PgaAst variants build valid DAG |
| `test_topological_sort` | Valid order, no cycles |
| `test_prune_null_plane` | e₀²=0 zeros eliminated |
| `test_prune_grade_overflow` | Grade >4 nodes removed |
| `test_prune_wedge_vee_contract` | Valid pairs contracted |
| `test_invariance_constant` | Const nodes → Invariant |
| `test_invariance_propagation` | Transient flows downstream |
| `test_classical_lowering` | Output matches current emit |
| `test_neuromorphic_lowering` | Valid adjacency + weights |

---

## 8. File Structure

```
src/
  ir/
    mod.rs           // public API
    multivector.rs   // Multivector struct, grade ops
    dag.rs           // GeomDag, GeomNode, GeomEdge
    prune.rs         // prune_metric pass
    invariance.rs    // annotate_invariance pass
    lower_classical.rs
    lower_neuromorphic.rs
  parser/
    mod.rs           // integrate build_dag_from_ast
    emit.rs          // refactor to ClassicalIR
    emit_cuda.rs     // refactor to ClassicalIR
```

---

## 9. Dependencies

- `core::simd` (f32x4)
- Existing: `parser::ast`, `parser::symbol_table`, `database` (unchanged)
- No new external dependencies