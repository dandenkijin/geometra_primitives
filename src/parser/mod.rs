pub mod ast;
pub mod emit;
pub mod emit_cuda;
pub mod token;
pub mod ir;
pub mod type_def;
pub mod symbol_table;

use crate::{F32x4, Plane, Point, Line, Motor};
use crate::parser::token::PgaToken;
use crate::parser::symbol_table::{SymbolTable, SymbolValue};
use crate::ir::{build_ir_pipeline, ClassicalIR};

// Parser: convert token stream to AST with real operand extraction (branchless scalar arithmetic preserved)
pub fn parse(tokens: Vec<(PgaToken, usize, usize)>, sym_table: &SymbolTable) -> Result<ast::PgaAst, String> {
    if tokens.is_empty() {
        return Err("unexpected EOF at line 0, column 0: empty token stream".to_string());
    }

    // Filter structural punctuation and whitespace
    let geometric: Vec<(PgaToken, usize, usize)> = tokens.into_iter()
        .filter(|(t, _, _)| !matches!(t, PgaToken::Skip | PgaToken::Comma | PgaToken::LParen | PgaToken::RParen | PgaToken::Arrow | PgaToken::Eq | PgaToken::Assign | PgaToken::SemiColon | PgaToken::Eof | PgaToken::Let))
        .collect();

    if geometric.is_empty() {
        return Err("no geometric tokens found".to_string());
    }

    // Parse with a cursor over the filtered tokens
    let mut cursor = 0;
    parse_operation(&geometric, &mut cursor, sym_table)
}

fn parse_operation(tokens: &[(PgaToken, usize, usize)], cursor: &mut usize, sym_table: &SymbolTable) -> Result<ast::PgaAst, String> {
    if *cursor >= tokens.len() {
        return Err("unexpected EOF".to_string());
    }

    let (token, line, col) = &tokens[*cursor];
    let token = token.clone();
    *cursor += 1;

    match token {
        PgaToken::Wedge => {
            let p = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            let q = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::Wedge(p, q))
        }
        PgaToken::Vee => {
            let p = parse_point(tokens, cursor, sym_table, *line, *col)?;
            let q = parse_point(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::Vee(p, q))
        }
        PgaToken::SandwichPoint => {
            let m = parse_motor(tokens, cursor, sym_table, *line, *col)?;
            let pt = parse_point(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::SandwichPoint(m, pt))
        }
        PgaToken::SandwichPlane => {
            let m = parse_motor(tokens, cursor, sym_table, *line, *col)?;
            let pl = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::SandwichPlane(m, pl))
        }
        PgaToken::Intersect => {
            let p = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            let pt = parse_point(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::IntersectPlanePoint(p, pt))
        }
        PgaToken::PointLineIntersect => {
            let pt = parse_point(tokens, cursor, sym_table, *line, *col)?;
            let ln = parse_line(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::PointLineIntersect(pt, ln))
        }
        PgaToken::MotorChain => {
            let mut chain = Vec::new();
            while *cursor < tokens.len() {
                if matches!(tokens[*cursor].0, PgaToken::Motor | PgaToken::Ident(_)) {
                    chain.push(parse_motor(tokens, cursor, sym_table, *line, *col)?);
                } else {
                    break;
                }
            }
            if chain.is_empty() {
                return Err("motor_chain requires at least one motor".to_string());
            }
            Ok(ast::PgaAst::MotorChain(chain))
        }
        PgaToken::GeomProduct => {
            let p = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            let pt = parse_point(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::GeomProduct(p, pt))
        }
        PgaToken::RedundancyMetric => {
            let m = parse_motor(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::RedundancyMetric(m))
        }
        PgaToken::SphereIntersectPlane => {
            let center = parse_point(tokens, cursor, sym_table, *line, *col)?;
            let radius = parse_scalar(tokens, cursor, sym_table, *line, *col)?;
            let plane = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::SphereIntersectPlane(center, radius, plane))
        }
        PgaToken::SphereIntersectSphere => {
            let c1 = parse_point(tokens, cursor, sym_table, *line, *col)?;
            let r1 = parse_scalar(tokens, cursor, sym_table, *line, *col)?;
            let c2 = parse_point(tokens, cursor, sym_table, *line, *col)?;
            let r2 = parse_scalar(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::SphereIntersectSphere(c1, r1, c2, r2))
        }
        PgaToken::Projection => {
            let a = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            let b = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::Projection(a, b))
        }
        PgaToken::Rejection => {
            let a = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            let b = parse_plane(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::Rejection(a, b))
        }
        PgaToken::Pseudoscalar => {
            let p = parse_scalar(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::Pseudoscalar(p))
        }
        PgaToken::Line => {
            let ln = parse_line(tokens, cursor, sym_table, *line, *col)?;
            Ok(ast::PgaAst::Line(ln))
        }
        PgaToken::Mul => {
            // Handle multiplication chain
            let mut chain = Vec::new();
            while *cursor < tokens.len() {
                if matches!(tokens[*cursor].0, PgaToken::Motor | PgaToken::Ident(_)) {
                    chain.push(parse_motor(tokens, cursor, sym_table, *line, *col)?);
                } else {
                    break;
                }
            }
            if chain.is_empty() {
                return Err("mul requires at least one motor".to_string());
            }
            Ok(ast::PgaAst::Chain(chain))
        }
        _ => Err(format!("unexpected geometric token in parse at line {}, column {}: {:?}", line, col, token)),
    }
}

