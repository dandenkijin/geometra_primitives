// CUDA backend — emits CUDA C++ / PTX from MIR
// Targets NVIDIA GPUs via CUDA runtime

use crate::codegen::{BackendEmitter, BackendValidationError, TargetFeatures};
use crate::ir::mir::MirModule;
use crate::target::TargetMachineDescriptor;
use std::error::Error;
use std::fmt;

/// CUDA emitter producing CUDA C++ source code
pub struct CudaEmitter;

impl BackendEmitter for CudaEmitter {
    type Output = String; // CUDA C++ source
    type Error = CudaError;

    fn emit_module(
        &mut self,
        module: &MirModule,
        target: &TargetMachineDescriptor,
    ) -> Result<String, CudaError> {
        self.validate_module(module, target)?;

        // TODO: Implement MIR -> CUDA lowering
        // - Map MirOp::Fma -> __fmaf_rn(a, b, c) or PTX fma.rn.f32
        // - Map Load/Store Global -> global memory pointers
        // - Map SharedWorkgroup -> __shared__ memory
        // - Map WarpTile -> __syncwarp() + __shfl_sync()
        // - Map ParallelFor (GpuWorkgroups) -> <<<grid, block>>>

        let mut out = String::new();
        out.push_str("// CUDA emission not yet implemented\n");
        out.push_str(&format!("// Target: {}\n", target));
        out.push_str("// TODO: Implement MIR -> CUDA lowering\n");
        Ok(out)
    }

    fn target_features(&self) -> TargetFeatures {
        TargetFeatures {
            supports_fma: true,
            supports_vpermilps: false, // CUDA uses __fmaf_rn / PTX
            supports_shared_memory: true,
            max_workgroup_size: 1024,
        }
    }
}

/// CUDA-specific errors
#[derive(Debug)]
pub enum CudaError {
    InvalidMIR(String),
    Validation(BackendValidationError),
    Codegen(String),
}

impl fmt::Display for CudaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CudaError::InvalidMIR(msg) => write!(f, "Invalid MIR: {msg}"),
            CudaError::Validation(err) => write!(f, "Validation error: {err}"),
            CudaError::Codegen(msg) => write!(f, "Codegen error: {msg}"),
        }
    }
}

impl Error for CudaError {}

impl From<BackendValidationError> for CudaError {
    fn from(err: BackendValidationError) -> Self {
        CudaError::Validation(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::TargetMachineDescriptor;

    #[test]
    fn test_cuda_emitter_creation() {
        let _emitter = CudaEmitter;
    }

    #[test]
    fn test_target_features() {
        let emitter = CudaEmitter;
        let features = emitter.target_features();
        assert!(features.supports_fma);
        assert!(features.supports_shared_memory);
    }
}
