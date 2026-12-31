// Target machine descriptors for multi-backend codegen
// Provides target-parameterized compilation via TargetMachineDescriptor

pub mod descriptor;

pub use descriptor::{
    ExecutionModel, TargetMachineDescriptor, TargetProfile, OptLevel, CompilerError,
};
