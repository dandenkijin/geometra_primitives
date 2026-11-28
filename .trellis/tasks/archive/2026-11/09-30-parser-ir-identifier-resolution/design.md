# Design: Parser/IR Pipeline — Identifier Resolution & Operand-Aware Lowering

## Architecture Overview

```
.pga source
    ↓ tokenize() → Vec<(PgaToken, line, col)>
    ↓ extract_identifiers() → SymbolTable (pre-populated with known idents)
    ↓ parse(tokens, &sym_table) → PgaAst (with REAL resolved values)
    ↓ parse_with_symbol_table() → (PgaAst, SymbolTable, OperandTracker)
    ↓ build_operand_context(ast, sym_table, tracker) → OperandContext
    ↓ lower_ast_to_ir_with_context(ast, ctx) → Vec<Op> (grade-aware indices)
    ↓ validate_op_grade(op, ctx) → bool
```

## Key Data Structures

### SymbolTable Extension
```rust
impl SymbolTable {
    // NEW: resolve identifier to concrete value
    pub fn resolve_plane(&self, name: &str) -> Option<Plane>;
    pub fn resolve_point(&self, name: &str) -> Option<Point>;
    pub fn resolve_line(&self, name: &str) -> Option<Line>;
    pub fn resolve_motor(&self, name: &str) -> Option<Motor>;
    pub fn resolve_scalar(&self, name: &str) -> Option<f32>;
}
```

### Parser Signature Changes
```rust
// Old
fn parse(tokens: Vec<(PgaToken, usize, usize)>) -> Result<PgaAst, String>

// New
fn parse(tokens: Vec<(PgaToken, usize, usize)>, sym_table: &SymbolTable) -> Result<PgaAst, String>
```

All helper functions get `sym_table: &SymbolTable` parameter.

### OperandContext Enhancement
Add method for grade-based slot finding:
```rust
impl OperandContext {
    pub fn find_slots_by_grade(&self, grades: &[Grade]) -> Option<Vec<usize>>;
    pub fn find_first_of_grade(&self, grade: Grade) -> Option<usize>;
    pub fn find_next_of_grade(&self, start: usize, grade: Grade) -> Option<usize>;
}
```

### Op Enum Extension
Add `GeomProduct` variant:
```rust
pub enum Op {
    // ... existing ...
    GeomProduct { out_idx: usize, p_idx: usize, pt_idx: usize },
}
```

## Component Changes

### 1. `src/parser/mod.rs`
- `parse()` accepts `&SymbolTable` parameter
- `parse_operation()` threads `sym_table` through
- All `parse_*` helpers accept `sym_table: &SymbolTable`
- On `PgaToken::Ident(name)`: `sym_table.resolve_*(name).ok_or_else(|| error_with_line_col(...))`
- `parse_and_lower()`: build `sym_table` from `let` bindings before calling `parse()`

### 2. `src/parser/symbol_table.rs`
- Add `resolve_*` methods that look up identifier and return concrete value
- Store values in symbol table entries (extend `SymbolTable` to hold values, not just indices)
- Or: maintain separate value store keyed by `SymbolLabel`

### 3. `src/parser/ir.rs`
- Add `Op::GeomProduct` variant
- Implement `OperandContext::find_slots_by_grade()` / `find_first_of_grade()`
- Rewrite `lower_ast_to_ir_with_context` to use grade-based slot finding
- Fix semantic mismatches:
  - `GeomProduct` → `Op::GeomProduct`
  - `Pseudoscalar` → no op (skip)
  - `Rotor` → no op (skip)
  - `Line` → no op (already correct, make explicit)
- Update `validate_op_grade` for new `Op::GeomProduct`

### 4. `src/parser/ast.rs`
- No changes needed (AST variants already correct)

### 5. Tests (`tests/test_pga_pipeline.rs`)
- Add test `parse_with_named_operands`
- Add test `validate_op_grade_rejects_invalid`

## Error Handling Strategy
- Identifier not found → `Err("identifier 'X' not defined at line L, column C")`
- Operand grade not found → `Err("expected 2 planes for wedge, found 0 at line L, column C")`
- Preserve line/col from tokens throughout

## Compatibility
- Existing tests use float literals, not identifiers → should continue working
- Geometry layer (`src/lib.rs`) untouched
- Emission layer (`emit.rs`, `emit_cuda.rs`) may need updates for new `Op::GeomProduct`