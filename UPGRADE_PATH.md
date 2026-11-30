# Geometra Compiler — Future Upgrade Path

> Roadmap for evolving the Geometra compiler from the current Core IR Layer toward full dual-backend deployment and domain-validated workloads.

---

## Current State: Core IR Layer ✅ (Commit `21ba44e`)

**Implemented:**
- **Atomic Multivector Token** — 16-coefficient R₃,₀,₁ PGA, 64-byte SIMD aligned (`Multivector`)
- **Pure Dataflow DAG** — `GeomDag` with topological sort, `GeomOp` nodes, `GeomEdge` multivector flow
- **Metric-Aware Pruning** — Null-plane constraint (e₀²=0) elimination, grade overflow, zero constant removal
- **Signal Invariance** — Two-pass annotation: Invariant (static weights) vs Transient (spike generation)
- **Dual Lowering Interface** — `ClassicalIR` (ARM Cortex-M7 SIMD FMA) + `NeuromorphicIR` (SNN/LIF)
- **Pipeline Integration** — `build_ir_pipeline()`: AST → DAG → prune → annotate → dual lowering
- **Emission Bridge** — `emit_wgsl_from_classical()`, `emit_cuda_from_classical()`

**Tests:** 25/25 integration tests passing

---

## Phase 1: Classical Silicon Backend — ARM Cortex-M7 (NXP i.MX RT)

> Target: Branchless, single-pass execution on crossover processors. Maps primitives directly to SIMD assembly, writes to FlexPWM, uses TCM/DTCM and LUTs.

### 1.1 SIMD Assembly Emission (`src/backend/arm/`)
- [ ] **Register Allocator** — 32×f32x4 (S0–S31), linear scan with spill to TCM
- [ ] **Instruction Selector** — Map `ClassicalOp::Fma`/`Add`/`Sub`/`Mul`/`Shuffle` → `VFMA.F32`, `VADD.F32`, `VSUB.F32`, `VMUL.F32`, `VMOV`/`VREV`
- [ ] **TCM/DTCM Layout** — `invariant_base=0x2000_0000`, `transient_base=0x2000_8000`, 64-byte aligned blocks
- [ ] **Prologue/Epilogue** — Stack frame, callee-saved registers, TCM initialization
- [ ] **Branchless Guarantee** — No conditional branches in hot paths; predicate masks only

### 1.2 FlexPWM Peripheral Mapping (`src/backend/arm/flexpwm.rs`)
- [ ] **Submodule 0–3** — Map `Sandwich` (motor action) → PWM duty cycles for 3-phase + DC-link
- [ ] **Dead-time Insertion** — Hardware register configuration via memory-mapped I/O
- [ ] **Synchronization** — Master reload, PWM sync across submodules
- [ ] **Fault Handling** — Overcurrent/overvoltage fault inputs → immediate shutdown

### 1.3 LUT Integration (`src/backend/arm/lut.rs`)
- [ ] **Taylor Series LUT** — `sin/cos` for `Rotor` angle → precomputed in TCM (256 entries, 16-bit)
- [ ] **Sqrt/Invsqrt LUT** — Normalization for `Motor`/`Point` → fixed-point in DTCM
- [ ] **Intersect Metric LUT** — `SphereIntersect` distance thresholds → branchless comparison

### 1.4 Build & Deployment (`src/backend/arm/build.rs`)
- [ ] **Linker Script** — TCM/DTCM sections, vector table, `.data`/`.bss` placement
- [ ] **Cargo Config** — `thumbv7em-none-eabihf`, panic=abort, LTO=fat
- [ ] **Flash/Run Scripts** — `probe-rs` / `openocd` integration for i.MX RT1060/1170

---

## Phase 2: Neuromorphic Mesh Backend — SNN / Memristor

> Target: Event-driven, asynchronous execution on Spiking Neural Networks or memristor substrates. Geometric relationships → physical synaptic routing, spike-timing windows, LIF activation.

