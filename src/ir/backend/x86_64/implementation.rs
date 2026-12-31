//! Backend implementation for x86_64 architecture with AVX2 SIMD
//! 
//! This module provides:
//! - Emit x86_64 machine code from ClassicalIR with AVX2/FMA support
//! - Emit human-readable assembly for debugging
//! - Execute the generated code via JIT compilation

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
use byteorder::{LittleEndian, ReadBytesExt};
use std::io::Cursor;

use crate::ir::{ClassicalIR, ClassicalOp, Reg};

/// Constants for multivector memory layout (matches src/ir/multivector.rs)
const MV_SIZE: usize = 64;
const OFF_S_V: usize = 0;
const OFF_V0_B: usize = 16;
const OFF_B2_T: usize = 32;
const OFF_T_PS: usize = 48;

/// Create Cranelift module configured for x86_64 AVX2+FMA
fn create_module() -> Result<(ObjectModule, Context), String> {
    let triple = Triple::host();
    let mut flag_builder = settings::builder();
    flag_builder.set("opt_level", "speed").unwrap();
    flag_builder.set("enable_verifier", "true").unwrap();
    flag_builder.set("is_pic", "false").unwrap();
    
    let shared_flags = settings::Flags::new(flag_builder);
    
    let mut isa_builder = isa::lookup(triple.clone())
        .map_err(|e| format!("Failed to lookup ISA: {}", e))?;
    
    // Explicitly enable AVX2 and FMA features for x86_64 via ISA-specific settings
    if triple.architecture == target_lexicon::Architecture::X86_64 {
        isa_builder.set("has_avx", "true").unwrap();
        isa_builder.set("has_avx2", "true").unwrap();
        isa_builder.set("has_fma", "true").unwrap();
    }
    
    let isa = isa_builder
        .finish(shared_flags)
        .map_err(|e| format!("Failed to create ISA: {}", e))?;
    
    let builder = ObjectBuilder::new(
        isa,
        "geometra_module",
        default_libcall_names(),
    ).map_err(|e| format!("Failed to create ObjectBuilder: {}", e))?;
    
    let module = ObjectModule::new(builder);
    let context = Context::new();
    Ok((module, context))
}

/// Get or create zero vector constant (f32x4 = [0, 0, 0, 0])
fn get_or_create_zero(builder: &mut FunctionBuilder, reg_values: &mut HashMap<Reg, Value>) -> Result<Value, String> {
    let zero_key = Reg::INVALID;
    if let Some(val) = reg_values.get(&zero_key) {
        return Ok(*val);
    }
    
    let zero_data = cranelift_codegen::ir::ConstantData::from([0u8; 16].as_slice());
    let zero_const = builder.func.dfg.constants.insert(zero_data);
    let zero = builder.ins().vconst(types::F32X4, zero_const);
    reg_values.insert(zero_key, zero);
    Ok(zero)
}

/// Get register value, loading from memory if not in SSA map
fn get_or_load_reg(
    builder: &mut FunctionBuilder,
    reg_values: &mut HashMap<Reg, Value>,
    reg: Reg,
    input_ptr: Value,
) -> Result<Value, String> {
    if reg == Reg::INVALID {
        return get_or_create_zero(builder, reg_values);
    }
    
    if let Some(val) = reg_values.get(&reg) {
        Ok(*val)
    } else {
        let offset = (reg.0 as i64) * 16;
        let addr_val = builder.ins().iadd_imm(input_ptr, offset);
        let load = builder.ins().load(types::F32X4, MemFlags::new(), addr_val, 0);
        reg_values.insert(reg, load);
        Ok(load)
    }
}

/// Store register value to output buffer
fn store_reg(
    builder: &mut FunctionBuilder,
    reg_values: &mut HashMap<Reg, Value>,
    reg: Reg,
    value: Value,
    output_ptr: Value,
) {
    reg_values.insert(reg, value);
    let offset = (reg.0 as i64) * 16;
    let addr_val = builder.ins().iadd_imm(output_ptr, offset);
    builder.ins().store(MemFlags::new(), value, addr_val, 0);
}

