# x86_64 Backend: Technical Design

## Architecture Overview

```
ClassicalIR (Vec<ClassicalOp>, RegAlloc, TCMLayout)
        │
        ▼
┌─────────────────────────────────────────────────────────┐
│                    Cranelift Codegen                       │
│  ┌─────────────────────────────────────────────────────┐  │
│  │  Module (ObjectBuilder)                              │  │
│  │   ├─ Target: x86_64 +avx2 +fma                      │  │
│  │   ├─ Function: geometra_execute                     │  │
│  │   │   ├─ Signature: (ptr, u32, ptr, u32) -> ()      │  │
│  │   │   ├─ Params: inputs, input_count, outputs,       │  │
│  │   │   │              output_count                    │  │
│  │   │   ├─ Blocks: single entry block                 │  │
│  │   │   └─ SSA Values: 32 f32x4 virtual regs          │  │
│  │   ├─ Constant Pool: .rodata section                 │  │
│  │   └─ Emission: ELF object → extract .text           │  │
│  └─────────────────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────────┘
        │
        ▼
Vec<u8> (ELF) → extract_text_section() → mmap + execute
```

## Data Flow

### ClassicalIR → Cranelift IR Mapping

| ClassicalIR | Cranelift IR |
|-------------|--------------|
| `Reg(u8)` 0-31 | `Value` (SSA) → YMM0-YMM15 allocated by regalloc |
| `ClassicalOp::Fma` | `Inst::fma` (AVX2 `vfmadd231ps`) |
| `ClassicalOp::Add` | `Inst::fadd` (`vaddps`) |
| `ClassicalOp::Sub` | `Inst::fsub` (`vsubps`) |
| `ClassicalOp::Mul` | `Inst::fmul` (`vmulps`) |
| `ClassicalOp::Shuffle` | `Inst::vpermilps` / `vshufps` |
| `ClassicalOp::Load` | `Inst::load` (`vmovups` from stack/global) |
| `ClassicalOp::Store` | `Inst::store` (`vmovups` to stack/global) |
| `ClassicalOp::Const` | Materialize via `iconst` + `vbroadcastss` or global_value |
| `ClassicalOp::Nop` | (skip) |

### Register Allocation Strategy

- **Linear scan** on ClassicalIR's pre-allocated SSA registers
- 32 logical f32x4 registers → map to Cranelift virtual registers
- Cranelift's register allocator maps virtual → physical (YMM0-YMM15)
- No spilling expected (PGA DAGs typically < 16 live multivectors = 64 f32x4)

### Constant Pool

```
ClassicalIR.invariant_constants: Vec<(u32, [f32; 4])>
         │
         ▼
For each constant:
  1. Create GlobalValue with data = bytes of [f32; 4]
  2. Add to module's data context
  3. Declare in function via `declare_data`
  4. Load via `global_value` + `load`
```

### Memory Model

ClassicalIR uses TCM/DTCM addresses (0x2000_0000, 0x2000_8000). On x86_64:
- Input buffer: `RDI` (ptr to Multivector[input_count])
- Output buffer: `RDX` (ptr to Multivector[output_count])
- Load/Store ops use offsets from these base pointers
- Each Multivector = 64 bytes = 4 × f32x4

## Instruction Lowering Details

### FMA (Core Operation)
```rust
// ClassicalOp::Fma { dst, a, b, c }
// dst = a * b + c
let a_val = get_reg(builder, a)?;
let b_val = get_reg(builder, b)?;
let c_val = if c != Reg::INVALID { get_reg(builder, c)? } else { zero };
let dst_val = builder.ins().fma(a_val, b_val, c_val);
set_reg(builder, dst, dst_val);
```

### Shuffle
```rust
// ClassicalOp::Shuffle { dst, src, mask }
// mask: u8, 2 bits per lane (0-3) selecting source lane
let src_val = get_reg(builder, src)?;
// vpermilps takes 8-bit immediate: 2 bits per lane
let dst_val = builder.ins().vpermilps(src_val, Imm64::new(mask as u64));
set_reg(builder, dst, dst_val);
```

### Load/Store
```rust
// Load { dst, addr } — addr is TCM offset from base
// Base pointer in RDI (inputs) or computed
let base_ptr = get_input_ptr(builder)?; // Value (i64)
let addr = builder.ins().iadd_imm(base_ptr, addr as i64);
let dst_val = builder.ins().load(types::F32X4, MemFlags::new(), addr, 0);
set_reg(builder, dst, dst_val);

// Store similar with builder.ins().store()
```

### Const Materialization
```rust
// Small constants (splat): iconst + vbroadcastss
// [1.0, 0.0, 0.0, 0.0] → iconst(1.0) + vbroadcastss
// Arbitrary: global_value from constant pool
```

## GeomOp Lowering Map

Each GeomOp expands to a fixed sequence of ClassicalOps (defined in lower_classical.rs). The x86_64 backend emits Cranelift IR for each ClassicalOp — no special GeomOp handling needed beyond what ClassicalIR already provides.

**Key insight**: ClassicalIR is already fully lowered to FMA/Add/Sub/Mul/Shuffle/Load/Store/Const. The x86_64 backend just maps these 1:1 to AVX2.

## Compatibility & Migration

- **No breaking changes** to ClassicalIR or public API
- `emit_x86_64` / `emit_x86_64_asm` signatures unchanged
- `execute_code` refined but compatible
- Existing scaffold tests should continue to pass

## Operational Considerations

### Build Requirements
- `cranelift-codegen` 0.109 with `target-lexicon` 0.12
- `cranelift-object` for ELF emission
- `byteorder` for constant byte manipulation
- Target CPU: `x86-64-v3` (AVX2 baseline)

### Performance Targets
- GeomProd: ~40 FMA → ~40 cycles (1/cycle throughput on Skylake+)
- Full pipeline (< 10 ops): < 500 cycles
- Code size: < 4KB per typical kernel

### Rollback Plan
If Cranelift backend has issues:
1. Revert to scaffold implementation (push rbp / ret)
2. Keep ClassicalIR → Cranelift logic in separate module for future
3. No impact on ARM backend or IR pipeline

## Risks & Mitigations

| Risk | Likelihood | Impact | Mitigation |
|------|------------|--------|------------|
| Cranelift API changes (v0.109 → v0.110) | Medium | High | Pin versions; isolate in `backend/x86_64/` |
| AVX2 not available on target | Low | High | Check `is_x86_feature_detected!("avx2")` at runtime |
| Register pressure > 16 YMM | Low | Medium | Spill to stack via Cranelift's regalloc |
| Constant pool relocation | Low | Medium | Use `global_value` with `Relocatable` |
| ELF parsing for .text extraction | Medium | Medium | Use `object` crate; test on multiple platforms |