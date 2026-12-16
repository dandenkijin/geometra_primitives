// Clang/LLVM backend — emits C with vector extensions from MIR
// Targets Clang compilation with explicit vector intrinsics

use crate::codegen::{BackendEmitter, BackendValidationError, TargetFeatures};
use crate::ir::mir::MirModule;
use crate::target::TargetMachineDescriptor;
use std::error::Error;
use std::fmt;

/// Clang emitter producing C source with vector extensions
pub struct ClangEmitter;

impl BackendEmitter for ClangEmitter {
    type Output = String; // C source with vector extensions
    type Error = ClangError;

    fn emit_module(
        &mut self,
        module: &MirModule,
        target: &TargetMachineDescriptor,
    ) -> Result<String, ClangError> {
        self.validate_module(module, target)?;

        // Reject SharedWorkgroup for CPU targets (should be caught by validation)
        for (_, space) in &module.value_spaces {
            if *space == crate::ir::mir::MemorySpace::SharedWorkgroup {
                return Err(ClangError::InvalidMIR(
                    "Clang backend does not support SharedWorkgroup memory space".to_string()
                ));
            }
        }

        // TODO: Implement MIR -> C with vector extensions
        // - Emit: typedef float f32x4 __attribute__((ext_vector_type(4), aligned(16)));
        // - Emit: __attribute__((aligned(64))) on buffers
        // - Emit: #pragma clang loop vectorize(enable) interleave(count=4)
        // - Map MirOp::Fma -> __builtin_fma / vector intrinsics
        // - Map SimdBlock -> vectorized loops

        let mut out = String::new();
        out.push_str("// Clang/LLVM emission not yet implemented\n");
        out.push_str(&format!("// Target: {}\n", target));
        out.push_str("// TODO: Implement MIR -> C with vector extensions\n");
        Ok(out)
    }

    fn target_features(&self) -> TargetFeatures {
        TargetFeatures {
            supports_fma: true,
            supports_vpermilps: true, // Via vector shuffles
            supports_shared_memory: false,
            max_workgroup_size: 1024,
        }
    }
}

/// Clang-specific errors
#[derive(Debug)]
pub enum ClangError {
    InvalidMIR(String),
    Validation(BackendValidationError),
    Codegen(String),
}

impl fmt::Display for ClangError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClangError::InvalidMIR(msg) => write!(f, "Invalid MIR: {msg}"),
            ClangError::Validation(err) => write!(f, "Validation error: {err}"),
            ClangError::Codegen(msg) => write!(f, "Codegen error: {msg}"),
        }
    }
}

impl Error for ClangError {}

impl From<BackendValidationError> for ClangError {
    fn from(err: BackendValidationError) -> Self {
        ClangError::Validation(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::TargetMachineDescriptor;

    #[test]
    fn test_clang_emitter_creation() {
        let _emitter = ClangEmitter;
    }

    #[test]
    fn test_target_features() {
        let emitter = ClangEmitter;
        let features = emitter.target_features();
        assert!(features.supports_fma);
        assert!(features.supports_vpermilps);
        assert!(!features.supports_shared_memory);
    }
}