fn parse_plane(tokens: &[(PgaToken, usize, usize)], cursor: &mut usize, sym_table: &SymbolTable, line: usize, col: usize) -> Result<Plane, String> {
    if *cursor >= tokens.len() {
        return Err("expected plane operand".to_string());
    }
    match &tokens[*cursor].0 {
        PgaToken::Plane => {
            *cursor += 1;
            parse_f32x4(tokens, cursor, sym_table, line, col, F32x4::from_array)
        }
        PgaToken::FloatLiteral(_) => {
            parse_f32x4(tokens, cursor, sym_table, line, col, F32x4::from_array)
        }
        PgaToken::Ident(name) => {
            // Resolve identifier directly from symbol table
            *cursor += 1;
            sym_table.resolve_plane(name)
                .ok_or_else(|| format!("identifier '{}' not defined as plane at line {}, column {}", name, line, col))
        }
        _ => Err(format!("expected plane or float at line {}, column {}", line, col)),
    }
}

fn parse_point(tokens: &[(PgaToken, usize, usize)], cursor: &mut usize, sym_table: &SymbolTable, line: usize, col: usize) -> Result<Point, String> {
    if *cursor >= tokens.len() {
        return Err("expected point operand".to_string());
    }
    match &tokens[*cursor].0 {
        PgaToken::Point => {
            *cursor += 1;
            parse_f32x4(tokens, cursor, sym_table, line, col, F32x4::from_array)
        }
        PgaToken::FloatLiteral(_) => {
            parse_f32x4(tokens, cursor, sym_table, line, col, F32x4::from_array)
        }
        PgaToken::Ident(name) => {
            // Resolve identifier directly from symbol table
            *cursor += 1;
            sym_table.resolve_point(name)
                .ok_or_else(|| format!("identifier '{}' not defined as point at line {}, column {}", name, line, col))
        }
        _ => Err(format!("expected point or float at line {}, column {}", line, col)),
    }
}

fn parse_line(tokens: &[(PgaToken, usize, usize)], cursor: &mut usize, sym_table: &SymbolTable, line: usize, col: usize) -> Result<Line, String> {
    if *cursor >= tokens.len() {
        return Err("expected line operand".to_string());
    }
    match &tokens[*cursor].0 {
        PgaToken::Line => {
            *cursor += 1;
            let comps = parse_f32x6(tokens, cursor, sym_table, line, col)?;
            Ok(Line { dir: F32x4::from_array([comps[0], comps[1], comps[2], comps[3]]), mom: F32x4::from_array([comps[4], comps[5], 0.0, 0.0]) })
        }
        PgaToken::FloatLiteral(_) => {
            let comps = parse_f32x6(tokens, cursor, sym_table, line, col)?;
            Ok(Line { dir: F32x4::from_array([comps[0], comps[1], comps[2], comps[3]]), mom: F32x4::from_array([comps[4], comps[5], 0.0, 0.0]) })
        }
        PgaToken::Ident(name) => {
            // Resolve identifier directly from symbol table
            *cursor += 1;
            sym_table.resolve_line(name)
                .ok_or_else(|| format!("identifier '{}' not defined as line at line {}, column {}", name, line, col))
        }
        _ => Err(format!("expected line or float at line {}, column {}", line, col)),
    }
}

