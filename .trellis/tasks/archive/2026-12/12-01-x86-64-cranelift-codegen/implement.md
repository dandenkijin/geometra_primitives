# x86_64 Backend: Implementation Plan

## Phase 1: Cranelift Module Setup

- [ ] 1.1 Create `CraneliftContext` struct holding `Module`, `FunctionBuilderContext`, `FunctionBuilder`
- [ ] 1.2 Implement `setup_module()` → `Module` with `ObjectBuilder`, target `x86_64-unknown-linux-gnu` + `avx2,fma`
- [ ] 1.3 Implement `setup_function()` → declare `geometra_execute` with signature `(i64, i32, i64, i32) -> ()`
- [ ] 1.4 Add constant pool support: `declare_data` for each invariant constant

## Phase 2: Register Mapping & SSA

- [ ] 2.1 Create `RegMap: HashMap<Reg, Value>` for ClassicalIR Reg → Cranelift Value
- [ ] 2.2 Implement `get_or_create_reg(builder, reg)` — creates `builder.ins().iconst()` for uninitialized
- [ ] 2.3 Pre-declare all 32 registers as `AbiParam::special(reg_class::simd)` in function signature

## Phase 3: Instruction Lowering (Core Ops)

- [ ] 3.1 `lower_fma(builder, reg_map, Fma)` → `ins.fma(a, b, c)`
- [ ] 3.2 `lower_add(builder, reg_map, Add)` → `ins.fadd(a, b)`
- [ ] 3.3 `lower_sub(builder, reg_map, Sub)` → `ins.fsub(a, b)`
- [ ] 3.4 `lower_mul(builder, reg_map, Mul)` → `ins.fmul(a, b)`
- [ ] 3.5 `lower_shuffle(builder, reg_map, Shuffle)` → `ins.vpermilps(src, Imm64::new(mask))`
- [ ] 3.6 `lower_load(builder, reg_map, Load)` → `ins.load(types::F32X4, addr)`
- [ ] 3.5 `lower_store(builder, reg_map, Store)` → `ins.store(value, addr)`
- [ ] 3.6 `lower_const(builder, reg_map, Const)` → materialize `[f32; 4]` via splat or global

## Phase 4: Constant Pool

- [ ] 4.1 Iterate `classical_ir.invariant_constants` → create `DataDescription` for each
- [ ] 4.2 Define data in module: `module.define_data(gv, &data_ctx)`
- [ ] 4.3 In function: `module.declare_data_in_func(gv, builder.func)`
- [ ] 4.4 Load via `builder.ins().global_value(types::I64, gv)` + `load`

## Phase 5: Function Body Emission

- [ ] 5.1 Create entry block, seal it
- [ ] 5.2 Load input pointers: `param0` (inputs), `param1` (input_count), `param2` (outputs), `param3` (output_count)
- [ ] 5.3 Iterate `classical_ir.ops` → dispatch to lowering functions
- [ ] 5.4 Store results to output buffer using `param2` + offsets
- [ ] 5.5 `builder.ins().return_(&[])`
- [ ] 5.6 `builder.finalize()`, `module.finish()`

## Phase 6: ELF Extraction & Emission

- [ ] 6.1 `emit_x86_64()` → returns `Vec<u8>` (full ELF)
- [ ] 6.2 `extract_text_section(elf_bytes)` → find `.text` section, return code bytes
- [ ] 6.3 `emit_x86_64_asm()` → use `cranelift_codegen::print_curated` or custom formatter

## Phase 7: JIT Execution

- [ ] 7.1 Refine `execute_code()`: use `extract_text_section()`, mmap RWX, copy, execute
- [ ] 7.2 Implement `prepare_buffers()` from ClassicalIR's reg_allocation / tcm_layout
- [ ] 7.3 Implement `print_results()` for debug output

## Phase 8: Testing & Validation

- [ ] 8.1 Add unit tests in `src/ir/backend/x86_64/mod.rs`:
    - [ ] Test Const emission (splat + arbitrary)
    - [ ] Test FMA round-trip: a*b+c matches f32x4 reference
    - [ ] Test Shuffle masks
    - [ ] Test Load/Store to/from buffers
- [ ] 8.2 Integration test: ClassicalIR with GeomProd → execute → verify against `multivector::geom_prod`
- [ ] 8.3 Test all GeomOps via `lower_dag_to_classical` → emit → execute
- [ ] 8.4 Verify assembly output contains `vfmadd231ps`, `vaddps`, `vmulps`, `vpermilps`

## Phase 9: Polish & CI

- [ ] 9.1 Run `cargo test --release` — all pass
- [ ] 9.2 Run `cargo build --release` — < 30s, no warnings
- [ ] 9.3 Benchmark: `cargo bench` (if criterion added) or manual timing
- [ ] 9.4 Update CHANGELOG.md

## Validation Commands

```bash
# Build check
cargo build --release 2>&1 | tail -20

# Run tests
cargo test --release 2>&1 | tail -50

# Check assembly output
cargo run -- --emit=asm examples/simple.pga 2>&1 | head -100

# Verify AVX2 instructions
cargo run -- --emit=asm examples/simple.pga 2>&1 | grep -E "vfmadd|vaddps|vmulps|vpermilps"

# Execute test
cargo run -- examples/simple.pga 2>&1
```

## Risky Files / Rollback Points

| File | Risk | Rollback |
|------|------|----------|
| `src/ir/backend/x86_64/mod.rs` | High — core implementation | `git checkout HEAD -- src/ir/backend/x86_64/mod.rs` |
| `Cargo.toml` | Low — dependency addition | `git checkout HEAD -- Cargo.toml` |
| `Cargo.lock` | Low — lockfile | `git checkout HEAD -- Cargo.lock` |

## Follow-up Checks Before `task.py start`

- [ ] PRD convergence pass complete (no duplicate facts, all anchors preserved)
- [ ] design.md covers all ClassicalOp variants
- [ ] implement.md has ordered checklist with validation commands
- [ ] No blocking open questions in PRD
- [ ] Sub-agent manifests (`implement.jsonl`, `check.jsonl`) curated with spec entries