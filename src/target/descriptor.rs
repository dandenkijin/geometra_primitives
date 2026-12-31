// TargetMachineDescriptor — parameterizes all MIR lowering passes and ISA construction
// Execution models: CpuSimd (vector registers) vs GpuSimt (warp/SIMT)

use std::fmt;
use std::sync::Arc;
use target_lexicon::Triple;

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

/// Target profile for CPU ISA feature sets
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetProfile {
    /// Baseline x86_64 (no AVX2/AVX-512)
    X86_64Baseline,
    /// x86_64 with AVX2 + FMA
    X86_64AVX2,
    /// x86_64 with AVX-512 (includes AVX2)
    X86_64AVX512,
    /// AArch64 with NEON + LSE + FP16
    AArch64Baseline,
    /// RISC-V 64 with MAFDCV extensions
    Riscv64Baseline,
    /// Custom profile with raw ISA flags
    Custom,
}

impl fmt::Display for TargetProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TargetProfile::X86_64Baseline => write!(f, "X86_64Baseline"),
            TargetProfile::X86_64AVX2 => write!(f, "X86_64AVX2"),
            TargetProfile::X86_64AVX512 => write!(f, "X86_64AVX512"),
            TargetProfile::AArch64Baseline => write!(f, "AArch64Baseline"),
            TargetProfile::Riscv64Baseline => write!(f, "Riscv64Baseline"),
            TargetProfile::Custom => write!(f, "Custom"),
        }
    }
}

/// Optimization level for codegen
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OptLevel {
    None,
    Speed,
    SpeedAndSize,
}

impl fmt::Display for OptLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OptLevel::None => write!(f, "none"),
            OptLevel::Speed => write!(f, "speed"),
            OptLevel::SpeedAndSize => write!(f, "speed_and_size"),
        }
    }
}

/// Errors that can occur during ISA construction and codegen
#[derive(Debug, thiserror::Error)]
pub enum CompilerError {
    #[error("Invalid target triple: {0}")]
    InvalidTriple(String),
    #[error("ISA lookup failed for triple '{0}': {1}")]
    IsaLookup(String, String),
    #[error("Feature enablement failed: {0}")]
    FeatureEnablement(String),
    #[error("ISA construction failed: {0}")]
    IsaConstruction(String),
    #[error("Object emission failed: {0}")]
    Emission(String),
    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),
}

/// Describes a target machine for codegen.
/// All MIR lowering passes are parameterized by this descriptor.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TargetMachineDescriptor {
    /// Target triple (e.g., "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")
    pub triple: String,
    /// Execution model: CPU vector (SIMD) or GPU thread (SIMT)
    pub execution_model: ExecutionModel,
    /// Target profile for ISA feature sets
    pub profile: TargetProfile,
    /// Optimization level
    pub opt_level: OptLevel,
    /// Enable position-independent code (required for shared libraries)
    pub is_pic: bool,
    /// Enable SIMD vector operations
    pub enable_simd: bool,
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
    /// Raw ISA flags escape hatch: applied via isa_builder.set(key, val)
    pub raw_isa_flags: Vec<(String, String)>,
}

impl TargetMachineDescriptor {
    // ========================================================================
    // CPU Presets
    // ========================================================================

    /// x86_64 Linux baseline (SSE2 only, no AVX2)
    pub fn x86_64_linux_baseline() -> Self {
        Self {
            triple: "x86_64-unknown-linux-gnu".to_string(),
            execution_model: ExecutionModel::CpuSimd,
            profile: TargetProfile::X86_64Baseline,
            opt_level: OptLevel::Speed,
            is_pic: true,
            enable_simd: true,
            simd_width_bits: 128,
            num_vector_regs: 16,
            cache_line_bytes: 64,
            shared_mem_bytes: 0,
            has_hardware_opmasks: false,
            native_f32x4_ops: true,
            raw_isa_flags: Vec::new(),
        }
    }

