// Cranelift backend — emits machine code from MIR for multiple target architectures
// Supports x86_64, aarch64, riscv64 via Cranelift 0.109 target ISA

use crate::codegen::{BackendEmitter, BackendValidationError, TargetFeatures};
use crate::ir::mir::{MirModule, MirOp, MirBlock, MemorySpace, ParallelismKind, ValueId, BlockId, MirType};
use crate::target::{ExecutionModel, TargetMachineDescriptor};
use crate::ir::multivector::Multivector;
use cranelift::prelude::*;
use cranelift_module::{Module, Linkage, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};
use cranelift::codegen::ir::{Function, InstBuilder, MemFlags, types, UserFuncName};
use cranelift_codegen::Context;
use cranelift::codegen::settings::{self, Configurable};
use cranelift::codegen::isa::{self, TargetIsa};
use std::collections::HashMap;
use std::error::Error;
use std::fmt as std_fmt;
use std::io::Read;
use target_lexicon::Triple;
use byteorder::{LittleEndian, ReadBytesExt};
use std::io::Cursor;
use std::sync::Arc;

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

        let (cranelift_module, context, isa) = create_module(target)?;
        let obj = emit_mir_module(cranelift_module, context, module, target, &isa)?;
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

impl CraneliftEmitter {
    /// Emit human-readable assembly for debugging
    pub fn emit_assembly(
        &mut self,
        module: &MirModule,
        target: &TargetMachineDescriptor,
    ) -> Result<String, CraneliftError> {
        self.validate_module(module, target)?;

        let (cranelift_module, context, isa) = create_module(target)?;
        let obj = emit_mir_module(cranelift_module, context, module, target, &isa)?;
        
        // Extract .text section and format as assembly
        let text_section = extract_text_section(&obj)?;
        Ok(format_assembly(&text_section))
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

impl std_fmt::Display for CraneliftError {
    fn fmt(&self, f: &mut std_fmt::Formatter<'_>) -> std_fmt::Result {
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

/// Create Cranelift module configured for the target using target.build_isa()
fn create_module(target: &TargetMachineDescriptor) -> Result<(ObjectModule, Context, Arc<dyn TargetIsa>), CraneliftError> {
    // Build ISA from target descriptor
    let isa = target.build_isa()
        .map_err(|e| CraneliftError::ModuleCreation(format!("Failed to build ISA: {e}")))?;
    
    let builder = ObjectBuilder::new(
        isa.clone(),
        "geometra_module",
        default_libcall_names(),
    ).map_err(|e| CraneliftError::ModuleCreation(format!("Failed to create ObjectBuilder: {e}")))?;
    
    let module = ObjectModule::new(builder);
    let context = Context::new();
    Ok((module, context, isa))
}

/// Emit a complete MIR module as Cranelift IR
fn emit_mir_module(
    mut module: ObjectModule,
    _context: Context,
    mir: &MirModule,
    target: &TargetMachineDescriptor,
    isa: &Arc<dyn TargetIsa>,
) -> Result<Vec<u8>, CraneliftError> {
    // Function signature: fn geometra_execute(*const Multivector, u32, *mut Multivector, u32)
    // Use target ISA's pointer type and default calling convention
    let ptr_type = isa.pointer_type();
    let call_conv = isa.default_call_conv();
    
    let mut sig = module.make_signature();
    sig.call_conv = call_conv;
    sig.params.push(AbiParam::new(ptr_type)); // input pointer
    sig.params.push(AbiParam::new(types::I32));  // input count
    sig.params.push(AbiParam::new(ptr_type)); // output pointer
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
    
    // Value mapping: MIR ValueId -> Cranelift Value (F32X4)
    // For multivectors, we use 4 consecutive ValueIds: base, base+1, base+2, base+3
    // corresponding to s_v, v0_b, b2_t, t_ps components
    let mut value_map: HashMap<ValueId, Value> = HashMap::new();
    
    // Build block lookup for recursive processing
    let block_map: HashMap<BlockId, &MirBlock> = mir.blocks.iter().map(|b| (b.id, b)).collect();
    
    // Recursive function to emit a block and its nested blocks
    fn emit_block(
        builder: &mut FunctionBuilder,
        value_map: &mut HashMap<ValueId, Value>,
        block: &MirBlock,
        block_map: &HashMap<BlockId, &MirBlock>,
        input_ptr: Value,
        output_ptr: Value,
        target: &TargetMachineDescriptor,
    ) -> Result<(), String> {
        for op in &block.ops {
            use crate::ir::mir::MirOp;
            match op {
                MirOp::SimdBlock { body, .. } => {
                    // CPU: Recursively emit the SimdBlock body
                    if let Some(inner_block) = block_map.get(body) {
                        emit_block(builder, value_map, inner_block, block_map, input_ptr, output_ptr, target)?;
                    }
                }
                MirOp::WarpTile { .. } | MirOp::ParallelFor { .. } | MirOp::Barrier { .. } => {
                    // GPU-only constructs - skip for Cranelift backend
                    continue;
                }
                _ => {
                    emit_mir_op(builder, value_map, op, input_ptr, output_ptr, target)?;
                }
            }
        }
        Ok(())
    }
    
    // Emit entry block (and recursively any nested blocks)
    if let Some(entry_block) = block_map.get(&mir.entry) {
        emit_block(&mut builder, &mut value_map, entry_block, &block_map, input_ptr, output_ptr, target)
            .map_err(|e| CraneliftError::FunctionDefinition(e))?;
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
    
    // Helper: load all 4 components of a multivector (base, base+1, base+2, base+3)
    fn load_mv(
        builder: &mut FunctionBuilder,
        value_map: &mut HashMap<ValueId, Value>,
        base: ValueId,
    ) -> Result<[Value; 4], String> {
        Ok([
            get_or_load_value(builder, value_map, base)?,
            get_or_load_value(builder, value_map, ValueId(base.0 + 1))?,
            get_or_load_value(builder, value_map, ValueId(base.0 + 2))?,
            get_or_load_value(builder, value_map, ValueId(base.0 + 3))?,
        ])
    }
    
    // Helper: store 4 components of a multivector
    fn store_mv(
        value_map: &mut HashMap<ValueId, Value>,
        base: ValueId,
        components: [Value; 4],
    ) {
        value_map.insert(base, components[0]);
        value_map.insert(ValueId(base.0 + 1), components[1]);
        value_map.insert(ValueId(base.0 + 2), components[2]);
        value_map.insert(ValueId(base.0 + 3), components[3]);
    }
    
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
                let _pred_cranelift = get_or_load_value(builder, value_map, *pred_val)?;
                // Predicated FMA would require blend/select - simplified for now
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
        MirOp::Load { dst, src, offset, space: _, align } => {
            let src_val = get_or_load_value(builder, value_map, *src)?;
            let addr_val = builder.ins().iadd_imm(src_val, *offset as i64);
            
            // Use aligned memory flags if alignment > 0
            let mut mem_flags = MemFlags::new();
            if *align > 0 {
                mem_flags = mem_flags.with_aligned();
            }
            
            let vec_type = vector_type_for_target(target);
            let load = builder.ins().load(vec_type, mem_flags, addr_val, 0);
            value_map.insert(*dst, load);
        }
        MirOp::Store { src, dst, offset, space: _, align } => {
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
            let select = builder.ins().bitselect(cond_val, then_v, else_v);
            value_map.insert(*dst, select);
        }
        MirOp::ConstVector { dst, value } => {
            // Materialize constant multivector: 16 components -> 4 F32X4 values
            // Store at dst, dst+1, dst+2, dst+3 for s_v, v0_b, b2_t, t_ps
            if value.len() != 16 {
                return Err(format!("ConstVector expects 16 components, got {}", value.len()));
            }
            let vec_type = vector_type_for_target(target);
            for lane in 0..4 {
                let mut bytes = [0u8; 16];
                for i in 0..4 {
                    let f = value[lane * 4 + i];
                    let f_bytes = f.to_le_bytes();
                    bytes[i*4..(i+1)*4].copy_from_slice(&f_bytes);
                }
                let const_data = cranelift_codegen::ir::ConstantData::from(bytes.as_slice());
                let constant = builder.func.dfg.constants.insert(const_data);
                let v = builder.ins().vconst(vec_type, constant);
                value_map.insert(ValueId(dst.0 + lane as u32), v);
            }
        }
        MirOp::ConstScalar { dst, value } => {
            let scalar = builder.ins().f32const(*value);
            let zero_data = cranelift_codegen::ir::ConstantData::from([0u8; 16].as_slice());
            let zero_const = builder.func.dfg.constants.insert(zero_data);
            let vec_type = vector_type_for_target(target);
            let zero = builder.ins().vconst(vec_type, zero_const);
            let v = builder.ins().insertlane(zero, scalar, 0);
            value_map.insert(*dst, v);
        }
        MirOp::GeomProd { dst, a, b } => {
            // GeomProd: component-wise product for now (simplified from full 16x16)
            // Load all 4 components of a and b
            let a_comps = load_mv(builder, value_map, *a)?;
            let b_comps = load_mv(builder, value_map, *b)?;
            
            // Component-wise product (simplified from full geometric product)
            let mut result = [a_comps[0]; 4];
            for i in 0..4 {
                result[i] = builder.ins().fmul(a_comps[i], b_comps[i]);
            }
            store_mv(value_map, *dst, result);
        }
        MirOp::Wedge { dst, a, b } => {
            // Wedge: antisymmetric product (simplified)
            let a_comps = load_mv(builder, value_map, *a)?;
            let b_comps = load_mv(builder, value_map, *b)?;
            let mut result = [a_comps[0]; 4]; // Will be overwritten
            for i in 0..4 {
                let next = (i + 1) % 4;
                let term1 = builder.ins().fmul(a_comps[i], b_comps[next]);
                let term2 = builder.ins().fmul(a_comps[next], b_comps[i]);
                result[i] = builder.ins().fsub(term1, term2);
            }
            store_mv(value_map, *dst, result);
        }
        MirOp::Vee { dst, a, b } => {
            // Vee: regressive product via duality (simplified as component-wise product)
            let a_comps = load_mv(builder, value_map, *a)?;
            let b_comps = load_mv(builder, value_map, *b)?;
            let mut result = [a_comps[0]; 4];
            for i in 0..4 {
                result[i] = builder.ins().fmul(a_comps[i], b_comps[i]);
            }
            store_mv(value_map, *dst, result);
        }
        MirOp::Project { dst, target, onto } => {
            // Project: target ⌋ onto = (target * onto_reverse).grade(0..3)
            // Simplified: component-wise product
            let target_comps = load_mv(builder, value_map, *target)?;
            let onto_comps = load_mv(builder, value_map, *onto)?;
            let mut result = [target_comps[0]; 4];
            for i in 0..4 {
                result[i] = builder.ins().fmul(target_comps[i], onto_comps[i]);
            }
            store_mv(value_map, *dst, result);
        }
        MirOp::Reject { dst, target, from } => {
            // Reject: target - Project(target, from)
            let target_comps = load_mv(builder, value_map, *target)?;
            let from_comps = load_mv(builder, value_map, *from)?;
            let mut result = [target_comps[0]; 4];
            for i in 0..4 {
                let proj = builder.ins().fmul(target_comps[i], from_comps[i]);
                result[i] = builder.ins().fsub(target_comps[i], proj);
            }
            store_mv(value_map, *dst, result);
        }
        MirOp::IntersectPlanes { dst, a, b } => {
            // IntersectPlanes: meet of two planes (simplified)
            let a_comps = load_mv(builder, value_map, *a)?;
            let b_comps = load_mv(builder, value_map, *b)?;
            let mut result = [a_comps[0]; 4];
            for i in 0..4 {
                result[i] = builder.ins().fmul(a_comps[i], b_comps[i]);
            }
            store_mv(value_map, *dst, result);
        }
        MirOp::IntersectSphereSphere { dst, a, b } => {
            // Sphere-sphere intersection: scalar result
            let a_comps = load_mv(builder, value_map, *a)?;
            let b_comps = load_mv(builder, value_map, *b)?;
            // Simplified: scalar product of first components
            let result = builder.ins().fmul(a_comps[0], b_comps[0]);
            // Store scalar in dst[0], zeros elsewhere
            let zero = get_or_create_zero(builder, value_map, target)?;
            let mut result_comps = [a_comps[0]; 4];
            result_comps[0] = result;
            result_comps[1] = zero;
            result_comps[2] = zero;
            result_comps[3] = zero;
            store_mv(value_map, *dst, result_comps);
        }
        MirOp::RedundancyMetric { dst, motor } => {
            // |motor|^2 = dir·dir + mom·mom
            // motor: dir in comps[0], mom in comps[3]
            let motor_comps = load_mv(builder, value_map, *motor)?;
            let dir_sq = builder.ins().fmul(motor_comps[0], motor_comps[0]);
            let mom_sq = builder.ins().fmul(motor_comps[3], motor_comps[3]);
            let metric = builder.ins().fadd(dir_sq, mom_sq);
            
            // Store scalar in dst[0], zeros elsewhere
            let zero = get_or_create_zero(builder, value_map, target)?;
            let mut result = [motor_comps[0]; 4];
            result[0] = metric;
            result[1] = zero;
            result[2] = zero;
            result[3] = zero;
            store_mv(value_map, *dst, result);
        }
        MirOp::MotorReverse { dst, motor } => {
            // Motor reverse: negate dual/translation components (v0_b and t_ps)
            let motor_comps = load_mv(builder, value_map, *motor)?;
            let mut result = [motor_comps[0]; 4];
            result[0] = motor_comps[0]; // s_v unchanged
            // v0_b: negate e0 component (lane 0 of v0_b)
            result[1] = builder.ins().fneg(motor_comps[1]);
            result[2] = motor_comps[2]; // b2_t unchanged
            // t_ps: negate e120, e130, e230 (lanes 0,1,2 of t_ps)
            result[3] = builder.ins().fneg(motor_comps[3]);
            store_mv(value_map, *dst, result);
        }
        MirOp::Sandwich { dst, motor, target: target_val } => {
            // Sandwich: M * X * M~
            // 1. Compute M_rev
            let motor_rev_id = ValueId(u32::MAX - 1); // temp register
            emit_mir_op(builder, value_map, &MirOp::MotorReverse { dst: motor_rev_id, motor: *motor }, input_ptr, output_ptr, target)?;
            
            // 2. temp = M * X
            let temp_id = ValueId(u32::MAX - 2);
            emit_mir_op(builder, value_map, &MirOp::GeomProd { dst: temp_id, a: *motor, b: *target_val }, input_ptr, output_ptr, target)?;
            
            // 3. result = temp * M_rev
            emit_mir_op(builder, value_map, &MirOp::GeomProd { dst: *dst, a: temp_id, b: motor_rev_id }, input_ptr, output_ptr, target)?;
        }
        // GPU-only constructs - skip for Cranelift backend
        MirOp::ParallelFor { .. }
        | MirOp::WarpTile { .. }
        | MirOp::SimdBlock { .. }
        | MirOp::Barrier { .. }
        | MirOp::TransposeAoSToSoA { .. }
        | MirOp::TransposeSoAToAoS { .. } => {
            // Skip GPU/memory layout ops
        }
    }
    Ok(())
}

/// Get value from map, or create zero if not found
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
    target: &TargetMachineDescriptor,
) -> Result<Value, String> {
    let zero_key = ValueId(u32::MAX);
    if let Some(val) = value_map.get(&zero_key) {
        return Ok(*val);
    }
    
    let zero_data = cranelift_codegen::ir::ConstantData::from([0u8; 16].as_slice());
    let zero_const = builder.func.dfg.constants.insert(zero_data);
    let vec_type = vector_type_for_target(target);
    let zero = builder.ins().vconst(vec_type, zero_const);
    value_map.insert(zero_key, zero);
    Ok(zero)
}

/// Select vector type based on target SIMD width
/// Get the vector type for the target, capped at 128-bit (F32X4, F64X2, I32X4)
fn vector_type_for_target(target: &TargetMachineDescriptor) -> types::Type {
    // Cap at 128-bit vectors regardless of target SIMD width
    // AVX2 uses YMM (256-bit) but Cranelift represents as 128-bit lanes
    // AVX-512 uses ZMM (512-bit) but we cap at 128-bit for portability
    types::F32X4
}

/// Get 128-bit integer vector type (I32X4)
#[allow(dead_code)]
fn int_vector_type_for_target() -> types::Type {
    types::I32X4
}

/// Get 128-bit double vector type (F64X2)
#[allow(dead_code)]
fn double_vector_type_for_target() -> types::Type {
    types::F64X2
}

/// Parse ELF object and extract .text section
fn extract_text_section(elf_bytes: &[u8]) -> Result<Vec<u8>, CraneliftError> {
    let mut cursor = Cursor::new(elf_bytes);
    
    // Helper function to read values with error handling
    macro_rules! read_val {
        ($cursor:expr, $ty:ty) => {
            $cursor.read::<$ty>().map_err(|_| CraneliftError::Emission("Failed to read ELF field".to_string()))?
        };
        ($cursor:expr, $ty:ty, $be:ident) => {
            $cursor.read::<$ty::$be>().map_err(|_| CraneliftError::Emission("Failed to read ELF field".to_string()))?
        };
    }
    
    // Read ELF header
    let magic = cursor.read_u32::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read ELF magic".to_string()))?;
    if magic != 0x464c457f { // ELF magic: 0x7f 'E' 'L' 'F'
        return Err(CraneliftError::Emission("Not a valid ELF file".to_string()));
    }
    
    let class = cursor.read_u8()
        .map_err(|_| CraneliftError::Emission("Failed to read ELF class".to_string()))?;
    if class != 2 { // 64-bit
        return Err(CraneliftError::Emission("Only 64-bit ELF supported".to_string()));
    }
    
    let data_encoding = cursor.read_u8()
        .map_err(|_| CraneliftError::Emission("Failed to read data encoding".to_string()))?;
    if data_encoding != 1 { // Little endian
        return Err(CraneliftError::Emission("Only little-endian ELF supported".to_string()));
    }
    
    let version = cursor.read_u8()
        .map_err(|_| CraneliftError::Emission("Failed to read ELF version".to_string()))?;
    if version != 1 {
        return Err(CraneliftError::Emission("Invalid ELF version".to_string()));
    }
    
    let _osabi = cursor.read_u8()
        .map_err(|_| CraneliftError::Emission("Failed to read OS/ABI".to_string()))?;
    let _abiversion = cursor.read_u8()
        .map_err(|_| CraneliftError::Emission("Failed to read ABI version".to_string()))?;
    let mut pad = [0u8; 7];
    cursor.read_exact(&mut pad)
        .map_err(|_| CraneliftError::Emission("Failed to read padding".to_string()))?;
    
    let _etype = cursor.read_u16::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read ELF type".to_string()))?;
    let _machine = cursor.read_u16::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read machine".to_string()))?;
    let _version = cursor.read_u32::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read ELF version".to_string()))?;
    let _entry = cursor.read_u64::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read entry point".to_string()))?;
    let _phoff = cursor.read_u64::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read program header offset".to_string()))?;
    let shoff = cursor.read_u64::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read section header offset".to_string()))?;
    let _flags = cursor.read_u32::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read flags".to_string()))?;
    let _ehsize = cursor.read_u16::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read ELF header size".to_string()))?;
    let _phentsize = cursor.read_u16::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read program header entry size".to_string()))?;
    let _phnum = cursor.read_u16::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read program header count".to_string()))?;
    let _shentsize = cursor.read_u16::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read section header entry size".to_string()))?;
    let shnum = cursor.read_u16::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read section header count".to_string()))?;
    let shstrndx = cursor.read_u16::<LittleEndian>()
        .map_err(|_| CraneliftError::Emission("Failed to read section header string table index".to_string()))?;
    
    // Read section headers
    cursor.set_position(shoff as u64);
    
    let mut section_headers = Vec::new();
    for _ in 0..shnum {
        let name_idx = cursor.read_u32::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section name index".to_string()))?;
        let stype = cursor.read_u32::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section type".to_string()))?;
        let flags = cursor.read_u64::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section flags".to_string()))?;
        let _addr = cursor.read_u64::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section address".to_string()))?;
        let offset = cursor.read_u64::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section offset".to_string()))?;
        let size = cursor.read_u64::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section size".to_string()))?;
        let _link = cursor.read_u32::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section link".to_string()))?;
        let _info = cursor.read_u32::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section info".to_string()))?;
        let _addralign = cursor.read_u64::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section alignment".to_string()))?;
        let _entsize = cursor.read_u64::<LittleEndian>()
            .map_err(|_| CraneliftError::Emission("Failed to read section entry size".to_string()))?;
        
        section_headers.push((name_idx, stype, flags, offset, size));
    }
    
    // Read section header string table
    let strtab_header = &section_headers[shstrndx as usize];
    let strtab_offset = strtab_header.3;
    let strtab_size = strtab_header.4;
    
    let mut strtab = vec![0u8; strtab_size as usize];
    let mut cursor = Cursor::new(elf_bytes);
    cursor.set_position(strtab_offset as u64);
    cursor.read_exact(&mut strtab)
        .map_err(|_| CraneliftError::Emission("Failed to read string table".to_string()))?;
    
    // Find .text section (SHT_PROGBITS = 1, SHF_ALLOC|SHF_EXECINSTR = 0x6)
    for (name_idx, stype, flags, offset, size) in section_headers {
        if stype == 1 && (flags & 0x6) == 0x6 { // SHT_PROGBITS and alloc+exec
            let name = &strtab[name_idx as usize..];
            let name_end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            let name = std::str::from_utf8(&name[..name_end])
                .map_err(|_| CraneliftError::Emission("Invalid UTF-8 in section name".to_string()))?;
            if name == ".text" {
                let text_data = &elf_bytes[offset as usize..(offset + size) as usize];
                return Ok(text_data.to_vec());
            }
        }
    }
    
    Err(CraneliftError::Emission("No .text section found".to_string()))
}

/// Format assembly output with instruction scan
fn format_assembly(text_section: &[u8]) -> String {
    let mut asm = String::new();
    asm.push_str("; Geometra x86_64 AVX2 Assembly Output\n");
    asm.push_str("; Function: geometra_execute\n");
    asm.push_str("; Target: x86_64-unknown-linux-gnu +avx2,+fma\n");
    asm.push_str(&format!(".text section size: {} bytes\n\n", text_section.len()));
    
    // Hex dump with instruction hints
    asm.push_str("; Hex dump of .text section:\n");
    for (i, chunk) in text_section.chunks(16).enumerate() {
        asm.push_str(&format!("{:04x}: ", i * 16));
        for byte in chunk {
            asm.push_str(&format!("{:02x} ", byte));
        }
        asm.push_str("\n");
    }
    
    // Check for AVX2 instructions
    asm.push_str("\n; Instruction scan:\n");
    let text_bytes = text_section;
    let mut found_vfmadd = false;
    let mut found_vaddps = false;
    let mut found_vmulps = false;
    let mut found_vpermilps = false;
    
    // Look for AVX2 instruction patterns (VEX prefix + opcode)
    for window in text_bytes.windows(4) {
        if window[0] == 0xC4 || window[0] == 0xC5 {
            // vfmadd231ps: C4 e2 78 a8 /r (VEX.256.66.0F38.W0 98 /r)
            if window.len() >= 4 && window[1] == 0xE2 && window[2] == 0x78 && window[3] == 0xA8 {
                found_vfmadd = true;
            }
            // vaddps: C4 e2 78 58 /r (VEX.256.0F.W0 58 /r)
            if window.len() >= 4 && window[1] == 0xE2 && window[2] == 0x78 && window[3] == 0x58 {
                found_vaddps = true;
            }
            // vmulps: C4 e2 78 59 /r (VEX.256.0F.W0 59 /r)
            if window.len() >= 4 && window[1] == 0xE2 && window[2] == 0x78 && window[3] == 0x59 {
                found_vmulps = true;
            }
            // vpermilps ymm: C4 e2 7d 00 /r (VEX.256.66.0F3A.W0 00 /r ib)
            if window.len() >= 4 && window[1] == 0xE2 && window[2] == 0x7D && window[3] == 0x00 {
                found_vpermilps = true;
            }
        }
    }
    
    if found_vfmadd { asm.push_str("  Found: vfmadd231ps (FMA)\n"); }
    if found_vaddps { asm.push_str("  Found: vaddps (ADD)\n"); }
    if found_vmulps { asm.push_str("  Found: vmulps (MUL)\n"); }
    if found_vpermilps { asm.push_str("  Found: vpermilps (SHUFFLE)\n"); }
    if !found_vfmadd && !found_vaddps && !found_vmulps && !found_vpermilps {
        asm.push_str("  Note: AVX2 instruction patterns not detected in simple scan\n");
        asm.push_str("  Use 'objdump -d' for full disassembly\n");
    }
    
    asm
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
    emitter.emit_assembly(&mir, &target).map_err(|e| e.to_string())
}

/// Execute machine code via JIT (legacy API - takes ClassicalIR)
pub fn execute_code(code: &[u8], classical_ir: &crate::ir::ClassicalIR) -> Result<(), String> {
    // Use the new MIR execution path
    let mir = classical_to_mir(classical_ir)?;
    execute_code_mir(code, &mir).map_err(|e| e.to_string())
}

/// Convert ClassicalIR to MIR (simplified for legacy compatibility)
fn classical_to_mir(classical_ir: &crate::ir::ClassicalIR) -> Result<MirModule, String> {
    use crate::ir::mir::{MirModule, MirOp, MirBlock, MemorySpace, ValueId, BlockId, MirType};
    use crate::ir::ClassicalOp;
    
    let target = TargetMachineDescriptor::x86_64_avx2();
    let block_id = BlockId(0);
    let mut block = MirBlock {
        id: block_id,
        ops: Vec::new(),
        terminator: None,
    };
    
    // Map ClassicalIR registers to MIR ValueIds
    let mut reg_to_value: HashMap<Reg, ValueId> = HashMap::new();
    let mut next_value_id = 0u32;
    
    fn get_or_alloc_value(reg: Reg, reg_to_value: &mut HashMap<Reg, ValueId>, next_id: &mut u32) -> ValueId {
        if reg == Reg::INVALID {
            return ValueId(u32::MAX);
        }
        *reg_to_value.entry(reg).or_insert_with(|| {
            let id = ValueId(*next_id);
            *next_id += 1;
            id
        })
    }
    
    for op in &classical_ir.ops {
        match op {
            ClassicalOp::Fma { dst, a, b, c } => {
                let dst_id = get_or_alloc_value(*dst, &mut reg_to_value, &mut next_value_id);
                let a_id = get_or_alloc_value(*a, &mut reg_to_value, &mut next_value_id);
                let b_id = get_or_alloc_value(*b, &mut reg_to_value, &mut next_value_id);
                let c_id = get_or_alloc_value(*c, &mut reg_to_value, &mut next_value_id);
                block.ops.push(MirOp::Fma { dst: dst_id, a: a_id, b: b_id, c: c_id, pred: None });
            }
            ClassicalOp::Add { dst, a, b } => {
                let dst_id = get_or_alloc_value(*dst, &mut reg_to_value, &mut next_value_id);
                let a_id = get_or_alloc_value(*a, &mut reg_to_value, &mut next_value_id);
                let b_id = get_or_alloc_value(*b, &mut reg_to_value, &mut next_value_id);
                block.ops.push(MirOp::Add { dst: dst_id, a: a_id, b: b_id, pred: None });
            }
            ClassicalOp::Sub { dst, a, b } => {
                let dst_id = get_or_alloc_value(*dst, &mut reg_to_value, &mut next_value_id);
                let a_id = get_or_alloc_value(*a, &mut reg_to_value, &mut next_value_id);
                let b_id = get_or_alloc_value(*b, &mut reg_to_value, &mut next_value_id);
                block.ops.push(MirOp::Sub { dst: dst_id, a: a_id, b: b_id, pred: None });
            }
            ClassicalOp::Mul { dst, a, b } => {
                let dst_id = get_or_alloc_value(*dst, &mut reg_to_value, &mut next_value_id);
                let a_id = get_or_alloc_value(*a, &mut reg_to_value, &mut next_value_id);
                let b_id = get_or_alloc_value(*b, &mut reg_to_value, &mut next_value_id);
                block.ops.push(MirOp::Mul { dst: dst_id, a: a_id, b: b_id, pred: None });
            }
            ClassicalOp::Shuffle { dst, src, mask: _ } => {
                // Shuffle -> Select with constant mask (simplified)
                let dst_id = get_or_alloc_value(*dst, &mut reg_to_value, &mut next_value_id);
                let src_id = get_or_alloc_value(*src, &mut reg_to_value, &mut next_value_id);
                // For now, just copy
                block.ops.push(MirOp::Select { dst: dst_id, cond: ValueId(u32::MAX), then_val: src_id, else_val: src_id });
            }
            ClassicalOp::Load { dst, addr } => {
                let dst_id = get_or_alloc_value(*dst, &mut reg_to_value, &mut next_value_id);
                let src_id = ValueId(0); // input pointer
                block.ops.push(MirOp::Load { dst: dst_id, src: src_id, offset: *addr, space: MemorySpace::Global, align: 16 });
            }
            ClassicalOp::Store { src, addr } => {
                let src_id = get_or_alloc_value(*src, &mut reg_to_value, &mut next_value_id);
                let dst_id = ValueId(1); // output pointer
                block.ops.push(MirOp::Store { src: src_id, dst: dst_id, offset: *addr, space: MemorySpace::Global, align: 16 });
            }
            ClassicalOp::Const { dst, val } => {
                let dst_id = get_or_alloc_value(*dst, &mut reg_to_value, &mut next_value_id);
                block.ops.push(MirOp::ConstVector { dst: dst_id, value: val.to_vec() });
            }
            ClassicalOp::Nop => {}
        }
    }
    
    // Construct MirModule directly (struct has public fields)
    let mir = MirModule {
        blocks: vec![block],
        entry: BlockId(0),
        value_types: HashMap::new(),
        value_spaces: {
            let mut spaces = HashMap::new();
            for i in 0..next_value_id {
                spaces.insert(ValueId(i), MemorySpace::Global);
            }
            spaces.insert(ValueId(0), MemorySpace::Global); // input pointer
            spaces.insert(ValueId(1), MemorySpace::Global); // output pointer
            spaces.insert(ValueId(u32::MAX), MemorySpace::Global); // zero
            spaces
        },
        target,
    };
    Ok(mir)
}

/// Execute machine code via JIT (MIR version)
pub fn execute_code_mir(code: &[u8], _mir: &MirModule) -> Result<(), CraneliftError> {
    use libc::{mmap, mprotect, munmap, PROT_READ, PROT_WRITE, PROT_EXEC, MAP_PRIVATE, MAP_ANONYMOUS, MAP_FAILED};
    
    // Extract .text section from ELF
    let text_section = extract_text_section(code)?;
    
    if text_section.is_empty() {
        return Err(CraneliftError::Emission("Empty .text section".to_string()));
    }
    
    // Align code size to page boundary
    let alloc_size = ((text_section.len() + 4095) / 4096) * 4096;
    
    // Allocate executable memory
    let ptr = unsafe {
        mmap(
            std::ptr::null_mut(),
            alloc_size,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    
    if ptr == MAP_FAILED {
        return Err(CraneliftError::Emission("mmap failed".to_string()));
    }
    
    // Copy .text section code
    unsafe {
        std::ptr::copy_nonoverlapping(text_section.as_ptr(), ptr as *mut u8, text_section.len());
    }
    
    // Make executable
    let ret = unsafe {
        mprotect(ptr, alloc_size, PROT_READ | PROT_EXEC)
    };
    if ret != 0 {
        unsafe { munmap(ptr, alloc_size); }
        return Err(CraneliftError::Emission("mprotect failed".to_string()));
    }
    
    // Cast to function pointer
    type ExecuteFn = unsafe extern "C" fn(*const crate::ir::Multivector, u32, *mut crate::ir::Multivector, u32);
    let execute: ExecuteFn = unsafe { std::mem::transmute(ptr) };
    
    // Prepare simple input/output buffers
    let inputs = vec![crate::ir::Multivector::default()];
    let mut outputs = vec![crate::ir::Multivector::default()];
    
    // Execute
    unsafe {
        execute(inputs.as_ptr(), inputs.len() as u32, outputs.as_mut_ptr(), outputs.len() as u32);
    }
    
    // Print results
    for (i, mv) in outputs.iter().enumerate() {
        let s_v_arr = mv.s_v.to_array();
        let v0_b_arr = mv.v0_b.to_array();
        let b2_t_arr = mv.b2_t.to_array();
        let t_ps_arr = mv.t_ps.to_array();
        
        let all_zero = s_v_arr.iter().all(|&x| x == 0.0) && 
                       v0_b_arr.iter().all(|&x| x == 0.0) &&
                       b2_t_arr.iter().all(|&x| x == 0.0) &&
                       t_ps_arr.iter().all(|&x| x == 0.0);
        
        if all_zero {
            println!("Output {}: [zero]", i);
        } else {
            println!("Output {}: s_v={:?} v0_b={:?} b2_t={:?} t_ps={:?}", 
                     i, s_v_arr, v0_b_arr, b2_t_arr, t_ps_arr);
        }
    }
    
    // Cleanup
    unsafe {
        munmap(ptr, alloc_size);
    }
    
    Ok(())
}

use crate::ir::{ClassicalIR, ClassicalOp, Reg};


#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::mir::{MirModule, MirBlock, MirOp, MirTerminator, ValueId, BlockId, MirType, MemorySpace};
    use crate::target::TargetMachineDescriptor;
    use cranelift_codegen::verify_function;
    use cranelift_codegen::ir::Function;
    use cranelift_object::ObjectModule;
    use cranelift_module::Module;
    use std::collections::HashMap;

    #[test]
    fn test_cranelift_emitter_verification() {
        use object::{Object, ObjectSection};
        
        // Build a simple MIR module with a GeomProd
        let mut mir = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
            value_spaces: HashMap::new(),
            target: TargetMachineDescriptor::x86_64_avx2(),
        };

        // Add value types
        mir.value_types.insert(ValueId(0), MirType::Vector { lanes: 16, elem_bits: 32 });
        mir.value_types.insert(ValueId(1), MirType::Vector { lanes: 16, elem_bits: 32 });
        mir.value_types.insert(ValueId(2), MirType::Vector { lanes: 16, elem_bits: 32 });

        // All values in Global memory space
        mir.value_spaces.insert(ValueId(0), MemorySpace::Global);
        mir.value_spaces.insert(ValueId(1), MemorySpace::Global);
        mir.value_spaces.insert(ValueId(2), MemorySpace::Global);

        // Create entry block with SimdBlock wrapping the computation
        let inner_block_id = BlockId(1);
        let lane_mask_id = ValueId(3);
        
        let entry_block = MirBlock {
            id: BlockId(0),
            ops: vec![
                MirOp::ConstScalar { dst: lane_mask_id, value: 0.0 },
                MirOp::SimdBlock {
                    body: inner_block_id,
                    simd_width: 8, // AVX2 = 256 bits / 32 = 8 lanes
                    lane_mask: Some(lane_mask_id),
                },
            ],
            terminator: Some(MirTerminator::Return(None)),
        };

        let inner_block = MirBlock {
            id: inner_block_id,
            ops: vec![
                MirOp::ConstVector { 
                    dst: ValueId(0), 
                    value: vec![1.0; 16] // 16 components
                },
                MirOp::ConstVector { 
                    dst: ValueId(1), 
                    value: vec![2.0; 16]
                },
                MirOp::GeomProd { dst: ValueId(2), a: ValueId(0), b: ValueId(1) },
            ],
            terminator: None,
        };

        mir.blocks.push(entry_block);
        mir.blocks.push(inner_block);

        // Emit using CraneliftEmitter
        let mut emitter = CraneliftEmitter;
        let obj = emitter.emit_module(&mir, &TargetMachineDescriptor::x86_64_avx2())
            .expect("Emission should succeed");

        // Parse the ELF object and verify functions
        let parsed = object::File::parse(&*obj).expect("Failed to parse ELF object");
        
        // Find the .text section
        let text_section = parsed.section_by_name(".text")
            .expect("No .text section found");
        
        // Verify that we have code
        let code = text_section.data().expect("Failed to get .text data");
        assert!(!code.is_empty(), "Code section should not be empty");
        
        // The verification of the Cranelift IR happens during module.finish()
        // when define_function is called. If there were verification errors,
        // the emission would have failed.
        println!("Cranelift verification passed - emitted {} bytes of code", code.len());
    }

    /// Test cross-compilation for x86_64 baseline (SSE2 only)
    #[test]
    fn test_cross_compile_x86_64_baseline() {
        test_cross_compile_for_target(TargetMachineDescriptor::x86_64_linux_baseline());
    }

    /// Test cross-compilation for x86_64 AVX2
    #[test]
    fn test_cross_compile_x86_64_avx2() {
        test_cross_compile_for_target(TargetMachineDescriptor::x86_64_linux_avx2());
    }

    /// Test cross-compilation for x86_64 AVX-512
    #[test]
    fn test_cross_compile_x86_64_avx512() {
        test_cross_compile_for_target(TargetMachineDescriptor::x86_64_linux_avx512());
    }

    /// Test cross-compilation for AArch64 (NEON + LSE)
    #[test]
    fn test_cross_compile_aarch64() {
        test_cross_compile_for_target(TargetMachineDescriptor::aarch64_linux_baseline());
    }

    /// Test cross-compilation for RISC-V 64 (MAFDCV)
    #[test]
    fn test_cross_compile_riscv64() {
        test_cross_compile_for_target(TargetMachineDescriptor::riscv64_linux_baseline());
    }

    /// Test cross-compilation for x86_64 Windows MSVC
    #[test]
    fn test_cross_compile_windows_msvc() {
        test_cross_compile_for_target(TargetMachineDescriptor::x86_64_windows_msvc());
    }

    /// Helper function to test cross-compilation for a given target
    fn test_cross_compile_for_target(target: TargetMachineDescriptor) {
        use object::{Object, ObjectSection};
        
        // Build a simple MIR module with basic operations
        let mut mir = MirModule {
            blocks: vec![],
            entry: BlockId(0),
            value_types: HashMap::new(),
            value_spaces: HashMap::new(),
            target: target.clone(),
        };

        // Add value types for 2 input multivectors and 1 output
        mir.value_types.insert(ValueId(0), MirType::Vector { lanes: 16, elem_bits: 32 });
        mir.value_types.insert(ValueId(1), MirType::Vector { lanes: 16, elem_bits: 32 });
        mir.value_types.insert(ValueId(2), MirType::Vector { lanes: 16, elem_bits: 32 });

        // All values in Global memory space
        mir.value_spaces.insert(ValueId(0), MemorySpace::Global);
        mir.value_spaces.insert(ValueId(1), MemorySpace::Global);
        mir.value_spaces.insert(ValueId(2), MemorySpace::Global);

        // Create entry block with SimdBlock wrapping the computation
        let inner_block_id = BlockId(1);
        let lane_mask_id = ValueId(3);
        
        let entry_block = MirBlock {
            id: BlockId(0),
            ops: vec![
                MirOp::ConstScalar { dst: lane_mask_id, value: 0.0 },
                MirOp::SimdBlock {
                    body: inner_block_id,
                    simd_width: target.lanes_per_vector(),
                    lane_mask: Some(lane_mask_id),
                },
            ],
            terminator: Some(MirTerminator::Return(None)),
        };

        let inner_block = MirBlock {
            id: inner_block_id,
            ops: vec![
                MirOp::ConstVector { 
                    dst: ValueId(0), 
                    value: vec![1.0; 16]
                },
                MirOp::ConstVector { 
                    dst: ValueId(1), 
                    value: vec![2.0; 16]
                },
                MirOp::GeomProd { dst: ValueId(2), a: ValueId(0), b: ValueId(1) },
            ],
            terminator: None,
        };

        mir.blocks.push(entry_block);
        mir.blocks.push(inner_block);

        // Emit using CraneliftEmitter
        let mut emitter = CraneliftEmitter;
        let obj = emitter.emit_module(&mir, &target)
            .unwrap_or_else(|e| panic!("Emission failed for target {}: {}", target.triple, e));

        // Parse the ELF/COFF object and verify
        let parsed = object::File::parse(&*obj).expect("Failed to parse object file");
        
        // Find the .text section
        let text_section = parsed.section_by_name(".text")
            .expect("No .text section found");
        
        // Verify that we have code
        let code = text_section.data().expect("Failed to get .text data");
        assert!(!code.is_empty(), "Code section should not be empty for target {}", target.triple);
        
        // Verify architecture-specific properties
        match target.triple.as_str() {
            "x86_64-unknown-linux-gnu" | "x86_64-pc-windows-msvc" => {
                // x86_64 targets
                assert_eq!(parsed.architecture(), object::Architecture::X86_64);
            }
            "aarch64-unknown-linux-gnu" => {
                assert_eq!(parsed.architecture(), object::Architecture::Aarch64);
            }
            "riscv64gc-unknown-linux-gnu" => {
                assert_eq!(parsed.architecture(), object::Architecture::Riscv64);
            }
            _ => {}
        }
        
        // Verify binary format
        if target.triple.contains("windows") {
            // Windows COFF
            assert_eq!(parsed.format(), object::BinaryFormat::Coff);
        } else {
            // Linux ELF
            assert_eq!(parsed.format(), object::BinaryFormat::Elf);
        }
        
        println!("Cross-compilation for {} passed - emitted {} bytes of {} code", 
                 target.triple, code.len(), target.profile);
    }
}
