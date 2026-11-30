# Implementation Plan: x86_64 Binary

## Phase 1: Skeleton & Cargo Setup

### 1.1 Cargo.toml Updates
- [ ] Add `[[bin]] name="geometra" path="src/main.rs"`
- [ ] Add dependencies: `cranelift`, `cranelift-module`, `cranelift-codegen` (with `avx2` feature), `cranelift-object`, `clap` (derive), `libc`
- [ ] Configure `profile.release`: opt-level=3, lto="fat", codegen-units=1, panic="abort"
- [ ] Add features: `default = ["avx2"]`, `avx2 = ["cranelift-codegen/avx2"]`

### 1.2 Create `src/main.rs` Skeleton
- [ ] `clap` argument parsing (input file/stdin, `--emit`, `--opt`)
- [ ] Read input source (file or stdin)
- [ ] Call existing `parse_and_lower` / `build_ir_pipeline`
- [ ] Stub `emit_x86_64`, `emit_x86_64_asm`, `execute_code`
- [ ] Match `--emit=ir|asm|exec` dispatch
- [ ] Error handling with exit codes

### 1.3 Verify Build
- [ ] `cargo build --release --bin geometra` succeeds
- [ ] Binary runs: `./target/release/geometra --help`

---

## Phase 2: Cranelift Backend Module

### 2.1 Create `src/backend/x86_64/mod.rs`
- [ ] `create_module()` → `ObjectModule` with AVX2 ISA
- [ ] `declare_execute_function()` — signature: `(input_ptr, input_count, output_ptr, output_count)`
- [ ] `compile_module()` → `ObjectProduct` → extract `.text` bytes as `Vec<u8>`

### 2.2 Create `src/backend/x86_64/lowering.rs`
- [ ] `FunctionBuilderContext` + `FunctionBuilder` setup
- [ ] `build_prologue()` — declare signature, create entry block
- [ ] `emit_classical_op(builder, op, ir)` — map each `ClassicalOp` to Cranelift IR
- [ ] `build_epilogue()` — return, finalize function
- [ ] Register allocation: rely on Cranelift (SSA-based)

### 2.3 ClassicalOp → Cranelift IR Mapping

| ClassicalOp | Implementation |
|-------------|----------------|
| `Fma {dst, a, b, c}` | `builder.ins().fma(dst, a, b)` then `iadd(dst, dst, c)` |
| `Add {dst, a, b}` | `builder.ins().fadd(dst, a, b)` |
| `Sub {dst, a, b}` | `builder.ins().fsub(dst, a, b)` |
| `Mul {dst, a, b}` | `builder.ins().fmul(dst, a, b)` |
| `Shuffle {dst, src, mask}` | `builder.ins().shuffle(src, mask)` |
| `Load {dst, addr}` | `builder.ins().load(types::F32X4, MemFlags::new(), addr, 0)` |
| `Store {src, addr}` | `builder.ins().store(MemFlags::new(), src, addr, 0)` |
| `Const {dst, val}` | `builder.ins().vconst(types::F32X4, val)` |
| `Nop` | (no-op) |

### 2.4 Register Mapping
- [ ] Maintain `HashMap<Reg, Value>` for SSA values
- [ ] Allocate Cranelift `Value` for each `Reg` on first use
- [ ] Reuse values for same `Reg` (SSA property)

### 2.5 Memory Layout Constants
- [ ] Define `MV_SIZE=64`, `OFF_S_V=0`, `OFF_V0_B=16`, `OFF_B2_T=32`, `OFF_T_PS=48`
- [ ] `emit_load_mv_regs(base_ptr, reg_idx)` → 4 loads at offsets
- [ ] `emit_store_mv_regs(base_ptr, reg_idx, values)` → 4 stores

---

## Phase 3: Codegen & Runtime

### 3.1 `emit_x86_64(classical_ir) -> Vec<u8>`
- [ ] Create Cranelift module + function
- [ ] Emit prologue (function signature, entry block)
- [ ] Emit constants to `.rodata` (via `Const` ops)
- [ ] Iterate `classical_ir.ops` in order, call `emit_classical_op`
- [ ] Emit epilogue (return)
- [ ] Finalize module → `ObjectProduct` → extract `.text` section bytes
- [ ] Return raw machine code `Vec<u8>`

### 3.2 `emit_x86_64_asm(classical_ir) -> String`
- [ ] Use `cranelift_module::emit_asm()` or `ObjectProduct::emit_asm()`
- [ ] Return assembly string for `--emit=asm`

