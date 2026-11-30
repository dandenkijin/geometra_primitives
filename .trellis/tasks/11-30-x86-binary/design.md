# Design: x86_64 Binary — ClassicalIR to Machine Code

## Overview

Two viable approaches for ClassicalIR → x86_64 machine code:

| Approach | Library | Pros | Cons |
|----------|---------|------|------|
| **A. Cranelift** | `cranelift-codegen` + `cranelift-module` | Pure Rust, fast compile, no LLVM dep, designed for JIT | Less mature AVX-512, smaller community |
| **B. LLVM (inkwell)** | `inkwell` (LLVM Rust bindings) | Full LLVM optimization, mature SIMD, mature register allocator | Heavy dependency (LLVM C++), version coupling |

**Decision: Approach A (Cranelift)** — Pure Rust, faster iteration, sufficient for x86_64 AVX2 target. Can swap to LLVM later if needed.

---

## 1. Cranelift Emission Architecture

### 1.1 Module Setup
```rust
use cranelift::prelude::*;
use cranelift_module::{Module, Linkage, FuncId};
use cranelift_object::{ObjectBuilder, ObjectModule, ObjectProduct};

fn create_module() -> ObjectModule {
    let isa_builder = cranelift::codegen::isa::Builder::new(
        target_lexicon::Triple::new("x86_64", "unknown", "linux", "gnu")
    ).enable_simd(true); // AVX2
    let isa = isa_builder.finish(settings::Flags::new(settings::builder()));
    let builder = ObjectBuilder::new(isa, "geometra_module", cranelift_module::default_libcall_names()).unwrap();
    ObjectModule::new(builder)
}
```

### 1.2 Function Signature
```rust
// Entry point: fn execute(input: *const Multivector, input_count: u32, output: *mut Multivector, output_count: u32)
let mut sig = module.make_signature();
sig.params.push(AbiParam::new(types::I64)); // input pointer
sig.params.push(AbiParam::new(types::I32)); // input count
sig.params.push(AbiParam::new(types::I64)); // output pointer
sig.params.push(AbiParam::new(types::I32)); // output count
let func_id = module.declare_function("geometra_execute", Linkage::Export, &sig).unwrap();
```

### 1.3 Multivector Memory Layout (matches `src/ir/multivector.rs`)
```rust
// Multivector = 4 × f32x4 = 64 bytes, 32-byte aligned for AVX
// Offsets within Multivector:
const OFF_S_V: usize = 0;      // f32x4: [s, v1, v2, v3]
const OFF_V0_B: usize = 16;    // f32x4: [v0, b1, b2, b3]
const OFF_B2_T: usize = 32;    // f32x4: [b4, b5, b6, t1]
const OFF_T_PS: usize = 48;    // f32x4: [t2, t3, t4, ps]
const MV_SIZE: usize = 64;
```

### 1.4 ClassicalOp → Cranelift IR Mapping

| ClassicalOp | Cranelift IR (AVX2) |
|-------------|---------------------|
| `Fma {dst, a, b, c}` | `vfmadd213ps dst, a, b` + `vaddps dst, dst, c` (or `vfmadd231ps` if operand order matches) |
| `Add {dst, a, b}` | `vaddps dst, a, b` |
| `Sub {dst, a, b}` | `vsubps dst, a, b` |
| `Mul {dst, a, b}` | `vmulps dst, a, b` |
| `Shuffle {dst, src, mask}` | `vpermilps dst, src, mask` or `vshufps` |
| `Load {dst, addr}` | `vmovaps dst, [addr]` (32-byte aligned) |
| `Store {src, addr}` | `vmovaps [addr], src` |
| `Const {dst, val}` | `vmovaps dst, [rip + .rodata_const]` |
| `Nop` | (emit nothing) |

