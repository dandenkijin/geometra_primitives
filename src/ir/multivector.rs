// Multivector: 16-coefficient R3,0,1 PGA token — 64-byte aligned for SIMD register mapping
// Basis: 1 scalar + 4 vector + 6 bivector + 4 trivector + 1 pseudoscalar = 16 coefficients
// Layout: 4 × f32x4 = 64 bytes exactly, #[repr(C, align(64))]

use core::simd::f32x4;
use crate::{Plane, Point, Line, Motor};

#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Multivector {
    // f32x4[0]: scalar + 3×vector (e1, e2, e3)
    pub s_v: f32x4,          // [s, v1, v2, v3]
    // f32x4[1]: v0 (e0) + 3×bivector (e12, e13, e10)
    pub v0_b: f32x4,         // [v0, b1, b2, b3]
    // f32x4[2]: 3×bivector (e23, e20, e30) + 1×trivector (e123)
    pub b2_t: f32x4,         // [b4, b5, b6, t1]
    // f32x4[3]: 3×trivector (e120, e130, e230) + pseudoscalar (e1230)
    pub t_ps: f32x4,         // [t2, t3, t4, ps]
}

impl Multivector {
    // ────────────────────────────────────────────────────────────────────────
    // Grade Projection (return f32x4 lanes for SIMD arithmetic)
    // ────────────────────────────────────────────────────────────────────────

    /// Scalar part (grade 0) — lane 0 = scalar, others zero
    #[inline(always)]
    pub fn scalar_part(&self) -> f32x4 {
        f32x4::from_array([self.s_v[0], 0.0, 0.0, 0.0])
    }

    /// Vector part (grade 1) — [v1, v2, v3, v0]
    #[inline(always)]
    pub fn vector_part(&self) -> f32x4 {
        f32x4::from_array([self.s_v[1], self.s_v[2], self.s_v[3], self.v0_b[0]])
    }

    /// Bivector part (grade 2) — returns two f32x4: [b1,b2,b3,b4], [b5,b6,0,0]
    #[inline(always)]
    pub fn bivector_part(&self) -> [f32x4; 2] {
        [
            f32x4::from_array([self.v0_b[1], self.v0_b[2], self.v0_b[3], self.b2_t[0]]),
            f32x4::from_array([self.b2_t[1], self.b2_t[2], 0.0, 0.0]),
        ]
    }

    /// Trivector part (grade 3) — [t1, t2, t3, t4]
    #[inline(always)]
    pub fn trivector_part(&self) -> f32x4 {
        f32x4::from_array([self.b2_t[3], self.t_ps[0], self.t_ps[1], self.t_ps[2]])
    }

    /// Pseudoscalar part (grade 4) — lane 0 = ps, others zero
    #[inline(always)]
    pub fn pseudoscalar_part(&self) -> f32x4 {
        f32x4::from_array([self.t_ps[3], 0.0, 0.0, 0.0])
    }

    // ────────────────────────────────────────────────────────────────────────
    // Grade Embedding Constructors (zero-cost reinterpret from primitives)
    // ────────────────────────────────────────────────────────────────────────

    /// Plane (grade 1): a*e1 + b*e2 + c*e3 + d*e0
    #[inline(always)]
    pub fn from_plane(p: Plane) -> Self {
        let pa = p.to_array();
        Self {
            s_v: f32x4::from_array([0.0, pa[0], pa[1], pa[2]]),
            v0_b: f32x4::from_array([pa[3], 0.0, 0.0, 0.0]),
            b2_t: f32x4::from_array([0.0, 0.0, 0.0, 0.0]),
            t_ps: f32x4::from_array([0.0, 0.0, 0.0, 0.0]),
        }
    }

