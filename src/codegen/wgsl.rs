// WGSL backend — emits WGSL (WebGPU Shading Language) from MIR
// Targets WebGPU / wgpu runtime

use crate::codegen::{BackendEmitter, BackendValidationError, TargetFeatures};
use crate::ir::mir::MirModule;
use crate::target::TargetMachineDescriptor;
use std::error::Error;
use std::fmt;

/// WGSL emitter producing WGSL source code
pub struct WgslEmitter;

impl BackendEmitter for WgslEmitter {
    type Output = String; // WGSL source
    type Error = WgslError;

    fn emit_module(
        &mut self,
        module: &MirModule,
        target: &TargetMachineDescriptor,
    ) -> Result<String, WgslError> {
        self.validate_module(module, target)?;

        // WGSL backend is not yet implemented. Return error for all ops.
        Err(WgslError::Codegen(
            "WGSL backend not yet implemented".to_string(),
        ))
    }

    fn target_features(&self) -> TargetFeatures {
        TargetFeatures {
            supports_fma: true,
            supports_vpermilps: false, // WGSL uses fma() intrinsic
            supports_shared_memory: true,
            max_workgroup_size: 1024,
        }
    }
}

/// WGSL-specific errors
#[derive(Debug)]
pub enum WgslError {
    InvalidMIR(String),
    Validation(BackendValidationError),
    Codegen(String),
    UnsupportedOperation(String),
}

impl fmt::Display for WgslError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WgslError::InvalidMIR(msg) => write!(f, "Invalid MIR: {msg}"),
            WgslError::Validation(err) => write!(f, "Validation error: {err}"),
            WgslError::Codegen(msg) => write!(f, "Codegen error: {msg}"),
            WgslError::UnsupportedOperation(msg) => write!(f, "Unsupported operation: {msg}"),
        }
    }
}

impl Error for WgslError {}

impl From<BackendValidationError> for WgslError {
    fn from(err: BackendValidationError) -> Self {
        WgslError::Validation(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::TargetMachineDescriptor;

    #[test]
    fn test_wgsl_emitter_creation() {
        let _emitter = WgslEmitter;
    }

    #[test]
    fn test_target_features() {
        let emitter = WgslEmitter;
        let features = emitter.target_features();
        assert!(features.supports_fma);
        assert!(features.supports_shared_memory);
    }
}
