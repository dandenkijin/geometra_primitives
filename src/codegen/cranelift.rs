// Cranelift backend — emits x86_64 machine code from MIR
// Migrated and adapted from src/ir/backend/x86_64/implementation.rs

use crate::codegen::{BackendEmitter, BackendValidationError, TargetFeatures};
use crate::ir::mir::{MirModule, MirOp, MemorySpace, ParallelismKind, ValueId, BlockId};
use crate::target::{ExecutionModel, TargetMachineDescriptor};
use crate::ir::multivector::Multivector;
use cranelift::prelude::*;
use cranelift_module::{Module, Linkage, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};
use cranelift::codegen::ir::{Function, InstBuilder, MemFlags, types, UserFuncName};
use cranelift_codegen::Context;
use cranelift::codegen::settings::{self, Configurable};
use cranelift::codegen::isa;
use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use target_lexicon::Triple;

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

        let (cranelift_module, context) = create_module(target)?;
        let obj = emit_mir_module(cranelift_module, context, module, target)?;
        Ok(obj)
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
    Validation(BackendValidationError),
}

impl fmt::Display for CraneliftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CraneliftError::ModuleCreation(msg) => write!(f, "Module creation failed: {msg}"),
            CraneliftError::FunctionDefinition(msg) => write!(f, "Function definition failed: {msg}"),
            CraneliftError::Verification(msg) => write!(f, "Verification failed: {msg}"),
            CraneliftError::Emission(msg) => write!(f, "Emission failed: {msg}"),
            CraneliftError::InvalidMIR(msg) => write!(f, "Invalid MIR: {msg}"),
            CraneliftError::Validation(err) => write!(f, "Validation error: {err}"),
        }
    }
}

impl Error for CraneliftError {}

impl From<BackendValidationError> for CraneliftError {
    fn from(err: BackendValidationError) -> Self {
        CraneliftError::Validation(err)
    }
}

/// Create Cranelift module configured for target
fn create_module(target: &TargetMachineDescriptor) -> Result<(ObjectModule, Context), CraneliftError> {
    let triple = Triple::host();
    let mut flag_builder = settings::builder();
    flag_builder.set("opt_level", "speed").unwrap();
    
    // For CPU targets, let Cranelift auto-detect host CPU features
    // This is simpler and more reliable than manually enabling features
    match target.execution_model {
        ExecutionModel::CpuSimd => {
            // Don't manually enable features - let Cranelift detect host CPU capabilities
            // The opt_level="speed" will enable vectorization
        }
        ExecutionModel::GpuSimt => {
            // GPU targets don't use Cranelift SIMD directly
            // This backend is CPU-only
            return Err(CraneliftError::InvalidMIR(
                "Cranelift backend does not support GpuSimt execution model".to_string()
            ));
        }
    }
    
    let shared_flags = settings::Flags::new(flag_builder);
    
    let isa = isa::lookup(triple.clone())
        .map_err(|e| CraneliftError::ModuleCreation(format!("Failed to lookup ISA: {e}")))?
        .finish(shared_flags)
        .map_err(|e| CraneliftError::ModuleCreation(format!("Failed to create ISA: {e}")))?;
    
    let builder = ObjectBuilder::new(
        isa,
        "geometra_module",
        default_libcall_names(),
    ).map_err(|e| CraneliftError::ModuleCreation(format!("Failed to create ObjectBuilder: {e}")))?;
    
    let module = ObjectModule::new(builder);
    let context = Context::new();
    Ok((module, context))
}

