# Database Guidelines

> Database patterns and conventions for this project.

---

## Overview

The project uses three database-like stores:

| Store | Purpose | Coordinates |
|-------|---------|-------------|
| **LadybugDB** | Inter-module dependency graph | Source → Target module IDs |
| **TileDB** | Predictive compilation cache | `[Module_ID, Pass_ID, Timestamp]` |
| **Ring Buffer** | Telemetry flush buffer | Circular buffer of `f32x4` metrics |

---

## TileDBStore — Cell Coordinates

### Contract

`TileCell` must store its `[Module_ID, Pass_ID, Timestamp]` coordinates. Cells cannot be looked up by coordinate without stored coordinates.

```rust
pub struct TileCell {
    pub module_id: u32,
    pub pass_id: u32,
    pub timestamp: u32,
    pub instructions_emitted: f32,
    pub cache_misses: u32,
    pub pass_duration_ms: f32,
    _pad: [u8; 36],
}
```

### Insertion

```rust
pub fn insert_cell(&mut self, module_id: u32, pass_id: u32, timestamp: u32, cell: TileCell)
```

Cells are stored with their coordinates. Use `get_cell(module_id, pass_id, timestamp)` to retrieve.

### Retrieval

```rust
pub fn get_cell(&self, module_id: u32, pass_id: u32, timestamp: u32) -> Option<&TileCell>
```

## Forecasting — LadybugDB Dependency Graph

### Contract

`forecast_exponential_smoothing` must accept and use `LadybugGraph` for cascading impact propagation:

```rust
pub fn forecast_exponential_smoothing(
    telemetry_slices: &[f32x4],
    graph: &LadybugGraph,
    alpha: f32,
) -> ForecastResult
```

The graph edges (`src → tgt`) are used to propagate impact:
- Each edge adds attenuated impact: `base_impact * alpha * alpha`
- Each edge target adds 1 to `affected_modules`

### Without Graph

If no graph edges exist, behavior matches the baseline (no cascade).

## TelemetryRingBuffer — Full vs Empty

### Contract

`read_index == write_index` is ambiguous — it means both empty AND full-after-wrap. A `count` field is required:

```rust
pub struct TelemetryRingBuffer {
    pub buffer: [f32x4; 64],
    pub write_index: usize,
    pub read_index: usize,
    pub capacity: usize,
    pub count: usize,  // Required: distinguishes full from empty
}
```

- `count == 0` → buffer empty → `read_metric()` returns `None`
- `count == capacity` → buffer full → `push_metric` overwrites oldest and advances `read_index`
- `0 < count < capacity` → normal operation

## Common Mistakes

### TileDB without coordinate storage

**Don't:**
```rust
// Cells stored without coordinates — impossible to retrieve by coordinate
pub struct TileCell {
    pub instructions_emitted: f32,
    pub cache_misses: u32,
    pub pass_duration_ms: f32,
    // NO coordinate fields!
}
```

**Do:**
```rust
pub struct TileCell {
    pub module_id: u32,      // Required coordinate
    pub pass_id: u32,        // Required coordinate
    pub timestamp: u32,      // Required coordinate
    pub instructions_emitted: f32,
    pub cache_misses: u32,
    pub pass_duration_ms: f32,
}
```

### Forecasting without LadybugGraph

**Don't:**
```rust
// Forecasting without graph parameter — no cascade possible
pub fn forecast_exponential_smoothing(
    telemetry_slices: &[f32x4],
    alpha: f32,
) -> ForecastResult
```

**Do:**
```rust
pub fn forecast_exponential_smoothing(
    telemetry_slices: &[f32x4],
    graph: &LadybugGraph,
    alpha: f32,
) -> ForecastResult
```

### Ring buffer without count field

**Don't:**
```rust
pub struct TelemetryRingBuffer {
    pub buffer: [f32x4; 64],
    pub write_index: usize,
    pub read_index: usize,
    pub capacity: usize,
    // NO count field — read_index == write_index is ambiguous
}
```

**Do:**
```rust
pub struct TelemetryRingBuffer {
    pub buffer: [f32x4; 64],
    pub write_index: usize,
    pub read_index: usize,
    pub capacity: usize,
    pub count: usize,  // Required
}
```

### Full ring buffer behavior

**Don't:**
```rust
pub fn push_metric(&mut self, metric: f32x4) {
    self.buffer[self.write_index] = metric;
    self.write_index = (self.write_index + 1) % self.capacity;
    // count never increments — buffer appears empty forever after wrap
}
```

**Do:**
```rust
pub fn push_metric(&mut self, metric: f32x4) {
    self.buffer[self.write_index] = metric;
    self.write_index = (self.write_index + 1) % self.capacity;
    if self.count < self.capacity {
        self.count += 1;
    } else {
        // Overwrite oldest: advance read index
        self.read_index = (self.read_index + 1) % self.capacity;
    }
}
```
