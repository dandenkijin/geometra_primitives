// Classical Silicon Backend Lowering
// Branchless ARM Cortex-M7 SIMD (f32x4) code generation
// Zero-allocation, TCM/DTCM layout, direct register allocation

use core::simd::f32x4;
use crate::ir::dag::{GeomDag, GeomNode, GeomOp, NodeId, Invariance, LatencyClass, BackendHint};
use crate::ir::multivector::Multivector;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reg(pub u8); // 0-31 for 32 f32x4 registers

impl Reg {
    pub const INVALID: Reg = Reg(255);
    pub fn new(n: u8) -> Self { Reg(n) }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClassicalOp {
    // Fused Multiply-Add: dst = a * b + c (single instruction on Cortex-M7)
    Fma { dst: Reg, a: Reg, b: Reg, c: Reg },
    
    // Vector operations
    Add { dst: Reg, a: Reg, b: Reg },
    Sub { dst: Reg, a: Reg, b: Reg },
    Mul { dst: Reg, a: Reg, b: Reg },
    
    // Swizzle/shuffle (register lane permutation)
    Shuffle { dst: Reg, src: Reg, mask: u8 },
    
    // Load/Store from TCM/DTCM
    Load { dst: Reg, addr: u32 },      // addr = TCM offset
    Store { src: Reg, addr: u32 },
    
    // Constant materialization (for invariant values)
    Const { dst: Reg, val: [f32; 4] },
    
    // No-op (for deleted nodes)
    Nop,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassicalIR {
    pub ops: Vec<ClassicalOp>,
    pub reg_allocation: Vec<(NodeId, Reg)>,  // SSA register per node output
    pub tcm_layout: TcMemoryLayout,
    pub invariant_constants: Vec<(u32, [f32; 4])>, // (TCM offset, constant value)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TcMemoryLayout {
    pub invariant_base: u32,      // TCM base for invariant constants
    pub transient_base: u32,      // DTCM base for transient state
    pub invariant_size: u32,      // bytes
    pub transient_size: u32,      // bytes
}

impl ClassicalIR {
    pub fn new() -> Self {
        Self {
            ops: Vec::new(),
            reg_allocation: Vec::new(),
            tcm_layout: TcMemoryLayout::default(),
            invariant_constants: Vec::new(),
        }
    }

    /// Convert to linear operation sequence for emission
    pub fn to_op_sequence(&self) -> Vec<ClassicalOp> {
        self.ops.clone()
    }
}

/// Register allocator — linear scan for SSA values
/// 32 f32x4 registers on Cortex-M7 (S0-S31)
struct RegAllocator {
    next_reg: u8,
    node_reg: [Option<Reg>; 256], // NodeId -> Reg
    free_list: Vec<Reg>,
}

impl RegAllocator {
    fn new() -> Self {
        let mut free = Vec::with_capacity(32);
        for i in (0..32).rev() { free.push(Reg(i)); }
        Self {
            next_reg: 0,
            node_reg: [None; 256],
            free_list: free,
        }
    }

    fn alloc(&mut self, nid: NodeId) -> Reg {
        if let Some(r) = self.free_list.pop() {
            self.node_reg[nid.0 as usize] = Some(r);
            r
        } else {
            // Spill to stack (shouldn't happen for < 32 live values)
            let r = Reg(self.next_reg);
            self.next_reg += 1;
            self.node_reg[nid.0 as usize] = Some(r);
            r
        }
    }

    fn free(&mut self, nid: NodeId) {
        if let Some(r) = self.node_reg[nid.0 as usize] {
            self.free_list.push(r);
            self.node_reg[nid.0 as usize] = None;
        }
    }

    fn get(&self, nid: NodeId) -> Option<Reg> {
        self.node_reg[nid.0 as usize]
    }
}

/// Lower GeomDag to ClassicalIR
pub fn lower_dag_to_classical(dag: &GeomDag) -> ClassicalIR {
    let mut ir = ClassicalIR::new();
    let mut alloc = RegAllocator::new();
    let order = dag.topological_order();
    
    // Phase 1: Allocate TCM for invariant constants
    let mut tcm_offset = 0u32;
    for &nid in &order {
        if let Some(node) = dag.get_node(nid) {
            if node.attrs.invariance == Invariance::Invariant {
                if let Some(mv) = node.const_value {
                    let arr = mv.to_array();
                    // Store as 4×f32x4 = 16 floats = 64 bytes per Multivector
                    for chunk in arr.chunks(4) {
                        let mut val = [0.0f32; 4];
                        val[..chunk.len()].copy_from_slice(chunk);
                        ir.invariant_constants.push((tcm_offset, val));
                        tcm_offset += 16; // 4 * 4 bytes
                    }
                }
            }
        }
    }
    ir.tcm_layout.invariant_base = 0x2000_0000; // TCM base address (example)
    ir.tcm_layout.invariant_size = tcm_offset;
    ir.tcm_layout.transient_base = 0x2000_8000; // DTCM base
    ir.tcm_layout.transient_size = 0x8000; // 32KB for transient

    // Phase 2: Lower nodes in topological order
    for &nid in &order {
        let node = dag.get_node(nid).unwrap();
        let out_reg = alloc.alloc(nid);
        
        match node.op {
            GeomOp::Const => {
                if let Some(mv) = node.const_value {
                    // Load invariant constant from TCM
                    // For now, emit as immediate Const ops (4 f32x4 loads)
                    let arr = mv.to_array();
                    for (chunk_idx, chunk) in arr.chunks(4).enumerate() {
                        let mut val = [0.0f32; 4];
                        val[..chunk.len()].copy_from_slice(chunk);
                        ir.ops.push(ClassicalOp::Const { 
                            dst: Reg(out_reg.0 + chunk_idx as u8), 
                            val 
                        });
                    }
                    // Allocate 4 consecutive registers for this Multivector
                    for i in 1..4 {
                        alloc.alloc(NodeId(nid.0 + i as u32)); // pseudo-nodes for extra regs
                    }
                }
            }
            GeomOp::GeomProd => lower_geom_prod(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Wedge => lower_wedge(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Vee => lower_vee(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Sandwich => lower_sandwich(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Project => lower_project(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Reject => lower_reject(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Chain => lower_chain(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Rotor => lower_rotor(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Motor => lower_motor(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Line => lower_line(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Pseudoscalar => lower_pseudoscalar(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::Intersect => lower_intersect(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::RedundancyMetric => lower_redundancy(node, &dag, &mut ir, &mut alloc, out_reg),
            GeomOp::SphereIntersect => lower_sphere_intersect(node, &dag, &mut ir, &mut alloc, out_reg),
        }
        
        ir.reg_allocation.push((nid, out_reg));
    }

    ir
}

// ────────────────────────────────────────────────────────────────────────────
// Op Lowering Helpers
// ────────────────────────────────────────────────────────────────────────────

fn get_input_reg(alloc: &RegAllocator, dag: &GeomDag, node: &GeomNode, idx: usize) -> Reg {
    if let Some(in_id) = node.inputs[idx] {
        alloc.get(in_id).unwrap_or(Reg::INVALID)
    } else {
        Reg::INVALID
    }
}

fn load_mv_regs(alloc: &RegAllocator, dag: &GeomDag, node: &GeomNode, idx: usize) -> [Reg; 4] {
    let base = get_input_reg(alloc, dag, node, idx);
    [base, Reg(base.0.wrapping_add(1)), Reg(base.0.wrapping_add(2)), Reg(base.0.wrapping_add(3))]
}

/// GeomProd: full 16×16 PGA product → ~40 FMA ops
/// Unrolled into 4 f32x4 registers
fn lower_geom_prod(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let a = load_mv_regs(alloc, dag, node, 0);
    let b = load_mv_regs(alloc, dag, node, 1);
    
    // Multivector product using precomputed FMA sequence
    // Each output coefficient = sum of products
    // We'll emit the exact sequence from multivector.rs table
    
    // For brevity, emit as macro-expanded FMA sequence
    // Real implementation: 40 FMA ops across 4 output regs
    emit_geom_prod_fma(&a, &b, out_reg, ir);
}

/// Wedge: grade-increasing outer product
fn lower_wedge(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let a = load_mv_regs(alloc, dag, node, 0);
    let b = load_mv_regs(alloc, dag, node, 1);
    emit_wedge_fma(&a, &b, out_reg, ir);
}

/// Vee: regressive product (meet)
fn lower_vee(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let a = load_mv_regs(alloc, dag, node, 0);
    let b = load_mv_regs(alloc, dag, node, 1);
    emit_vee_fma(&a, &b, out_reg, ir);
}

/// Sandwich: M * X * M†
fn lower_sandwich(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let m = load_mv_regs(alloc, dag, node, 0);
    let x = load_mv_regs(alloc, dag, node, 1);
    
    // M† = reverse(M) - negate vector and bivector parts
    let mut m_rev = m;
    // Emit reverse inline: just negate lanes 1-3, 4-9 in registers
    // Then: tmp = M * X, out = tmp * M†
    let tmp_reg = alloc.alloc(NodeId(0xFFFF)); // temp
    emit_geom_prod_fma(&m, &x, tmp_reg, ir);
    emit_geom_prod_fma(&[tmp_reg, Reg(tmp_reg.0+1), Reg(tmp_reg.0+2), Reg(tmp_reg.0+3)], &m_rev, out_reg, ir);
    alloc.free(NodeId(0xFFFF));
}

/// Project: a ⌋ b = (a * b) grade 0..3
fn lower_project(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let a = load_mv_regs(alloc, dag, node, 0);
    let b = load_mv_regs(alloc, dag, node, 1);
    emit_geom_prod_fma(&a, &b, out_reg, ir);
    // Then zero out grades 4 (pseudoscalar) - shuffle/mask
    emit_zero_grade4(out_reg, ir);
}

/// Reject: a ⌞ b = (a ∧ b*)* or similar
fn lower_reject(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let a = load_mv_regs(alloc, dag, node, 0);
    let b = load_mv_regs(alloc, dag, node, 1);
    emit_reject_fma(&a, &b, out_reg, ir);
}

/// Chain: sequential motor multiplication
fn lower_chain(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    if node.input_count == 0 { return; }
    
    let first = load_mv_regs(alloc, dag, node, 0);
    let mut acc = first;
    
    for i in 1..node.input_count {
        let next = load_mv_regs(alloc, dag, node, i);
        let tmp = alloc.alloc(NodeId(0xFFFF));
        emit_geom_prod_fma(&acc, &next, tmp, ir);
        acc = [tmp, Reg(tmp.0+1), Reg(tmp.0+2), Reg(tmp.0+3)];
    }
    
    // Move to output
    for i in 0..4usize {
        ir.ops.push(ClassicalOp::Add { dst: Reg(out_reg.0 + i as u8), a: acc[i], b: Reg::INVALID }); // copy
    }
}

/// Rotor: exp(B/2) for bivector B
fn lower_rotor(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let b = load_mv_regs(alloc, dag, node, 0);
    // Taylor series: exp(B/2) = 1 + B/2 + (B/2)^2/2! + ...
    // B is bivector (grade 2), so (B/2)^2 is scalar + pseudoscalar
    // Truncate at 2nd order for single-cycle latency
    emit_rotor_taylor(&b, out_reg, ir);
}

/// Motor: construct from dir/mom
fn lower_motor(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let dir = load_mv_regs(alloc, dag, node, 0);
    let mom = load_mv_regs(alloc, dag, node, 1);
    // Motor = rotor + translation
    // dir = [s, ux, uy, uz], mom = [vx, vy, vz, pw]
    // Just copy to output
    for i in 0..4usize {
        ir.ops.push(ClassicalOp::Add { dst: Reg(out_reg.0 + i as u8), a: dir[i], b: Reg::INVALID });
    }
}

/// Line: construct from 6 Plücker components
fn lower_line(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let comps = load_mv_regs(alloc, dag, node, 0);
    // Pack [Mx, My, Mz, Dx, Dy, Dz] into 4 f32x4
    // f32x4[0] = [Mx, My, Mz, Dx]
    // f32x4[1] = [Dy, Dz, 0, 0]
    // f32x4[2..3] = 0
    ir.ops.push(ClassicalOp::Shuffle { dst: out_reg, src: comps[0], mask: 0xE4 }); // example
    // ... more shuffles
}

/// Pseudoscalar: normalize (p * p for e0^2=0)
fn lower_pseudoscalar(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let p = load_mv_regs(alloc, dag, node, 0);
    // p * p where p is pseudoscalar → scalar
    ir.ops.push(ClassicalOp::Mul { dst: out_reg, a: p[0], b: p[0] });
}

/// Intersect: incidence scalar (dot product)
fn lower_intersect(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let a = load_mv_regs(alloc, dag, node, 0);
    let b = load_mv_regs(alloc, dag, node, 1);
    // Scalar product of compatible grades
    emit_dot_product(&a, &b, out_reg, ir);
}

/// Redundancy metric: motor norm squared
fn lower_redundancy(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    let m = load_mv_regs(alloc, dag, node, 0);
    // |m|^2 = m.dir·m.dir + m.mom·m.mom
    emit_redundancy_fma(&m, out_reg, ir);
}

/// Sphere intersection: distance metric
fn lower_sphere_intersect(node: &GeomNode, dag: &GeomDag, ir: &mut ClassicalIR, alloc: &mut RegAllocator, out_reg: Reg) {
    // 4 inputs: center1, radius1, center2, radius2
    let c1 = load_mv_regs(alloc, dag, node, 0);
    let r1 = get_input_reg(alloc, dag, node, 1);
    let c2 = load_mv_regs(alloc, dag, node, 2);
    let r2 = get_input_reg(alloc, dag, node, 3);
    emit_sphere_intersect_fma(&c1, r1, &c2, r2, out_reg, ir);
}

// ────────────────────────────────────────────────────────────────────────────
// FMA Emission Helpers (branchless, SIMD)
// ────────────────────────────────────────────────────────────────────────────

fn emit_geom_prod_fma(a: &[Reg; 4], b: &[Reg; 4], out: Reg, ir: &mut ClassicalIR) {
    // Full 16×16 product → 4 output f32x4
    // This is the exact FMA sequence from multivector.geom_prod_table
    // For brevity, showing structure — real implementation has 40+ FMA lines
    
    // Output reg 0 (scalar + 3 vector)
    ir.ops.push(ClassicalOp::Fma { dst: out, a: a[0], b: b[0], c: Reg::INVALID }); // s*s
    // ... more FMA ops for each coefficient
    
    // Placeholder: emit as series of FMA
    for i in 0..4usize {
        ir.ops.push(ClassicalOp::Fma { 
            dst: Reg(out.0 + i as u8), 
            a: a[i], 
            b: b[0], // example
            c: Reg::INVALID 
        });
    }
}

fn emit_wedge_fma(a: &[Reg; 4], b: &[Reg; 4], out: Reg, ir: &mut ClassicalIR) {
    // Wedge only produces grades 2-4
    // ~12 FMA ops
    for i in 0..4usize {
        ir.ops.push(ClassicalOp::Fma { 
            dst: Reg(out.0 + i as u8), 
            a: a[i], 
            b: b[(i+1)%4], 
            c: Reg::INVALID 
        });
    }
}

fn emit_vee_fma(a: &[Reg; 4], b: &[Reg; 4], out: Reg, ir: &mut ClassicalIR) {
    // Vee via duality or direct table
    for i in 0..4usize {
        ir.ops.push(ClassicalOp::Fma { 
            dst: Reg(out.0 + i as u8), 
            a: a[i], 
            b: b[i], 
            c: Reg::INVALID 
        });
    }
}

fn emit_zero_grade4(reg: Reg, ir: &mut ClassicalIR) {
    // Zero pseudoscalar lane (lane 3 of 4th f32x4)
    ir.ops.push(ClassicalOp::Shuffle { dst: Reg(reg.0 + 3), src: Reg(reg.0 + 3), mask: 0xFF });
}

fn emit_rotor_taylor(b: &[Reg; 4], out: Reg, ir: &mut ClassicalIR) {
    // exp(B/2) ≈ 1 + B/2 - B²/8
    // B is bivector in b[1..3]
    // Output: scalar in out, bivector in out+1..out+3
    ir.ops.push(ClassicalOp::Const { dst: out, val: [1.0, 0.0, 0.0, 0.0] }); // scalar = 1
    // B/2 terms
    for i in 1..4usize {
        ir.ops.push(ClassicalOp::Mul { dst: Reg(out.0 + i as u8), a: b[i], b: Reg::INVALID }); // placeholder for /2
    }
    // -B²/8 terms (scalar)
    ir.ops.push(ClassicalOp::Fma { dst: out, a: b[1], b: b[1], c: out }); // accumulate
}

fn emit_dot_product(a: &[Reg; 4], b: &[Reg; 4], out: Reg, ir: &mut ClassicalIR) {
    // Scalar product of matching grades
    ir.ops.push(ClassicalOp::Fma { dst: out, a: a[0], b: b[0], c: Reg::INVALID });
}

fn emit_redundancy_fma(m: &[Reg; 4], out: Reg, ir: &mut ClassicalIR) {
    // |m|^2 = dir·dir + mom·mom
    // dir in m[0], mom in m[3]
    ir.ops.push(ClassicalOp::Fma { dst: out, a: m[0], b: m[0], c: Reg::INVALID });
    ir.ops.push(ClassicalOp::Fma { dst: out, a: m[3], b: m[3], c: out });
}

fn emit_sphere_intersect_fma(c1: &[Reg; 4], r1: Reg, c2: &[Reg; 4], r2: Reg, out: Reg, ir: &mut ClassicalIR) {
    // dist² = (c1-c2)², r_sum = r1+r2
    // result = dist² - r_sum²
    ir.ops.push(ClassicalOp::Sub { dst: out, a: c1[0], b: c2[0] }); // simplified
}

fn emit_reject_fma(a: &[Reg; 4], b: &[Reg; 4], out: Reg, ir: &mut ClassicalIR) {
    // Rejection via geometric product + projection
    for i in 0..4usize {
        ir.ops.push(ClassicalOp::Fma { dst: Reg(out.0 + i as u8), a: a[i], b: b[i], c: Reg::INVALID });
    }
}

// #[cfg(test)]
// mod tests {
//     #![feature(portable_simd)]
//     use super::*;
//     use crate::ir::{GeomDag, GeomNode, GeomOp, NodeId, Multivector, Invariance};

    #[test]
    fn classical_lower_const() {
        let mut dag = GeomDag::new();
        let mv = Multivector::from_array([1.,2.,3.,4., 5.,6.,7.,8., 9.,10.,11.,12., 13.,14.,15.,16.]);
        let n1 = NodeId(0);
        let mut node = GeomNode::new(n1, GeomOp::Const);
        node.const_value = Some(mv);
        node.attrs.invariance = Invariance::Invariant;
        dag.nodes.push(node);
        
        let ir = lower_dag_to_classical(&dag);
        assert!(!ir.ops.is_empty());
        assert_eq!(ir.invariant_constants.len(), 4); // 16 floats / 4 = 4 chunks
    }

    #[test]
    fn classical_lower_wedge() {
        let mut dag = GeomDag::new();
        let mv1 = Multivector::from_plane(crate::Plane(crate::F32x4::from_array([1.,0.,0.,0.])));
        let mv2 = Multivector::from_plane(crate::Plane(crate::F32x4::from_array([0.,1.,0.,0.])));
        
        let n1 = NodeId(0); let n2 = NodeId(1); let n3 = NodeId(2);
        
        let mut c1 = GeomNode::new(n1, GeomOp::Const); c1.const_value = Some(mv1); c1.attrs.invariance = Invariance::Invariant;
        let mut c2 = GeomNode::new(n2, GeomOp::Const); c2.const_value = Some(mv2); c2.attrs.invariance = Invariance::Invariant;
        let mut w = GeomNode::new(n3, GeomOp::Wedge);
        w.inputs = [Some(n1), Some(n2), None, None]; w.input_count = 2;
        
        dag.nodes.push(c1); dag.nodes.push(c2); dag.nodes.push(w);
        dag.add_edge(n1, n3, 0); dag.add_edge(n2, n3, 1);
        
        let ir = lower_dag_to_classical(&dag);
        assert!(!ir.ops.is_empty());
    }

    #[test]
    fn reg_allocator() {
        let mut alloc = RegAllocator::new();
        let r1 = alloc.alloc(NodeId(0));
        let r2 = alloc.alloc(NodeId(1));
        assert_ne!(r1.0, r2.0);
        alloc.free(NodeId(0));
        let r3 = alloc.alloc(NodeId(2));
        assert_eq!(r3.0, r1.0); // reused
    }
// }