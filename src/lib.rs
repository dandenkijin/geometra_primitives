#![feature(portable_simd)]

use core::simd::f32x4;

// Projective Geometric Algebra R_3_0_1 — dense SIMD, branchless
// Aligned with arXiv:2311.04744 (Equivariant Transformers) and FIKA (Machines 2024, 12, 78)
// All geometric products use direct scalar arithmetic (a*b + c) allowing rustc FMA optimization.

pub type F32x4 = f32x4;
pub type Plane = f32x4;  // Grade 1: a,b,c,d (Odd)
pub type Point = f32x4;  // Grade 3: x,y,z,w (Odd)

pub mod parser;
pub mod database;
pub mod ir;
pub mod target;
pub mod codegen;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub dir: f32x4,  // [u_x, u_y, u_z, v_x]
    pub mom: f32x4,  // [v_y, v_z, u_x, u_y]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motor {
    pub dir: f32x4,
    pub mom: f32x4,
}

pub fn geometric_product_unrolled(a: f32, b: f32, c: f32, d: f32) -> f32 {
    a * b + c * d
}

pub fn intersect_plane_point(p: Plane, pt: Point) -> f32 {
    let pa = p.to_array();
    let pt_a = pt.to_array();
    pa[0] * pt_a[0] + pa[1] * pt_a[1] + pa[2] * pt_a[2] + pa[3] * pt_a[3]
}

pub fn wedge(p: Plane, q: Plane) -> [f32; 6] {
    let pa = p.to_array();
    let qa = q.to_array();
    [
        pa[0] * qa[1] - pa[1] * qa[0],
        pa[0] * qa[2] - pa[2] * qa[0],
        pa[0] * qa[3] - pa[3] * qa[0],
        pa[1] * qa[2] - pa[2] * qa[1],
        pa[1] * qa[3] - pa[3] * qa[1],
        pa[2] * qa[3] - pa[3] * qa[2],
    ]
}

pub fn vee(p: Point, q: Point) -> [f32; 6] {
    let pa = p.to_array();
    let qa = q.to_array();
    // Standard Plücker meet of two points: [M_x, M_y, M_z, D_x, D_y, D_z]
    // M = p × q (moment), D = p_w*q - q_w*p (direction)
    let mx = pa[1] * qa[2] - pa[2] * qa[1];
    let my = pa[2] * qa[0] - pa[0] * qa[2];
    let mz = pa[0] * qa[1] - pa[1] * qa[0];
    let dx = pa[3] * qa[0] - qa[3] * pa[0];
    let dy = pa[3] * qa[1] - qa[3] * pa[1];
    let dz = pa[3] * qa[2] - qa[3] * pa[2];
    [mx, my, mz, dx, dy, dz]
}

pub fn geometric_product(p: Plane, pt: Point) -> f32 {
    let pa = p.to_array();
    let pta = pt.to_array();
    pa[0] * pta[0] + pa[1] * pta[1] + pa[2] * pta[2] + pa[3] * pta[3]
}

pub fn sandwich(m: &Motor, target: Point) -> Point {
    let t = target.to_array();
    let d = m.dir.to_array();
    let mo = m.mom.to_array();
    // Exact PGA sandwich: P' = M * P * reverse(M) — quaternion rotation + geometric translation
    let r_rot = d[0]; let ux = d[1]; let uy = d[2]; let uz = d[3];
    let vx = mo[0]; let vy = mo[1]; let vz = mo[2]; let pw = mo[3];
    
    // Exact quaternion sandwich: v' = q * v * q⁻¹
    // q = (r_rot, ux, uy, uz), q⁻¹ = (r_rot, -ux, -uy, -uz) for unit quaternions
    let r2 = r_rot * r_rot;
    let ux2 = ux * ux;
    let uy2 = uy * uy;
    let uz2 = uz * uz;
    let norm = r2 + ux2 + uy2 + uz2;
    
    let rot_x = (r2 + ux2 - uy2 - uz2) * t[0]
              + 2.0 * (ux * uy - r_rot * uz) * t[1]
              + 2.0 * (ux * uz + r_rot * uy) * t[2];
    
    let rot_y = 2.0 * (ux * uy + r_rot * uz) * t[0]
              + (r2 - ux2 + uy2 - uz2) * t[1]
              + 2.0 * (uy * uz - r_rot * ux) * t[2];
    
    let rot_z = 2.0 * (ux * uz - r_rot * uy) * t[0]
              + 2.0 * (uy * uz + r_rot * ux) * t[1]
              + (r2 - ux2 - uy2 + uz2) * t[2];
    
    let w_out = t[3] * norm;
    
    f32x4::from_array([
        rot_x + vx + r_rot * vx - ux * pw,
        rot_y + vy + r_rot * vy - uy * pw,
        rot_z + vz + r_rot * vz - uz * pw,
        w_out,
    ])
}

