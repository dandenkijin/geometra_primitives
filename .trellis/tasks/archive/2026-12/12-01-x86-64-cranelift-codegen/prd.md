# x86_64 Backend: Cranelift AVX2 SIMD Codegen

## Goal

Full Cranelift codegen implementation for ClassicalIR to x86_64 machine code with AVX2 SIMD emission. Replace the scaffold implementation with a production-ready backend that emits optimized AVX2 instructions for all ClassicalIR operations.

## Background

The geometra_pg compiler has a two-stage IR pipeline:
1. **PgaAst → GeomDAG** — High-level geometric operations with invariance annotation
2. **GeomDAG → ClassicalIR** — Lowered to branchless SSA form with 16 f32x4 registers (SIMD lanes for 4×4 multivector coefficients)
3. **ClassicalIR → x86_64 Machine Code** — THIS TASK: Emit via Cranelift with AVX2

The ClassicalIR uses 16-coefficient Multivectors (PGA in R³,⁰,¹) stored as 4×f32x4 = 64 bytes:
- Reg 0: Scalar + Vector (e0, e1, e2, e3)
- Reg 1: Bivectors (e12, e13, e10, e23)
- Reg 2: Bivectors continued (e20, e30) + Trivectors (e123, e120)
- Reg 3: Trivectors continued (e130, e230) + Pseudoscalar (e1230)

## Requirements

### Core Codegen (mandatory)

1. **Cranelift Module Setup** — Create `Module` with `ObjectBuilder` targeting x86_64 with AVX2
2. **Function Signature** — `extern "C" fn geometra_execute(*const Multivector, u32, *mut Multivector, u32)` 
3. **Register Mapping** — Map ClassicalIR's 32 logical f32x4 registers to Cranelift SSA values (AVX2 YMM registers)
4. **AVX2 Instruction Emission** for each ClassicalOp:
   - `Fma` → `vfmadd231ps` (AVX2 FMA)
   - `Add` → `vaddps`
   - `Sub` → `vsubps`
   - `Mul` → `vmulps`
   - `Shuffle` → `vpermilps` / `vshufps`
   - `Load` → `vmovups` from memory
   - `Store` → `vmovups` to memory
   - `Const` → `vmovaps` from constant pool / immediate materialization
   - `Nop` → no instruction
5. **Constant Pool** — Emit invariant constants to `.rodata`, reference via RIP-relative addressing
6. **TCM/DTCM Memory Model** — Map ClassicalIR's TCM layout to function parameters (input/output buffers)

### Multivector Operations (mandatory)

The backend must correctly lower all GeomOps from ClassicalIR:
- **GeomProd** — Full 16×16 geometric product (40+ FMA ops)
- **Wedge** — Antisymmetric grade-increasing product (~12 FMA ops)
- **Vee** — Regressive product via duality or direct table
- **Sandwich** — Motor/rotor sandwich: `M * X * M~` (2 GeomProds)
- **Project** — Projection via geometric product
- **Reject** — Rejection: `X - Project(X, A)`
- **Chain** — Motor chain multiplication
- **Rotor** — Exponential map for bivector → rotor
- **Motor** — Motor construction from line + angle + translation
- **Line** — Line from two points (wedge)
- **Pseudoscalar** — Pseudoscalar construction
- **Intersect** — Meet/intersection (vee-based)
- **RedundancyMetric** — Norm squared for normalization
- **SphereIntersect** — Sphere-sphere intersection test

### Emission Modes (mandatory)

1. **`emit_x86_64(ClassicalIR) -> Result<Vec<u8>, String>`** — Raw machine code bytes (ELF object)
2. **`emit_x86_64_asm(ClassicalIR) -> Result<String, String>`** — Human-readable assembly
3. **`execute_code(&[u8], &ClassicalIR) -> Result<(), String>`** — JIT execute via mmap (existing scaffold, refine)

### Testing & Validation (mandatory)

1. Round-trip test: ClassicalIR → x86_64 → execute → verify outputs match reference multivector math
2. Test each GeomOp lowering with known inputs/outputs
3. Verify AVX2 instructions emitted (check assembly output)
4. Benchmark: < 1000 cycles per GeomOp on Skylake+

## Acceptance Criteria

| Criterion | Verification |
|-----------|--------------|
| All ClassicalOp variants emit correct AVX2 instructions | `emit_x86_64_asm` shows `vfmadd231ps`, `vaddps`, etc. |
| Full GeomProd lowering matches reference multivector.rs table | Round-trip test passes with random multivectors |
| Sandwich (motor action) produces correct transformed multivector | Test with known rotor + point → rotated point |
| SphereIntersect returns correct boolean/scalar result | Test with intersecting/non-intersecting spheres |
| Constant pool correctly emits invariant values | Assembly shows RIP-relative loads from `.rodata` |
| Function signature matches calling convention | `execute_code` runs without segfault |
| No Cranelift verification errors | `module.verify()` passes |
| Release build completes in < 30s | `cargo build --release` |

## Out of Scope

- NeuromorphicIR backend (separate target)
- ARM/NEON backend (ClassicalIR is ARM-first; x86_64 is secondary)
- Auto-vectorization of scalar fallback paths
- Register allocation beyond 32 f32x4 (spilling not needed for PGA)
- Debug info / DWARF emission
- Incremental compilation / caching (handled by dual-db-cascade task)

## Technical Notes

### Cranelift API (v0.109)
- Use `cranelift_codegen::ir::Function`, `FunctionBuilder`
- `Module` with `ObjectBuilder` for ELF output
- `settings::Flags` for `enable_simd`, `enable_fma`
- Target: `x86_64-unknown-linux-gnu` with `+avx2,+fma`

### Register Strategy
- 32 logical f32x4 → 16 YMM registers (YMM0-YMM15) for values
- YMM16-YMM31 reserved for temporaries / spill slots
- Use `AbiParam::special` for SIMD register class

### Constant Materialization
- Small constants: `iconst` + `vmovd` + `vbroadcastss`
- Large constants: Emit to `.rodata`, load via `symbol_value` + `global_value`

### Calling Convention
- System V AMD64 ABI
- Args: RDI (inputs), RSI (input_count), RDX (outputs), RCX (output_count)
- Return: void (results in output buffer)

## Open Questions

1. **Constant pool strategy**: Emit all constants to `.rodata` vs. materialize small immediates inline?
   - Recommendation: Hybrid — inline for splats (0, 1, -1, 0.5), `.rodata` for arbitrary values

2. **FMA vs. separate mul+add**: Cranelift's `fma` instruction vs. separate `fmul`+`fadd`?
   - Recommendation: Always use `fma` (single instruction, better throughput)

3. **Shuffle mask encoding**: ClassicalOp::Shuffle uses u8 mask — map directly to `vpermilps` immediate?
   - Recommendation: Yes, ClassicalIR masks match `vpermilps` 8-bit immediate format

4. **Testing infrastructure**: Integrate with existing test harness or standalone?
   - Recommendation: Add `#[cfg(test)]` module in x86_64/mod.rs with round-trip tests