### 1.5 Register Allocation
- Cranelift handles register allocation automatically (SSA-based)
- 16 YMM registers (YMM0–YMM15) on x86_64 AVX2
- Spill to stack if >16 live values (rare for our DAG sizes)
- Calling convention: System V AMD64 (RDI, RSI, RDX, RCX, R8, R9 for args)

---

## 2. CLI Structure (`src/main.rs`)

```rust
use clap::Parser;
use geometra_pg::{parser::{parse_and_lower, token::tokenize}, ir::{build_ir_pipeline, ClassicalIR, emit_x86_64}};

#[derive(Parser)]
#[command(name = "geometra", version, about = "Geometra PGA Compiler")]
struct Args {
    /// Input .pga file (or "-" for stdin)
    input: String,
    /// Emission mode
    #[arg(short, long, default_value = "exec")]
    emit: EmitMode,
    /// Optimization level
    #[arg(short, long, default_value = "2")]
    opt: u8,
}

#[derive(clap::ValueEnum, Clone, Copy)]
enum EmitMode { Exec, Ir, Asm }

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let source = if args.input == "-" {
        std::io::read_to_string(std::io::stdin())?
    } else {
        std::fs::read_to_string(&args.input)?
    };

    let ast = geometra_pg::parser::parse(
        geometra_pg::parser::token::tokenize(&source).into_iter().map(|(t,l,c)| (t,l,c)).collect(),
        &geometra_pg::parser::symbol_table::SymbolTable::new()
    )?;

    let (classical_ir, _) = build_ir_pipeline(&ast, &geometra_pg::parser::symbol_table::SymbolTable::new());

    match args.emit {
        EmitMode::Ir => {
            for op in &classical_ir.ops {
                println!("{:?}", op);
            }
        }
        EmitMode::Asm => {
            let asm = emit_x86_64_asm(&classical_ir);
            print!("{}", asm);
        }
        EmitMode::Exec => {
            let code = emit_x86_64(&classical_ir);
            execute_code(&code, &classical_ir)?;
        }
    }
    Ok(())
}
```

---

## 3. x86_64 Execution Runtime

### 3.1 Executable Memory Allocation
```rust
use std::os::unix::io::AsRawFd;
use libc::{mmap, mprotect, PROT_READ, PROT_WRITE, PROT_EXEC, MAP_PRIVATE, MAP_ANONYMOUS};

fn allocate_executable(code: &[u8]) -> *mut u8 {
    let size = code.len().next_multiple_of(4096);
    let ptr = unsafe {
        mmap(std::ptr::null_mut(), size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)
    };
    if ptr == libc::MAP_FAILED { panic!("mmap failed"); }
    unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), ptr as *mut u8, code.len()); }
    unsafe { mprotect(ptr, size, PROT_READ | PROT_EXEC) };
    ptr as *mut u8
}
```

### 3.2 Function Call
```rust
type ExecuteFn = unsafe extern "C" fn(*const Multivector, u32, *mut Multivector, u32);

fn execute_code(code: &[u8], ir: &ClassicalIR) -> Result<(), String> {
    let exec_ptr = allocate_executable(code);
    let execute: ExecuteFn = unsafe { std::mem::transmute(exec_ptr) };
    
    // Prepare input/output buffers from IR
    let (inputs, outputs) = prepare_buffers(ir);
    
    unsafe { execute(inputs.as_ptr(), inputs.len() as u32, outputs.as_mut_ptr(), outputs.len() as u32) };
    
    print_results(&outputs, ir);
    Ok(())
}
```

### 3.3 Result Formatting
```rust
fn print_results(outputs: &[Multivector], ir: &ClassicalIR) {
    for (i, &mv) in outputs.iter().enumerate() {
        let node_id = ir.reg_allocation.iter().find(|(_, r)| r.0 == i as u8).map(|(n,_)| n);
        if let Some(nid) = node_id {
            if let Some(node) = ir.dag.get_node(*nid) { // need access to DAG
                match node.op {
                    GeomOp::Wedge => println!("Line {{ dir: [{}, {}, {}, {}], mom: [{}, {}, 0, 0] }}", 
                        mv.v0_b[1], mv.v0_b[2], mv.v0_b[3], mv.b2_t[0], mv.b2_t[1], mv.b2_t[2]),
                    // ... other ops
                }
            }
        }
    }
}
```

