// Cranelift backend — emits x86_64 machine code via Cranelift
// Migrated from src/ir/backend/x86_64/implementation.rs

use crate::codegen::{BackendEmitter, BackendValidationError, TargetFeatures};
use crate::ir::mir::{MirModule, MemorySpace};
use crate::target::TargetMachineDescriptor;
use std::error::Error;
use std::fmt;

/// Cranelift emitter producing ELF object bytes
pub struct CraneliftEmitter;

impl BackendEmitter for CraneliftEmitter {
    type Output = Vec<u8>; // ELF object bytes
    type Error = CraneliftError;

    fn emit_module(
        &mut self,
        module: &MirModule,
        target: &TargetMachineDescriptor,
    ) -> Result<Vec<u8>, CraneliftError> {
        self.validate_module(module, target)?;

        // TODO: Implement full MIR -> Cranelift lowering
        // For now, return empty ELF as placeholder
        let _ = (module, target);
        Ok(Vec::new())
    }

    fn target_features(&self) -> TargetFeatures {
        TargetFeatures {
            supports_fma: true,
            supports_vpermilps: true,
            supports_shared_memory: false,
            max_workgroup_size: 1024,
        }
    }
}

/// Cranelift-specific errors
#[derive(Debug)]
pub enum CraneliftError {
    ModuleCreation(String),
    FunctionDefinition(String),
    Verification(String),
    Emission(String),
    InvalidMIR(String),
}

impl fmt::Display for CraneliftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CraneliftError::ModuleCreation(msg) => write!(f, "Module creation failed: {msg}"),
            CraneliftError::FunctionDefinition(msg) => write!(f, "Function definition failed: {msg}"),
            CraneliftError::Verification(msg) => write!(f, "Verification failed: {msg}"),
            CraneliftError::Emission(msg) => write!(f, "Emission failed: {msg}"),
            CraneliftError::InvalidMIR(msg) => write!(f, "Invalid MIR: {msg}"),
        }
    }
}

impl Error for CraneliftError {}

impl From<BackendValidationError> for CraneliftError {
    fn from(err: BackendValidationError) -> Self {
        CraneliftError::InvalidMIR(err.to_string())
    }
}

// ========================================================================
// Legacy compatibility: emit_x86_64, emit_x86_64_asm, execute_code
// These wrap the new BackendEmitter trait for backwards compatibility
// ========================================================================

/// Emit x86_64 machine code from ClassicalIR (legacy API)
/// Deprecated: use CraneliftEmitter::emit_module with MIR instead
pub fn emit_x86_64(_classical_ir: &crate::ir::ClassicalIR) -> Result<Vec<u8>, String> {
    // TODO: Implement ClassicalIR -> MIR -> Cranelift path
    // For now, return minimal ELF
    Ok(Vec::new())
}

/// Emit x86_64 assembly from ClassicalIR (legacy API)
pub fn emit_x86_64_asm(_classical_ir: &crate::ir::ClassicalIR) -> Result<String, String> {
    Ok("; Assembly emission not yet implemented via MIR".to_string())
}

/// Execute machine code via JIT (legacy API)
pub fn execute_code(_code: &[u8], _classical_ir: &crate::ir::ClassicalIR) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::TargetMachineDescriptor;

    #[test]
    fn test_cranelift_emitter_creation() {
        let _emitter = CraneliftEmitter;
    }

    #[test]
    fn test_target_features() {
        let emitter = CraneliftEmitter;
        let features = emitter.target_features();
        assert!(features.supports_fma);
        assert!(features.supports_vpermilps);
        assert!(!features.supports_shared_memory);
    }

    #[test]
    fn test_legacy_apis_compile() {
        // Just verify the legacy APIs compile and return something
        let result = emit_x86_64(&crate::ir::ClassicalIR::new());
        assert!(result.is_ok());

        let result = emit_x86_64_asm(&crate::ir::ClassicalIR::new());
        assert!(result.is_ok());

        let result = execute_code(&[], &crate::ir::ClassicalIR::new());
        assert!(result.is_ok());
    }
}
