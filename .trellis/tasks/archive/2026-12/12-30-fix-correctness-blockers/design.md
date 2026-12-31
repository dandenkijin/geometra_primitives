# Fix Correctness Blockers — Technical Design

## Overview

Four independent but related correctness blockers must be fixed:
1. **Cranelift PGA Behavior** — Incorrect GeomProd, Sandwich, ConstVector truncation, missing ops
2. **Target Selection** — Always uses `Triple::host()`, ignores target descriptor
3. **DAG Indexing** — Fixed 256-element arrays, incomplete rewire_dead/replace_contracted
4. **HIR-to-MIR Lowering** — Silent miscompilation, get_scalar_value always errors, placeholder GPU

---

## Blocker 1: Cranelift PGA Behavior

### Current Problems
| Operation | Current Behavior | Required Behavior |
|-----------|------------------|-------------------|
| `GeomProd` | Single FMA (`a * b + 0`) | Full 16×16 PGA product (40+ FMA) matching `multivector.rs::geom_prod_table` |
| `Sandwich` | `motor * target * motor` | `motor * target * motor.reverse()` |
| `ConstVector` | Truncates to 4 f32s (first 4 components) | 4×F32X4 = 16 components preserved |
| Wedge/Vee/Project/Reject/Intersect* | Returns error at emission | Implement or reject explicitly before execution |

### Design: Multivector Representation in Cranelift
- **MIR Type**: `MirType::Vector { lanes: 16, elem_bits: 32 }` for multivectors
- **Cranelift Type**: 4×`F32X4` values per multivector (s_v, v0_b, b2_t, t_ps)
- **Value Mapping**: Each `ValueId` for a multivector maps to 4 Cranelift SSA values
- **Reg Map**: `HashMap<ValueId, [Value; 4]>` instead of `HashMap<ValueId, Value>`

### Design: GeomProd Lowering
```
For each of 4 output registers (out0..out3):
  out[i] = Σ FMA(a_reg[j], b_reg[k], zero) for all (j,k) pairs per geom_prod_table
```
Use the exact coefficient table from `multivector.rs` (lines ~200-400).

### Design: Sandwich Lowering
```
Sandwich(M, X) = GeomProd(GeomProd(M, X), M_reverse)
Where M_reverse = motor_reverse(M) — negates translation/dual parts
```

### Design: ConstVector
```rust
MirOp::ConstVector { dst, value: Vec<f32> } // len=16
→ 4 Cranelift constants (F32X4 each) for s_v, v0_b, b2_t, t_ps
```

### Design: Execution Model
- Function signature: `fn(ptr inputs, u32, ptr outputs, u32)` 
- Load inputs from `input_ptr` at MIR-specified offsets
- Store results to `output_ptr` at MIR-specified offsets
- `execute_code_mir` prepares buffers from MIR `value_spaces`/`reg_allocation`

---

## Blocker 2: Target Selection

### Current Problem
```rust
fn create_module(target: &TargetMachineDescriptor) -> ... {
    let triple = Triple::host(); // IGNORES target!
}
```

### Design: Target-Aware Module Creation
```rust
fn create_module(target: &TargetMachineDescriptor) -> Result<(ObjectModule, Context), CraneliftError> {
    let triple = match target.execution_model {
        ExecutionModel::CpuSimd => {
            // Map simd_width_bits to architecture
            if target.simd_width_bits >= 512 {
                Triple::new("x86_64", "unknown", "linux", "gnu")
            } else if target.simd_width_bits == 256 {
                Triple::new("x86_64", "unknown", "linux", "gnu")
            } else if target.simd_width_bits == 128 && target.native_f32x4_ops {
                Triple::new("aarch64", "unknown", "linux", "gnu") // NEON
            } else {
                Triple::host() // fallback
            }
        }
        ExecutionModel::GpuSimt => {
            // GPU targets not supported by Cranelift — return error
            return Err(CraneliftError::ModuleCreation("GPU targets not supported by Cranelift backend".into()));
        }
    };
    
    // Set ISA features based on target
    let mut flag_builder = settings::builder();
    flag_builder.set("opt_level", "speed").unwrap();
    flag_builder.set("enable_verifier", "true").unwrap();
    flag_builder.set("is_pic", "false").unwrap();
    
    // CPU feature flags
    if target.simd_width_bits >= 512 {
        flag_builder.set("enable_avx512", "true").unwrap();
        flag_builder.set("enable_simd", "true").unwrap();
        flag_builder.set("enable_fma", "true").unwrap();
    } else if target.simd_width_bits == 256 {
        flag_builder.set("enable_avx2", "true").unwrap();
        flag_builder.set("enable_simd", "true").unwrap();
        flag_builder.set("enable_fma", "true").unwrap();
    } else if target.simd_width_bits == 128 {
        flag_builder.set("enable_neon", "true").unwrap();
        flag_builder.set("enable_simd", "true").unwrap();
    }
    
    let shared_flags = settings::Flags::new(flag_builder);
    let isa = isa::lookup(triple)?.finish(shared_flags)?;
    ...
}
```