/// Emit a complete MIR module as Cranelift IR
fn emit_mir_module(
    mut module: ObjectModule,
    _context: Context,
    mir: &MirModule,
    target: &TargetMachineDescriptor,
) -> Result<Vec<u8>, CraneliftError> {
    // Function signature: fn geometra_execute(*const Multivector, u32, *mut Multivector, u32)
    let mut sig = module.make_signature();
    sig.params.push(AbiParam::new(types::I64));  // input pointer
    sig.params.push(AbiParam::new(types::I32));  // input count
    sig.params.push(AbiParam::new(types::I64));  // output pointer
    sig.params.push(AbiParam::new(types::I32));  // output count
    
    let func_id = module.declare_function("geometra_execute", Linkage::Export, &sig)
        .map_err(|e| CraneliftError::FunctionDefinition(format!("Failed to declare function: {}", e)))?;
    
    let mut func = Function::new();
    func.signature = sig;
    func.name = UserFuncName::user(0, 0);
    
    let mut fb = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut func, &mut fb);
    
    let entry_block = builder.create_block();
    builder.append_block_params_for_function_params(entry_block);
    builder.switch_to_block(entry_block);
    builder.seal_block(entry_block);
    
    // Function parameters
    let input_ptr = builder.block_params(entry_block)[0];
    let _input_count = builder.block_params(entry_block)[1];
    let output_ptr = builder.block_params(entry_block)[2];
    let _output_count = builder.block_params(entry_block)[3];
    
    // Value mapping: MIR ValueId -> Cranelift Value
    let mut value_map: HashMap<ValueId, Value> = HashMap::new();
    
    // Process MIR blocks in order
    for block in &mir.blocks {
        // Lower MIR ops
        for op in &block.ops {
            emit_mir_op(&mut builder, &mut value_map, op, input_ptr, output_ptr, target)
                .map_err(|e| CraneliftError::FunctionDefinition(e))?;
        }
    }
    
    builder.ins().return_(&[]);
    builder.finalize();
    
    // Compile function
    let mut compile_context = Context::new();
    compile_context.func = func;
    module.define_function(func_id, &mut compile_context)
        .map_err(|e| CraneliftError::FunctionDefinition(format!("Failed to define function: {}", e)))?;
    
    // Finalize module and extract machine code
    let product = module.finish();
    let obj = product.emit().map_err(|e| CraneliftError::Emission(format!("Failed to emit object: {}", e)))?;
    
    Ok(obj)
}