/// Emit a single ClassicalOp as Cranelift IR
fn emit_classical_op(
    builder: &mut FunctionBuilder,
    module: &mut ObjectModule,
    reg_values: &mut HashMap<Reg, Value>,
    op: &ClassicalOp,
    input_ptr: Value,
    output_ptr: Value,
) -> Result<(), String> {
    use ClassicalOp::*;
    
    match op {
        Fma { dst, a, b, c } => {
            let a_val = get_or_load_reg(builder, reg_values, *a, input_ptr)?;
            let b_val = get_or_load_reg(builder, reg_values, *b, input_ptr)?;
            let c_val = get_or_load_reg(builder, reg_values, *c, input_ptr)?;
            // FMA: dst = a * b + c (AVX2: vfmadd231ps)
            let fma = builder.ins().fma(a_val, b_val, c_val);
            store_reg(builder, reg_values, *dst, fma, output_ptr);
        }
        Add { dst, a, b } => {
            let a_val = get_or_load_reg(builder, reg_values, *a, input_ptr)?;
            let b_val = get_or_load_reg(builder, reg_values, *b, input_ptr)?;
            let add = builder.ins().fadd(a_val, b_val);
            store_reg(builder, reg_values, *dst, add, output_ptr);
        }
        Sub { dst, a, b } => {
            let a_val = get_or_load_reg(builder, reg_values, *a, input_ptr)?;
            let b_val = get_or_load_reg(builder, reg_values, *b, input_ptr)?;
            let sub = builder.ins().fsub(a_val, b_val);
            store_reg(builder, reg_values, *dst, sub, output_ptr);
        }
        Mul { dst, a, b } => {
            let a_val = get_or_load_reg(builder, reg_values, *a, input_ptr)?;
            let b_val = get_or_load_reg(builder, reg_values, *b, input_ptr)?;
            let mul = builder.ins().fmul(a_val, b_val);
            store_reg(builder, reg_values, *dst, mul, output_ptr);
        }
        Shuffle { dst, src, mask } => {
            let src_val = get_or_load_reg(builder, reg_values, *src, input_ptr)?;
            // Shuffle with immediate mask - takes 16-byte immediate for 128-bit vectors
            // ClassicalOp::Shuffle mask has 2 bits per lane (4 lanes = 8 bits)
            // Encode as 16 bytes in the immediate (for 128-bit shuffle)
            let mask_bytes = [
                (mask & 0x3) as u8,
                ((mask >> 2) & 0x3) as u8,
                ((mask >> 4) & 0x3) as u8,
                ((mask >> 6) & 0x3) as u8,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ];
            let imm_data = cranelift_codegen::ir::ConstantData::from(mask_bytes.as_slice());
            let imm = builder.func.dfg.immediates.push(imm_data);
            let shuffle = builder.ins().shuffle(src_val, src_val, imm);
            store_reg(builder, reg_values, *dst, shuffle, output_ptr);
        }
        Load { dst, addr } => {
            let addr_val = builder.ins().iadd_imm(input_ptr, *addr as i64);
            let load = builder.ins().load(types::F32X4, MemFlags::new(), addr_val, 0);
            store_reg(builder, reg_values, *dst, load, output_ptr);
        }
        Store { src, addr } => {
            let src_val = get_or_load_reg(builder, reg_values, *src, input_ptr)?;
            let addr_val = builder.ins().iadd_imm(output_ptr, *addr as i64);
            builder.ins().store(MemFlags::new(), src_val, addr_val, 0);
        }
        Const { dst, val } => {
            // Materialize constant f32x4 using Cranelift's vconst (embedded in function body)
            // This avoids the need for a constant pool and works for JIT execution
            let mut bytes = [0u8; 16];
            for (i, &f) in val.iter().enumerate() {
                let f_bytes = f.to_le_bytes();
                bytes[i*4..(i+1)*4].copy_from_slice(&f_bytes);
            }
            let const_data = cranelift_codegen::ir::ConstantData::from(bytes.as_slice());
            let const_id = builder.func.dfg.constants.insert(const_data);
            let const_val = builder.ins().vconst(types::F32X4, const_id);
            store_reg(builder, reg_values, *dst, const_val, output_ptr);
        }
        Nop => {
            // No operation
        }
    }
    Ok(())
}

/// Emit raw machine code (ELF object) from ClassicalIR
pub fn emit_x86_64(classical_ir: &ClassicalIR) -> Result<Vec<u8>, String> {
    let (mut module, mut context) = create_module()?;
    let mut fb = FunctionBuilderContext::new();
    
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
    
    // Create entry block with function parameters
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
    let mut reg_values: HashMap<Reg, Value> = HashMap::new();
    
    // Process ClassicalOps in order
    for op in &classical_ir.ops {
        emit_classical_op(&mut builder, &mut module, &mut reg_values, op, input_ptr, output_ptr)?;
    }
    
    builder.ins().return_(&[]);
    builder.finalize();
    
    context.func = func;
    module.define_function(func_id, &mut context)
        .map_err(|e| format!("Failed to define function: {}", e))?;
    
    // Finalize module and extract machine code
    let product = module.finish();
    let obj = product.emit().map_err(|e| format!("Failed to emit object: {}", e))?;
    
    Ok(obj)
}