### 2.1 Synaptic Router (`src/backend/neuromorphic/router.rs`)
- [ ] **Physical Layout** — 2D/3D mesh coordinate assignment for `GeomNode` → neuron cores
- [ ] **Routing Algorithm** — Shortest-path (Manhattan) for `GeomEdge` → axon/dendrite wires
- [ ] **Congestion Avoidance** — Multi-commodity flow for high-fanout nodes (e.g., `Const` broadcast)
- [ ] **Crossbar Mapping** — Memristor crossbar assignment for dense `GeomProd`/`Wedge` weight matrices

### 2.2 LIF Neuron Models (`src/backend/neuromorphic/lif.rs`)
- [ ] **Parameter Quantization** — `tau_m`, `v_th`, `v_reset`, `v_rest` → 8-bit fixed-point
- [ ] **Spike Generation** — Event-driven update: `v += (I_syn - v)/tau_m`; spike when `v >= v_th`
- [ ] **Refractory Period** — Absolute/relative refractory enforcement per neuron
- [ ] **STDP Rules** — Spike-timing-dependent plasticity for `Transient`→`Transient` edges

### 2.3 Spike-Timing Windows (`src/backend/neuromorphic/timing.rs`)
- [ ] **Latency Classes** — `SingleCycle` (1 tick), `MultiCycle` (N ticks), `Async` (event-driven)
- [ ] **Window Assignment** — Topological level → simulation timestep window `[t_start, t_end]`
- [ ] **Synchronization Barriers** — Global sync for `Chain`/`Sandwich` multi-cycle ops
- [ ] **AER Interface** — Address-Event Representation for off-chip communication

### 2.4 Memristor Weight Mapping (`src/backend/neuromorphic/memristor.rs`)
- [ ] **Conductance Range** — G_min/G_max → weight quantization (4-bit/8-bit)
- [ ] **Write-Verify** — Pulse programming with read-back verification
- [ ] **Drift Compensation** — Periodic recalibration for conductance drift
- [ ] **Fault Tolerance** — Redundant crossbar rows for stuck-at faults

### 2.5 Simulation/Emulation Targets
- [ ] **Loihi 2** — Intel neuromorphic chip (x86 host + mesh)
- [ ] **SpiNNaker 2** — ARM-based many-core SNN
- [ ] **Custom Memristor Array** — Crossbar SPI/I2C interface

---

## Phase 3: Domain Validation Workloads

> Real-world edge workloads that validate mathematical primitives and backend correctness.

### 3.1 Software-Defined Power Conversion (`src/domain/power/`)
- [ ] **Plasma Arc Tracking** — `Wedge` plane intersection for chaotic arc trajectory
- [ ] **PSFB ZVS Boundaries** — `Sandwich` motor action for phase-shifted full-bridge zero-voltage switching
- [ ] **Control Loop** — 100kHz+ branchless loop: sense → `GeomProd`/`Intersect` → PWM update
- [ ] **FPGA Replacement** — Demonstrate software-defined power loop on i.MX RT

### 3.2 Field-Oriented Control & Robotics (`src/domain/foc/`)
- [ ] **Rotor Operations** — `R v R†` single-pass geometric rotation (replaces Clarke/Park)
- [ ] **Multi-Variable MV PID** — `Motor` state + `GeomProd` error → branchless PID
- [ ] **Phase Lag Elimination** — Coordinate-free execution vs. matrix transforms
- [ ] **Loop-Fighting Prevention** — Geometric coupling awareness in multi-axis control

### 3.3 Real-Time Ephemerides & Ballistics (`src/domain/astro/`)
- [ ] **Orbital Precession** — Moving line spaces (bivectors) as `Line` evolution
- [ ] **Ballistic Lines** — `Line` + `Motor` for trajectory propagation
- [ ] **Branchless Taylor Rotor** — `Rotor` approximation without transcendental calls
- [ ] **HPC Bypass** — Single-node execution vs. multi-node cluster

### 3.4 Dual-Database Memory Routing (`src/database/`)
- [ ] **LadybugDB → TileDB Cascade** — Graph topology filter → sparse chunk elimination
- [ ] **Predictive Compilation Cache** — Forecasting-driven precompilation
- [ ] **Cache-Aligned Dense Blocks** — Output localized `f32x4` arrays for TCM/DTCM

