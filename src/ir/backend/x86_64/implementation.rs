/// Backend implementation for x86_64 architecture
/// 
/// This module contains the actual implementation of the x86_64 backend functions.
/// It provides:
/// - Emit x86_64 machine code from ClassicalIR
/// - Emit human-readable assembly for debugging
/// - Execute the generated code via JIT compilation

use cranelift::prelude::*;
use cranelift_module::{Module, Linkage, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};
use cranelift::codegen::ir::{Function, InstBuilder, MemFlags, types, UserFuncName};
use cranelift_codegen::Context;
use cranelift::codegen::settings::{self, Configurable};
use cranelift::codegen::isa;
use std::collections::HashMap;
use std::io::Read;
use target_lexicon::Triple;

use crate::ir::{ClassicalIR, ClassicalOp, Reg};

/// Constants for multivector memory layout (matches src/ir/multivector.rs)
const MV_SIZE: usize = 64;
const OFF_S_V: usize = 0;
const OFF_V0_B: usize = 16;
const OFF_B2_T: usize = 32;
const OFF_T_PS: usize = 48;

/// Create Cranelift module configured for x86_64 AVX2
fn create_module() -> (ObjectModule, Context) {
    let triple = Triple::host();
    let mut flag_builder = settings::builder();
    flag_builder.set("opt_level", "speed").unwrap();
    let shared_flags = settings::Flags::new(flag_builder);
    
    let isa = isa::lookup(triple.clone())
        .expect("Failed to lookup ISA")
        .finish(shared_flags.clone())
        .expect("Failed to create ISA");
    
    let builder = ObjectBuilder::new(
        isa,
        "geometra_module",
        default_libcall_names(),
    ).unwrap();
    let module = ObjectModule::new(builder);
    let context = Context::new();
    (module, context)
}

/// Emit raw machine code (ELF object) from ClassicalIR
/// 
/// This function creates a Cranelift module, defines the function signature,
/// emits the Cranelift IR, and returns the raw machine code bytes.
pub fn emit_x86_64(classical_ir: &crate::ir::ClassicalIR) -> Result<Vec<u8>, String> {
    let (mut module, mut context) = create_module();
    
    // Function signature: fn geometra_execute(*const Multivector, u32, *mut Multivector, u32)
    let mut sig = module.make_signature();
    sig.params.push(AbiParam::new(types::I64));  // input pointer
    sig.params.push(AbiParam::new(types::I32));  // input count
    sig.params.push(AbiParam::new(types::I64));  // output pointer
    sig.params.push(AbiParam::new(types::I32));  // output count
    
    let func_id = module.declare_function("geometra_execute", Linkage::Export, &sig)
        .map_err(|e| format!("Failed to declare function: {}", e))?;
    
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
    
    // Register mapping: Reg -> Cranelift Value
    let mut reg_values: HashMap<crate::ir::Reg, Value> = HashMap::new();
    
    // Process ClassicalOps in order
    for op in &classical_ir.ops {
        emit_classical_op(&mut builder, &mut reg_values, op, input_ptr, output_ptr)?;
    }
    
    builder.ins().return_(&[]);
    builder.finalize();
    
    // Compile function
    let mut context = Context::new();
    context.func = func;
    module.define_function(func_id, &mut context)
        .map_err(|e| format!("Failed to define function: {}", e))?;
    
    // Finalize module and extract machine code
    let product = module.finish();
    let obj = product.emit().map_err(|e| format!("Failed to emit object: {}", e))?;
    
    // Return the full object bytes (ELF format) - the execute_code will parse it
    Ok(obj)
}