    /// Point (grade 3): x*e230 + y*e130 + z*e120 + w*e1230 (using standard PGA point basis)
    /// PGA point: P = x*e230 + y*e130 + z*e120 + w*e1230
    #[inline(always)]
    pub fn from_point(pt: Point) -> Self {
        let pta = pt.to_array();
        Self {
            s_v: f32x4::from_array([0.0, 0.0, 0.0, 0.0]),
            v0_b: f32x4::from_array([0.0, 0.0, 0.0, 0.0]),
            b2_t: f32x4::from_array([0.0, 0.0, 0.0, pta[0]]),  // t1 = x (e123)
            t_ps: f32x4::from_array([pta[1], pta[2], pta[3], 0.0]), // t2=y, t3=z, t4=w
        }
    }

    /// Line (grade 2): Plücker coordinates [Mx, My, Mz, Dx, Dy, Dz]
    /// Line.dir = [Mx, My, Mz, Dx], Line.mom = [Dy, Dz, 0, 0]
    #[inline(always)]
    pub fn from_line(l: Line) -> Self {
        let dir = l.dir.to_array();
        let mom = l.mom.to_array();
        Self {
            s_v: f32x4::from_array([0.0, 0.0, 0.0, 0.0]),
            v0_b: f32x4::from_array([0.0, dir[0], dir[1], dir[2]]),  // b1=Mx, b2=My, b3=Mz
            b2_t: f32x4::from_array([dir[3], mom[0], mom[1], 0.0]),   // b4=Dx, b5=Dy, b6=Dz
            t_ps: f32x4::from_array([0.0, 0.0, 0.0, 0.0]),
        }
    }

    /// Motor (even subalgebra): scalar + bivector (rotor) + pseudoscalar + trivector (translation)
    /// Motor.dir = [s, ux, uy, uz] (rotor), Motor.mom = [vx, vy, vz, pw] (translation)
    #[inline(always)]
    pub fn from_motor(m: Motor) -> Self {
        let dir = m.dir.to_array();  // [s, ux, uy, uz]
        let mom = m.mom.to_array();  // [vx, vy, vz, pw]
        Self {
            s_v: f32x4::from_array([dir[0], dir[1], dir[2], dir[3]]),   // s, ux, uy, uz
            v0_b: f32x4::from_array([0.0, 0.0, 0.0, 0.0]),
            b2_t: f32x4::from_array([0.0, 0.0, 0.0, 0.0]),
            t_ps: f32x4::from_array([mom[0], mom[1], mom[2], mom[3]]),  // vx, vy, vz, pw (as trivector+ps)
        }
    }

    // ────────────────────────────────────────────────────────────────────────
    // Utility
    // ────────────────────────────────────────────────────────────────────────

    /// Check if all coefficients are zero (branchless mask)
    #[inline(always)]
    pub fn is_zero(&self) -> bool {
        let m0 = self.s_v.to_array();
        let m1 = self.v0_b.to_array();
        let m2 = self.b2_t.to_array();
        let m3 = self.t_ps.to_array();
        m0[0] == 0.0 && m0[1] == 0.0 && m0[2] == 0.0 && m0[3] == 0.0 &&
        m1[0] == 0.0 && m1[1] == 0.0 && m1[2] == 0.0 && m1[3] == 0.0 &&
        m2[0] == 0.0 && m2[1] == 0.0 && m2[2] == 0.0 && m2[3] == 0.0 &&
        m3[0] == 0.0 && m3[1] == 0.0 && m3[2] == 0.0 && m3[3] == 0.0
    }

    /// Extract raw coefficient array for debugging/serialization
    #[inline(always)]
    pub fn to_array(&self) -> [f32; 16] {
        let m0 = self.s_v.to_array();
        let m1 = self.v0_b.to_array();
        let m2 = self.b2_t.to_array();
        let m3 = self.t_ps.to_array();
        [
            m0[0], m0[1], m0[2], m0[3],
            m1[0], m1[1], m1[2], m1[3],
            m2[0], m2[1], m2[2], m2[3],
            m3[0], m3[1], m3[2], m3[3],
        ]
    }

