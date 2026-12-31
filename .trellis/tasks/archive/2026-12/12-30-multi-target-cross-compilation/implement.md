# Multi-Target Cross-Compilation — Implementation Plan

## Execution Order
Phases must be executed in sequence. Each phase has validation commands.

---

## Phase 1: Cargo Dependencies & Target Descriptor Extension

### 1.1 Update Cargo.toml
- [ ] Change `cranelift-codegen` to use `features = ["all-arch"]`
- [ ] Verify all required crates present

**Validation:**
```bash
cargo check 2>&1 | grep -E "error" || echo "DEPS OK"
cargo build --target x86_64-unknown-linux-gnu 2>&1 | tail -5
```

### 1.2 Extend TargetMachineDescriptor
- [ ] Add `TargetProfile` enum
- [ ] Add `build_isa(&self) -> Result<Arc<dyn TargetIsa>, CompilerError>`
- [ ] Add preset constructors (6 presets)
- [ ] Add `CompilerError` type
- [ ] Add `raw_isa_flags` escape hatch

**Validation:**
```bash
cargo test target_descriptor 2>&1 | grep "test result: ok"
```

---

## Phase 2: ISA Construction Implementation

### 2.1 Implement `build_isa()` Core Logic
- [ ] Triple parsing via `target_lexicon`
- [ ] Shared flags builder (opt_level, is_pic, enable_simd)
- [ ] ISA lookup via `isa::lookup()`
- [ ] Feature enablement in dependency order
- [ ] `raw_isa_flags` application
- [ ] `finish()` and return `Arc<dyn TargetIsa>`

### 2.2 Add Profile-Specific Feature Sets
- [ ] `x86_64` Baseline (no extra features)
- [ ] `x86_64` AVX2 + FMA (11 features)
- [ ] `x86_64` AVX-512 (11 + 5 features)
- [ ] `aarch64` Baseline (LSE + FP16)
- [ ] `riscv64` Baseline (M, A, F, D, C, V)
- [ ] Windows MSVC (no SIMD features by default)

**Validation:**
```bash
cargo test isa_construction 2>&1 | grep "test result: ok"
cargo test x86_64_avx2_isa 2>&1 | grep "test result: ok"
cargo test aarch64_isa 2>&1 | grep "test result: ok"
cargo test riscv64_isa 2>&1 | grep "test result: ok"
cargo test windows_msvc_isa 2>&1 | grep "test result: ok"
```

---

## Phase 3: Cranelift Backend Refactoring

### 3.1 Update Function Signature & Pointer Types
- [ ] Change `emit_mir_module` to accept `TargetIsa` or `TargetMachineDescriptor`
- [ ] Replace all `types::I64` pointer types with `isa.pointer_type()`
- [ ] Replace hardcoded `CallConv::SystemV` with `isa.default_call_conv()`
- [ ] Update constant pool logic for target pointer size

### 3.2 Cap Vector Types at 128-bit
- [ ] Audit all `types::F32X4`, `F64X2`, `I32X4` usage
- [ ] Remove any 256/512-bit vector type references
- [ ] Ensure FMA/shuffle ops use 128-bit vectors

### 3.3 Object Emission via ObjectBuilder
- [ ] Instantiate `ObjectBuilder::new(isa, name, default_libcall_names())`
- [ ] Wrap in `ObjectModule::new(builder)`
- [ ] Emit via `product.emit()`
- [ ] Handle ELF/Mach-O/COFF based on target triple

### 3.4 Update Legacy Compatibility Functions
- [ ] Update `emit_x86_64`, `emit_x86_64_asm`, `execute_code` to use new pipeline
- [ ] Preserve ClassicalIR fallback for x86_64 host execution

**Validation:**
```bash
cargo test cranelift_backend 2>&1 | grep "test result: ok"
cargo run -- examples/simple.pga --emit=asm --target=avx2 2>&1 | grep vfmadd
cargo run -- examples/simple.pga --emit=asm --target=avx512 2>&1 # should work on host with AVX-512
```

---

## Phase 4: Cross-Compilation Tests

### 4.1 Add Target Descriptor Tests
- [ ] Test each preset constructs valid ISA
- [ ] Verify pointer type = I64 for 64-bit targets
- [ ] Verify calling convention matches target
- [ ] Test `raw_isa_flags` escape hatch

### 4.2 Add Object Emission Tests
- [ ] `x86_64-unknown-linux-gnu` → verify ELF64
- [ ] `aarch64-unknown-linux-gnu` → verify ELF64
- [ ] `riscv64gc-unknown-linux-gnu` → verify ELF64
- [ ] `x86_64-pc-windows-msvc` → verify COFF + WindowsFastcall

### 4.3 Add Integration Test Harness
- [ ] Compile minimal function for each target
- [ ] Verify object format with `file` command
- [ ] Verify symbols present with `objdump -t`

**Validation:**
```bash
cargo test cross_compile 2>&1 | grep "test result: ok"
cargo test object_emission 2>&1 | grep "test result: ok"
```

---

## Phase 5: CLI Integration & Documentation

### 5.1 Update CLI Target Flag
- [ ] Map `--target` values to `TargetMachineDescriptor` presets
- [ ] Add `--target=avx512`, `--target=riscv64`, etc.
- [ ] Update help text with all supported targets

### 5.2 Cross-Compilation Mode
- [ ] For `--emit=asm|obj`, use target ISA (no host execution)
- [ ] For `--emit=exec`, only allow if target == host
- [ ] Error with clear message if exec requested for cross-target

**Validation:**
```bash
cargo run -- --help 2>&1 | grep -A 10 "target"
cargo run -- examples/simple.pga --emit=asm --target=avx512 2>&1 | head -20
cargo run -- examples/simple.pga --emit=exec --target=aarch64 2>&1 | grep "not executable"
```

---

## Phase 6: Full Test Suite & CI

### 6.1 Run Complete Test Suite
```bash
cargo test 2>&1 | tail -30
cargo build --release 2>&1 | tail -10
```

### 6.2 Cross-Compilation Smoke Tests
```bash
# These should produce valid object files without host execution
cargo run -- examples/simple.pga --emit=asm --target=avx2 2>&1 | grep -E "vfmadd|vmov"
cargo run -- examples/simple.pga --emit=asm --target=avx512 2>&1 | grep -E "vfmadd|vmov"
# On host without AVX-512, avx512 should still emit but exec should fail
```

---

## Rollback Points

| Phase | Files | Rollback Command |
|-------|-------|------------------|
| 1 | `Cargo.toml`, `src/target/descriptor.rs` | `git checkout HEAD -- Cargo.toml src/target/descriptor.rs` |
| 2 | `src/target/descriptor.rs` | `git checkout HEAD -- src/target/descriptor.rs` |
| 3 | `src/codegen/cranelift.rs` | `git checkout HEAD -- src/codegen/cranelift.rs` |
| 4 | `src/codegen/cranelift.rs`, test files | `git checkout HEAD -- src/codegen/cranelift.rs tests/` |
| 5 | `src/main.rs` | `git checkout HEAD -- src/main.rs` |

---

## Notes

- **Parallelism**: Phases 1-2 can be done in parallel (independent files)
- **Dependencies**: Phase 3 depends on Phase 2; Phase 4 depends on Phase 3
- **Compat**: Keep ClassicalIR pipeline functional for x86_64 host execution
- **Nightly**: Required for `std::simd` — use `rustup run nightly cargo test`
- **Cross-compilation**: Object emission works without target hardware; only execution requires target