fn parse_motor(tokens: &[(PgaToken, usize, usize)], cursor: &mut usize, sym_table: &SymbolTable, line: usize, col: usize) -> Result<Motor, String> {
    if *cursor >= tokens.len() {
        return Err("expected motor operand".to_string());
    }
    match &tokens[*cursor].0 {
        PgaToken::Motor => {
            *cursor += 1;
            parse_motor_components(tokens, cursor, sym_table, line, col)
        }
        PgaToken::FloatLiteral(_) => {
            parse_motor_components(tokens, cursor, sym_table, line, col)
        }
        PgaToken::Ident(name) => {
            // Resolve identifier directly from symbol table
            *cursor += 1;
            sym_table.resolve_motor(name)
                .ok_or_else(|| format!("identifier '{}' not defined as motor at line {}, column {}", name, line, col))
        }
        _ => Err(format!("expected motor or float at line {}, column {}", line, col)),
    }
}

fn parse_scalar(tokens: &[(PgaToken, usize, usize)], cursor: &mut usize, sym_table: &SymbolTable, line: usize, col: usize) -> Result<f32, String> {
    if *cursor >= tokens.len() {
        return Err("expected scalar operand".to_string());
    }
    match &tokens[*cursor].0 {
        PgaToken::FloatLiteral(val) => {
            *cursor += 1;
            Ok(*val)
        }
        PgaToken::Ident(name) => {
            // Look up identifier in symbol table
            *cursor += 1;
            sym_table.resolve_scalar(name)
                .ok_or_else(|| format!("identifier '{}' not defined as scalar at line {}, column {}", name, line, col))
        }
        _ => Err(format!("expected float literal at line {}, column {}", line, col)),
    }
}

// Generic parser for 4-component vectors (Plane or Point)
fn parse_f32x4<F>(tokens: &[(PgaToken, usize, usize)], cursor: &mut usize, _sym_table: &SymbolTable, line: usize, col: usize, f: F) -> Result<F32x4, String>
where
    F: FnOnce([f32; 4]) -> F32x4,
{
    let mut components = [0.0f32; 4];
    for i in 0..4 {
        if *cursor >= tokens.len() {
            return Err(format!("expected 4 float components for vector at line {}, column {}", line, col));
        }
        match &tokens[*cursor].0 {
            PgaToken::FloatLiteral(val) => {
                components[i] = *val;
                *cursor += 1;
            }
            _ => return Err(format!("expected float at component {} line {}, column {}", i, line, col)),
        }
    }
    Ok(f(components))
}

fn parse_f32x6(tokens: &[(PgaToken, usize, usize)], cursor: &mut usize, _sym_table: &SymbolTable, line: usize, col: usize) -> Result<[f32; 6], String> {
    let mut components = [0.0f32; 6];
    for i in 0..6 {
        if *cursor >= tokens.len() {
            return Err(format!("expected 6 float components for line at line {}, column {}", line, col));
        }
        match &tokens[*cursor].0 {
            PgaToken::FloatLiteral(val) => {
                components[i] = *val;
                *cursor += 1;
            }
            _ => return Err(format!("expected float at component {} line {}, column {}", i, line, col)),
        }
    }
    Ok(components)
}

fn parse_motor_components(tokens: &[(PgaToken, usize, usize)], cursor: &mut usize, sym_table: &SymbolTable, line: usize, col: usize) -> Result<Motor, String> {
    let dir = parse_f32x4(tokens, cursor, sym_table, line, col, F32x4::from_array)?;
    let mom = parse_f32x4(tokens, cursor, sym_table, line, col, F32x4::from_array)?;
    Ok(Motor { dir, mom })
}

