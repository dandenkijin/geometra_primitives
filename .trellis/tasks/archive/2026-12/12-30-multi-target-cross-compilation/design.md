# Multi-Target Cross-Compilation — Technical Design

## Architecture Overview

```
TargetMachineDescriptor
         │
         ▼
    build_isa()
         │
         ▼
┌─────────────────────────────────────┐
│  Target-Specific ISA Construction   │
│  • Triple parsing (target-lexicon)  │
│  • Shared Flags (opt_level, PIC,    │
│    SIMD)                            │
│  • ISA Builder + Feature Enablement │
│  • finish() → Arc<dyn TargetIsa>    │
└─────────────────────────────────────┘
         │
         ▼
┌─────────────────────────────────────┐
│  Target-Agnostic Codegen Pipeline   │
│  • isa.pointer_type() for pointers  │
│  • isa.default_call_conv() for CC   │
│  • 128-bit max vector types in CLIF │
│  • ObjectModule emission            │
└─────────────────────────────────────┘
         │
         ▼
    Vec<u8> (ELF/Mach-O/COFF)
```

## Module Structure

### 1. `src/target/descriptor.rs` — Extended
```rust
pub struct TargetMachineDescriptor {
    pub triple: String,
    pub opt_level: OptLevel,
    pub is_pic: bool,
    pub enable_simd: bool,
    pub isa_features: HashMap<String, String>, // enable_* / has_* flags
    pub raw_isa_flags: Vec<(String, String)>,  // escape hatch
    pub profile: TargetProfile,                 // AVX2, AVX512, NEON, RISC-V
}

pub enum TargetProfile {
    X86_64Baseline,
    X86_64AVX2,
    X86_64AVX512,
    AArch64Baseline,
    Riscv64Baseline,
    Custom,
}

impl TargetMachineDescriptor {
    pub fn build_isa(&self) -> Result<Arc<dyn TargetIsa>, CompilerError>;
    
    // Preset constructors
    pub fn x86_64_linux_baseline() -> Self;
    pub fn x86_64_linux_avx2() -> Self;
    pub fn x86_64_linux_avx512() -> Self;
    pub fn aarch64_linux_baseline() -> Self;
    pub fn riscv64_linux_baseline() -> Self;
    pub fn x86_64_windows_msvc() -> Self;
}
```

### 2. `src/codegen/cranelift.rs` — Refactored

**Key Changes:**
- Remove `Triple::host()` usage
- Accept `TargetIsa` (or `TargetMachineDescriptor`) in `emit_mir_module`
- Use `isa.pointer_type()` for all pointers
- Use `isa.default_call_conv()` for function signatures
- Vector types capped at 128-bit (`F32X4`, `F64X2`, `I32X4`)
- `ObjectBuilder` with target ISA for emission

### 3. `src/codegen/mod.rs` — BackendEmitter Trait Update
```rust
pub trait BackendEmitter {
    type Output;
    type Error;
    fn emit_module(
        &mut self,
        module: &MirModule,
        target: &TargetMachineDescriptor,
    ) -> Result<Self::Output, Self::Error>;
}
```

## ISA Feature Enablement Strategy

### Dependency Order (Critical)
Features must be enabled in dependency order before `finish()`:

```rust
// x86_64 AVX2 + FMA
isa_builder.enable("has_sse3")?;
isa_builder.enable("has_ssse3")?;
isa_builder.enable("has_sse41")?;
isa_builder.enable("has_sse42")?;
isa_builder.enable("has_popcnt")?;
isa_builder.enable("has_bmi1")?;
isa_builder.enable("has_bmi2")?;
isa_builder.enable("has_lzcnt")?;
isa_builder.enable("has_avx")?;
isa_builder.enable("has_avx2")?;
isa_builder.enable("has_fma")?;

// x86_64 AVX-512 (add to above)
isa_builder.enable("has_avx512f")?;
isa_builder.enable("has_avx512vl")?;
isa_builder.enable("has_avx512dq")?;
isa_builder.enable("has_avx512bitalg")?;
isa_builder.enable("has_avx512vbmi")?;

// aarch64
isa_builder.enable("has_lse")?;
isa_builder.enable("has_fp16")?;

// riscv64
isa_builder.enable("has_m")?;
isa_builder.enable("has_a")?;
isa_builder.enable("has_f")?;
isa_builder.enable("has_d")?;
isa_builder.enable("has_c")?;
isa_builder.enable("has_v")?;
```

## Target Presets

| Preset | Triple | Profile | is_pic | enable_simd |
|--------|--------|---------|--------|-------------|
| `x86_64_linux_baseline()` | `x86_64-unknown-linux-gnu` | Baseline | true | true |
| `x86_64_linux_avx2()` | `x86_64-unknown-linux-gnu` | AVX2 | true | true |
| `x86_64_linux_avx512()` | `x86_64-unknown-linux-gnu` | AVX-512 | true | true |
| `aarch64_linux_baseline()` | `aarch64-unknown-linux-gnu` | Baseline | true | true |
| `riscv64_linux_baseline()` | `riscv64gc-unknown-linux-gnu` | Baseline | true | true |
| `x86_64_windows_msvc()` | `x86_64-pc-windows-msvc` | Baseline | false | true |

## Object Emission

```rust
fn emit_object(
    isa: Arc<dyn TargetIsa>,
    mir: &MirModule,
) -> Result<Vec<u8>, CraneliftError> {
    let builder = ObjectBuilder::new(
        isa.clone(),
        "geometra_module",
        default_libcall_names(),
    )?;
    let mut module = ObjectModule::new(builder);
    // ... emit functions using isa.pointer_type(), isa.default_call_conv()
    let product = module.finish();
    product.emit()
}
```

## Error Handling

```rust
#[derive(Debug, thiserror::Error)]
pub enum CompilerError {
    #[error("Invalid target triple: {0}")]
    InvalidTriple(#[from] target_lexicon::TripleError),
    #[error("ISA lookup failed: {0}")]
    IsaLookup(String),
    #[error("Feature enablement failed: {0}")]
    FeatureEnablement(String),
    #[error("ISA construction failed: {0}")]
    IsaConstruction(String),
    #[error("Object emission failed: {0}")]
    Emission(String),
}
```

## Testing Strategy

### Unit Tests (per target)
```rust
#[test]
fn test_x86_64_baseline_isa() {
    let target = TargetMachineDescriptor::x86_64_linux_baseline();
    let isa = target.build_isa().unwrap();
    assert_eq!(isa.pointer_type(), types::I64);
    assert!(matches!(isa.default_call_conv(), CallConv::SystemV));
}

#[test]
fn test_x86_64_avx2_isa() {
    let target = TargetMachineDescriptor::x86_64_linux_avx2();
    let isa = target.build_isa().unwrap();
    // Verify AVX2 features enabled
}

#[test]
fn test_aarch64_isa() {
    let target = TargetMachineDescriptor::aarch64_linux_baseline();
    let isa = target.build_isa().unwrap();
    assert_eq!(isa.pointer_type(), types::I64);
}

#[test]
fn test_riscv64_isa() {
    let target = TargetMachineDescriptor::riscv64_linux_baseline();
    let isa = target.build_isa().unwrap();
    assert_eq!(isa.pointer_type(), types::I64);
}

#[test]
fn test_windows_msvc_isa() {
    let target = TargetMachineDescriptor::x86_64_windows_msvc();
    let isa = target.build_isa().unwrap();
    assert!(matches!(isa.default_call_conv(), CallConv::WindowsFastcall));
}
```

### Integration Tests
- Emit minimal function → verify object file format with `file` / `objdump`
- Cross-compile and run on target (if CI supports it)