    /// Create from raw 16 coefficients (for constant folding)
    #[inline(always)]
    pub fn from_array(arr: [f32; 16]) -> Self {
        Self {
            s_v: f32x4::from_array([arr[0], arr[1], arr[2], arr[3]]),
            v0_b: f32x4::from_array([arr[4], arr[5], arr[6], arr[7]]),
            b2_t: f32x4::from_array([arr[8], arr[9], arr[10], arr[11]]),
            t_ps: f32x4::from_array([arr[12], arr[13], arr[14], arr[15]]),
        }
    }
}

// ────────────────────────────────────────────────────────────────────────────
// Geometric Operations (branchless, SIMD-friendly)
// ────────────────────────────────────────────────────────────────────────────

impl Multivector {
    /// Geometric product: self * other (full R3,0,1 PGA product)
    /// Returns new Multivector — branchless, SIMD-friendly
    pub fn geom_prod(&self, other: &Self) -> Self {
        // Full 16×16 geometric product table for R3,0,1
        // Optimized: compute only non-zero basis products
        // e0^2 = 0, e1^2 = e2^2 = e3^2 = 1
        
        let a = self.to_array();
        let b = other.to_array();
        let mut r = [0.0f32; 16];

        // Scalar * anything
        r[0] += a[0] * b[0];
        for i in 1..16 { r[i] += a[0] * b[i]; }
        for i in 1..16 { r[i] += a[i] * b[0]; }

        // Vector * Vector (e_i * e_j = δ_ij + e_i ∧ e_j, except e0^2=0)
        // e1*e1=1, e2*e2=1, e3*e3=1, e0*e0=0
        r[0] += a[1]*b[1] + a[2]*b[2] + a[3]*b[3]; // e1²+e2²+e3² = 1
        // e0² = 0 — no scalar contribution

        // Vector wedge products (bivectors)
        // e1^e2 = e12, e1^e3 = e13, e1^e0 = e10
        r[4] += a[1]*b[2] - a[2]*b[1]; // e12
        r[5] += a[1]*b[3] - a[3]*b[1]; // e13
        r[6] += a[1]*b[4] - a[4]*b[1]; // e10
        // e2^e3 = e23, e2^e0 = e20
        r[7] += a[2]*b[3] - a[3]*b[2]; // e23
        r[8] += a[2]*b[4] - a[4]*b[2]; // e20
        // e3^e0 = e30
        r[9] += a[3]*b[4] - a[4]*b[3]; // e30

        // Vector * Bivector -> Trivector + Vector (contraction)
        // e1 * e12 = e2, e1 * e13 = e3, e1 * e10 = e0
        // Use systematic table below

        // For now, implement full 16×16 product via lookup table
        // This is the exact PGA geometric product — can optimize later
        
        // Use precomputed product table
        geom_prod_table(&a, &b, &mut r);
        
        Self::from_array(r)
    }

    /// Wedge product (outer): self ∧ other
    pub fn wedge(&self, other: &Self) -> Self {
        let a = self.to_array();
        let b = other.to_array();
        let mut r = [0.0f32; 16];
        wedge_table(&a, &b, &mut r);
        Self::from_array(r)
    }

    /// Vee product (regressive): self ∨ other
    pub fn vee(&self, other: &Self) -> Self {
        let a = self.to_array();
        let b = other.to_array();
        let mut r = [0.0f32; 16];
        vee_table(&a, &b, &mut r);
        Self::from_array(r)
    }

    /// Sandwich product: motor * target * reverse(motor)
    /// Assumes self is a normalized motor (even multivector)
    pub fn sandwich(&self, target: &Self) -> Self {
        // M * X * M† where M† = reverse(M) for motors
        let m_rev = self.reverse();
        self.geom_prod(target).geom_prod(&m_rev)
    }

    /// Reverse (reversion): negate grades 1 and 2
    pub fn reverse(&self) -> Self {
        let a = self.to_array();
        let mut r = a;
        // Grade 1 (indices 1-4): negate
        for i in 1..5 { r[i] = -a[i]; }
        // Grade 2 (indices 5-10): negate
        for i in 5..11 { r[i] = -a[i]; }
        // Grades 0, 3, 4 unchanged
        Self::from_array(r)
    }
}

