// Codegen backends — pluggable MIR emitters
// Each backend implements BackendEmitter for a specific target

use crate::ir::mir::{MirModule, MemorySpace};
use crate::target::TargetMachineDescriptor;
use std::error::Error;
use std::fmt;

/// Optional target features for backend capability queries
#[derive(Debug, Clone, Default)]
pub struct TargetFeatures {
    pub supports_fma: bool,
    pub supports_vpermilps: bool,
    pub supports_shared_memory: bool,
    pub max_workgroup_size: u32,
}

/// Unified trait for all backend emitters
/// Consumes validated MIR and produces target-specific output
pub trait BackendEmitter {
    type Output;
    type Error: Error + Send + Sync + 'static;

    /// Emit a complete module from MIR
    fn emit_module(
        &mut self,
        module: &MirModule,
        target: &TargetMachineDescriptor,
    ) -> Result<Self::Output, Self::Error>;

    /// Query optional target features
    fn target_features(&self) -> TargetFeatures {
        TargetFeatures::default()
    }

    /// Validate that the backend can handle this module
    /// Default implementation checks memory space compatibility
    fn validate_module(&self, module: &MirModule, target: &TargetMachineDescriptor) -> Result<(), BackendValidationError> {
        for (val_id, space) in &module.value_spaces {
            if !target.supports_memory_space(*space) {
                return Err(BackendValidationError::UnsupportedMemorySpace {
                    value: *val_id,
                    space: *space,
                    target: target.execution_model,
                });
            }
        }
        Ok(())
    }
}

/// Backend-specific validation errors
#[derive(Debug, Clone, PartialEq)]
pub enum BackendValidationError {
    UnsupportedMemorySpace {
        value: crate::ir::mir::ValueId,
        space: MemorySpace,
        target: crate::target::ExecutionModel,
    },
    UnsupportedOperation {
        op: String,
        reason: String,
    },
    InvalidConfiguration(String),
}

impl fmt::Display for BackendValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BackendValidationError::UnsupportedMemorySpace { value, space, target } => {
                write!(f, "Value {value:?} uses memory space {space:?} unsupported on {target:?}")
            }
            BackendValidationError::UnsupportedOperation { op, reason } => {
                write!(f, "Operation {op} not supported: {reason}")
            }
            BackendValidationError::InvalidConfiguration(msg) => {
                write!(f, "Invalid configuration: {msg}")
            }
        }
    }
}

impl Error for BackendValidationError {}

// ========================================================================
// Backend Modules (implemented in separate files)
// ========================================================================

pub mod cranelift;
pub mod wgsl;
pub mod cuda;
pub mod clang;

// Re-export for convenience
pub use cranelift::CraneliftEmitter;
pub use wgsl::WgslEmitter;
pub use cuda::CudaEmitter;
pub use clang::ClangEmitter;