/// Emit x86_64 assembly for debugging (--emit=asm)
/// 
/// This function creates a Cranelift module with the same function signature
/// as emit_x86_64, but instead of emitting machine code, it attempts to
/// produce human-readable assembly. In practice, this would use objdump
/// or a similar tool to disassemble the generated object file.
pub fn emit_x86_64_asm(classical_ir: &crate::ir::ClassicalIR) -> Result<String, String> {
    let (mut module, mut context) = create_module();
    
    let mut sig = module.make_signature();
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I32));
    sig.params.push(AbiParam::new(types::I64));
    sig.params.push(AbiParam::new(types::I32));
    
    let func_id = module.declare_function("geometra_execute", Linkage::Export, &sig)
        .map_err(|e| format!("Failed to declare function: {}", e))?;
    
    let mut func = Function::new();
    func.signature = sig;
    func.name = UserFuncName::user(0, 0);
    
    let mut fb = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut func, &mut fb);
    
    let entry_block = builder.create_block();
    builder.append_block_params_for_function_params(entry_block);
    builder.switch_to_block(entry_block);
    builder.seal_block(entry_block);
    
    let input_ptr = builder.block_params(entry_block)[0];
    let _input_count = builder.block_params(entry_block)[1];
    let output_ptr = builder.block_params(entry_block)[2];
    let _output_count = builder.block_params(entry_block)[3];
    
    let mut reg_values: HashMap<crate::ir::Reg, Value> = HashMap::new();
    
    for op in &classical_ir.ops {
        emit_classical_op(&mut builder, &mut reg_values, op, input_ptr, output_ptr)?;
    }
    
    builder.ins().return_(&[]);
    builder.finalize();
    
    let mut context = Context::new();
    context.func = func;
    module.define_function(func_id, &mut context)
        .map_err(|e| format!("Failed to define function: {}", e))?;
    
    let product = module.finish();
    let asm_bytes = product.emit().map_err(|e| format!("Failed to emit object: {}", e))?;
    
    // Convert object to assembly (simplified - real implementation would use objdump)
    // For now, we'll return a placeholder indicating the approach
    Ok(format!("; Assembly emission not fully implemented\n; Object size: {} bytes", asm_bytes.len()))
}

/// Emit a single ClassicalOp as Cranelift IR
fn emit_classical_op(
    builder: &mut FunctionBuilder,
    reg_values: &mut HashMap<crate::ir::Reg, Value>,
    op: &crate::ir::ClassicalOp,
    input_ptr: Value,
    output_ptr: Value,
) -> Result<(), String> {
    use crate::ir::ClassicalOp::*;
    
    match op {
        ClassicalOp::Fma { dst, a, b, c } => {
            let a_val = get_or_load_reg(builder, reg_values, *a)?;
            let b_val = get_or_load_reg(builder, reg_values, *b)?;
            let c_val = get_or_load_reg(builder, reg_values, *c)?;
            
            // FMA: dst = a * b + c (AVX2: vfmadd231ps)
            let fma = builder.ins().fma(a_val, b_val, c_val);
            reg_values.insert(*dst, fma);
        }
        ClassicalOp::Add { dst, a, b } => {
            let a_val = get_or_load_reg(builder, reg_values, *a)?;
            let b_val = get_or_load_reg(builder, reg_values, *b)?;
            let add = builder.ins().fadd(a_val, b_val);
            reg_values.insert(*dst, add);
        }
        ClassicalOp::Sub { dst, a, b } => {
            let a_val = get_or_load_reg(builder, reg_values, *a)?;
            let b_val = get_or_load_reg(builder, reg_values, *b)?;
            let sub = builder.ins().fsub(a_val, b_val);
            reg_values.insert(*dst, sub);
        }
        ClassicalOp::Mul { dst, a, b } => {
            let a_val = get_or_load_reg(builder, reg_values, *a)?;
            let b_val = get_or_load_reg(builder, reg_values, *b)?;
            let mul = builder.ins().fmul(a_val, b_val);
            reg_values.insert(*dst, mul);
        }
        ClassicalOp::Shuffle { dst, src, mask } => {
            let src_val = get_or_load_reg(builder, reg_values, *src)?;
            // Shuffle with immediate mask - Cranelift shuffle uses uimm128 (16 bytes)
            // ClassicalOp::Shuffle mask has 2 bits per lane (4 lanes = 8 bits)
            // Encode as 4 bytes in the uimm128 mask (little-endian)
            let mask_bytes = [
                (mask & 0x3) as u8,
                ((mask >> 2) & 0x3) as u8,
                ((mask >> 4) & 0x3) as u8,
                ((mask >> 6) & 0x3) as u8,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ];
            // Create immediate in the DataFlowGraph
            let imm_data = cranelift_codegen::ir::ConstantData::from(mask_bytes.as_slice());
            let imm = builder.func.dfg.immediates.push(imm_data);
            let shuffle = builder.ins().shuffle(src_val, src_val, imm);
            reg_values.insert(*dst, shuffle);
        }
        ClassicalOp::Load { dst, addr } => {
            // Load from input buffer at offset
            let addr_val = builder.ins().iadd_imm(input_ptr, *addr as i64);
            let load = builder.ins().load(types::F32X4, MemFlags::new(), addr_val, 0);
            reg_values.insert(*dst, load);
        }
        ClassicalOp::Store { src, addr } => {
            let src_val = get_or_load_reg(builder, reg_values, *src)?;
            // Store to output buffer at offset
            let addr_val = builder.ins().iadd_imm(output_ptr, *addr as i64);
            builder.ins().store(MemFlags::new(), src_val, addr_val, 0);
        }
        ClassicalOp::Const { dst, val } => {
            // Materialize constant f32x4 using constant pool
            // Convert [f32; 4] to 16 bytes (little-endian)
            let mut bytes = [0u8; 16];
            for (i, &f) in val.iter().enumerate() {
                let f_bytes = f.to_le_bytes();
                bytes[i*4..(i+1)*4].copy_from_slice(&f_bytes);
            }
            let const_data = cranelift_codegen::ir::ConstantData::from(bytes.as_slice());
            let constant = builder.func.dfg.constants.insert(const_data);
            let v = builder.ins().vconst(types::F32X4, constant);
            reg_values.insert(*dst, v);
        }
        ClassicalOp::Nop => {
            // No operation
        }
    }
    Ok(())
}