---

## 4. Cargo Configuration

```toml
# Cargo.toml additions
[[bin]]
name = "geometra"
path = "src/main.rs"

[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
panic = "abort"
strip = true

[features]
default = ["avx2"]
avx2 = ["cranelift-codegen/avx2"]
avx512 = ["cranelift-codegen/avx512"]

[dependencies]
cranelift = "0.109"
cranelift-module = "0.109"
cranelift-codegen = { version = "0.109", features = ["avx2"] }
cranelift-object = "0.109"
clap = { version = "4", features = ["derive"] }
libc = "0.2"
```

---

## 5. Testing Strategy

| Test | Command | Expected |
|------|---------|----------|
| Build | `cargo build --release --bin geometra` | Binary at `target/release/geometra` |
| Stdin exec | `echo "wedge Plane 1 0 0 0 Plane 0 1 0 0" \| ./target/release/geometra` | Prints Line components |
| File exec | `./target/release/geometra examples/basic.pga` | Executes file |
| IR emit | `./target/release/geometra --emit=ir examples/basic.pga` | Prints ClassicalOp list |
| ASM emit | `./target/release/geometra --emit=asm examples/basic.pga` | Prints x86_64 asm |
| Error handling | `echo "wedge p q" \| ./target/release/geometra` | Exit 1, line/col error |

---

## 6. Implementation Phases

| Phase | Deliverable |
|-------|-------------|
| **1. Skeleton** | `src/main.rs` with CLI, `Cargo.toml` with `[[bin]]`, empty `emit_x86_64` |
| **2. Cranelift Module** | `src/backend/x86_64/mod.rs` — `create_module()`, `declare_function()` |
| **3. Op Lowering** | `emit_classical_op()` mapping each `ClassicalOp` to Cranelift IR |
| **4. Codegen** | `emit_x86_64()` → `Vec<u8>` machine code |
| **5. Runtime** | `execute_code()` with mmap + function call |
| **6. CLI Integration** | Wire `--emit=ir|asm|exec`, error handling |
| **7. Testing** | All 15 PgaAst variants, error cases, benchmarks |

---

## 7. Files to Create/Modify

```
src/
  main.rs                    # NEW: CLI entry point
  backend/
    x86_64/
      mod.rs                 # NEW: Cranelift emission
      lowering.rs            # NEW: ClassicalOp → Cranelift IR
      runtime.rs             # NEW: mmap + execution
  lib.rs                     # MOD: export emit_x86_64, emit_x86_64_asm
Cargo.toml                   # MOD: [[bin]], cranelift deps, profile.release
examples/
  basic.pga                  # NEW: test file
tests/
  test_x86_binary.rs         # NEW: integration tests
```

---

## 8. Risks & Mitigations

| Risk | Mitigation |
|------|------------|
| Cranelift AVX2 bugs | Test each op with known-good inputs; fallback to scalar if needed |
| JIT memory permissions | Use `mmap` + `mprotect` correctly; test on Linux/macOS |
| Register pressure | Cranelift handles spilling; keep DAGs small |
| Calling convention mismatch | Use `AbiParam` explicitly; test with known C function |
| Alignment faults | Ensure 32-byte alignment for `vmovaps`; use `vmovups` if uncertain |

---

## 9. Success Criteria

- [ ] `cargo build --release --bin geometra` succeeds
- [ ] Binary executes all 15 PgaAst variants correctly
- [ ] `--emit=ir|asm|exec` all work
- [ ] No UB (Miri), no leaks (Valgrind)
- [ ] Binary size < 5MB (striped, LTO)
- [ ] Startup latency < 10ms (no heavy JIT warmup)