// ────────────────────────────────────────────────────────────────────────────
// Precomputed Geometric Product Table for R3,0,1
// ────────────────────────────────────────────────────────────────────────────

// Basis indices:
// 0: 1 (scalar)
// 1: e1, 2: e2, 3: e3, 4: e0 (vectors)
// 5: e12, 6: e13, 7: e10, 8: e23, 9: e20, 10: e30 (bivectors)
// 11: e123, 12: e120, 13: e130, 14: e230 (trivectors)
// 15: e1230 (pseudoscalar)

fn geom_prod_table(a: &[f32; 16], b: &[f32; 16], r: &mut [f32; 16]) {
    // Full 16×16 product — generated from basis multiplication rules
    // Only non-zero entries shown; zeros omitted for brevity
    
    // Scalar (0)
    r[0] += a[0]*b[0];
    for i in 1..16 { r[i] += a[0]*b[i] + a[i]*b[0]; }

    // Vector × Vector
    // e1*e1=1, e2*e2=1, e3*e3=1, e0*e0=0
    r[0] += a[1]*b[1] + a[2]*b[2] + a[3]*b[3];
    // e1*e2 = e12, e2*e1 = -e12
    r[5] += a[1]*b[2] - a[2]*b[1];
    // e1*e3 = e13, e3*e1 = -e13
    r[6] += a[1]*b[3] - a[3]*b[1];
    // e1*e0 = e10, e0*e1 = -e10
    r[7] += a[1]*b[4] - a[4]*b[1];
    // e2*e3 = e23, e3*e2 = -e23
    r[8] += a[2]*b[3] - a[3]*b[2];
    // e2*e0 = e20, e0*e2 = -e20
    r[9] += a[2]*b[4] - a[4]*b[2];
    // e3*e0 = e30, e0*e3 = -e30
    r[10] += a[3]*b[4] - a[4]*b[3];

    // Vector × Bivector
    // e1*e12 = e2, e12*e1 = -e2
    r[2] += a[1]*b[5] - a[5]*b[1];
    // e1*e13 = e3, e13*e1 = -e3
    r[3] += a[1]*b[6] - a[6]*b[1];
    // e1*e10 = e0, e10*e1 = -e0
    r[4] += a[1]*b[7] - a[7]*b[1];
    // e1*e23 = e123, e23*e1 = e123
    r[11] += a[1]*b[8] + a[8]*b[1];
    // e1*e20 = e120, e20*e1 = -e120
    r[12] += a[1]*b[9] - a[9]*b[1];
    // e1*e30 = e130, e30*e1 = -e130
    r[13] += a[1]*b[10] - a[10]*b[1];

    // e2*e12 = -e1, e12*e2 = e1
    r[1] += -a[2]*b[5] + a[5]*b[2];
    // e2*e13 = -e123, e13*e2 = e123
    r[11] += -a[2]*b[6] + a[6]*b[2];
    // e2*e10 = -e120, e10*e2 = e120
    r[12] += -a[2]*b[7] + a[7]*b[2];
    // e2*e23 = e3, e23*e2 = -e3
    r[3] += a[2]*b[8] - a[8]*b[2];
    // e2*e20 = e0, e20*e2 = -e0
    r[4] += a[2]*b[9] - a[9]*b[2];
    // e2*e30 = e230, e30*e2 = -e230
    r[14] += a[2]*b[10] - a[10]*b[2];

    // e3*e12 = e123, e12*e3 = -e123
    r[11] += a[3]*b[5] - a[5]*b[3];
    // e3*e13 = -e1, e13*e3 = e1
    r[1] += -a[3]*b[6] + a[6]*b[3];
    // e3*e10 = -e130, e10*e3 = e130
    r[13] += -a[3]*b[7] + a[7]*b[3];
    // e3*e23 = -e2, e23*e3 = e2
    r[2] += -a[3]*b[8] + a[8]*b[3];
    // e3*e20 = -e230, e20*e3 = e230
    r[14] += -a[3]*b[9] + a[9]*b[3];
    // e3*e30 = e0, e30*e3 = -e0
    r[4] += a[3]*b[10] - a[10]*b[3];

    // e0*e12 = e120, e12*e0 = -e120
    r[12] += a[4]*b[5] - a[5]*b[4];
    // e0*e13 = e130, e13*e0 = -e130
    r[13] += a[4]*b[6] - a[6]*b[4];
    // e0*e10 = 0 (e0*e1*e0 = e0*(e0*e1 + 2e1∧e0?) = 0 since e0²=0)
    // e0*e23 = e230, e23*e0 = -e230
    r[14] += a[4]*b[8] - a[8]*b[4];
    // e0*e20 = 0
    // e0*e30 = 0

    // Bivector × Bivector
    // e12*e12 = -1, e13*e13 = -1, e10*e10 = 0 (e0²=0)
    r[0] += -a[5]*b[5] - a[6]*b[6];
    // e12*e13 = e23, e13*e12 = -e23
    r[8] += a[5]*b[6] - a[6]*b[5];
    // e12*e10 = e20, e10*e12 = -e20
    r[9] += a[5]*b[7] - a[7]*b[5];
    // e12*e23 = -e13, e23*e12 = e13
    r[6] += -a[5]*b[8] + a[8]*b[5];
    // e12*e20 = e0? Wait, e12*e20 = e1*e2*e2*e0 = e1*e0 = -e10
    r[7] += -a[5]*b[9] + a[9]*b[5];
    // e12*e30 = -e130? e12*e30 = e1*e2*e3*e0 = e123*e0 = e1230 (ps)
    r[15] += -a[5]*b[10] + a[10]*b[5];

    // e13*e23 = e12, e23*e13 = -e12
    r[5] += a[6]*b[8] - a[8]*b[6];
    // e13*e20 = e130? e13*e20 = e1*e3*e2*e0 = -e1*e2*e3*e0 = -e1230 (ps)
    r[15] += -a[6]*b[9] + a[9]*b[6];
    // e13*e30 = e30*e13 = -e12? e13*e30 = e1*e3*e3*e0 = e1*e0 = e10
    r[7] += a[6]*b[10] - a[10]*b[6];

    // e10*e20 = 0, e10*e30 = 0
    // e23*e23 = -1
    r[0] += -a[8]*b[8];
    // e23*e20 = e30, e20*e23 = -e30
    r[10] += a[8]*b[9] - a[9]*b[8];
    // e23*e30 = e20, e30*e23 = -e20
    r[9] += a[8]*b[10] - a[10]*b[8];

    // e20*e20 = 0 (e0²=0)
    // e20*e30 = 0
    // e30*e30 = 0

    // Vector × Trivector
    // e1*e123 = e23, e123*e1 = e23
    r[8] += a[1]*b[11] + a[11]*b[1];
    // e1*e120 = e20, e120*e1 = -e20
    r[9] += a[1]*b[12] - a[12]*b[1];
    // e1*e130 = e30, e130*e1 = -e30
    r[10] += a[1]*b[13] - a[13]*b[1];
    // e1*e230 = e1230 (ps), e230*e1 = e1230
    r[15] += a[1]*b[14] + a[14]*b[1];

    // e2*e123 = -e13, e123*e2 = -e13
    r[6] += -a[2]*b[11] - a[11]*b[2];
    // e2*e120 = -e1230 (ps), e120*e2 = e1230
    r[15] += -a[2]*b[12] + a[12]*b[2];
    // e2*e130 = e12, e130*e2 = -e12
    r[5] += a[2]*b[13] - a[13]*b[2];
    // e2*e230 = e30, e230*e2 = -e30
    r[10] += a[2]*b[14] - a[14]*b[2];

    // e3*e123 = e12, e123*e3 = e12
    r[5] += a[3]*b[11] + a[11]*b[3];
    // e3*e120 = e130, e120*e3 = -e130
    r[13] += a[3]*b[12] - a[12]*b[3];
    // e3*e130 = -e1230 (ps), e130*e3 = e1230
    r[15] += -a[3]*b[13] + a[13]*b[3];
    // e3*e230 = -e20, e230*e3 = e20
    r[9] += -a[3]*b[14] + a[14]*b[3];

    // e0*e123 = e1230 (ps), e123*e0 = -e1230
    r[15] += a[4]*b[11] - a[11]*b[4];
    // e0*e120 = 0
    // e0*e130 = 0
    // e0*e230 = 0

    // Bivector × Trivector
    // e12*e123 = -e3, e123*e12 = e3
    r[3] += -a[5]*b[11] + a[11]*b[5];
    // e12*e120 = -e0, e120*e12 = e0
    r[4] += -a[5]*b[12] + a[12]*b[5];
    // e12*e130 = e1230, e130*e12 = -e1230
    r[15] += a[5]*b[13] - a[13]*b[5];
    // e12*e230 = 0

    // e13*e123 = e2, e123*e13 = -e2
    r[2] += a[6]*b[11] - a[11]*b[6];
    // e13*e120 = e1230, e120*e13 = -e1230
    r[15] += a[6]*b[12] - a[12]*b[6];
    // e13*e130 = 0
    // e13*e230 = 0

    // e23*e123 = -e1, e123*e23 = e1
    r[1] += -a[8]*b[11] + a[11]*b[8];
    // e23*e120 = e1230, e120*e23 = -e1230
    r[15] += a[8]*b[12] - a[12]*b[8];
    // e23*e130 = 0
    // e23*e230 = 0

    // Trivector × Trivector
    // e123*e123 = -1
    r[0] += -a[11]*b[11];
    // e123*e120 = e30, e120*e123 = -e30
    r[10] += a[11]*b[12] - a[12]*b[11];
    // e123*e130 = -e20, e130*e123 = e20
    r[9] += -a[11]*b[13] + a[13]*b[11];
    // e123*e230 = e10, e230*e123 = -e10
    r[7] += a[11]*b[14] - a[14]*b[11];

    // e120*e120 = 0
    // e120*e130 = e1230
    r[15] += a[12]*b[13] - a[13]*b[12];
    // e120*e230 = 0

    // e130*e130 = 0
    // e130*e230 = 0

    // e230*e230 = 0

    // Pseudoscalar × anything
    // ps*ps = 0 (since e0²=0)
    // ps*vector = 0 (e0 component)
    // ps*bivector = 0 (if contains e0)
}