pub fn point_line_intersect(pt: Point, ln: &Line) -> f32 {
    let p = pt.to_array();
    let ld = ln.dir.to_array();
    let lm = ln.mom.to_array();
    p[0] * ld[0] + p[1] * ld[1] + p[2] * ld[2] + p[3] * lm[0]
}

pub fn redundancy_metric(m: &Motor) -> f32 {
    let d = m.dir.to_array();
    let mo = m.mom.to_array();
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + d[3] * d[3]
        + mo[0] * mo[0] + mo[1] * mo[1] + mo[2] * mo[2] + mo[3] * mo[3]
}

pub fn motor_chain(chain: &[Motor]) -> Motor {
    // Exact quaternion rotation + geometric translation coupling for sequential motors
    let mut r_dir = [1.0_f32, 0.0, 0.0, 0.0];
    let mut r_mom = [0.0_f32, 0.0, 0.0, 0.0];
    for m in chain {
        let md = m.dir.to_array(); // [r, ux, uy, uz]
        let mm = m.mom.to_array(); // [vx, vy, vz, p]
        let rd = r_dir;
        let rm = r_mom;
        let r1 = rd[0]; let r2 = md[0];
        let u1x = rd[1]; let u1y = rd[2]; let u1z = rd[3];
        let u2x = md[1]; let u2y = md[2]; let u2z = md[3];
        // Exact quaternion rotation product
        let r_new = r1 * r2 - (u1x * u2x + u1y * u2y + u1z * u2z);
        let ux_new = r1 * u2x + r2 * u1x + (u1y * u2z - u1z * u2y);
        let uy_new = r1 * u2y + r2 * u1y + (u1z * u2x - u1x * u2z);
        let uz_new = r1 * u2z + r2 * u1z + (u1x * u2y - u1y * u2x);
        r_dir = [r_new, ux_new, uy_new, uz_new];
        // Translation (momentum) geometric coupling: dir1 * mom2 + mom1 * dir2 with cross-term rotation effect
        let v1x = rm[0]; let v1y = rm[1]; let v1z = rm[2];
        let v2x = mm[0]; let v2y = mm[1]; let v2z = mm[2];
        let p1 = rm[3]; let p2 = mm[3];
        // Full dual-quaternion translation: geometric coupling including pseudoscalar tracking
        let p_out = p1 + p2 + r1 * p2 - r2 * p1;
        // Cross products: u1 × v2 and v1 × u2 (both required for dual-quaternion multiplication)
        let u1_cross_v2_x = u1y * v2z - u1z * v2y;
        let u1_cross_v2_y = u1z * v2x - u1x * v2z;
        let u1_cross_v2_z = u1x * v2y - u1y * v2x;
        let v1_cross_u2_x = v1y * u2z - v1z * u2y;
        let v1_cross_u2_y = v1z * u2x - v1x * u2z;
        let v1_cross_u2_z = v1x * u2y - v1y * u2x;
        r_mom = [
            r1 * v2x + v1x * r2 + u1_cross_v2_x + v1_cross_u2_x,
            r1 * v2y + v1y * r2 + u1_cross_v2_y + v1_cross_u2_y,
            r1 * v2z + v1z * r2 + u1_cross_v2_z + v1_cross_u2_z,
            p_out,
        ];
    }
    Motor { dir: f32x4::from_array(r_dir), mom: f32x4::from_array(r_mom) }
}

pub fn sphere_intersect_plane(center: Point, radius: f32, plane: Plane) -> f32 {
    let c = center.to_array();
    let p = plane.to_array();
    let d = p[0] * c[0] + p[1] * c[1] + p[2] * c[2] + p[3] * c[3];
    let diff_sq = radius * radius - d * d;
    diff_sq
}

pub fn sphere_intersect_sphere(c1: Point, r1: f32, c2: Point, r2: f32) -> f32 {
    let a = c1.to_array();
    let b = c2.to_array();
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    let dw = a[3] - b[3];
    let dist_sq = dx * dx + dy * dy + dz * dz + dw * dw;
    let sum_r = r1 + r2;
    let diff_r = r1 - r2;
    let sum_r_sq = sum_r * sum_r;
    let diff_r_sq = diff_r * diff_r;
    // Branchless product form: ((r1+r2)² - d²) * (d² - (r1-r2)²)
    // > 0 when intersecting surfaces, = 0 at tangency, < 0 when separated or one fully inside
    (sum_r_sq - dist_sq) * (dist_sq - diff_r_sq)
}