    /// x86_64 Linux with AVX2 + FMA
    pub fn x86_64_linux_avx2() -> Self {
        Self {
            triple: "x86_64-unknown-linux-gnu".to_string(),
            execution_model: ExecutionModel::CpuSimd,
            profile: TargetProfile::X86_64AVX2,
            opt_level: OptLevel::Speed,
            is_pic: true,
            enable_simd: true,
            simd_width_bits: 256,
            num_vector_regs: 16,
            cache_line_bytes: 64,
            shared_mem_bytes: 0,
            has_hardware_opmasks: false,
            native_f32x4_ops: true,
            raw_isa_flags: Vec::new(),
        }
    }

    /// x86_64 Linux with AVX-512 (includes AVX2)
    pub fn x86_64_linux_avx512() -> Self {
        Self {
            triple: "x86_64-unknown-linux-gnu".to_string(),
            execution_model: ExecutionModel::CpuSimd,
            profile: TargetProfile::X86_64AVX512,
            opt_level: OptLevel::Speed,
            is_pic: true,
            enable_simd: true,
            simd_width_bits: 512,
            num_vector_regs: 32,
            cache_line_bytes: 64,
            shared_mem_bytes: 0,
            has_hardware_opmasks: true,
            native_f32x4_ops: true,
            raw_isa_flags: Vec::new(),
        }
    }

    /// AArch64 Linux with NEON + LSE + FP16
    pub fn aarch64_linux_baseline() -> Self {
        Self {
            triple: "aarch64-unknown-linux-gnu".to_string(),
            execution_model: ExecutionModel::CpuSimd,
            profile: TargetProfile::AArch64Baseline,
            opt_level: OptLevel::Speed,
            is_pic: true,
            enable_simd: true,
            simd_width_bits: 128,
            num_vector_regs: 32,
            cache_line_bytes: 64,
            shared_mem_bytes: 0,
            has_hardware_opmasks: false,
            native_f32x4_ops: true,
            raw_isa_flags: Vec::new(),
        }
    }

    /// RISC-V 64 Linux with MAFDCV extensions
    pub fn riscv64_linux_baseline() -> Self {
        Self {
            triple: "riscv64gc-unknown-linux-gnu".to_string(),
            execution_model: ExecutionModel::CpuSimd,
            profile: TargetProfile::Riscv64Baseline,
            opt_level: OptLevel::Speed,
            is_pic: true,
            enable_simd: true,
            simd_width_bits: 128,
            num_vector_regs: 32,
            cache_line_bytes: 64,
            shared_mem_bytes: 0,
            has_hardware_opmasks: false,
            native_f32x4_ops: false, // RISC-V V extension uses different vector types
            raw_isa_flags: Vec::new(),
        }
    }

    /// x86_64 Windows MSVC (COFF, WindowsFastcall)
    pub fn x86_64_windows_msvc() -> Self {
        Self {
            triple: "x86_64-pc-windows-msvc".to_string(),
            execution_model: ExecutionModel::CpuSimd,
            profile: TargetProfile::X86_64Baseline,
            opt_level: OptLevel::Speed,
            is_pic: false,
            enable_simd: true,
            simd_width_bits: 128,
            num_vector_regs: 16,
            cache_line_bytes: 64,
            shared_mem_bytes: 0,
            has_hardware_opmasks: false,
            native_f32x4_ops: true,
            raw_isa_flags: Vec::new(),
        }
    }

    // ========================================================================
    // GPU Presets
    // ========================================================================

    /// Generic WGSL/WebGPU target (32-wide warp, 48KB shared mem)
    pub fn gpu_wgsl_default() -> Self {
        Self {
            triple: "wasm32-unknown-unknown".to_string(),
            execution_model: ExecutionModel::GpuSimt,
            profile: TargetProfile::Custom,
            opt_level: OptLevel::Speed,
            is_pic: true,
            enable_simd: true,
            simd_width_bits: 1024,
            num_vector_regs: 255,
            cache_line_bytes: 128,
            shared_mem_bytes: 49152,
            has_hardware_opmasks: true,
            native_f32x4_ops: true,
            raw_isa_flags: Vec::new(),
        }
    }

