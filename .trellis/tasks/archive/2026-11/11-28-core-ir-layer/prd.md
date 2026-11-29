# Core IR Layer: Atomic Multivector Tokens, DAG Topology, Metric-Aware Pruning, Signal Invariance

## Goal

Implement unified 16-coefficient Multivector token (R3,0,1 PGA), pure dataflow DAG topology with GeomOp nodes, metric-aware pruning pass (e0^2=0 null-plane constraint), and signal invariance/transient annotations for dual backend targeting (ARM Cortex-M7 SIMD + neuromorphic mesh).

## Requirements

### R1: Atomic Multivector Token (16-Coefficient R₃,₀,₁ PGA)
- Define `Multivector` struct with exactly 16 `f32` coefficients matching R₃,₀,₁ basis: 1 scalar + 4 vectors + 6 bivectors + 4 trivectors + 1 pseudoscalar
- Layout must be `#[repr(C, align(64))]` for SIMD register mapping (4 × f32x4)
- Provide grade-projection methods: `scalar_part()`, `vector_part()`, `bivector_part()`, `trivector_part()`, `pseudoscalar_part()` returning `f32x4` SIMD lanes
- No loose scalar decomposition in IR — all geometric values flow as complete `Multivector` tokens
- Zero-cost conversion from existing `Plane`/`Point`/`Line`/`Motor` via grade-embedding (no data copy, just reinterpret)

### R2: Pure Dataflow DAG Topology
- Define `GeomDag` with nodes (`GeomNode`) and edges (`GeomEdge`)
- `GeomNode` contains: `op: GeomOp`, `inputs: [NodeId; MAX_INPUTS]`, `outputs: Vec<NodeId>`, `attrs: NodeAttrs`
- `GeomOp` enum: `GeomProd`, `Wedge`, `Vee`, `Sandwich`, `Project`, `Reject`, `Chain`, `Rotor`, `Motor`, `Line`, `Pseudoscalar`, `Intersect`, `RedundancyMetric`, `SphereIntersect`
- `NodeAttrs`: `invariance: Invariance`, `latency_hint: LatencyClass`, `backend_hint: BackendHint`
- `Invariance`: `Invariant` (steady-state, maps to static synaptic weights) | `Transient` (dynamic, requires spike generation)
- `LatencyClass`: `SingleCycle` | `MultiCycle` | `Async`
- `BackendHint`: `Classical` | `Neuromorphic` | `Both`
- DAG must be serializable to linear topological order for branchless classical emission
- DAG must be convertible to physical wire routing (adjacency matrix) for neuromorphic emission

### R3: Metric-Aware Pruning Pass (Null-Plane Constraint e₀² = 0)
- Implement `prune_metric(dag: &mut GeomDag)` pass that evaluates all `GeomProd`/`Wedge`/`Vee` nodes against R₃,₀,₁ metric
- Null-plane basis: e₀² = 0, e₁² = e₂² = e₃² = 1
- Prune rules:
  - Any `Wedge` producing grade > 4 → dead (PGA max grade = 4)
  - Any `GeomProd` where both operands have e₀-only components → zero (e₀·e₀ = 0)
  - Any `Sandwich` with pure translation motor (dir = [1,0,0,0], mom ≠ 0) on Point → reduces to translation-only
  - Any node whose output coefficients are provably zero → remove node, rewire edges
  - Chain adjacent `Wedge`+`Vee` pairs where grades permit → contract to `GeomProd`
- Must run in single pass over topological order, branchless where possible (mask-based elimination)

### R4: Signal Invariance & Transient Annotations
- Implement `annotate_invariance(dag: &mut GeomDag)` pass
- Rules:
  - Nodes with all `Invariant` inputs and no time-varying parameters → `Invariant`
  - `Rotor` with constant angle → `Invariant`
  - `Motor` with constant dir/mom → `Invariant`
  - `GeomProd`/`Wedge`/`Vee` with any `Transient` input → `Transient`
  - `Chain` with any `Transient` motor → `Transient`
  - `SphereIntersect` → always `Transient` (position-dependent)
- Output: every node tagged; `Invariant` nodes marked for static weight extraction

### R5: Backend-Agnostic IR Contracts
- IR layer must not import `parser::ast` or emission modules
- Public API: `build_dag_from_ast(ast: &PgaAst) -> GeomDag`, `lower_dag_to_classical(dag: &GeomDag) -> ClassicalIR`, `lower_dag_to_neuromorphic(dag: &GeomDag) -> NeuromorphicIR`
- ClassicalIR: linear `Vec<ClassicalOp>` with `f32x4` register allocation map
- NeuromorphicIR: adjacency list + spike-timing windows + synaptic weight matrix

### R6: Integration with Existing Pipeline
- `build_dag_from_ast` called from `parse_and_lower` after symbol resolution
- Replace current `Vec<Op>` return with `GeomDag`
- Existing `validate_op_grade` → subsumed by DAG type-checking
- Existing emission (`emit_wgsl`, `emit_cuda`) → refactored to consume `ClassicalIR`

## Acceptance Criteria

- [ ] AC1: `Multivector` struct compiles with `#[repr(C, align(64))]`, size = 64 bytes, 16 `f32` coefficients
- [ ] AC2: Grade projection methods return correct `f32x4` lanes for each grade
- [ ] AC3: `GeomDag` builds correctly from all `PgaAst` variants (15 variants tested)
- [ ] AC4: DAG topological sort produces valid linear order for all test cases
- [ ] AC5: `prune_metric` removes ≥1 dead node in test case with null-plane zeros
- [ ] AC6: `prune_metric` contracts `Wedge`+`Vee` pairs to `GeomProd` where valid
- [ ] AC7: `annotate_invariance` correctly classifies constant `Rotor`/`Motor` as `Invariant`
- [ ] AC8: `annotate_invariance` propagates `Transient` through dependent nodes
- [ ] AC9: `lower_dag_to_classical` emits branchless `f32x4` operations matching current emission output
- [ ] AC10: `lower_dag_to_neuromorphic` produces valid adjacency + weight matrix
- [ ] AC11: All existing tests pass (14 test_pga + 11 test_pga_pipeline)
- [ ] AC12: Zero allocations in hot paths (DAG build, prune, annotate, lower)
- [ ] AC13: No `if`/`else` arithmetic branches in `prune_metric` loop (mask-based only)

## Constraints

- C1: Must use `core::simd::f32x4` for all SIMD operations
- C2: Zero heap allocations in arithmetic/pruning/annotation loops (`Vec` only at pipeline boundaries)
- C3: Branchless arithmetic in hot loops (mask operations, not conditional branches)
- C4: Exact arithmetic preservation — no approximation in geometric computations
- C5: Multi-backend independent — IR layer cannot reference classical/neuromorphic specifics
- C6: Must integrate with existing symbol table, parser, and dual-database layers

## Notes

This is a complex task requiring `design.md` and `implement.md` before `task.py start`. The design must specify:
- Multivector memory layout and basis ordering
- DAG node/edge data structures with exact field types
- Pruning algorithm with metric evaluation rules
- Invariance propagation algorithm
- Lowering strategy for both backends