# x86_64 Binary: CLI Entry Point, ClassicalIR Emission, Executable Build

## Goal

Create a working x86_64 binary that can parse `.pga` files, lower to ClassicalIR, and execute geometric operations on the host machine. This is the first step toward the ARM Cortex-M7 backend — validate the pipeline end-to-end on the development machine before cross-compiling.

## Requirements

### R1: CLI Entry Point (`src/main.rs`)
- Binary target `geometra` accepting `.pga` file path or stdin (`-`)
- Usage: `geometra <file.pga>` or `cat file.pga | geometra`
- Flags: `--emit=ir|asm|exec` (default: exec), `--opt=0|1|2|3` (default: 2)
- Exit codes: 0=success, 1=parse error, 2=lowering error, 3=execution error
- Human-readable error messages with line/column from parser

### R2: ClassicalIR → x86_64 Emission
- Implement `emit_x86_64(classical_ir: &ClassicalIR) -> Vec<u8>` producing executable machine code
- Two viable approaches (choose one):
  - **A. Cranelift** — Use `cranelift-codegen` + `cranelift-module` to JIT-compile `ClassicalOp` sequences to x86_64
  - **B. LLVM via `inkwell`** — Lower to LLVM IR, compile to object file, link
- Map `ClassicalOp` to x86_64 SIMD (AVX/AVX2):
  - `Fma` → `vfmadd231ps` (AVX) / `vfmadd213ps` (AVX2)
  - `Add`/`Sub`/`Mul` → `vaddps`/`vsubps`/`vmulps`
  - `Shuffle` → `vpermilps` / `vshufps`
  - `Load`/`Store` → `vmovaps` (aligned) / `vmovups` (unaligned)
  - `Const` → immediate materialization via `vmovaps` from `.rodata`
- Register allocation: 16×YMM (AVX) or 32×ZMM (AVX-512 if available)
- Calling convention: System V AMD64 ABI

### R3: Cargo Binary Target
- Add `[[bin]] name="geometra" path="src/main.rs"` to `Cargo.toml`
- Profile: `opt-level=3`, `lto="fat"`, `codegen-units=1`, `panic="abort"`
- Features: `avx2` (required), `avx512f` (optional)
- Dependencies: `cranelift` + `cranelift-module` + `cranelift-codegen` (if approach A) OR `inkwell` (if approach B)

### R4: Execution Runtime (Minimal)
- Allocate executable memory (`mmap` with `PROT_READ|PROT_WRITE|PROT_EXEC`)
- Copy emitted machine code to executable region
- Call entry point as `fn(input: *const Multivector, output: *mut Multivector)` 
- Input: array of `Multivector` (from parsed constants + stdin values)
- Output: array of `Multivector` (results of exit nodes)
- Print results as formatted `.pga` syntax (Plane/Point/Line/Motor components)

### R5: Integration Test
- End-to-end test: `echo "wedge Plane 1 0 0 0 Plane 0 1 0 0" | cargo run --bin geometra`
- Verify output matches geometric expectation (Line bivector components)
- Test all 15 `PgaAst` variants through binary

## Acceptance Criteria

- [ ] AC1: `cargo build --release --bin geometra` produces `target/release/geometra` binary
- [ ] AC2: `echo "wedge Plane 1 0 0 0 Plane 0 1 0 0" | ./target/release/geometra` executes and prints valid Line result
- [ ] AC3: `./target/release/geometra examples/basic.pga` reads file and executes
- [ ] AC4: All 15 `PgaAst` variants execute without crash via binary
- [ ] AC5: Error handling: malformed `.pga` → non-zero exit + line/col error message
- [ ] AC6: `--emit=ir` prints ClassicalIR ops; `--emit=asm` prints x86_64 assembly
- [ ] AC7: Binary runs on host x86_64 Linux (no cross-compilation needed)
- [ ] AC8: Zero undefined behavior (Miri clean), no memory leaks (Valgrind clean)

## Constraints

- C1: Use existing `ClassicalIR` and `ClassicalOp` — no IR changes
- C2: Branchless emission — no conditional branches in generated hot paths
- C3: SIMD-aligned — 32-byte (AVX) or 64-byte (AVX-512) alignment for loads/stores
- C4: Exact arithmetic — FMA-preserving, no approximation in geometric ops
- C5: Minimal dependencies — prefer `cranelift` (pure Rust) over `inkwell` (LLVM C++)

## Notes

This is a complex task requiring `design.md` (emission strategy, register allocation, calling convention) and `implement.md` (phased implementation) before `task.py start`.

The x86_64 binary is a stepping stone: once working, the same `ClassicalIR → machine code` pipeline can be retargeted to ARM Cortex-M7 (thumbv7em) by swapping the backend.