### Design: CLI Target Validation
```rust
// In main.rs before execution
if args.emit == EmitMode::Exec && !target.is_executable_on_host() {
    eprintln!("Error: Target {} not executable on current host ({}). Use --emit=asm or --emit=ir instead.", 
              args.target, Triple::host());
    std::process::exit(1);
}
```

---

## Blocker 3: DAG Indexing

### Current Problems
1. `topological_order`: `id_to_idx = [0u32; 256]` — panics on NodeId ≥ 256
2. `rewire_dead`: `id_map = [None; 256]` — same limit
3. `rewire_dead`: Does NOT update `node.inputs` / `node.outputs` — stale references
4. `replace_contracted`: Does NOT update `node.inputs` / `node.outputs` / `entry_nodes` / `exit_nodes`

### Design: Dynamic ID-to-Index Mapping
```rust
// Replace fixed arrays with HashMap
let mut id_to_idx: HashMap<u32, usize> = HashMap::with_capacity(n);
for (idx, node) in self.nodes.iter().enumerate() {
    id_to_idx.insert(node.id.0, idx);
}

// Access with bounds checking
let dst_idx = *id_to_idx.get(&edge.dst.0).ok_or("Unknown node ID")?;
```

### Design: Complete Rewire in rewire_dead
```rust
pub fn rewire_dead(&mut self, dead_mask: &[bool]) -> Result<(), DagError> {
    // Build id_map: old NodeId -> new NodeId (using HashMap for unbounded IDs)
    let mut id_map: HashMap<u32, NodeId> = HashMap::new();
    let mut new_nodes = Vec::with_capacity(self.nodes.len());
    
    for node in self.nodes.drain(..) {
        if !dead_mask.get(node.id.0 as usize).copied().unwrap_or(false) {
            let new_id = NodeId(new_nodes.len() as u32);
            id_map.insert(node.id.0, new_id);
            let mut new_node = node;
            new_node.id = new_id;
            new_nodes.push(new_node);
        }
    }
    
    // Rewire edges (using id_map)
    let mut new_edges = Vec::with_capacity(self.edges.len());
    for edge in self.edges.drain(..) {
        if let (Some(&new_src), Some(&new_dst)) = (id_map.get(&edge.src.0), id_map.get(&edge.dst.0)) {
            new_edges.push(GeomEdge { src: new_src, dst: new_dst, ... });
        }
    }
    
    // CRITICAL: Update node.inputs and node.outputs for ALL remaining nodes
    for node in &mut new_nodes {
        node.inputs = node.inputs.iter()
            .filter_map(|opt| opt.and_then(|id| id_map.get(&id.0)).copied())
            .map(Some)
            .collect();
        node.outputs = node.outputs.iter()
            .filter_map(|id| id_map.get(&id.0).copied())
            .collect();
    }
    
    // Update entry/exit nodes
    self.entry_nodes = self.entry_nodes.iter()
        .filter_map(|&id| id_map.get(&id.0).copied())
        .collect();
    self.exit_nodes = self.exit_nodes.iter()
        .filter_map(|&id| id_map.get(&id.0).copied())
        .collect();
    
    self.nodes = new_nodes;
    self.edges = new_edges;
    Ok(())
}
```

### Design: Complete Rewire in replace_contracted
```rust
pub fn replace_contracted(&mut self, old_a: NodeId, old_b: NodeId, new_node: GeomNode) -> Result<(), DagError> {
    let new_id = new_node.id;
    self.nodes.push(new_node);
    
    let mut new_edges = Vec::new();
    for edge in self.edges.drain(..) {
        let src = if edge.src == old_a || edge.src == old_b { new_id } else { edge.src };
        let dst = if edge.dst == old_a || edge.dst == old_b { new_id } else { edge.dst };
        if src != dst {
            new_edges.push(GeomEdge { src, dst, ..edge });
        }
    }
    
    // CRITICAL: Update all node inputs/outputs
    for node in &mut self.nodes {
        node.inputs = node.inputs.iter()
            .map(|opt| opt.map(|id| if id == old_a || id == old_b { new_id } else { id }))
            .collect();
        node.outputs = node.outputs.iter()
            .map(|id| if id == old_a || id == old_b { new_id } else { id })
            .collect();
    }
    
    // Update entry/exit nodes
    for id in &mut self.entry_nodes {
        if *id == old_a || *id == old_b { *id = new_id; }
    }
    for id in &mut self.exit_nodes {
        if *id == old_a || *id == old_b { *id = new_id; }
    }
    
    self.edges = new_edges;
    Ok(())
}
```

