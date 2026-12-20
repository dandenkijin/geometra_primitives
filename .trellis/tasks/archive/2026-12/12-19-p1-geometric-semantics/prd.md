# P1: Establish and enforce geometric semantics

**Parent task**: `.trellis/tasks/12-19-fix-verified-implementation-problems/`
**Child task**: `.trellis/tasks/12-19-p1-geometric-semantics/`
**Priority**: P1
**Status**: Planning

## Problem Statement

Four geometric operations produce incorrect results due to convention errors:

1. **Geometric product double-adds scalar/vector contributions** — `geom_prod` wrapper adds them (lines 180-183) AND `geom_prod_table` adds them again (lines 260-263).

2. **Vee table incomplete** — `vee_table` has `TODO: full vee table` (line 533), only handles pseudoscalar ∨ X.

3. **Reverse negates wrong grades** — Negates grades 1 and 2, but reversion should negate grades 2 and 3 only (grade 1 unchanged, grade 3 negated).

4. **`from_point` misplaces coefficients** — x,y,z,w placed at indices 11,12,13,14 instead of 14,13,12,15.

## Goals

- Geometric product computes each basis product exactly once.
- Vee table handles all grade combinations.
- Reverse implements correct reversion sign = (-1)^(k(k-1)/2).
- `from_point` maps x→e230(14), y→e130(13), z→e120(12), w→e1230(15).

## Acceptance Criteria

| Criterion | Verification |
|-----------|--------------|
| `geom_prod(scalar(1), scalar(2)) == scalar(2)` | `cargo test geom_prod_no_double_count` |
| `geom_prod(vector(e1), vector(e1)) == scalar(1)` | `cargo test geom_prod_no_double_count` |
| `vee(e123, e120) == e30` | `cargo test vee_complete_table` |
| `reverse(vector(e1)) == vector(e1)` | `cargo test reverse_grade_signs` |
| `reverse(bivector(e12)) == -bivector(e12)` | `cargo test reverse_grade_signs` |
| `reverse(trivector(e123)) == -trivector(e123)` | `cargo test reverse_grade_signs` |
| `from_point(point(1,0,0,1))[14] == 1.0` | `cargo test from_point_basis` |
| `from_point(point(0,0,0,1))[15] == 1.0` | `cargo test from_point_basis` |
| `reverse(reverse(m)) == m` (involution) | `cargo test reverse_involution` |

## Verified Current Behavior

| Issue | File:Line | Evidence |
|-------|-----------|----------|
| geom_prod double-counts scalar/vector | `src/ir/multivector.rs:180-183,260-263` | Same accumulation in wrapper and table |
| vee_table incomplete | `src/ir/multivector.rs:533` | `// TODO: full vee table` |
| reverse negates wrong grades | `src/ir/multivector.rs:236-239` | Loops 1..5 and 5..11 |
| from_point wrong indices | `src/ir/multivector.rs:82-85` | x→idx11, y→12, z→13, w→14 |

## Tests Required

- `test_geom_prod_no_double_count` — `src/ir/multivector.rs`
- `test_vee_complete_table` — `src/ir/multivector.rs`
- `test_reverse_grade_signs` — `src/ir/multivector.rs`
- `test_reverse_involution` — `src/ir/multivector.rs`
- `test_from_point_basis` — `src/ir/multivector.rs`

## Dependencies

None — independent child task.

## Milestones

| Milestone | Deliverable |
|-----------|-------------|
| M1 | Fix geom_prod double-counting |
| M2 | Complete vee_table |
| M3 | Fix reverse grade signs |
| M4 | Fix from_point coefficient mapping |

---

## Definition of Done

- [ ] All P1 geometric acceptance criteria pass
- [ ] `cargo test --lib` passes with 0 failures
- [ ] No existing tests weakened
- [ ] PRD reviewed and approved