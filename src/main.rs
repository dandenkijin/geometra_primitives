// Geometra x86_64 Binary — CLI Entry Point
// Parses .pga, lowers to ClassicalIR, emits x86_64 machine code, executes.

use clap::Parser;
use geometra_pg::{
    parser::{parse_and_lower, token::tokenize},
    ir::{build_ir_pipeline, ClassicalIR, emit_x86_64, emit_x86_64_asm, execute_code},
    parser::symbol_table::SymbolTable,
};

#[derive(Parser, Debug)]
#[command(name = "geometra", version, about = "Geometra PGA Compiler — x86_64 Backend")]
struct Args {
    /// Input .pga file (or "-" for stdin)
    #[arg(default_value = "-")]
    input: String,

    /// Emission mode
    #[arg(short, long, default_value = "exec", value_enum)]
    emit: EmitMode,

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

    // Build IR pipeline: AST -> DAG -> prune -> annotate -> dual lowering
    let (classical_ir, _neuromorphic_ir) = build_ir_pipeline(&ast, &sym_table);

    match args.emit {
        EmitMode::Ir => {
            for op in &classical_ir.ops {
                println!("{:?}", op);
            }
        }
        EmitMode::Asm => {
            let asm = emit_x86_64_asm(&classical_ir)?;
            print!("{}", asm);
        }
        EmitMode::Exec => {
            let code = emit_x86_64(&classical_ir)?;
            execute_code(&code, &classical_ir)?;
        }
    }
    Ok(())
}