### Design: Cycle Detection
```rust
pub fn topological_order(&self) -> Result<Vec<NodeId>, DagError> {
    // ... existing algorithm with HashMap ...
    if result.len() != n {
        return Err(DagError::CycleDetected);
    }
    Ok(result)
}
```

---

## Blocker 4: HIR-to-MIR Lowering

### Current Problems
| HIR Op | Current Lowering | Required |
|--------|------------------|----------|
| `RedundancyMetric` | `GeomProd(motor, motor)` | `RedundancyMetric` MirOp (scalar = dir·dir + mom·mom) |
| `get_scalar_value` | Always errors | Extract scalar from ConstMultivector or ConstScalar |
| `If` | Placeholder (no-op) | Lower to `Select` via predication phase |
| `MakePlane/Point/Line/Motor` | Call broken `get_scalar_value` | Extract components from const operands |
| GPU tiling | lane_id=0, warp_id=0 | Proper GPU indexing (deferred — stub for now) |

### Design: Scalar Value Extraction
```rust
fn get_scalar_value(&self, value_id: ValueId) -> Result<f32, LoweringError> {
    // Check if it's a known constant in HIR
    // For now, look up in a constant map built during lowering
    // HIR ConstMultivector → scalar is component[0]
    // HIR ConstScalar → scalar is the value
    self.const_scalars.get(&value_id).copied()
        .ok_or_else(|| LoweringError::ValueAllocation(format!("Scalar value {} not found", value_id.0)))
}
```

### Design: RedundancyMetric Lowering
```rust
HirOp::RedundancyMetric { dst, motor } => {
    // |motor|² = dir·dir + mom·mom
    // motor is 8 components (dir[4] + mom[4])
    // Emit as: Fma(dir, dir, 0) + Fma(mom, mom, 0) → scalar
    // For now, lower to MirOp::RedundancyMetric { dst, motor }
    mir_ops.push(MirOp::RedundancyMetric { dst: dst_mir, motor: motor_mir });
}
```

### Design: Add Missing MirOps
Add to `MirOp` enum:
```rust
RedundancyMetric { dst: ValueId, motor: ValueId },
MotorReverse { dst: ValueId, motor: ValueId }, // for Sandwich
```

### Design: ConstVector Handling
```rust
HirOp::ConstMultivector { dst, value } => {
    let components = Self::multivector_to_components(value); // 16 f32s
    mir_ops.push(MirOp::ConstVector { dst: dst_mir, value: components });
}
```

---

## Integration Points

### MIR Type System Consistency
| Level | Multivector Type |
|-------|------------------|
| HIR | `HirType::Multivector` |
| MIR | `MirType::Vector { lanes: 16, elem_bits: 32 }` |
| Cranelift | 4×`F32X4` (s_v, v0_b, b2_t, t_ps) |

### Cranelift Value Mapping
```rust
struct MultivectorValue {
    s_v: Value,   // F32X4: scalar + e1,e2,e3
    v0_b: Value,  // F32X4: e0 + e12,e13,e10
    b2_t: Value,  // F32X4: e23,e20,e30 + e123
    t_ps: Value,  // F32X4: e120,e130,e230 + e1230
}
type ValueMap = HashMap<ValueId, MultivectorValue>;
```

---

## Error Handling Strategy

- **Unsupported target**: Return `CraneliftError::ModuleCreation` with clear message
- **Unsupported MIR op**: Return error in `emit_mir_op` with op name
- **DAG errors**: New `DagError` enum with `CycleDetected`, `UnknownNodeId`, `InvalidRewire`
- **HIR lowering**: `LoweringError` variants for each failure mode
- **CLI**: Exit with non-zero code and clear error message for unsupported exec targets

---

## Testing Strategy

1. **DAG Tests**: 300+ nodes, sparse IDs, cycles, rewire_dead, replace_contracted
2. **Cranelift Tests**: Each PGA op with known inputs → verify output components
3. **HIR-to-MIR Tests**: Each HIR op → correct MIR; unsupported → LoweringError
4. **CLI E2E**: `.pga` with wedge → `--emit=mir` → `--emit=exec` → verify output