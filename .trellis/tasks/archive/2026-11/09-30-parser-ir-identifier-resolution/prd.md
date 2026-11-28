# PRD: Parser/IR Pipeline — Identifier Resolution & Operand-Aware Lowering

## Problem
The parser/IR pipeline has three layers that are not functionally connected:
1. **Parser** - treats `PgaToken::Ident(_)` as zero placeholders (`0.0`) instead of resolving from symbol table
2. **Symbol Table** - built but never consulted during parsing; identifiers discarded
3. **IR Lowering** - uses hardcoded positional indices (`p_idx=0, q_idx=1`) instead of operand-aware slot matching by grade

Additionally, several AST variants are lowered to semantically incorrect `Op` values:
- `GeomProduct(Plane, Point)` → `Op::Intersect` (should be geometric product, not intersect)
- `Pseudoscalar(f32)` → `Op::Intersect` (literal, should be no-op)
- `Rotor(Motor)` → `Op::SandwichPt` (construction value, should be no-op)
- `Line(Line)` → no op (correct, but needs explicit handling)

## Requirements

### 1. Identifier Resolution in Parser
- Pass symbol table reference through `parse()` → helper functions (`parse_plane`, `parse_point`, `parse_line`, `parse_motor`, `parse_scalar`, `parse_f32x4`, `parse_f32x6`)
- When `PgaToken::Ident(name)` encountered: look up in symbol table; if found, use stored value; if not found, return error with line/col
- `parse_and_lower` must build symbol table from token stream **before** parsing (pre-populate with known identifiers)

### 2. Line Ownership Semantics
- `Line` already has `#[derive(Debug, Clone, Copy, PartialEq)]` in `src/lib.rs` ✓
- Verify all uses in `src/parser/ir.rs` compile without explicit `.clone()` calls

### 3. Operand-Aware IR Slot Assignment
- Replace hardcoded indices in `lower_ast_to_ir_with_context` with grade-based slot lookup
- For each AST variant, find operand slots by matching `Grade` in `OperandContext`
- `Wedge(Plane, Plane)` → find first two `Grade::Vector` slots
- `Vee(Point, Point)` → find first two `Grade::Trivector` slots
- `SandwichPoint(Motor, Point)` → find `Grade::Motor` then `Grade::Trivector`
- Apply consistently to all variants
- Return error if required operand grade not found

### 4. Semantic Lowering Fixes
| AST Variant | Current | Correct |
|-------------|---------|---------|
| `GeomProduct(Plane, Point)` | `Op::Intersect` | `Op::GeomProduct` (new variant needed) or scalar FMA op |
| `Pseudoscalar(f32)` | `Op::Intersect` | No op (literal value) |
| `Rotor(Motor)` | `Op::SandwichPt` | No op (construction literal) |
| `Line(Line)` | No op | No op (literal value) |
| `Chain(Vec<Motor>)` | `Op::ChainMotors` | Keep (valid) |
| `MotorChain(Vec<Motor>)` | `Op::ChainMotors` | Keep (valid) |

### 5. Symbol Table Pipeline Connection
- `parse_and_lower`: extract identifiers from token stream, pre-populate symbol table
- Pass symbol table to `parse()` and through to helpers
- In `build_operand_context`, use symbol table to resolve identifier names to concrete values
- By IR lowering time, all operands should be real values or validated placeholders

### 6. Tests
- New test: parse expression with named operands (e.g., `wedge p q` where `p`, `q` are identifiers)
- Verify AST contains correct operand values (not zeros)
- Verify IR lowering produces correct slot indices
- Test `validate_op_grade` rejects invalid op (e.g., `Wedge` with non-plane operands)

## Acceptance Criteria
- [ ] `cargo +nightly check --all-targets` passes (no parser/IR warnings/errors)
- [ ] `cargo +nightly test` passes (all existing + new tests)
- [ ] Identifiers resolved to real values, not zero placeholders
- [ ] IR lowering uses operand-aware slot assignment (no hardcoded 0/1)
- [ ] AST variants lowered to semantically correct `Op` values
- [ ] New tests demonstrate named operand parsing + validation
- [ ] No regressions in geometry or database layer

## Constraints
- Do not alter geometry implementations in `src/lib.rs` (`sandwich`, `vee`, `rotor`, `exp`, etc.)
- Surgical edits focused on parser/IR pipeline
- No unnecessary allocations or branches
- Preserve zero-alloc and branchless intent