/// Get register value, loading from memory if not in SSA map
fn get_or_load_reg(
    builder: &mut FunctionBuilder,
    reg_values: &mut HashMap<crate::ir::Reg, Value>,
    reg: crate::ir::Reg,
) -> Result<Value, String> {
    if reg == crate::ir::Reg::INVALID {
        // Return zero vector for invalid registers (used as zero in FMA)
        // Create a zero constant in the constant pool first
        let zero_data = cranelift_codegen::ir::ConstantData::from([0u8; 16].as_slice());
        let zero_const = builder.func.dfg.constants.insert(zero_data);
        let zero = builder.ins().vconst(types::F32X4, zero_const);
        return Ok(zero);
    }
    if let Some(val) = reg_values.get(&reg) {
        Ok(*val)
    } else {
        Err(format!("Register R{} not initialized", reg.0))
    }
}

/// Parse ELF object and extract .text section
fn extract_text_section(elf_bytes: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Cursor;
    use byteorder::{LittleEndian, ReadBytesExt};
    
    let mut cursor = Cursor::new(elf_bytes);
    
    // Read ELF header
    let magic = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read ELF magic")?;
    if magic != 0x464c457f { // ELF magic: 0x7f 'E' 'L' 'F'
        return Err("Not a valid ELF file".to_string());
    }
    
    let class = cursor.read_u8().map_err(|_| "Failed to read ELF class")?;
    if class != 2 { // 64-bit
        return Err("Only 64-bit ELF supported".to_string());
    }
    
    let data_encoding = cursor.read_u8().map_err(|_| "Failed to read data encoding")?;
    if data_encoding != 1 { // Little endian
        return Err("Only little-endian ELF supported".to_string());
    }
    
    let version = cursor.read_u8().map_err(|_| "Failed to read ELF version")?;
    if version != 1 {
        return Err("Invalid ELF version".to_string());
    }
    
    let _osabi = cursor.read_u8().map_err(|_| "Failed to read OS/ABI")?;
    let _abiversion = cursor.read_u8().map_err(|_| "Failed to read ABI version")?;
    let _pad = [0u8; 7]; cursor.read_exact(&mut [0u8; 7]).map_err(|_| "Failed to read padding")?;
    
    let _etype = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read ELF type")?;
    let _machine = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read machine")?;
    let _version = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read ELF version")?;
    let _entry = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read entry point")?;
    let _phoff = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read program header offset")?;
    let _shoff = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section header offset")?;
    let _flags = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read flags")?;
    let _ehsize = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read ELF header size")?;
    let _phentsize = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read program header entry size")?;
    let _phnum = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read program header count")?;
    let _shentsize = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read section header entry size")?;
    let shnum = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read section header count")?;
    let shstrndx = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read section header string table index")?;
    let shoff = _shoff;
    
    // Read section headers
    cursor.set_position(shoff as u64);
    
    let mut section_headers = Vec::new();
    for _ in 0..shnum {
        let name_idx = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read section name index")?;
        let stype = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read section type")?;
        let flags = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section flags")?;
        let addr = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section address")?;
        let offset = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section offset")?;
        let size = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section size")?;
        let link = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read section link")?;
        let info = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read section info")?;
        let addralign = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section alignment")?;
        let entsize = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section entry size")?;
        
        section_headers.push((name_idx, stype, offset, size));
    }
    
    // Read section header string table
    let strtab_header = &section_headers[shstrndx as usize];
    let strtab_offset = strtab_header.2;
    let strtab_size = strtab_header.3;
    
    let mut strtab = vec![0u8; strtab_size as usize];
    let mut cursor = Cursor::new(elf_bytes);
    cursor.set_position(strtab_offset as u64);
    cursor.read_exact(&mut strtab).map_err(|_| "Failed to read string table")?;
    
    // Find .text section
    for (name_idx, stype, offset, size) in section_headers {
        if stype == 1 { // SHT_PROGBITS
            let name = &strtab[name_idx as usize..];
            let name_end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            let name = std::str::from_utf8(&name[..name_end]).map_err(|_| "Invalid UTF-8 in section name")?;
            let name_end_idx = name_end;
            if name == ".text" {
                let text_data = &elf_bytes[offset as usize..(offset + size) as usize];
                return Ok(text_data.to_vec());
            }
        }
    }
    
    Err("No .text section found".to_string())
}