    /// NVIDIA CUDA SM 8.9 (RTX 40-series, 32-wide warp, 48KB shared mem)
    pub fn gpu_cuda_sm89() -> Self {
        Self {
            triple: "nvptx64-nvidia-cuda".to_string(),
            execution_model: ExecutionModel::GpuSimt,
            profile: TargetProfile::Custom,
            opt_level: OptLevel::Speed,
            is_pic: true,
            enable_simd: true,
            simd_width_bits: 1024,
            num_vector_regs: 255,
            cache_line_bytes: 128,
            shared_mem_bytes: 49152,
            has_hardware_opmasks: true,
            native_f32x4_ops: true,
            raw_isa_flags: Vec::new(),
        }
    }

    // ========================================================================
    // ISA Construction
    // ========================================================================

    /// Build a Cranelift TargetIsa from this descriptor.
    /// Returns Arc<dyn TargetIsa> for use in codegen.
    pub fn build_isa(&self) -> Result<Arc<dyn cranelift_codegen::isa::TargetIsa>, CompilerError> {
        use cranelift_codegen::isa;
        use cranelift_codegen::settings::{self, Configurable};

        // Parse target triple
        let triple: Triple = self.triple.parse()
            .map_err(|e: target_lexicon::ParseError| CompilerError::InvalidTriple(e.to_string()))?;

        // Build shared settings
        let mut flag_builder = settings::builder();
        let opt_level_str = match self.opt_level {
            OptLevel::None => "none",
            OptLevel::Speed => "speed",
            OptLevel::SpeedAndSize => "speed_and_size",
        };
        flag_builder.set("opt_level", opt_level_str).map_err(|e| CompilerError::InvalidConfig(e.to_string()))?;
        flag_builder.set("is_pic", if self.is_pic { "true" } else { "false" }).map_err(|e| CompilerError::InvalidConfig(e.to_string()))?;

        let shared_flags = settings::Flags::new(flag_builder);

        // Lookup ISA builder
        let mut isa_builder = isa::lookup(triple.clone())
            .map_err(|e| CompilerError::IsaLookup(self.triple.clone(), e.to_string()))?;

        // Apply profile-specific ISA features
        self.apply_profile_features(&mut isa_builder)?;

        // Apply raw ISA flags escape hatch
        for (key, val) in &self.raw_isa_flags {
            isa_builder.set(key, val).map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
        }

        // Finish ISA construction
        let isa: Arc<dyn cranelift_codegen::isa::TargetIsa> = isa_builder
            .finish(shared_flags)
            .map_err(|e| CompilerError::IsaConstruction(e.to_string()))?;

        Ok(isa)
    }

    /// Apply profile-specific ISA features to the ISA builder
    fn apply_profile_features(&self, isa_builder: &mut cranelift_codegen::isa::Builder) -> Result<(), CompilerError> {
        use cranelift_codegen::settings::Configurable;

        match self.profile {
            TargetProfile::X86_64Baseline => {
                // No extra features - baseline SSE2 only
                Ok(())
            }
            TargetProfile::X86_64AVX2 => {
                // AVX2 + FMA feature chain (dependency order matters)
                isa_builder.enable("has_sse3").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_ssse3").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_sse41").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_sse42").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_popcnt").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_bmi1").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_bmi2").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_lzcnt").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_avx").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_avx2").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_fma").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                Ok(())
            }
            TargetProfile::X86_64AVX512 => {
                // AVX2 + FMA features
                isa_builder.enable("has_sse3").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_ssse3").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_sse41").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_sse42").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_popcnt").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_bmi1").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_bmi2").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_lzcnt").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_avx").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_avx2").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_fma").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                // AVX-512 features
                isa_builder.enable("has_avx512f").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_avx512vl").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_avx512dq").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_avx512bitalg").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_avx512vbmi").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                Ok(())
            }
            TargetProfile::AArch64Baseline => {
                // NEON (always available on AArch64) + LSE
                isa_builder.enable("has_lse").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                Ok(())
            }
            TargetProfile::Riscv64Baseline => {
                // RISC-V MAFDCV extensions
                isa_builder.enable("has_m").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_a").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_f").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_d").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_c").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                isa_builder.enable("has_v").map_err(|e| CompilerError::FeatureEnablement(e.to_string()))?;
                Ok(())
            }
            TargetProfile::Custom => {
                // No automatic features - use raw_isa_flags
                Ok(())
            }
        }
    }

    // ========================================================================
    // Legacy Presets (for backward compatibility)
    // ========================================================================

    /// x86_64 with AVX2 (256-bit YMM, 16 registers) — legacy alias
    pub fn x86_64_avx2() -> Self {
        Self::x86_64_linux_avx2()
    }

    /// x86_64 with AVX-512 (512-bit ZMM, 32 registers, opmasks) — legacy alias
    pub fn x86_64_avx512() -> Self {
        Self::x86_64_linux_avx512()
    }

    /// AArch64 with NEON (128-bit, 32 registers) — legacy alias
    pub fn aarch64_neon() -> Self {
        Self::aarch64_linux_baseline()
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
        Self::x86_64_linux_avx2()
    }
}