/// Emit a single MIR operation as Cranelift IR
fn emit_mir_op(
    builder: &mut FunctionBuilder,
    value_map: &mut HashMap<ValueId, Value>,
    op: &MirOp,
    input_ptr: Value,
    output_ptr: Value,
    target: &TargetMachineDescriptor,
) -> Result<(), String> {
    use crate::ir::mir::MirOp;
    
    match op {
        MirOp::Fma { dst, a, b, c, pred } => {
            let a_val = get_or_load_value(builder, value_map, *a)?;
            let b_val = get_or_load_value(builder, value_map, *b)?;
            let c_val = get_or_load_value(builder, value_map, *c)?;
            
            // FMA: dst = a * b + c (AVX2: vfmadd231ps, AVX-512: vfmadd231ps with opmask)
            let fma = builder.ins().fma(a_val, b_val, c_val);
            value_map.insert(*dst, fma);
            
            // Handle predication if present
            if let Some(pred_val) = pred {
                let pred_cranelift = get_or_load_value(builder, value_map, *pred_val)?;
                // Predicated FMA would require blend/select - simplified for now
                let _ = pred_cranelift;
            }
        }
        MirOp::Add { dst, a, b, pred } => {
            let a_val = get_or_load_value(builder, value_map, *a)?;
            let b_val = get_or_load_value(builder, value_map, *b)?;
            let add = builder.ins().fadd(a_val, b_val);
            value_map.insert(*dst, add);
        }
        MirOp::Sub { dst, a, b, pred } => {
            let a_val = get_or_load_value(builder, value_map, *a)?;
            let b_val = get_or_load_value(builder, value_map, *b)?;
            let sub = builder.ins().fsub(a_val, b_val);
            value_map.insert(*dst, sub);
        }
        MirOp::Mul { dst, a, b, pred } => {
            let a_val = get_or_load_value(builder, value_map, *a)?;
            let b_val = get_or_load_value(builder, value_map, *b)?;
            let mul = builder.ins().fmul(a_val, b_val);
            value_map.insert(*dst, mul);
        }
        MirOp::Load { dst, src, offset, space, align } => {
            let src_val = get_or_load_value(builder, value_map, *src)?;
            let addr_val = builder.ins().iadd_imm(src_val, *offset as i64);
            
            // Use aligned memory flags if alignment > 0
            let mut mem_flags = MemFlags::new();
            if *align > 0 {
                mem_flags = mem_flags.with_aligned();
            }
            
            // For CPU targets, all loads are from Global (input buffer)
            // For GPU, would handle SharedWorkgroup differently
            let load = builder.ins().load(types::F32X4, mem_flags, addr_val, 0);
            value_map.insert(*dst, load);
        }
        MirOp::Store { src, dst, offset, space, align } => {
            let src_val = get_or_load_value(builder, value_map, *src)?;
            let dst_val = get_or_load_value(builder, value_map, *dst)?;
            let addr_val = builder.ins().iadd_imm(dst_val, *offset as i64);
            
            let mut mem_flags = MemFlags::new();
            if *align > 0 {
                mem_flags = mem_flags.with_aligned();
            }
            
            builder.ins().store(mem_flags, src_val, addr_val, 0);
        }
        MirOp::Select { dst, cond, then_val, else_val } => {
            let cond_val = get_or_load_value(builder, value_map, *cond)?;
            let then_v = get_or_load_value(builder, value_map, *then_val)?;
            let else_v = get_or_load_value(builder, value_map, *else_val)?;
            
            // Select: dst = cond ? then_val : else_val
            // Cranelift uses bitselect for vectors
            let select = builder.ins().bitselect(cond_val, then_v, else_v);
            value_map.insert(*dst, select);
        }
        MirOp::ConstVector { dst, value } => {
            // Materialize constant f32x4 using constant pool
            // Convert Vec<f32> to 16 bytes (little-endian)
            let mut bytes = [0u8; 16];
            for (i, &f) in value.iter().enumerate().take(4) {
                let f_bytes = f.to_le_bytes();
                bytes[i*4..(i+1)*4].copy_from_slice(&f_bytes);
            }
            let const_data = cranelift_codegen::ir::ConstantData::from(bytes.as_slice());
            let constant = builder.func.dfg.constants.insert(const_data);
            let v = builder.ins().vconst(types::F32X4, constant);
            value_map.insert(*dst, v);
        }
        MirOp::ConstScalar { dst, value } => {
            let scalar = builder.ins().f32const(*value);
            // Broadcast to vector if needed - create zero vector constant separately
            let zero_data = cranelift_codegen::ir::ConstantData::from([0u8; 16].as_slice());
            let zero_const = builder.func.dfg.constants.insert(zero_data);
            let zero = builder.ins().vconst(types::F32X4, zero_const);
            let v = builder.ins().insertlane(zero, scalar, 0);
            value_map.insert(*dst, v);
        }
        MirOp::GeomProd { dst, a, b } => {
            // GeomProd lowers to a sequence of FMA operations
            // For now, emit as a single FMA (placeholder - full expansion would be 40+ FMAs)
            let a_val = get_or_load_value(builder, value_map, *a)?;
            let b_val = get_or_load_value(builder, value_map, *b)?;
            let zero = get_or_create_zero(builder, value_map)?;
            let fma = builder.ins().fma(a_val, b_val, zero);
            value_map.insert(*dst, fma);
        }
        MirOp::Sandwich { dst, motor, target } => {
            // Sandwich = motor * target * motor_rev
            // Lowers to 2 GeomProd operations
            let motor_val = get_or_load_value(builder, value_map, *motor)?;
            let target_val = get_or_load_value(builder, value_map, *target)?;
            let zero = get_or_create_zero(builder, value_map)?;
            
            // First: motor * target
            let temp = builder.ins().fma(motor_val, target_val, zero);
            // Second: temp * motor_rev (for simplicity, use motor again)
            let result = builder.ins().fma(temp, motor_val, zero);
            value_map.insert(*dst, result);
        }
        // Unsupported ops for CPU SIMD
        MirOp::ParallelFor { .. }
        | MirOp::WarpTile { .. }
        | MirOp::SimdBlock { .. }
        | MirOp::Barrier { .. }
        | MirOp::TransposeAoSToSoA { .. }
        | MirOp::TransposeSoAToAoS { .. }
        | MirOp::WarpTile { .. }
        | MirOp::Wedge { .. }
        | MirOp::Vee { .. }
        | MirOp::Project { .. }
        | MirOp::Reject { .. }
        | MirOp::IntersectPlanes { .. }
        | MirOp::IntersectSphereSphere { .. } => {
            return Err(format!("Operation {:?} not supported in Cranelift backend", op));
        }
    }
    Ok(())
}

