// TargetMachineDescriptor — parameterizes all MIR lowering passes
// Execution models: CpuSimd (vector registers) vs GpuSimt (warp/SIMT)

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExecutionModel {
    CpuSimd,
    GpuSimt,
}

impl fmt::Display for ExecutionModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExecutionModel::CpuSimd => write!(f, "CpuSimd"),
            ExecutionModel::GpuSimt => write!(f, "GpuSimt"),
        }
    }
}

/// Describes a target machine for codegen.
/// All MIR lowering passes are parameterized by this descriptor.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TargetMachineDescriptor {
    /// Execution model: CPU vector (SIMD) or GPU thread (SIMT)
    pub execution_model: ExecutionModel,
    /// SIMD/vector width in bits (CPU: 128/256/512, GPU: warp_width * 32)
    pub simd_width_bits: usize,
    /// Number of vector registers available (CPU: 16/32, GPU: register budget per thread)
    pub num_vector_regs: usize,
    /// Cache line / coalesced transaction size in bytes (CPU: 64, GPU: 128)
    pub cache_line_bytes: usize,
    /// Shared/workgroup memory in bytes (CPU: 0, GPU: e.g., 49152)
    pub shared_mem_bytes: usize,
    /// Whether hardware lane masks / opmasks are available (AVX-512, SVE, SIMT)
    pub has_hardware_opmasks: bool,
    /// Whether native f32x4 vector ops exist (WGSL vec4, NEON, SSE/AVX)
    pub native_f32x4_ops: bool,
}

impl TargetMachineDescriptor {
    // ========================================================================
    // CPU Presets
    // ========================================================================

    /// x86_64 with AVX2 (256-bit YMM, 16 registers)
    pub fn x86_64_avx2() -> Self {
        Self {
            execution_model: ExecutionModel::CpuSimd,
            simd_width_bits: 256,
            num_vector_regs: 16,
            cache_line_bytes: 64,
            shared_mem_bytes: 0,
            has_hardware_opmasks: false,
            native_f32x4_ops: true,
        }
    }

    /// x86_64 with AVX-512 (512-bit ZMM, 32 registers, opmasks)
    pub fn x86_64_avx512() -> Self {
        Self {
            execution_model: ExecutionModel::CpuSimd,
            simd_width_bits: 512,
            num_vector_regs: 32,
            cache_line_bytes: 64,
            shared_mem_bytes: 0,
            has_hardware_opmasks: true,
            native_f32x4_ops: true,
        }
    }

    /// AArch64 with NEON (128-bit, 32 registers)
    pub fn aarch64_neon() -> Self {
        Self {
            execution_model: ExecutionModel::CpuSimd,
            simd_width_bits: 128,
            num_vector_regs: 32,
            cache_line_bytes: 64,
            shared_mem_bytes: 0,
            has_hardware_opmasks: false,
            native_f32x4_ops: true,
        }
    }

    // ========================================================================
    // GPU Presets
    // ========================================================================

    /// Generic WGSL/WebGPU target (32-wide warp, 48KB shared mem)
    pub fn gpu_wgsl_default() -> Self {
        Self {
            execution_model: ExecutionModel::GpuSimt,
            simd_width_bits: 1024,   // 32 lanes * 32 bits
            num_vector_regs: 255,    // Register budget per thread
            cache_line_bytes: 128,   // Coalesced 128B transaction
            shared_mem_bytes: 49152, // 48 KB workgroup shared memory
            has_hardware_opmasks: true,
            native_f32x4_ops: true,
        }
    }

    /// NVIDIA CUDA SM 8.9 (RTX 40-series, 32-wide warp, 48KB shared mem)
    pub fn gpu_cuda_sm89() -> Self {
        Self {
            execution_model: ExecutionModel::GpuSimt,
            simd_width_bits: 1024,
            num_vector_regs: 255,
            cache_line_bytes: 128,
            shared_mem_bytes: 49152,
            has_hardware_opmasks: true,
            native_f32x4_ops: true,
        }
    }

    // ========================================================================
    // Derived Properties
    // ========================================================================

    /// Bytes per vector register (simd_width_bits / 8)
    pub fn vector_bytes(&self) -> usize {
        self.simd_width_bits / 8
    }

    /// Total vector register file size in bytes
    pub fn register_file_bytes(&self) -> usize {
        self.num_vector_regs * self.vector_bytes()
    }

    /// Maximum working set for tiling (leave half for temporaries)
    pub fn max_tiling_working_set(&self) -> usize {
        self.register_file_bytes() / 2
    }

    /// Lanes per vector (simd_width_bits / 32 for f32)
    pub fn lanes_per_vector(&self) -> usize {
        self.simd_width_bits / 32
    }

    /// Check if target supports a given memory space
    pub fn supports_memory_space(&self, space: crate::ir::mir::MemorySpace) -> bool {
        use crate::ir::mir::MemorySpace;
        match (self.execution_model, space) {
            (ExecutionModel::CpuSimd, MemorySpace::SharedWorkgroup) => false,
            (ExecutionModel::CpuSimd, MemorySpace::RegisterTile) => true,
            (ExecutionModel::GpuSimt, _) => true,
            _ => true,
        }
    }
}

impl Default for TargetMachineDescriptor {
    fn default() -> Self {
        Self::x86_64_avx2()
    }
}

impl fmt::Display for TargetMachineDescriptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "TargetMachineDescriptor {{ model: {}, simd: {}b, regs: {}, cache: {}B, shared: {}B, opmasks: {}, f32x4: {} }}",
            self.execution_model,
            self.simd_width_bits,
            self.num_vector_regs,
            self.cache_line_bytes,
            self.shared_mem_bytes,
            self.has_hardware_opmasks,
            self.native_f32x4_ops
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_presets_construct() {
        let _ = TargetMachineDescriptor::x86_64_avx2();
        let _ = TargetMachineDescriptor::x86_64_avx512();
        let _ = TargetMachineDescriptor::aarch64_neon();
        let _ = TargetMachineDescriptor::gpu_wgsl_default();
        let _ = TargetMachineDescriptor::gpu_cuda_sm89();
    }

    #[test]
    fn test_derived_properties() {
        let avx2 = TargetMachineDescriptor::x86_64_avx2();
        assert_eq!(avx2.vector_bytes(), 32);
        assert_eq!(avx2.register_file_bytes(), 16 * 32);
        assert_eq!(avx2.max_tiling_working_set(), 256);
        assert_eq!(avx2.lanes_per_vector(), 8);

        let cuda = TargetMachineDescriptor::gpu_cuda_sm89();
        assert_eq!(cuda.vector_bytes(), 128);
        assert_eq!(cuda.lanes_per_vector(), 32);
    }

    #[test]
    fn test_memory_space_support() {
        use crate::ir::mir::MemorySpace;
        let cpu = TargetMachineDescriptor::x86_64_avx2();
        let gpu = TargetMachineDescriptor::gpu_cuda_sm89();

        assert!(!cpu.supports_memory_space(MemorySpace::SharedWorkgroup));
        assert!(cpu.supports_memory_space(MemorySpace::Global));
        assert!(cpu.supports_memory_space(MemorySpace::RegisterTile));

        assert!(gpu.supports_memory_space(MemorySpace::SharedWorkgroup));
        assert!(gpu.supports_memory_space(MemorySpace::Global));
        assert!(gpu.supports_memory_space(MemorySpace::RegisterTile));
    }
}