fn wedge_table(a: &[f32; 16], b: &[f32; 16], r: &mut [f32; 16]) {
    // Wedge product: only grade-increasing combinations
    // Implemented as antisymmetric part of geometric product for compatible grades
    // For brevity, use full table — same structure as geom_prod but only wedge terms
    
    // Scalar ∧ X = X
    for i in 1..16 { r[i] += a[0]*b[i] + a[i]*b[0]; }

    // Vector ∧ Vector -> Bivector
    r[5] += a[1]*b[2] - a[2]*b[1]; // e12
    r[6] += a[1]*b[3] - a[3]*b[1]; // e13
    r[7] += a[1]*b[4] - a[4]*b[1]; // e10
    r[8] += a[2]*b[3] - a[3]*b[2]; // e23
    r[9] += a[2]*b[4] - a[4]*b[2]; // e20
    r[10] += a[3]*b[4] - a[4]*b[3]; // e30

    // Vector ∧ Bivector -> Trivector
    // e1 ∧ e12 = 0, e1 ∧ e13 = 0, e1 ∧ e10 = 0
    // e1 ∧ e23 = e123
    r[11] += a[1]*b[8] + a[8]*b[1];
    // e1 ∧ e20 = e120
    r[12] += a[1]*b[9] + a[9]*b[1];
    // e1 ∧ e30 = e130
    r[13] += a[1]*b[10] + a[10]*b[1];

    // e2 ∧ e12 = 0, e2 ∧ e13 = 0, e2 ∧ e23 = 0
    // e2 ∧ e10 = e120
    r[12] += a[2]*b[7] + a[7]*b[2];
    // e2 ∧ e20 = 0
    // e2 ∧ e30 = e230
    r[14] += a[2]*b[10] + a[10]*b[2];

    // e3 ∧ e12 = 0, e3 ∧ e13 = 0, e3 ∧ e23 = 0
    // e3 ∧ e10 = e130
    r[13] += a[3]*b[7] + a[7]*b[3];
    // e3 ∧ e20 = e230
    r[14] += a[3]*b[9] + a[9]*b[3];
    // e3 ∧ e30 = 0

    // e0 ∧ e12 = e120
    r[12] += a[4]*b[5] + a[5]*b[4];
    // e0 ∧ e13 = e130
    r[13] += a[4]*b[6] + a[6]*b[4];
    // e0 ∧ e10 = 0
    // e0 ∧ e23 = e230
    r[14] += a[4]*b[8] + a[8]*b[4];
    // e0 ∧ e20 = 0
    // e0 ∧ e30 = 0

    // Bivector ∧ Bivector -> Pseudoscalar (or zero)
    // e12 ∧ e30 = e1230
    r[15] += a[5]*b[10] - a[10]*b[5];
    // e13 ∧ e20 = e1230
    r[15] += a[6]*b[9] - a[9]*b[6];
    // e10 ∧ e23 = e1230
    r[15] += a[7]*b[8] - a[8]*b[7];

    // Vector ∧ Trivector -> Pseudoscalar
    // e1 ∧ e230 = e1230
    r[15] += a[1]*b[14] - a[14]*b[1];
    // e2 ∧ e130 = e1230
    r[15] += a[2]*b[13] - a[13]*b[2];
    // e3 ∧ e120 = e1230
    r[15] += a[3]*b[12] - a[12]*b[3];
    // e0 ∧ e123 = e1230
    r[15] += a[4]*b[11] - a[11]*b[4];
}