---

## Phase 4: Compiler Hardening & Ecosystem

### 4.1 Correctness & Verification
- [ ] **Formal Semantics** — Iris/Coq model of R₃,₀,₁ PGA operations
- [ ] **Property-Based Testing** — `proptest` for geometric identities (associativity, grade preservation)
- [ ] **Differential Testing** — IR vs. reference CPU vs. GPU (CUDA) vs. ARM SIMD
- [ ] **Bounded Model Checking** — DAG pruning correctness, invariance propagation

### 4.2 Developer Experience
- [ ] **LSP Server** — `geometra-lsp` for VS Code (hover, goto-def, diagnostics)
- [ ] **REPL** — Interactive `.pga` evaluation with IR visualization
- [ ] **Profiling** — Cycle-accurate simulation for both backends
- [ ] **Documentation** — `mdBook` with executable examples

### 4.3 Packaging & Distribution
- [ ] **Crate Publishing** — `geometra_pg`, `geometra_arm`, `geometra_snn` to crates.io
- [ ] **Docker Images** — Build environments for ARM Cortex-M7 and neuromorphic simulators
- [ ] **CI/CD** — GitHub Actions: `cargo test`, `cargo clippy`, `cargo deny`, cross-compile checks

---

## Dependency Graph

```
Core IR Layer (DONE)
    │
    ├─→ Phase 1: Classical Silicon Backend
    │     ├─ 1.1 SIMD Assembly Emission
    │     ├─ 1.2 FlexPWM Mapping
    │     ├─ 1.3 LUT Integration
    │     └─ 1.4 Build/Deploy
    │
    ├─→ Phase 2: Neuromorphic Mesh Backend
    │     ├─ 2.1 Synaptic Router
    │     ├─ 2.2 LIF Neurons
    │     ├─ 2.3 Spike Timing
    │     ├─ 2.4 Memristor Weights
    │     └─ 2.5 Targets (Loihi 2, SpiNNaker 2, Custom)
    │
    └─→ Phase 3: Domain Validation (parallel, feeds back to IR)
          ├─ 3.1 Power Conversion
          ├─ 3.2 FOC/Robotics
          ├─ 3.3 Astro/Ballistics
          └─ 3.4 DB Routing
                │
                └─→ Phase 4: Hardening (formal, testing, DX, packaging)
```

---

## Next Immediate Steps

1. **Create Trellis task** for Phase 1.1 (SIMD Assembly Emission) — highest leverage
2. **Prototype ARM Cortex-M7 FMA emission** for `GeomProd`/`Wedge`/`Sandwich`
3. **Validate on i.MX RT1060 EVK** — measure cycle counts vs. reference

---

## Design Principles (Non-Negotiable)

| Principle | Enforcement |
|-----------|-------------|
| **Branchless arithmetic** | Zero `if`/`else` in hot loops; mask operations only |
| **Zero allocations in hot paths** | `Vec`/`String` only at pipeline boundaries |
| **Exact arithmetic** | No approximation in geometric computations; FMA-preserving |
| **Multi-backend independence** | IR layer cannot reference backend specifics |
| **SIMD-aligned** | 64-byte alignment, `f32x4` native, `repr(C, align(64))` |
| **Coordinate-free** | No basis-dependent code in IR; geometric primitives only |

---

## References

- **PGA Foundation**: arXiv:2311.04744 (Equivariant Transformers), FIKA (Machines 2024, 12, 78)
- **ARM Cortex-M7**: ARM DDI 0489F, NXP i.MX RT1060/1170 Reference Manuals
- **Neuromorphic**: Loihi 2 Architecture (Intel), SpiNNaker 2 (TU Dresden), Memristor Crossbar Surveys
- **Power Conversion**: IEEE Trans. Power Electronics, PSFB ZVS literature
- **FOC**: IEEE Trans. Industrial Electronics, geometric algebra motor control papers

---

*Last updated: Commit `21ba44e` — Core IR Layer complete. Next: Phase 1.1 SIMD Assembly Emission.*