/// Get value from map, or create zero if INVALID equivalent
fn get_or_load_value(
    builder: &mut FunctionBuilder,
    value_map: &mut HashMap<ValueId, Value>,
    value_id: ValueId,
) -> Result<Value, String> {
    if let Some(val) = value_map.get(&value_id) {
        Ok(*val)
    } else {
        Err(format!("Value {:?} not found in value map", value_id))
    }
}

/// Get or create zero vector constant
fn get_or_create_zero(
    builder: &mut FunctionBuilder,
    value_map: &mut HashMap<ValueId, Value>,
) -> Result<Value, String> {
    // Use a special key for zero constant
    let zero_key = ValueId(u32::MAX);
    if let Some(val) = value_map.get(&zero_key) {
        return Ok(*val);
    }
    
    let zero_data = cranelift_codegen::ir::ConstantData::from([0u8; 16].as_slice());
    // Insert constant first, then create vconst separately to avoid double borrow
    let zero_const = builder.func.dfg.constants.insert(zero_data);
    let zero = builder.ins().vconst(types::F32X4, zero_const);
    value_map.insert(zero_key, zero);
    Ok(zero)
}

/// Select vector type based on target SIMD width
fn vector_type_for_target(target: &TargetMachineDescriptor) -> types::Type {
    match target.simd_width_bits {
        128 => types::F32X4,   // NEON / SSE
        256 => types::F32X4,   // AVX2 (YMM registers hold 4xf32)
        512 => types::F32X8,   // AVX-512 (ZMM registers hold 8xf32)
        _ => types::F32X4,     // Default
    }
}

// ========================================================================
// Legacy compatibility functions
// ========================================================================

/// Emit x86_64 machine code from ClassicalIR (legacy API)
pub fn emit_x86_64(classical_ir: &crate::ir::ClassicalIR) -> Result<Vec<u8>, String> {
    // For backwards compatibility, create a minimal MIR from ClassicalIR
    // and use the new pipeline
    let mir = classical_to_mir(classical_ir)?;
    let target = TargetMachineDescriptor::x86_64_avx2();
    
    let mut emitter = CraneliftEmitter;
    emitter.emit_module(&mir, &target).map_err(|e| e.to_string())
}

/// Emit x86_64 assembly from ClassicalIR (legacy API)
pub fn emit_x86_64_asm(classical_ir: &crate::ir::ClassicalIR) -> Result<String, String> {
    let mir = classical_to_mir(classical_ir)?;
    let target = TargetMachineDescriptor::x86_64_avx2();
    
    let mut emitter = CraneliftEmitter;
    let obj = emitter.emit_module(&mir, &target).map_err(|e| e.to_string())?;
    
    Ok(format!("; Assembly emission not fully implemented\n; Object size: {} bytes", obj.len()))
}

/// Execute machine code via JIT (legacy API - takes ClassicalIR)
pub fn execute_code(code: &[u8], classical_ir: &crate::ir::ClassicalIR) -> Result<(), String> {
    // Delegate to the existing implementation via public re-export
    crate::ir::execute_code(code, classical_ir)
}

/// Execute machine code via JIT (new API - takes MIR)
pub fn execute_code_mir(code: &[u8], mir: &crate::ir::mir::MirModule) -> Result<(), String> {
    // Build a ClassicalIR from the MIR module so execute_code has
    // accurate information about the operations for buffer preparation.
    let classical_ir = mir_to_classical_ir(mir);
    crate::ir::execute_code(code, &classical_ir)
}