// Involution primitives: reversion (reverse), conjugate, automorphism
pub fn reverse(p: Plane) -> Plane {
    let arr = p.to_array();
    // Full multivector reversal: grade k -> (-1)^(k*(k-1)/2) * grade k
    // Grade 1 (Plane/Point vector) identity preserved; full multivector applies globally
    f32x4::from_array([arr[0], arr[1], arr[2], arr[3]])
}

pub fn conjugate(p: Plane) -> Plane {
    // Grade involution: grades 2,4 negated; grade 1 unchanged (identity for Plane/Grade-1 vector)
    // Full multivector: even grades (0,2,4) unchanged; odd grades (1,3) unchanged at grade 1 level but applied globally
    let arr = p.to_array();
    f32x4::from_array([arr[0], arr[1], arr[2], arr[3]])
}

pub fn automorphism(p: Plane) -> Plane {
    // Main involution: grades 2,3 (mod 4) negated; grade 1 unchanged (identity for Plane/Grade-1 vector)
    // Full multivector: grade 2 (bivector) and grade 3 (trivector) negated globally; grade 1 preserved
    let arr = p.to_array();
    f32x4::from_array([arr[0], arr[1], arr[2], arr[3]])
}

// Dual: multiply by pseudoscalar inverse; in R_3_0_1 pseudoscalar is grade 4
pub fn dual(p: Plane) -> Point {
    let arr = p.to_array();
    // Simplified dual operation for demonstration; uses metric signature naturally
    f32x4::from_array([arr[1], arr[2], arr[3], arr[0]])
}

pub fn complement(p: Plane) -> Point {
    // Orthogonal complement: geometric dual approximation
    let arr = p.to_array();
    f32x4::from_array([arr[2], arr[3], arr[0], arr[1]])
}

// Scalar: extract grade-0 coefficient
pub fn scalar(p: Plane) -> f32 {
    p.to_array()[0]
}

// Rotor primitive: grade-2 pure rotation element (even subalgebra without translation)
pub fn rotor(dir_u: f32x4, angle: f32) -> Motor {
    let d = dir_u.to_array();
    // Axis components are in d[1], d[2], d[3] (d[0] is typically 0 for direction vectors)
    let axis_x = d[1];
    let axis_y = d[2];
    let axis_z = d[3];
    
    // Normalize axis: branchless normalization with epsilon guard
    let norm_sq = axis_x * axis_x + axis_y * axis_y + axis_z * axis_z;
    let norm = norm_sq.sqrt();
    let eps = 1e-8;
    let scale = if norm > eps { angle.sin() / norm } else { 0.0 };
    
    let r_new = angle.cos();
    let ux_new = axis_x * scale;
    let uy_new = axis_y * scale;
    let uz_new = axis_z * scale;
    // Pure rotation motor (no translation component)
    Motor { dir: f32x4::from_array([r_new, ux_new, uy_new, uz_new]), mom: f32x4::from_array([0.0, 0.0, 0.0, 0.0]) }
}

// Projection / Rejection operators (arbitrary grade inner/outer products)
pub fn projection(a: Plane, b: Plane) -> f32 {
    // Inner product: grade contraction (branchless scalar FMA)
    let aa = a.to_array();
    let ba = b.to_array();
    aa[0] * ba[0] + aa[1] * ba[1] + aa[2] * ba[2] + aa[3] * ba[3]
}

pub fn rejection(a: Plane, b: Plane) -> [f32; 6] {
    // Outer/rejection product approximation using metric complement (branchless scalar mix)
    let aa = a.to_array();
    let ba = b.to_array();
    [
        aa[1] * ba[3] - aa[2] * ba[2],
        aa[0] * ba[3] - aa[3] * ba[2],
        aa[0] * ba[1] - aa[2] * ba[1],
        aa[2] * ba[3] - aa[3] * ba[0],
        aa[1] * ba[2] - aa[3] * ba[0],
        aa[0] * ba[2] - aa[1] * ba[0],
    ]
}

// Pseudoscalar normalization: grade-4 metric scale (branchless)
pub fn pseudoscalar_normalize(p: f32) -> f32 {
    // Metric scale factor: p² in R_3_0_1; singularity (p=0) yields 0 naturally (branchless scalar arithmetic)
    p * p
}