pub fn parse_and_lower(input: &str) -> Result<Vec<crate::ir::ClassicalOp>, String> {
    let tokens = token::tokenize(input);
    
    // Pre-populate symbol table from let bindings in the token stream
    let mut sym_table = symbol_table::SymbolTable::new();
    let token_refs: Vec<PgaToken> = tokens.iter().map(|(t, _, _)| t.clone()).collect();
    populate_symbol_table_from_lets(&token_refs, &mut sym_table)?;
    
    // Filter out let-binding tokens, keeping only geometric operations
    let filtered = filter_lets(&tokens, &sym_table)?;
    
    // Parse with symbol table
    let ast = parse(filtered, &sym_table)?;
    
    // New IR pipeline: DAG construction → metric pruning → invariance annotation → dual lowering
    let (classical_ir, _neuromorphic_ir) = build_ir_pipeline(&ast, &sym_table);
    
    // Convert ClassicalIR to legacy Op sequence for backward compatibility with emission
    let ops = classical_ir.to_op_sequence();
    
    // Grade validation is now done during DAG construction and lowering
    // No separate validation pass needed
    
    Ok(ops)
}

/// Filter out let-binding tokens, keeping only geometric operations
/// A let-binding is: Let Ident Eq (<value tokens>) SemiColon
pub fn filter_lets(tokens: &[(PgaToken, usize, usize)], sym_table: &SymbolTable) -> Result<Vec<(PgaToken, usize, usize)>, String> {
    let token_refs: Vec<PgaToken> = tokens.iter().map(|(t, _, _)| t.clone()).collect();
    
    let keep: Vec<bool> = {
        let mut skip = vec![false; token_refs.len()];
        let mut i = 0;
        while i < token_refs.len() {
            if matches!(token_refs[i], PgaToken::Let) {
                // Mark this as skip, then find the end of the let binding
                skip[i] = true;
                i += 1;
                if i < token_refs.len() {
                    // Skip the identifier
                    skip[i] = true;
                    i += 1;
                    // Skip the equality operator
                    if i < token_refs.len() && matches!(token_refs[i], PgaToken::Eq | PgaToken::Assign) {
                        skip[i] = true;
                        i += 1;
                    }
                    // Skip the value tokens (type keyword + floats, or another ident)
                    if i < token_refs.len() {
                        match &token_refs[i] {
                            PgaToken::Plane | PgaToken::Point => {
                                skip[i] = true;
                                i += 1;
                                // Skip 4 float components
                                while i < token_refs.len() && matches!(&token_refs[i], PgaToken::FloatLiteral(_)) {
                                    skip[i] = true;
                                    i += 1;
                                }
                            }
                            PgaToken::Line => {
                                skip[i] = true;
                                i += 1;
                                // Skip 6 float components
                                while i < token_refs.len() && matches!(&token_refs[i], PgaToken::FloatLiteral(_)) {
                                    skip[i] = true;
                                    i += 1;
                                }
                            }
                            PgaToken::Motor => {
                                skip[i] = true;
                                i += 1;
                                // Skip 8 float components (dir + mom, each 4)
                                for _ in 0..8 {
                                    if i < token_refs.len() && matches!(&token_refs[i], PgaToken::FloatLiteral(_)) {
                                        skip[i] = true;
                                        i += 1;
                                    }
                                }
                            }
                            PgaToken::FloatLiteral(_) => {
                                // Scalar let binding
                                skip[i] = true;
                                i += 1;
                            }
                            PgaToken::Ident(_) => {
                                // Reference to another identifier
                                skip[i] = true;
                                i += 1;
                            }
                            _ => {}
                        }
                    }
                }
            } else {
                i += 1;
            }
        }
        skip
    };
    
    // Build filtered token stream (with line/col from original positions)
    let filtered: Vec<(PgaToken, usize, usize)> = tokens.iter().enumerate()
        .filter(|(idx, _)| !keep[*idx])
        .map(|(idx, (t, l, c))| (t.clone(), *l, *c))
        .collect();
    
    Ok(filtered)
}