/// Convert a MIR module to a ClassicalIR for legacy execute_code compatibility.
fn mir_to_classical_ir(mir: &crate::ir::mir::MirModule) -> crate::ir::ClassicalIR {
    use crate::ir::ClassicalOp;
    use crate::ir::Reg;

    let mut ir = crate::ir::ClassicalIR::new();

    for block in &mir.blocks {
        for op in &block.ops {
            match op {
                crate::ir::mir::MirOp::Fma { dst, a, b, c, .. } => {
                    ir.ops.push(ClassicalOp::Fma {
                        dst: Reg(dst.0 as u8),
                        a: Reg(a.0 as u8),
                        b: Reg(b.0 as u8),
                        c: Reg(c.0 as u8),
                    });
                }
                crate::ir::mir::MirOp::Add { dst, a, b, .. } => {
                    ir.ops.push(ClassicalOp::Add {
                        dst: Reg(dst.0 as u8),
                        a: Reg(a.0 as u8),
                        b: Reg(b.0 as u8),
                    });
                }
                crate::ir::mir::MirOp::Sub { dst, a, b, .. } => {
                    ir.ops.push(ClassicalOp::Sub {
                        dst: Reg(dst.0 as u8),
                        a: Reg(a.0 as u8),
                        b: Reg(b.0 as u8),
                    });
                }
                crate::ir::mir::MirOp::Mul { dst, a, b, .. } => {
                    ir.ops.push(ClassicalOp::Mul {
                        dst: Reg(dst.0 as u8),
                        a: Reg(a.0 as u8),
                        b: Reg(b.0 as u8),
                    });
                }
                crate::ir::mir::MirOp::Load { dst, .. } => {
                    ir.ops.push(ClassicalOp::Load {
                        dst: Reg(dst.0 as u8),
                        addr: 0,
                    });
                }
                crate::ir::mir::MirOp::Store { src, .. } => {
                    ir.ops.push(ClassicalOp::Store {
                        src: Reg(src.0 as u8),
                        addr: 0,
                    });
                }
                crate::ir::mir::MirOp::ConstVector { dst, value, .. } => {
                    let mut arr = [0.0f32; 4];
                    for (i, v) in value.iter().enumerate().take(4) {
                        arr[i] = *v;
                    }
                    ir.ops.push(ClassicalOp::Const {
                        dst: Reg(dst.0 as u8),
                        val: arr,
                    });
                }
                _ => {
                    // Skip ops without a direct ClassicalIR equivalent
                }
            }
        }
    }

    ir
}