### 3.3 Runtime (`src/backend/x86_64/runtime.rs`)
- [ ] `allocate_executable(code: &[u8]) -> *mut u8` — `mmap` + `mprotect(PROT_READ|PROT_EXEC)`
- [ ] `ExecuteFn` type: `unsafe extern "C" fn(*const Multivector, u32, *mut Multivector, u32)`
- [ ] `prepare_buffers(ir)` — allocate input/output `Vec<Multivector>` from `ir.reg_allocation` and `ir.invariant_constants`
- [ ] `execute_code(code, ir)` — mmap, transmute, call, print results
- [ ] `print_results(outputs, ir)` — format as `.pga` syntax (Plane/Point/Line/Motor)

---

## Phase 4: CLI Integration

### 4.1 Wire `--emit` Modes
- [ ] `--emit=ir` → print `classical_ir.ops` as debug
- [ ] `--emit=asm` → call `emit_x86_64_asm()`, print assembly
- [ ] `--emit=exec` (default) → `emit_x86_64()` + `execute_code()`

### 4.2 Error Handling
- [ ] Parse errors → exit 1, print line/col from parser
- [ ] Lowering errors → exit 2
- [ ] Codegen errors → exit 3
- [ ] Execution errors (SIGSEGV, etc.) → exit 4

### 4.3 Input/Output
- [ ] Input: file path or `-` for stdin
- [ ] Output: stdout for results, stderr for errors
- [ ] `--opt` level passed to Cranelift optimization settings

---

## Phase 5: Testing & Verification

### 5.1 Create Test Files
- [ ] `examples/basic.pga` — simple wedge/vee/sandwich
- [ ] `examples/all_variants.pga` — all 15 PgaAst variants

### 5.2 Integration Tests (`tests/test_x86_binary.rs`)
- [ ] Test binary builds: `cargo build --release --bin geometra`
- [ ] Test stdin execution: `echo "..." | ./target/release/geometra`
- [ ] Test file execution: `./target/release/geometra examples/basic.pga`
- [ ] Test all 15 variants produce correct output
- [ ] Test `--emit=ir`, `--emit=asm`, `--emit=exec`
- [ ] Test error cases (malformed input, missing identifiers)

### 5.3 Verification
- [ ] `cargo +nightly test --test test_x86_binary`
- [ ] `cargo +nightly test` (all tests still pass)
- [ ] `cargo miri test` (no UB)
- [ ] `valgrind --leak-check=full ./target/release/geometra` (no leaks)
- [ ] Binary size check: `ls -lh target/release/geometra` (< 5MB)

---

## Phase 6: Spec Documentation

### 6.1 Update `.trellis/spec/backend/`
- [ ] Add `x86_64-backend.md` documenting emission conventions, register mapping, calling convention
- [ ] Update `parser-ir-pipeline.md` with binary integration notes

### 6.2 Archive Task
- [ ] `task.py archive 11-30-x86-binary`

---

## File Edit Order

1. `Cargo.toml` — dependencies, `[[bin]]`, profile
2. `src/main.rs` — CLI skeleton
3. `src/backend/x86_64/mod.rs` — Cranelift module creation
4. `src/backend/x86_64/lowering.rs` — ClassicalOp → Cranelift IR
5. `src/backend/x86_64/runtime.rs` — mmap + execution
6. `src/lib.rs` — export `emit_x86_64`, `emit_x86_64_asm`, `execute_code`
7. `examples/basic.pga` — test file
8. `tests/test_x86_binary.rs` — integration tests
9. `.trellis/spec/backend/x86_64-backend.md` — spec doc

---

## Validation Commands

```bash
# After Phase 1
cargo build --release --bin geometra
./target/release/geometra --help

# After Phase 3
cargo build --release --bin geometra
echo "wedge Plane 1 0 0 0 Plane 0 1 0 0" | ./target/release/geometra

# After Phase 5
cargo +nightly test --test test_x86_binary
cargo +nightly test
cargo miri test
valgrind --leak-check=full ./target/release/geometra
```

---

## Rollback Points

- After Phase 1: Binary builds, CLI parses args
- After Phase 2: Cranelift module compiles function
- After Phase 3: Machine code emitted, runtime executes
- After Phase 4: All CLI modes work
- After Phase 5: All tests pass, binary is production-ready

---

## Dependencies

- `cranelift` 0.109+ (with `avx2` feature)
- `clap` 4.x (derive feature)
- `libc` for `mmap`/`mprotect`
- Existing: `geometra_pg::ir::ClassicalIR`, `ClassicalOp`, `Reg`, `Multivector`