/// Execute machine code via mmap + function call
pub fn execute_code(code: &[u8], classical_ir: &crate::ir::ClassicalIR) -> Result<(), String> {
    use libc::{mmap, mprotect, PROT_READ, PROT_WRITE, PROT_EXEC, MAP_PRIVATE, MAP_ANONYMOUS, MAP_FAILED};
    
    // Extract .text section from ELF
    let text_section = extract_text_section(code)?;
    
    // Align code size to page boundary
    let alloc_size = ((text_section.len() + 4095) / 4096) * 4096;
    
    // Allocate executable memory
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            alloc_size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    
    if ptr == libc::MAP_FAILED {
        return Err("mmap failed".to_string());
    }
    
    // Copy .text section code
    unsafe {
        std::ptr::copy_nonoverlapping(text_section.as_ptr(), ptr as *mut u8, text_section.len());
    }
    
    // Make executable
    let ret = unsafe {
        libc::mprotect(ptr, alloc_size, libc::PROT_READ | libc::PROT_EXEC)
    };
    if ret != 0 {
        return Err("mprotect failed".to_string());
    }
    
    // Cast to function pointer
    type ExecuteFn = unsafe extern "C" fn(*const crate::ir::Multivector, u32, *mut crate::ir::Multivector, u32);
    let execute: unsafe extern "C" fn(*const crate::ir::Multivector, u32, *mut crate::ir::Multivector, u32) = 
        unsafe { std::mem::transmute(ptr) };
    
    // Prepare input/output buffers - this should be based on ClassicalIR analysis
    // For now, use default buffers
    let (inputs, mut outputs) = prepare_buffers()?;
    
    // Execute
    unsafe {
        execute(inputs.as_ptr(), inputs.len() as u32, outputs.as_mut_ptr(), outputs.len() as u32);
    }
    
    // Print results
    print_results(&outputs)?;
    
    Ok(())
}

/// Prepare input/output buffers for execution
fn prepare_buffers() -> Result<(Vec<crate::ir::Multivector>, Vec<crate::ir::Multivector>), String> {
    use crate::ir::Multivector;
    
    // TODO: Implement proper buffer preparation based on ClassicalIR analysis
    // For now, return default empty vectors as a placeholder
    let default_mv = Multivector::default();
    Ok((vec![default_mv.clone()], vec![default_mv.clone()]))
}

/// Print results as .pga syntax with validation
fn print_results(outputs: &[crate::ir::Multivector]) -> Result<(), String> {
    for (i, mv) in outputs.iter().enumerate() {
        // Validate that the multivector has the expected structure
        // Access f32x4 lanes via array conversion
        let s_v_arr = mv.s_v.to_array();
        let v0_b_arr = mv.v0_b.to_array();
        let b2_t_arr = mv.b2_t.to_array();
        let t_ps_arr = mv.t_ps.to_array();
        
        if s_v_arr.iter().any(|&x| x != 0.0) || 
           v0_b_arr.iter().any(|&x| x != 0.0) ||
           b2_t_arr.iter().any(|&x| x != 0.0) ||
           t_ps_arr.iter().any(|&x| x != 0.0) {
            println!("Output {}: INVALID multivector structure", i);
        } else {
            println!("Output {}: {:?}", i, mv.to_array());
        }
    }
    Ok(())
}