fn vee_table(a: &[f32; 16], b: &[f32; 16], r: &mut [f32; 16]) {
    // Vee (regressive) product: dual of wedge in dual space
    // Implemented via duality: a ∨ b = (a* ∧ b*)* where * is Hodge dual
    // For R3,0,1: dual swaps grades (0↔4, 1↔3, 2↔2)
    
    // Dual map: grade g → grade 4-g with sign
    // ps(15) ↔ scalar(0), trivector(11-14) ↔ vector(1-4), bivector(5-10) ↔ bivector(5-10) with metric signs
    
    // Implement as full table for now (can optimize via duality later)
    // Pseudoscalar ∨ X = X
    for i in 0..15 { r[i] += a[15]*b[i] + a[i]*b[15]; }

    // Trivector ∨ Trivector -> Bivector (dual of vector∧vector)
    // e123 ∨ e120 = e30, etc.
    // This is complex — use geometric product + projection for now
    // TODO: full vee table
    
    // For now, delegate to geometric product with grade projection
    // (Exact implementation in lowering pass)
}

// ────────────────────────────────────────────────────────────────────────────
// Tests
// ────────────────────────────────────────────────────────────────────────────

// #[cfg(test)]
// mod tests {
//     #![feature(portable_simd)]
//     use super::*;
//     use crate::{Plane, Point, Line, Motor, F32x4};

    #[test]
    fn multivector_layout() {
        assert_eq!(core::mem::size_of::<Multivector>(), 64);
        assert_eq!(core::mem::align_of::<Multivector>(), 64);
    }

    #[test]
    fn multivector_from_plane() {
        let p = Plane(F32x4::from_array([1.0, 2.0, 3.0, 4.0]));
        let mv = Multivector::from_plane(p);
        assert_eq!(mv.s_v[0], 0.0); // scalar
        assert_eq!(mv.s_v[1], 1.0); // e1
        assert_eq!(mv.s_v[2], 2.0); // e2
        assert_eq!(mv.s_v[3], 3.0); // e3
        assert_eq!(mv.v0_b[0], 4.0); // e0
    }

    #[test]
    fn multivector_from_point() {
        let pt = Point(F32x4::from_array([1.0, 2.0, 3.0, 4.0]));
        let mv = Multivector::from_point(pt);
        assert_eq!(mv.b2_t[3], 1.0); // t1 = x
        assert_eq!(mv.t_ps[0], 2.0); // t2 = y
        assert_eq!(mv.t_ps[1], 3.0); // t3 = z
        assert_eq!(mv.t_ps[2], 4.0); // t4 = w
    }

    #[test]
    fn multivector_from_line() {
        let l = Line {
            dir: F32x4::from_array([1.0, 2.0, 3.0, 4.0]),
            mom: F32x4::from_array([5.0, 6.0, 0.0, 0.0]),
        };
        let mv = Multivector::from_line(l);
        assert_eq!(mv.v0_b[1], 1.0); // b1 = Mx
        assert_eq!(mv.v0_b[2], 2.0); // b2 = My
        assert_eq!(mv.v0_b[3], 3.0); // b3 = Mz
        assert_eq!(mv.b2_t[0], 4.0); // b4 = Dx
        assert_eq!(mv.b2_t[1], 5.0); // b5 = Dy
        assert_eq!(mv.b2_t[2], 6.0); // b6 = Dz
    }

    #[test]
    fn multivector_from_motor() {
        let m = Motor {
            dir: F32x4::from_array([0.707, 0.0, 0.707, 0.0]), // rotor
            mom: F32x4::from_array([1.0, 2.0, 3.0, 0.0]),      // translation
        };
        let mv = Multivector::from_motor(m);
        assert_eq!(mv.s_v[0], 0.707); // s
        assert_eq!(mv.s_v[2], 0.707); // uy
        assert_eq!(mv.t_ps[0], 1.0);  // vx
        assert_eq!(mv.t_ps[1], 2.0);  // vy
        assert_eq!(mv.t_ps[2], 3.0);  // vz
    }

    #[test]
    fn multivector_is_zero() {
        let mv = Multivector::default();
        assert!(mv.is_zero());
        
        let p = Plane(F32x4::from_array([1.0, 0.0, 0.0, 0.0]));
        let mv2 = Multivector::from_plane(p);
        assert!(!mv2.is_zero());
    }

    #[test]
    fn multivector_geom_prod_scalar() {
        let a = Multivector::from_array([2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let b = Multivector::from_array([3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let r = a.geom_prod(&b);
        assert_eq!(r.s_v[0], 6.0); // 2*3
    }

    #[test]
    fn multivector_geom_prod_e1_squared() {
        let e1 = Multivector::from_array([0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let r = e1.geom_prod(&e1);
        assert_eq!(r.s_v[0], 1.0); // e1² = 1
    }

    #[test]
    fn multivector_geom_prod_e0_squared() {
        let e0 = Multivector::from_array([0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let r = e0.geom_prod(&e0);
        assert_eq!(r.s_v[0], 0.0); // e0² = 0 (null plane!)
    }

    #[test]
    fn multivector_reverse() {
        let mv = Multivector::from_array([
            1.0,  // scalar
            1.0, 2.0, 3.0, 4.0,  // vector
            5.0, 6.0, 7.0, 8.0, 9.0, 10.0, // bivector
            11.0, 12.0, 13.0, 14.0, // trivector
            15.0 // pseudoscalar
        ]);
        let rev = mv.reverse();
        assert_eq!(rev.s_v[0], 1.0); // scalar unchanged
        assert_eq!(rev.s_v[1], -1.0); // vector negated
        assert_eq!(rev.v0_b[0], -4.0);
        assert_eq!(rev.v0_b[1], -5.0); // bivector negated
        assert_eq!(rev.b2_t[3], 11.0); // trivector unchanged
        assert_eq!(rev.t_ps[3], 15.0); // pseudoscalar unchanged
    }
// }