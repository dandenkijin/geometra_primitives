# Multi-Target Cross-Compilation in Cranelift 0.109 Backend

## Goal

Implement full AOT cross-compilation across target architectures (`x86_64`, `aarch64`, `riscv64`) using `TargetMachineDescriptor`, explicit ISA feature configuration, and `cranelift-object` emission.

## Requirements

### 1. Cargo Dependencies (`Cargo.toml`)
- Enable all target architectures in `cranelift-codegen` via `features = ["all-arch"]`
- Include required crates:
  - `cranelift-codegen = { version = "0.109", features = ["all-arch"] }`
  - `cranelift-frontend = "0.109"`
  - `cranelift-module = "0.109"`
  - `cranelift-object = "0.109"`
  - `target-lexicon = "0.12"`

### 2. Target Machine Abstraction & ISA Construction
Implement `TargetMachineDescriptor` with `build_isa(&self) -> Result<Arc<dyn TargetIsa>, CompilerError>` method:

**Triple Parsing:**
- Parse target triple string via `target_lexicon::Triple::from_str(&self.triple)`

**Shared Flags:**
- Build architecture-independent `settings::Flags` using `settings::builder()`:
  - Set `opt_level` (`"none"`, `"speed"`, or `"speed_and_size"`)
  - Enable `enable_simd`
  - Enable `is_pic` for position-independent executables/shared libraries

**ISA Lookup & Feature Enablement:**
- Look up target builder with `cranelift_codegen::isa::lookup(triple.clone())`
- Configure CPU features via `cranelift_codegen::settings::Configurable` (`isa_builder.enable(...)` / `isa_builder.set(...)`) in strict dependency order before calling `isa_builder.finish(shared_flags)`:

| Target | Profile | Required Features |
|--------|---------|-------------------|
| `x86_64` | AVX2 + FMA | `has_sse3`, `has_ssse3`, `has_sse41`, `has_sse42`, `has_popcnt`, `has_bmi1`, `has_bmi2`, `has_lzcnt`, `has_avx`, `has_avx2`, `has_fma` |
| `x86_64` | AVX-512 | All AVX2+FMA flags + `has_avx512f`, `has_avx512vl`, `has_avx512dq`, `has_avx512bitalg`, `has_avx512vbmi` |
| `aarch64` | Baseline | `has_lse`, `has_fp16` (in addition to baseline NEON) |
| `riscv64` | Baseline | `has_m`, `has_a`, `has_f`, `has_d`, `has_c`, `has_v` |

**Custom Overrides:**
- Support `raw_isa_flags: Vec<(String, String)>` escape hatch applied via `isa_builder.set(key, val)` prior to `.finish()`

### 3. Target-Agnostic Lowering & Object Emission
Audit and update CLIF IR lowering and module emission to avoid host architecture assumptions:

- **Pointer Types:** Derive from `isa.pointer_type()` (`I64` vs `I32`)
- **Calling Conventions:** Query `isa.default_call_conv()` (`SystemV`, `WindowsFastcall`, etc.)
- **SIMD Width Constraint:** Keep CLIF vector types capped at 128-bit (`F32X4`, `F64X2`, `I32X4`)
- **Object Output:** Use `ObjectBuilder::new(isa, unit_name, default_libcall_names())` wrapped in `ObjectModule` to emit target-native object files (ELF, Mach-O, COFF) via `object_module.finish().emit()`

### 4. Verification Tests
Add unit/integration tests that construct `TargetIsa` instances and compile a minimal function into object bytes for:
1. `x86_64-unknown-linux-gnu` (Baseline and AVX2+FMA profiles)
2. `aarch64-unknown-linux-gnu`
3. `riscv64gc-unknown-linux-gnu`
4. `x86_64-pc-windows-msvc` (verifying `WindowsFastcall` selection and COFF emission)

## Acceptance Criteria

| Criterion | Verification |
|-----------|--------------|
| All target architectures compile with `cargo build --all-targets` | `cargo build --target x86_64-unknown-linux-gnu --target aarch64-unknown-linux-gnu --target riscv64gc-unknown-linux-gnu` |
| `TargetMachineDescriptor::build_isa()` produces valid `TargetIsa` for each profile | Unit tests for each ISA profile |
| Object emission produces valid target-native binaries | `file` command / `objdump` verification on emitted bytes |
| Pointer sizes match target (64-bit for x86_64/aarch64/riscv64) | Test that `isa.pointer_type()` returns correct type |
| Calling convention matches target OS/ABI | Test `isa.default_call_conv()` returns expected convention |
| SIMD vector types capped at 128-bit in CLIF IR | Verify no `F32X8`/`I64X4` etc. in emitted IR |
| Windows MSVC target emits COFF with WindowsFastcall | Test with `x86_64-pc-windows-msvc` triple |

## Out of Scope

- JIT execution on cross-compiled targets
- Linker integration (object files only)
- Debug info / DWARF emission
- Incremental compilation / caching

## Notes

- This task addresses the "Target Selection" deferred item from the correctness blockers fix
- The existing `TargetMachineDescriptor` in `src/target/descriptor.rs` should be extended
- The Cranelift backend in `src/codegen/cranelift.rs` needs refactoring for target-agnostic lowering