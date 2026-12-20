# Error Handling

> How errors are handled in this project.

---

## Overview

Backend emitters must return `Err` for unsupported operations rather than `Ok` with placeholder output. Silence is worse than an error — silently returning placeholder output makes bugs impossible to detect.

## Error Types

```rust
// Pattern used by all backend emitters (Cranelift, WGSL, CUDA, Clang)
pub enum BackendError {
    InvalidMIR(String),
    Validation(BackendValidationError),
    Codegen(String),
    UnsupportedOperation(String),
}
```

## Error Handling Patterns

### Backend Emission Errors

Every backend emitter must validate MIR before processing. Unsupported operations must return `Err`:

```rust
fn emit_module(&mut self, module: &MirModule, target: &TargetMachineDescriptor) -> Result<Self::Output, Self::Error> {
    self.validate_module(module, target)?;  // Validate first
    
    // Reject unsupported operations explicitly:
    match op {
        MirOp::Wedge { .. } | MirOp::Vee { .. } | MirOp::Project { .. }
        | MirOp::Reject { .. } | MirOp::IntersectPlanes { .. }
        | MirOp::IntersectSphereSphere { .. } => {
            return Err(CraneliftError::Codegen(
                format!("Operation {:?} not supported in Cranelift backend", op)
            ));
        }
        _ => {} // Supported operations continue normally
    }
}
```

### MIR Validation

`MirModule::validate()` rejects backend-unsupported constructs before emission:
- `MemorySpace::SharedWorkgroup` on `CpuSimd` targets → `MirValidationError::UnsupportedMemorySpace`
- `RegisterTile` exceeding `max_tiling_working_set()` → `MirValidationError::TileTooLarge`
- Missing type for a value → `MirValidationError::MissingType`

## Common Mistakes

### Returning `Ok` with placeholder output

**Don't:**
```rust
// WGSL/CUDA/Clang stubs returning Ok with placeholder comments
let mut out = String::new();
out.push_str("// WGSL emission not yet implemented\n");
Ok(out) // <-- False success!
```

**Do:**
```rust
Err(CodegenError::Codegen(
    "WGSL backend not yet implemented".to_string()
))
```

### HIR DCE on `Return(None)` terminators

**Don't:**
```rust
// Only marking Return(Some(val)) as used
if let Some(HirTerminator::Return(Some(val))) = &block.terminator {
    used.insert(*val);
}
// Return(None) is ignored → all ops removed as dead code
```

**Do:**
```rust
// Conservatively mark all block ops as used when Return(None)
Some(HirTerminator::Return(None)) => {
    for op in &block.ops {
        let dst = get_dst(op);
        used.insert(dst);
    }
}
```

## Error Messages

All error messages must:
1. Name the specific operation or setting
2. Identify the target if applicable (e.g., "CpuSimd", "GpuSimt")
3. Provide actionable guidance for fixing