/// Emit x86_64 assembly for debugging (--emit=asm)
pub fn emit_x86_64_asm(classical_ir: &ClassicalIR) -> Result<String, String> {
    let obj = emit_x86_64(classical_ir)?;
    
    let text_section = extract_text_section(&obj)?;
    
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
    let text_bytes = &text_section;
    let mut found_vfmadd = false;
    let mut found_vaddps = false;
    let mut found_vmulps = false;
    let mut found_vsubps = false;
    let mut found_vpermilps = false;
    let mut found_vmovups = false;
    
    // Look for AVX2 instruction patterns (VEX prefix + opcode)
    // VEX 3-byte prefix: C4 (or C5 for 2-byte)
    // C4 rxb.mmmmm W.vvvv.L.pp opcode
    // C5 r.vvvv.L.pp opcode
    for window in text_bytes.windows(4) {
        if window[0] == 0xC4 {
            // 3-byte VEX prefix
            // window[1] = RXB.mmmmm
            // window[2] = W.vvvv.L.pp
            // window[3] = opcode
            let mmmmm = window[1] & 0x1F;
            let opcode = window[3];
            
            // 0F map (mmmmm=1): vaddps(58), vmulps(59), vsubps(5C), vmovups(10/11)
            // 0F38 map (mmmmm=2): vfmadd231ps(98), vfmadd213ps(A8), etc.
            // 0F3A map (mmmmm=3): vpermilps(00), etc.
            match mmmmm {
                1 => { // 0F map
                    if opcode == 0x58 { found_vaddps = true; }
                    if opcode == 0x59 { found_vmulps = true; }
                    if opcode == 0x5C { found_vsubps = true; }
                    if opcode == 0x10 || opcode == 0x11 { found_vmovups = true; }
                }
                2 => { // 0F38 map
                    if opcode == 0x98 || opcode == 0xA8 || opcode == 0xB8 || opcode == 0xC8 {
                        found_vfmadd = true;
                    }
                }
                3 => { // 0F3A map
                    if opcode == 0x00 { found_vpermilps = true; }
                }
                _ => {}
            }
        } else if window[0] == 0xC5 {
            // 2-byte VEX prefix
            // window[1] = R.vvvv.L.pp
            // window[2] = opcode
            let opcode = window[2];
            if opcode == 0x58 { found_vaddps = true; }
            if opcode == 0x59 { found_vmulps = true; }
            if opcode == 0x5C { found_vsubps = true; }
            if opcode == 0x10 || opcode == 0x11 { found_vmovups = true; }
        }
    }
    
    if found_vfmadd { asm.push_str("  Found: vfmadd231ps (FMA)\n"); }
    if found_vaddps { asm.push_str("  Found: vaddps (ADD)\n"); }
    if found_vsubps { asm.push_str("  Found: vsubps (SUB)\n"); }
    if found_vmulps { asm.push_str("  Found: vmulps (MUL)\n"); }
    if found_vpermilps { asm.push_str("  Found: vpermilps (SHUFFLE)\n"); }
    if found_vmovups { asm.push_str("  Found: vmovups (LOAD/STORE)\n"); }
    if !found_vfmadd && !found_vaddps && !found_vsubps && !found_vmulps && !found_vpermilps && !found_vmovups {
        asm.push_str("  Note: AVX2 instruction patterns not detected in simple scan\n");
        asm.push_str("  Use 'objdump -d' for full disassembly\n");
    }
    
    Ok(asm)
}

/// Parse ELF object and extract .text section
fn extract_text_section(elf_bytes: &[u8]) -> Result<Vec<u8>, String> {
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
    let mut pad = [0u8; 7];
    cursor.read_exact(&mut pad).map_err(|_| "Failed to read padding")?;
    
    let _etype = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read ELF type")?;
    let _machine = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read machine")?;
    let _version = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read ELF version")?;
    let _entry = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read entry point")?;
    let _phoff = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read program header offset")?;
    let shoff = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section header offset")?;
    let _flags = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read flags")?;
    let _ehsize = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read ELF header size")?;
    let _phentsize = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read program header entry size")?;
    let _phnum = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read program header count")?;
    let _shentsize = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read section header entry size")?;
    let shnum = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read section header count")?;
    let shstrndx = cursor.read_u16::<LittleEndian>().map_err(|_| "Failed to read section header string table index")?;
    
    // Read section headers
    cursor.set_position(shoff as u64);
    
    let mut section_headers = Vec::new();
    for _ in 0..shnum {
        let name_idx = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read section name index")?;
        let stype = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read section type")?;
        let flags = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section flags")?;
        let _addr = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section address")?;
        let offset = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section offset")?;
        let size = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section size")?;
        let _link = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read section link")?;
        let _info = cursor.read_u32::<LittleEndian>().map_err(|_| "Failed to read section info")?;
        let _addralign = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section alignment")?;
        let _entsize = cursor.read_u64::<LittleEndian>().map_err(|_| "Failed to read section entry size")?;
        
        section_headers.push((name_idx, stype, flags, offset, size));
    }
    
    // Read section header string table
    let strtab_header = &section_headers[shstrndx as usize];
    let strtab_offset = strtab_header.3;
    let strtab_size = strtab_header.4;
    
    let mut strtab = vec![0u8; strtab_size as usize];
    let mut cursor = Cursor::new(elf_bytes);
    cursor.set_position(strtab_offset as u64);
    cursor.read_exact(&mut strtab).map_err(|_| "Failed to read string table")?;
    
    // Find .text section (SHT_PROGBITS = 1, SHF_ALLOC|SHF_EXECINSTR = 0x6)
    for (name_idx, stype, flags, offset, size) in section_headers {
        if stype == 1 && (flags & 0x6) == 0x6 { // SHT_PROGBITS and alloc+exec
            let name = &strtab[name_idx as usize..];
            let name_end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            let name = std::str::from_utf8(&name[..name_end]).map_err(|_| "Invalid UTF-8 in section name")?;
            if name == ".text" {
                let text_data = &elf_bytes[offset as usize..(offset + size) as usize];
                return Ok(text_data.to_vec());
            }
        }
    }
    
    Err("No .text section found".to_string())
}