impl fmt::Display for TargetMachineDescriptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "TargetMachineDescriptor {{ triple: {}, profile: {}, simd: {}b, regs: {}, cache: {}B, shared: {}B, opmasks: {}, f32x4: {} }}",
            self.triple,
            self.profile,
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
        let _ = TargetMachineDescriptor::x86_64_linux_baseline();
        let _ = TargetMachineDescriptor::x86_64_linux_avx2();
        let _ = TargetMachineDescriptor::x86_64_linux_avx512();
        let _ = TargetMachineDescriptor::aarch64_linux_baseline();
        let _ = TargetMachineDescriptor::riscv64_linux_baseline();
        let _ = TargetMachineDescriptor::x86_64_windows_msvc();
        let _ = TargetMachineDescriptor::gpu_wgsl_default();
        let _ = TargetMachineDescriptor::gpu_cuda_sm89();
    }

    #[test]
    fn test_legacy_aliases() {
        let _ = TargetMachineDescriptor::x86_64_avx2();
        let _ = TargetMachineDescriptor::x86_64_avx512();
        let _ = TargetMachineDescriptor::aarch64_neon();
    }

    #[test]
    fn test_build_isa_baseline() {
        let target = TargetMachineDescriptor::x86_64_linux_baseline();
        let isa = target.build_isa().expect("ISA construction should succeed");
        assert_eq!(isa.pointer_type(), cranelift_codegen::ir::types::I64);
    }

    #[test]
    fn test_build_isa_avx2() {
        let target = TargetMachineDescriptor::x86_64_linux_avx2();
        let isa = target.build_isa().expect("ISA construction should succeed");
        assert_eq!(isa.pointer_type(), cranelift_codegen::ir::types::I64);
    }

    #[test]
    fn test_build_isa_aarch64() {
        let target = TargetMachineDescriptor::aarch64_linux_baseline();
        let isa = target.build_isa().expect("ISA construction should succeed");
        assert_eq!(isa.pointer_type(), cranelift_codegen::ir::types::I64);
    }

    #[test]
    fn test_build_isa_riscv64() {
        let target = TargetMachineDescriptor::riscv64_linux_baseline();
        let isa = target.build_isa().expect("ISA construction should succeed");
        assert_eq!(isa.pointer_type(), cranelift_codegen::ir::types::I64);
    }

    #[test]
    fn test_windows_msvc() {
        let target = TargetMachineDescriptor::x86_64_windows_msvc();
        let isa = target.build_isa().expect("ISA construction should succeed");
        assert_eq!(isa.pointer_type(), cranelift_codegen::ir::types::I64);
        assert!(matches!(isa.default_call_conv(), cranelift_codegen::isa::CallConv::WindowsFastcall));
    }

    #[test]
    fn test_derived_properties() {
        let avx2 = TargetMachineDescriptor::x86_64_linux_avx2();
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
        let cpu = TargetMachineDescriptor::x86_64_linux_avx2();
        let gpu = TargetMachineDescriptor::gpu_cuda_sm89();

        assert!(!cpu.supports_memory_space(MemorySpace::SharedWorkgroup));
        assert!(cpu.supports_memory_space(MemorySpace::Global));
        assert!(cpu.supports_memory_space(MemorySpace::RegisterTile));

        assert!(gpu.supports_memory_space(MemorySpace::SharedWorkgroup));
        assert!(gpu.supports_memory_space(MemorySpace::Global));
        assert!(gpu.supports_memory_space(MemorySpace::RegisterTile));
    }
}