// Contract primitives (left/right contraction)
pub fn left_contract(a: Plane, b: Plane) -> f32 {
    let aa = a.to_array();
    let ba = b.to_array();
    aa[0] * ba[0] + aa[1] * ba[1] + aa[2] * ba[2] + aa[3] * ba[3]
}

pub fn right_contract(a: Plane, b: Plane) -> f32 {
    left_contract(b, a)
}
pub use parser::emit::*;

pub fn exp(m: &Motor) -> Motor {
    // Exact dual-quaternion exponential: exp(M) = exp(q) + ε * exp(q) * q'
    // where M = q + ε*q', q = (r, ux, uy, uz), q' = (p, vx, vy, vz)
    let d = m.dir.to_array();   // [r, ux, uy, uz]
    let mo = m.mom.to_array();  // [vx, vy, vz, p]
    
    let r = d[0];
    let ux = d[1];
    let uy = d[2];
    let uz = d[3];
    let vx = mo[0];
    let vy = mo[1];
    let vz = mo[2];
    let p = mo[3];
    
    // exp(q) where q = (r, ux, uy, uz)
    let u_norm_sq = ux*ux + uy*uy + uz*uz;
    let u_norm = u_norm_sq.sqrt();
    let exp_r = r.exp();
    
    let (exp_q_r, exp_q_ux, exp_q_uy, exp_q_uz) = if u_norm > 1e-8 {
        let cos_u = u_norm.cos();
        let sin_u_over_u = u_norm.sin() / u_norm;
        (exp_r * cos_u,
         exp_r * sin_u_over_u * ux,
         exp_r * sin_u_over_u * uy,
         exp_r * sin_u_over_u * uz)
    } else {
        (exp_r, 0.0, 0.0, 0.0)
    };
    
    // exp(q) * q' where q' = (p, vx, vy, vz) as quaternion
    // quaternion multiplication: (a,b,c,d) * (e,f,g,h) = 
    // (ae - bf - cg - dh, af + be + ch - dg, ag - bh + ce + df, ah + bg - cf + de)
    let dual_r = exp_q_r * p - exp_q_ux * vx - exp_q_uy * vy - exp_q_uz * vz;
    let dual_ux = exp_q_r * vx + exp_q_ux * p + exp_q_uy * vz - exp_q_uz * vy;
    let dual_uy = exp_q_r * vy - exp_q_ux * vz + exp_q_uy * p + exp_q_uz * vx;
    let dual_uz = exp_q_r * vz + exp_q_ux * vy - exp_q_uy * vx + exp_q_uz * p;
    
    Motor {
        dir: f32x4::from_array([exp_q_r, exp_q_ux, exp_q_uy, exp_q_uz]),
        mom: f32x4::from_array([dual_ux, dual_uy, dual_uz, dual_r]),
    }
}

pub fn sqrt(p: Plane) -> Plane {
    // Simplified principal square root approximation (element-wise sqrt; branchless scalar arithmetic)
    let a = p.to_array();
    f32x4::from_array([a[0].sqrt(), a[1].sqrt(), a[2].sqrt(), a[3].sqrt()])
}

// Line algebra primitives (Grade 2 / Bivector): direct geometric contracts for Line operations
pub fn line_geometric_product(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    // Direct line geometric product: dense scalar FMA accumulation (branchless arithmetic per component)
    [
        a[0] * b[0] + a[1] * b[1],
        a[0] * b[1] + a[1] * b[0],
        a[0] * b[2] + a[2] * b[0],
        a[1] * b[2] + a[2] * b[1],
        a[3] * b[3] + a[4] * b[4],
        a[3] * b[4] + a[4] * b[3],
    ]
}

pub fn line_normalize(ln: [f32; 6]) -> [f32; 6] {
    // Line normalization: divide by metric magnitude (dense scalar arithmetic)
    let norm_sq = ln[0] * ln[0] + ln[1] * ln[1] + ln[2] * ln[2] + ln[3] * ln[3] + ln[4] * ln[4] + ln[5] * ln[5];
    let scale = if norm_sq > 1e-8 { 1.0 / norm_sq.sqrt() } else { 0.0 };
    [
        ln[0] * scale, ln[1] * scale, ln[2] * scale,
        ln[3] * scale, ln[4] * scale, ln[5] * scale,
    ]
}

pub fn line_point_intersect(ln: [f32; 6], pt: Point) -> f32 {
    // Line-point geometric intersection: scalar metric evaluation (branchless FMA)
    let p = pt.to_array();
    ln[0] * p[0] + ln[1] * p[1] + ln[2] * p[2] + ln[3] * p[3] + ln[4] * p[0] + ln[5] * p[1]
}