/// Prepare input/output buffers for execution based on ClassicalIR
fn prepare_buffers(classical_ir: &ClassicalIR) -> Result<(Vec<crate::ir::Multivector>, Vec<crate::ir::Multivector>), String> {
    use crate::ir::Multivector;
    
    // Determine number of input/output multivectors from reg_allocation and tcm_layout
    let input_count = classical_ir.tcm_layout.transient_size / MV_SIZE as u32;
    
    // For outputs, find the maximum register index used in ops to size the buffer
    let max_reg = classical_ir.ops.iter().fold(0u8, |max, op| {
        match op {
            crate::ir::ClassicalOp::Fma { dst, .. } => max.max(dst.0),
            crate::ir::ClassicalOp::Add { dst, .. } => max.max(dst.0),
            crate::ir::ClassicalOp::Sub { dst, .. } => max.max(dst.0),
            crate::ir::ClassicalOp::Mul { dst, .. } => max.max(dst.0),
            crate::ir::ClassicalOp::Shuffle { dst, .. } => max.max(dst.0),
            crate::ir::ClassicalOp::Load { dst, .. } => max.max(dst.0),
            crate::ir::ClassicalOp::Const { dst, .. } => max.max(dst.0),
            crate::ir::ClassicalOp::Store { .. } => max,
            crate::ir::ClassicalOp::Nop => max,
        }
    });
    
    // Each multivector = 4 f32x4 registers
    let output_count = ((max_reg as u32) / 4 + 1).max(1);
    let in_count = input_count.max(1) as usize;
    let out_count = output_count as usize;
    
    let mut inputs = Vec::with_capacity(in_count);
    let mut outputs = Vec::with_capacity(out_count);
    
    for _ in 0..in_count {
        inputs.push(Multivector::default());
    }
    for _ in 0..out_count {
        outputs.push(Multivector::default());
    }
    
    Ok((inputs, outputs))
}

/// Print results as .pga syntax with validation
fn print_results(outputs: &[crate::ir::Multivector]) -> Result<(), String> {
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
    Ok(())
}

/// Execute machine code via mmap + function call
pub fn execute_code(code: &[u8], classical_ir: &ClassicalIR) -> Result<(), String> {
    use libc::{mmap, mprotect, munmap, PROT_READ, PROT_WRITE, PROT_EXEC, MAP_PRIVATE, MAP_ANONYMOUS, MAP_FAILED};
    
    // Extract .text section from ELF
    let text_section = extract_text_section(code)?;
    
    if text_section.is_empty() {
        return Err("Empty .text section".to_string());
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
        return Err("mmap failed".to_string());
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
        return Err("mprotect failed".to_string());
    }
    
    // Cast to function pointer
    type ExecuteFn = unsafe extern "C" fn(*const crate::ir::Multivector, u32, *mut crate::ir::Multivector, u32);
    let execute: ExecuteFn = unsafe { std::mem::transmute(ptr) };
    
    // Prepare input/output buffers
    let (mut inputs, mut outputs) = prepare_buffers(classical_ir)?;
    
    // Execute
    unsafe {
        execute(inputs.as_ptr(), inputs.len() as u32, outputs.as_mut_ptr(), outputs.len() as u32);
    }
    
    // Print results
    print_results(&outputs)?;
    
    // Cleanup
    unsafe {
        munmap(ptr, alloc_size);
    }
    
    Ok(())
}

