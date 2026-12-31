// Geometra x86_64 Binary — CLI Entry Point
// Parses .pga, lowers to ClassicalIR, emits x86_64 machine code, executes.
// Supports three-tier pipeline: HIR -> MIR -> BackendEmitter (Cranelift, WGSL, CUDA, Clang)

use clap::Parser;
use geometra_pg::{
    parser::{parse_and_lower, token::tokenize},
    ir::{build_ir_pipeline, ClassicalIR, emit_x86_64, emit_x86_64_asm, execute_code, build_mir_pipeline},
    target::TargetMachineDescriptor,
    codegen::{BackendEmitter, CraneliftEmitter},
    parser::symbol_table::SymbolTable,
};

#[derive(Parser, Debug)]
#[command(name = "geometra", version, about = "Geometra PGA Compiler — Multi-Backend Progressive Lowering")]
struct Args {
    /// Input .pga file (or "-" for stdin)
    #[arg(default_value = "-")]
    input: String,

    /// Emission mode
    #[arg(short, long, default_value = "exec", value_enum)]
    emit: EmitMode,

    /// Target backend
    #[arg(short, long, default_value = "x86-64-avx2", value_enum)]
    target: TargetBackend,

    /// Optimization level (0-3)
    #[arg(short, long, default_value = "2")]
    opt: u8,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum EmitMode {
    /// Execute the program (default)
    Exec,
    /// Print ClassicalIR ops
    Ir,
    /// Print x86_64 assembly
    Asm,
    /// Print HIR ops
    Hir,
    /// Print MIR ops
    Mir,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum TargetBackend {
    /// x86_64 Linux baseline (SSE2 only)
    X86_64Baseline,
    /// x86_64 Linux AVX2 + FMA
    X86_64Avx2,
    /// x86_64 Linux AVX-512 (includes AVX2)
    X86_64Avx512,
    /// AArch64 Linux NEON + LSE + FP16
    AArch64Baseline,
    /// RISC-V 64 Linux MAFDCV extensions
    Riscv64Baseline,
    /// x86_64 Windows MSVC (COFF)
    X86_64Windows,
    /// WebGPU WGSL
    Wgsl,
    /// NVIDIA CUDA SM 8.9
    Cuda,
}

impl TargetBackend {
    fn to_descriptor(&self) -> TargetMachineDescriptor {
        match self {
            TargetBackend::X86_64Baseline => TargetMachineDescriptor::x86_64_linux_baseline(),
            TargetBackend::X86_64Avx2 => TargetMachineDescriptor::x86_64_linux_avx2(),
            TargetBackend::X86_64Avx512 => TargetMachineDescriptor::x86_64_linux_avx512(),
            TargetBackend::AArch64Baseline => TargetMachineDescriptor::aarch64_linux_baseline(),
            TargetBackend::Riscv64Baseline => TargetMachineDescriptor::riscv64_linux_baseline(),
            TargetBackend::X86_64Windows => TargetMachineDescriptor::x86_64_windows_msvc(),
            TargetBackend::Wgsl => TargetMachineDescriptor::gpu_wgsl_default(),
            TargetBackend::Cuda => TargetMachineDescriptor::gpu_cuda_sm89(),
        }
    }

    fn is_gpu(&self) -> bool {
        matches!(self, TargetBackend::Wgsl | TargetBackend::Cuda)
    }

    fn is_x86_64(&self) -> bool {
        matches!(self, TargetBackend::X86_64Baseline | TargetBackend::X86_64Avx2 | TargetBackend::X86_64Avx512 | TargetBackend::X86_64Windows)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();

    // Read input source
    let source = if args.input == "-" {
        std::io::read_to_string(std::io::stdin())?
    } else {
        std::fs::read_to_string(&args.input)?
    };

    // Tokenize and parse with symbol table
    let tokens = tokenize(&source);
    let token_tuples: Vec<_> = tokens.into_iter().map(|(t, l, c)| (t, l, c)).collect();
    let mut sym_table = SymbolTable::new();
    geometra_pg::parser::populate_symbol_table_from_lets(&token_tuples.iter().map(|(t,_,_)| t.clone()).collect::<Vec<_>>(), &mut sym_table)?;

    // Parse with symbol table
    let filtered = geometra_pg::parser::filter_lets(&token_tuples, &sym_table)?;
    let ast = geometra_pg::parser::parse(filtered, &sym_table)?;

    let target = args.target.to_descriptor();

    match args.emit {
        EmitMode::Ir => {
            // ClassicalIR pipeline (legacy)
            let (classical_ir, _neuromorphic_ir) = build_ir_pipeline(&ast, &sym_table);
            for op in &classical_ir.ops {
                println!("{:?}", op);
            }
        }
        EmitMode::Hir => {
            // HIR pipeline
            let mut hir = geometra_pg::ir::build_hir_from_ast(&ast, &sym_table);
            geometra_pg::ir::hir::passes::run_all_passes(&mut hir);
            println!("{}", hir.pretty_print());
        }
        EmitMode::Mir => {
            // MIR pipeline
            let mir = build_mir_pipeline(&ast, &sym_table, target.clone())?;
            println!("{}", mir.pretty_print());
        }
        EmitMode::Asm => {
            if args.target.is_gpu() {
                eprintln!("Assembly emission not supported for GPU targets");
                std::process::exit(1);
            }
            // For x86_64 targets, use ClassicalIR backend which properly emits AVX2 instructions
            if args.target.is_x86_64() {
                let (classical_ir, _neuromorphic_ir) = build_ir_pipeline(&ast, &sym_table);
                let asm = emit_x86_64_asm(&classical_ir)?;
                print!("{}", asm);
            } else {
                // Other CPU targets use MIR pipeline
                let mir = build_mir_pipeline(&ast, &sym_table, target.clone())?;
                let mut emitter = CraneliftEmitter;
                let asm = emitter.emit_assembly(&mir, &target)?;
                print!("{}", asm);
            }
        }
        EmitMode::Exec => {
            if args.target.is_gpu() {
                eprintln!("Execution not supported for GPU targets yet");
                std::process::exit(1);
            }
            // For x86_64 targets, use ClassicalIR backend which properly emits AVX2 instructions
            if args.target.is_x86_64() {
                let (classical_ir, _neuromorphic_ir) = build_ir_pipeline(&ast, &sym_table);
                let code = emit_x86_64(&classical_ir)?;
                execute_code(&code, &classical_ir)?;
            } else {
                // Other CPU targets use MIR pipeline
                let mir = build_mir_pipeline(&ast, &sym_table, target.clone())?;
                let mut emitter = CraneliftEmitter;
                let code = emitter.emit_module(&mir, &target)?;
                geometra_pg::codegen::cranelift::execute_code_mir(&code, &mir)?;
            }
        }
    }
    Ok(())
}