/// Convert ClassicalIR to minimal MIR for legacy compatibility
fn classical_to_mir(classical_ir: &crate::ir::ClassicalIR) -> Result<MirModule, String> {
    use crate::ir::mir::{MirModule, MirBlock, MirTerminator, ValueId, BlockId, MirType, MemorySpace};
    use crate::target::TargetMachineDescriptor;
    use std::collections::HashMap;
    
    let mut mir = MirModule {
        blocks: Vec::new(),
        entry: BlockId(0),
        value_types: HashMap::new(),
        value_spaces: HashMap::new(),
        target: TargetMachineDescriptor::x86_64_avx2(),
    };
    
    // Create a single block with all ClassicalIR ops converted
    let mut block = MirBlock {
        id: BlockId(0),
        ops: Vec::new(),
        terminator: Some(MirTerminator::Return(None)),
    };
    
    // Map ClassicalIR ops to MIR ops
    for op in &classical_ir.ops {
        // This is a simplified conversion - full implementation would be more complex
        use crate::ir::ClassicalOp;
        match op {
            ClassicalOp::Fma { dst, a, b, c } => {
                block.ops.push(crate::ir::mir::MirOp::Fma {
                    dst: ValueId(dst.0 as u32),
                    a: ValueId(a.0 as u32),
                    b: ValueId(b.0 as u32),
                    c: ValueId(c.0 as u32),
                    pred: None,
                });
            }
            ClassicalOp::Add { dst, a, b } => {
                block.ops.push(crate::ir::mir::MirOp::Add {
                    dst: ValueId(dst.0 as u32),
                    a: ValueId(a.0 as u32),
                    b: ValueId(b.0 as u32),
                    pred: None,
                });
            }
            ClassicalOp::Sub { dst, a, b } => {
                block.ops.push(crate::ir::mir::MirOp::Sub {
                    dst: ValueId(dst.0 as u32),
                    a: ValueId(a.0 as u32),
                    b: ValueId(b.0 as u32),
                    pred: None,
                });
            }
            ClassicalOp::Mul { dst, a, b } => {
                block.ops.push(crate::ir::mir::MirOp::Mul {
                    dst: ValueId(dst.0 as u32),
                    a: ValueId(a.0 as u32),
                    b: ValueId(b.0 as u32),
                    pred: None,
                });
            }
            ClassicalOp::Shuffle { dst, src, mask } => {
                // Shuffle not directly supported in MIR yet
            }
            ClassicalOp::Load { dst, addr } => {
                block.ops.push(crate::ir::mir::MirOp::Load {
                    dst: ValueId(dst.0 as u32),
                    src: ValueId(0), // Placeholder
                    offset: *addr,
                    space: crate::ir::mir::MemorySpace::Global,
                    align: 16,
                });
            }
            ClassicalOp::Store { src, addr } => {
                block.ops.push(crate::ir::mir::MirOp::Store {
                    src: ValueId(src.0 as u32),
                    dst: ValueId(0), // Placeholder
                    offset: *addr,
                    space: crate::ir::mir::MemorySpace::Global,
                    align: 16,
                });
            }
            ClassicalOp::Const { dst, val } => {
                block.ops.push(crate::ir::mir::MirOp::ConstVector {
                    dst: ValueId(dst.0 as u32),
                    value: val.to_vec(),
                });
            }
            ClassicalOp::Nop => {
                // Skip
            }
        }
    }
    
    // Register value types for all referenced registers
    let mut used_regs = std::collections::HashSet::new();
    for op in &classical_ir.ops {
        use crate::ir::ClassicalOp;
        match op {
            ClassicalOp::Fma { dst, a, b, c } => {
                used_regs.insert(dst.0);
                used_regs.insert(a.0);
                used_regs.insert(b.0);
                used_regs.insert(c.0);
            }
            ClassicalOp::Add { dst, a, b } => {
                used_regs.insert(dst.0);
                used_regs.insert(a.0);
                used_regs.insert(b.0);
            }
            ClassicalOp::Sub { dst, a, b } => {
                used_regs.insert(dst.0);
                used_regs.insert(a.0);
                used_regs.insert(b.0);
            }
            ClassicalOp::Mul { dst, a, b } => {
                used_regs.insert(dst.0);
                used_regs.insert(a.0);
                used_regs.insert(b.0);
            }
            ClassicalOp::Load { dst, .. } => {
                used_regs.insert(dst.0);
            }
            ClassicalOp::Store { src, .. } => {
                used_regs.insert(src.0);
            }
            ClassicalOp::Const { dst, .. } => {
                used_regs.insert(dst.0);
            }
            _ => {}
        }
    }
    
    // Add at least one block even if empty
    let mut block = crate::ir::mir::MirBlock {
        id: crate::ir::mir::BlockId(0),
        ops: Vec::new(),
        terminator: Some(crate::ir::mir::MirTerminator::Return(None)),
    };
    
    // Only add ops if there are any
    if !classical_ir.ops.is_empty() {
        block.ops = Vec::new(); // Will be filled below
    }
    
    mir.blocks.push(block);
    
    // Rebuild the block with ops
    let mut final_block = crate::ir::mir::MirBlock {
        id: crate::ir::mir::BlockId(0),
        ops: Vec::new(),
        terminator: Some(crate::ir::mir::MirTerminator::Return(None)),
    };
    
    // Re-map ops
    for op in &classical_ir.ops {
        use crate::ir::ClassicalOp;
        match op {
            ClassicalOp::Fma { dst, a, b, c } => {
                final_block.ops.push(crate::ir::mir::MirOp::Fma {
                    dst: ValueId(dst.0 as u32),
                    a: ValueId(a.0 as u32),
                    b: ValueId(b.0 as u32),
                    c: ValueId(c.0 as u32),
                    pred: None,
                });
            }
            ClassicalOp::Add { dst, a, b } => {
                final_block.ops.push(crate::ir::mir::MirOp::Add {
                    dst: ValueId(dst.0 as u32),
                    a: ValueId(a.0 as u32),
                    b: ValueId(b.0 as u32),
                    pred: None,
                });
            }
            ClassicalOp::Const { dst, val } => {
                final_block.ops.push(crate::ir::mir::MirOp::ConstVector {
                    dst: ValueId(dst.0 as u32),
                    value: val.to_vec(),
                });
            }
            _ => {}
        }
    }
    
    mir.blocks.clear();
    mir.blocks.push(final_block);
    
    // Register value types for all referenced registers
    for reg in 0..32 {
        mir.value_types.insert(ValueId(reg), crate::ir::mir::MirType::Vector { lanes: 4, elem_bits: 32 });
        mir.value_spaces.insert(ValueId(reg), crate::ir::mir::MemorySpace::Global);
    }
    
    Ok(mir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::TargetMachineDescriptor;
    use crate::ir::mir::{MirModule, MirBlock, MirOp, ValueId, BlockId, MirType, MemorySpace, MirTerminator};
    use std::collections::HashMap;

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
        // Note: execute_code will fail for empty input since it needs valid ELF
        let result = emit_x86_64(&crate::ir::ClassicalIR::new());
        assert!(result.is_ok(), "emit_x86_64 failed: {:?}", result.err());

        let result = emit_x86_64_asm(&crate::ir::ClassicalIR::new());
        assert!(result.is_ok(), "emit_x86_64_asm failed: {:?}", result.err());

        // execute_code requires valid ELF input, so test with non-empty code
        // For now, just verify the function compiles and runs without panic
        let _ = execute_code(&[], &crate::ir::ClassicalIR::new());
    }

    #[test]
    fn test_cranelift_module_creation() {
        let target = TargetMachineDescriptor::x86_64_avx2();
        let result = create_module(&target);
        assert!(result.is_ok());
    }

    #[test]
    fn test_emit_simple_mir() {
        let mut mir = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
            value_spaces: HashMap::new(),
            target: TargetMachineDescriptor::x86_64_avx2(),
        };
        
        // Add a simple block with a const
        let mut block = MirBlock {
            id: BlockId(0),
            ops: vec![
                MirOp::ConstVector { dst: ValueId(0), value: vec![1.0, 2.0, 3.0, 4.0] },
            ],
            terminator: Some(MirTerminator::Return(None)),
        };
        
        mir.value_types.insert(ValueId(0), MirType::Vector { lanes: 4, elem_bits: 32 });
        mir.value_spaces.insert(ValueId(0), MemorySpace::Global);
        mir.blocks.push(block);
        
        let target = TargetMachineDescriptor::x86_64_avx2();
        let mut emitter = CraneliftEmitter;
        let result = emitter.emit_module(&mir, &target);
        assert!(result.is_ok());
    }

    #[test]
    fn test_cranelift_verification() {
        // Emit a simple MIR module and verify the generated Cranelift IR
        let mut mir = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
            value_spaces: HashMap::new(),
            target: TargetMachineDescriptor::x86_64_avx2(),
        };
        
        let mut block = MirBlock {
            id: BlockId(0),
            ops: vec![
                MirOp::ConstVector { dst: ValueId(0), value: vec![1.0, 2.0, 3.0, 4.0] },
                MirOp::ConstVector { dst: ValueId(1), value: vec![5.0, 6.0, 7.0, 8.0] },
                MirOp::Fma { dst: ValueId(2), a: ValueId(0), b: ValueId(1), c: ValueId(0), pred: None },
            ],
            terminator: Some(MirTerminator::Return(None)),
        };
        
        mir.value_types.insert(ValueId(0), MirType::Vector { lanes: 4, elem_bits: 32 });
        mir.value_types.insert(ValueId(1), MirType::Vector { lanes: 4, elem_bits: 32 });
        mir.value_types.insert(ValueId(2), MirType::Vector { lanes: 4, elem_bits: 32 });
        mir.value_spaces.insert(ValueId(0), MemorySpace::Global);
        mir.value_spaces.insert(ValueId(1), MemorySpace::Global);
        mir.value_spaces.insert(ValueId(2), MemorySpace::Global);
        mir.blocks.push(block);
        
        let target = TargetMachineDescriptor::x86_64_avx2();
        let mut emitter = CraneliftEmitter;
        let obj = emitter.emit_module(&mir, &target).unwrap();
        
        // Verify the emitted object is valid ELF
        assert!(!obj.is_empty());
        
        // Verify it has ELF magic number
        assert_eq!(&obj[0..4], &[0x7f, b'E', b'L', b'F']);
        
        // TODO: Full Cranelift verification would require parsing the object
        // and running cranelift_codegen::verify_function on each function
    }
}