/// Scan token stream for `let ident = value` patterns and populate symbol table
pub fn populate_symbol_table_from_lets(tokens: &[PgaToken], sym_table: &mut SymbolTable) -> Result<(), String> {
    let mut i = 0;
    while i < tokens.len() {
        if matches!(tokens[i], PgaToken::Let) {
            i += 1;
            if i >= tokens.len() {
                return Err("expected identifier after 'let'".to_string());
            }
            let ident = match &tokens[i] {
                PgaToken::Ident(name) => name.clone(),
                _ => return Err("expected identifier after 'let'".to_string()),
            };
            i += 1;
            if i >= tokens.len() {
                return Err("expected '=' after identifier in let binding".to_string());
            }
            if !matches!(tokens[i], PgaToken::Eq | PgaToken::Assign) {
                return Err("expected '=' after identifier in let binding".to_string());
            }
            i += 1;
            
            // Parse the value based on next token (type keyword or literal)
            if i >= tokens.len() {
                return Err("expected value after '=' in let binding".to_string());
            }
            
            let value = match &tokens[i] {
                PgaToken::Plane => {
                    i += 1;
                    let comps = parse_let_f32x4(tokens, &mut i, "Plane", &ident)?;
                    SymbolValue::Plane(F32x4::from_array(comps))
                }
                PgaToken::Point => {
                    i += 1;
                    let comps = parse_let_f32x4(tokens, &mut i, "Point", &ident)?;
                    SymbolValue::Point(F32x4::from_array(comps))
                }
                PgaToken::Line => {
                    i += 1;
                    let comps = parse_let_f32x6(tokens, &mut i, "Line", &ident)?;
                    SymbolValue::Line(Line { dir: F32x4::from_array([comps[0], comps[1], comps[2], comps[3]]), mom: F32x4::from_array([comps[4], comps[5], 0.0, 0.0]) })
                }
                PgaToken::Motor => {
                    i += 1;
                    let dir = parse_let_f32x4(tokens, &mut i, "Motor dir", &ident)?;
                    let mom = parse_let_f32x4(tokens, &mut i, "Motor mom", &ident)?;
                    SymbolValue::Motor(Motor { dir: F32x4::from_array(dir), mom: F32x4::from_array(mom) })
                }
                PgaToken::FloatLiteral(val) => {
                    i += 1;
                    SymbolValue::Scalar(*val)
                }
                PgaToken::Ident(_) => {
                    // Reference to another identifier - skip for now
                    i += 1;
                    continue;
                }
                _ => return Err(format!("expected value after '=' in let binding for '{}'", ident)),
            };
            
            sym_table.insert(ident, value);
        } else {
            i += 1;
        }
    }
    Ok(())
}

fn parse_let_f32x4(tokens: &[PgaToken], i: &mut usize, type_name: &str, ident: &str) -> Result<[f32; 4], String> {
    let mut comps = [0.0f32; 4];
    for j in 0..4 {
        if *i >= tokens.len() {
            return Err(format!("expected 4 components for {} in let binding for '{}'", type_name, ident));
        }
        match &tokens[*i] {
            PgaToken::FloatLiteral(val) => {
                comps[j] = *val;
                *i += 1;
            }
            _ => return Err(format!("expected float component for {} in let binding for '{}'", type_name, ident)),
        }
    }
    Ok(comps)
}

fn parse_let_f32x6(tokens: &[PgaToken], i: &mut usize, type_name: &str, ident: &str) -> Result<[f32; 6], String> {
    let mut comps = [0.0f32; 6];
    for j in 0..6 {
        if *i >= tokens.len() {
            return Err(format!("expected 6 components for {} in let binding for '{}'", type_name, ident));
        }
        match &tokens[*i] {
            PgaToken::FloatLiteral(val) => {
                comps[j] = *val;
                *i += 1;
            }
            _ => return Err(format!("expected float component for {} in let binding for '{}'", type_name, ident)),
        }
    }
    Ok(comps)
}