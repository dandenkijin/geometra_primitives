# P1: Complete core database behavior

**Parent task**: `.trellis/tasks/12-19-fix-verified-implementation-problems/`
**Child task**: `.trellis/tasks/12-19-p1-database-behavior/`
**Priority**: P1
**Status**: Planning

## Problem Statement

Three database modules violate their documented contracts:

1. **TileDB drops `[Module_ID, Pass_ID, Timestamp]` coordinates** — `TileDBStore` has `cells: Vec<TileCell]` with no coordinate storage (`src/database/tiledb.rs`). Cells cannot be uniquely identified or queried by coordinates.

2. **Forecasting ignores Ladybug graph** — `forecast_exponential_smoothing` takes `&[f32x4]` slices, not `LadybugGraph` (`src/database/forecast.rs`). No graph traversal or cascading impact propagation.

3. **Ring buffer full/empty indistinguishable** — `read_metric` checks `read_index != write_index` (`src/database/ring_buffer.rs:52`), which is true for both empty and full-after-wrap states.

## Goals

- TileDB cells must retain `[Module_ID, Pass_ID, Timestamp]` coordinates.
- Forecasting must accept and use `LadybugGraph` for cascading impact propagation.
- Ring buffer must distinguish empty from full states.

## Acceptance Criteria

| Criterion | Verification |
|-----------|--------------|
| TileDB: insert with coordinate, retrieve by same coordinate | `cargo test tiledb_coordinate_uniqueness` |
| TileDB: different coordinates don't collide | `cargo test tiledb_coordinate_uniqueness` |
| Forecast: graph edge A→B shows impact on B | `cargo test forecast_uses_ladybug` |
| Forecast: no edges = baseline behavior | `cargo test forecast_uses_ladybug` |
| Ring buffer: full buffer returns `Some(metric)` | `cargo test ring_buffer_full_vs_empty` |
| Ring buffer: empty buffer returns `None` | `cargo test ring_buffer_full_vs_empty` |
| Ring buffer: overflow overwrites oldest | `cargo test ring_buffer_full_vs_empty` |

## Verified Current Behavior

| Issue | File:Line | Evidence |
|-------|-----------|----------|
| TileDB no coordinate storage | `src/database/tiledb.rs` | `cells: Vec<TileCell]`, no coord fields |
| Forecast no Ladybug param | `src/database/forecast.rs` | Signature: `(&[f32x4], f32)` |
| Ring buffer read_index==write_index | `src/database/ring_buffer.rs:52` | `if self.read_index != self.write_index` |

## Tests Required

- `test_tiledb_coordinate_uniqueness` — `src/database/tiledb.rs`
- `test_forecast_uses_ladybug` — `src/database/forecast.rs`
- `test_ring_buffer_full_vs_empty` — `src/database/ring_buffer.rs`
- Integration test: TileDB + Ladybug + forecast pipeline

## Dependencies

None — independent child task.

## Milestones

| Milestone | Deliverable |
|-----------|-------------|
| M1 | TileDB coordinate storage |
| M2 | Forecasting with Ladybug graph |
| M3 | Ring buffer full/empty distinction |

---

## Definition of Done

- [ ] All P1 database acceptance criteria pass
- [ ] `cargo test --lib` passes with 0 failures
- [ ] No existing tests weakened
- [ ] PRD reviewed and approved