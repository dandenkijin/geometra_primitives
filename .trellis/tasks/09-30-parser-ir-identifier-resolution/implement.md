# Implementation Plan: Parser/IR Pipeline Fixes

## Phase 1: Symbol Table Value Resolution (`src/parser/symbol_table.rs`)

### 1.1 Extend SymbolTable to store values
- [ ] Change `entries: HashMap<String, SymbolLabel>` to store `(SymbolLabel, OperandValue)`
- [ ] Add `insert_with_value(ident: String, value: OperandValue) -> SymbolLabel`
- [ ] Add `resolve_plane`, `resolve_point`, `resolve_line`, `resolve_motor`, `resolve_scalar` methods

### 1.2 Update OperandTracker
- [ ] Track both symbol table index and operand value
- [ ] Ensure values flow from tracker to context

## Phase 2: Parser Identifier Resolution (`src/parser/mod.rs`)

### 2.1 Thread symbol table through parse functions
- [ ] `parse(tokens, sym_table: &SymbolTable) -> Result<PgaAst, String>`
- [ ] `parse_operation(tokens, cursor, sym_table) -> Result<PgaAst, String>`
- [ ] All `parse_*` helpers accept `sym_table: &SymbolTable`

### 2.2 Implement identifier lookup
- [ ] In `parse_scalar`: on `Ident`, call `sym_table.resolve_scalar(name)`
- [ ] In `parse_f32x4`: on `Ident`, call `sym_table.resolve_plane/point` (context-dependent)
- [ ] In `parse_f32x6`: on `Ident`, call `sym_table.resolve_line`
- [ ] In `parse_motor_components`: on `Ident`, call `sym_table.resolve_motor`
- [ ] Return error with line/col if not found

### 2.3 Update `parse_and_lower`
- [ ] Pre-populate symbol table from token stream (scan for `let ident = ...` patterns)
- [ ] Pass `sym_table` to `parse()`
- [ ] Pass `sym_table` to `build_operand_context`

## Phase 3: Operand Context Grade-Based Slot Finding (`src/parser/ir.rs`)

### 3.1 Add slot finding methods to OperandContext
- [ ] `find_first_of_grade(&self, grade: Grade) -> Option<usize>`
- [ ] `find_next_of_grade(&self, start: usize, grade: Grade) -> Option<usize>`
- [ ] `find_slots_by_grade(&self, grades: &[Grade]) -> Result<Vec<usize>, String>`

### 3.2 Add Op::GeomProduct variant
- [ ] `GeomProduct { out_idx: usize, p_idx: usize, pt_idx: usize }`

## Phase 4: Rewrite lower_ast_to_ir_with_context (`src/parser/ir.rs`)

### 4.1 Use grade-based slot finding for each variant
- [ ] `Wedge` → find 2× `Grade::Vector`
- [ ] `Vee` → find 2× `Grade::Trivector`
- [ ] `SandwichPoint` → find `Grade::Motor` then `Grade::Trivector`
- [ ] `SandwichPlane` → find `Grade::Motor` then `Grade::Vector`
- [ ] `IntersectPlanePoint` → find `Grade::Vector` then `Grade::Trivector`
- [ ] `PointLineIntersect` → find `Grade::Trivector` then `Grade::Bivector`
- [ ] `GeomProduct` → find `Grade::Vector` then `Grade::Trivector` → `Op::GeomProduct`
- [ ] `Chain` / `MotorChain` → find all `Grade::Motor`
- [ ] `RedundancyMetric` → find `Grade::Motor`
- [ ] `SphereIntersectPlane` → find `Grade::Trivector`, `Grade::Scalar`, `Grade::Vector`
- [ ] `SphereIntersectSphere` → find 2× `Grade::Trivector`, 2× `Grade::Scalar`
- [ ] `Projection` → find 2× `Grade::Vector`
- [ ] `Rejection` → find 2× `Grade::Vector`
- [ ] `Pseudoscalar` → no op (skip)
- [ ] `Rotor` → no op (skip)
- [ ] `Line` → no op (skip)

### 4.2 Return errors for missing operands
- [ ] Each variant returns `Result<Vec<Op>, String>`

## Phase 5: Fix validate_op_grade (`src/parser/ir.rs`)

### 5.1 Update for new Op variants
- [ ] Add case for `Op::GeomProduct`

## Phase 6: Tests (`tests/test_pga_pipeline.rs`)

### 6.1 Add named operand test
- [ ] Test: `let p = Plane 1 2 3 4; let q = Plane 5 6 7 8; wedge p q`
- [ ] Verify AST has correct values
- [ ] Verify IR uses correct slot indices

### 6.2 Add grade validation rejection test
- [ ] Create invalid context (e.g., Wedge with Point operands)
- [ ] Verify `validate_op_grade` returns false

## Phase 7: Verification

### 7.1 Run checks
- [ ] `cargo +nightly check --all-targets`
- [ ] `cargo +nightly test`

## File Edit Order
1. `src/parser/symbol_table.rs` - extend with value storage
2. `src/parser/mod.rs` - thread symbol table, resolve identifiers
3. `src/parser/ir.rs` - OperandContext methods, Op::GeomProduct, rewrite lowering
4. `tests/test_pga_pipeline.rs` - new tests
5. `src/parser/emit.rs` / `emit_cuda.rs` - if needed for GeomProduct emission