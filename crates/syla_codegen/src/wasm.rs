//! Unified WebAssembly (.wasm / .wat) code generator for SYLA Common IR.
//!
//! Emits a self-contained WebAssembly 1.0 module backed by a boxed-value linear
//! memory runtime (`wasm_rt`) and a minimal 4-import ABI (`env.syla_yield_i64`,
//! `env.syla_yield_f64`, `env.syla_yield_bool`, `env.syla_yield_str`), providing
//! full runtime parity with `syla_vm` and `native` across closures, `Choice`
//! variants, `Record`s, `Option`/`Result` (`?`), `List`/`Map`/`Set`, `Text`,
//! JSON, and synchronous `Task`/`Channel`.

use std::collections::HashMap;

use syla_ast::{BinaryOp, UnaryOp};
use syla_ir::{CallTarget, CastKind, IrConst, IrFunction, IrInstr, IrModule, Terminator};

use crate::wasm_asm::{BlockType, ValType, WInstr, WasmFunc, WasmGlobal, WasmModule};
use crate::wasm_rt::{
    self, CAST_BOOL, CAST_CHAR, CAST_FLOAT, CAST_INT, CAST_STR, FnBuilder, NAME_ERR, NAME_NONE,
    NAME_OK, NAME_SOME, NamePool, OP_ADD, OP_AND, OP_DIV, OP_EQ, OP_GE, OP_GT, OP_LE, OP_LT,
    OP_MOD, OP_MUL, OP_NE, OP_OR, OP_POW, OP_SUB, RtIndices, TAG_VARIANT,
};

/// Emit a textual WebAssembly `.wat` module for the given Common IR module.
pub fn emit_wat(module: &IrModule) -> String {
    build_wasm_module(module).render_wat()
}

/// Emit a binary WebAssembly 1.0 `.wasm` module for the given Common IR module.
pub fn emit_wasm_binary(module: &IrModule) -> Vec<u8> {
    build_wasm_module(module).encode_binary()
}

struct PoolAndMethods {
    fn_map: HashMap<String, u32>,
    table_map: HashMap<String, usize>,
    record_methods: Vec<(i32, i32, u32)>,
}

fn ir_uses_read_line(ir: &IrModule) -> bool {
    ir.functions.iter().any(|func| {
        func.blocks.iter().any(|block| {
            block.instrs.iter().any(|instr| {
                matches!(
                    instr,
                    IrInstr::Call {
                        callee: CallTarget::Named(name),
                        ..
                    } if name == "sys::read_line" || name == "sys::read_line_opt"
                )
            })
        })
    })
}

fn collect_pool_and_methods(
    module: &IrModule,
    pool: &mut NamePool,
    import_count: u32,
) -> PoolAndMethods {
    let mut fn_map = HashMap::new();
    let mut table_map = HashMap::new();
    let mut record_methods = Vec::new();

    for (idx, func) in module.functions.iter().enumerate() {
        fn_map.insert(func.name.clone(), import_count + idx as u32);
        table_map.insert(func.name.clone(), idx);
        if let Some((rec_ty, mname)) = func.name.split_once("::") {
            let tid = pool.intern(rec_ty);
            let mid = pool.intern(mname);
            record_methods.push((tid, mid, idx as u32));
        }

        for block in &func.blocks {
            for instr in &block.instrs {
                match instr {
                    IrInstr::LoadConst {
                        value: IrConst::String(s),
                        ..
                    } => {
                        pool.intern(s);
                    }
                    IrInstr::MakeRecord { name, fields, .. } => {
                        pool.intern(name);
                        for (fname, _) in fields {
                            pool.intern(fname);
                        }
                    }
                    IrInstr::MakeVariant {
                        choice, variant, ..
                    } => {
                        pool.intern(choice);
                        pool.intern(variant);
                    }
                    IrInstr::GetField { field, .. } | IrInstr::SetField { field, .. } => {
                        pool.intern(field);
                    }
                    IrInstr::IsVariant { variant, .. } => {
                        pool.intern(variant);
                    }
                    IrInstr::Call {
                        callee: CallTarget::Named(name),
                        ..
                    } => {
                        pool.intern(name);
                        if name == "join" {
                            pool.intern("text::join");
                        }
                    }
                    IrInstr::CallMethod { method, .. } => {
                        pool.intern(method);
                        let forwarded = match method.as_str() {
                            "join" => Some("text::join"),
                            "contains" => Some("text::contains"),
                            "split" => Some("text::split"),
                            "repeat" => Some("text::repeat"),
                            "index_of" => Some("text::index_of"),
                            "trim" => Some("text::trim"),
                            "upper" | "uppercase" => Some("text::upper"),
                            "lower" | "lowercase" => Some("text::lower"),
                            "lines" => Some("text::lines"),
                            "split_once" => Some("text::split_once"),
                            "starts_with" => Some("text::starts_with"),
                            "ends_with" => Some("text::ends_with"),
                            "pad_left" => Some("text::pad_left"),
                            "pad_right" => Some("text::pad_right"),
                            "reverse" => Some("collections::reverse"),
                            "sort" => Some("collections::sort"),
                            _ => None,
                        };
                        if let Some(bname) = forwarded {
                            pool.intern(bname);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    PoolAndMethods {
        fn_map,
        table_map,
        record_methods,
    }
}

fn build_wasm_module(ir: &IrModule) -> WasmModule {
    let uses_read_line = ir_uses_read_line(ir);
    let imports = wasm_rt::imports_for(uses_read_line);
    let import_count = imports.len() as u32;

    let mut pool = NamePool::new();
    let PoolAndMethods {
        fn_map,
        table_map,
        record_methods,
    } = collect_pool_and_methods(ir, &mut pool, import_count);
    let heap_start = pool.finalize().max(4096);
    let init_pages = heap_start.div_ceil(65536).max(4);
    let table_funcs: Vec<u32> = (0..ir.functions.len())
        .map(|i| import_count + i as u32)
        .collect();

    // Pre-populate placeholders matching uniform indirect signature `(i32, i32) -> i64`
    // so `rt` helper indices and `tramp_type_idx` resolve deterministically.
    let placeholders: Vec<WasmFunc> = ir
        .functions
        .iter()
        .map(|f| WasmFunc {
            name: f.name.clone(),
            export: None,
            params: vec![ValType::I32, ValType::I32],
            locals: Vec::new(),
            result: Some(ValType::I64),
            body: vec![WInstr::I64Const(0)],
        })
        .collect();

    let mut module = WasmModule {
        imports,
        funcs: placeholders,
        globals: vec![WasmGlobal {
            name: "__heap_ptr".to_string(),
            ty: ValType::I32,
            mutable: true,
            init_i32: heap_start as i32,
        }],
        table_funcs,
        data_offset: 0,
        data: pool.data.clone(),
        init_pages,
    };

    let tramp_type_idx = module.tramp_type_index();
    let rt = wasm_rt::emit_runtime_helpers(&mut module, &pool, tramp_type_idx, &record_methods);

    for (idx, func) in ir.functions.iter().enumerate() {
        let compiled = compile_ir_func(func, &pool, &fn_map, &table_map, &rt);
        module.funcs[idx] = compiled;
    }

    // Exported `_start` entrypoint calls `ir.main_fn` with `(args_ptr=0, argc=0)`.
    let main_fn_idx = import_count + ir.main_fn as u32;
    let mut start = FnBuilder::new(vec![]);
    start.emit(WInstr::I32Const(0));
    start.emit(WInstr::I32Const(0));
    start.emit(WInstr::Call(main_fn_idx));
    module
        .funcs
        .push(start.build("_start", Some("_start"), Some(ValType::I64)));

    // Host-callable wrappers for top-level functions with a scalar ABI.
    //
    // SYLA values inside a module are boxed i64 cell pointers, so a wrapper must
    // convert each host argument into its boxed representation and unbox the
    // result. Exporting the raw tagged word would hand the host a pointer it
    // cannot interpret; only functions in `ir.exports` (all-scalar signatures)
    // are exported at all.
    for spec in &ir.exports {
        let Some((idx, func)) = ir
            .functions
            .iter()
            .enumerate()
            .find(|(i, f)| *i != ir.main_fn && f.name == spec.name)
        else {
            continue;
        };
        if func.num_captures > 0 || func.params.len() != spec.params.len() {
            continue;
        }
        let param_ty = |name: &str| match name {
            "Float" => ValType::F64,
            "Boolean" => ValType::I32,
            _ => ValType::I64,
        };
        let ret_ty = match spec.ret.as_str() {
            "Integer" => Some(ValType::I64),
            "Float" => Some(ValType::F64),
            "Boolean" => Some(ValType::I32),
            "Unit" => None,
            _ => continue,
        };
        let target_idx = import_count + idx as u32;
        let argc = spec.params.len();
        let mut w = FnBuilder::new(spec.params.iter().map(|name| param_ty(name)).collect());
        if argc == 0 {
            w.emit(WInstr::I32Const(0));
        } else {
            let buf = w.local(ValType::I32);
            w.emit(WInstr::I32Const((argc * 8) as i32));
            w.emit(WInstr::Call(rt.alloc));
            w.emit(WInstr::LocalSet(buf));
            for (p, ty) in spec.params.iter().enumerate() {
                w.emit(WInstr::LocalGet(buf));
                w.emit(WInstr::LocalGet(p as u32));
                match ty.as_str() {
                    "Float" => {
                        w.emit(WInstr::Call(rt.new_float));
                    }
                    "Boolean" => {
                        w.emit(WInstr::Call(rt.new_bool));
                    }
                    _ => {
                        w.emit(WInstr::Call(rt.new_int));
                    }
                }
                w.emit(WInstr::I64Store((p * 8) as u32));
            }
            w.emit(WInstr::LocalGet(buf));
        }
        w.emit(WInstr::I32Const(argc as i32));
        w.emit(WInstr::Call(target_idx));
        // Unbox the returned cell: tag/payload live at offset 8 of a 24-byte cell.
        match spec.ret.as_str() {
            "Integer" => {
                w.emit(WInstr::I32WrapI64);
                w.emit(WInstr::I64Load(8));
            }
            "Float" => {
                w.emit(WInstr::I32WrapI64);
                w.emit(WInstr::I64Load(8));
                w.emit(WInstr::F64ReinterpretI64);
            }
            "Boolean" => {
                w.emit(WInstr::I32WrapI64);
                w.emit(WInstr::I64Load(8));
                w.emit(WInstr::I64Eqz);
                w.emit(WInstr::I32Eqz);
            }
            "Unit" => {
                w.emit(WInstr::Drop);
            }
            _ => continue,
        }
        let export_name = spec.name.clone();
        module
            .funcs
            .push(w.build(&export_name, Some(&export_name), ret_ty));
    }

    module
}

fn compile_ir_func(
    func: &IrFunction,
    pool: &NamePool,
    fn_map: &HashMap<String, u32>,
    table_map: &HashMap<String, usize>,
    rt: &RtIndices,
) -> WasmFunc {
    // Signature: (args_ptr: i32 [0], argc: i32 [1]) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let num_regs = func.num_regs.max(func.params.len()).max(1);
    let mut regs = Vec::with_capacity(num_regs);
    for _ in 0..num_regs {
        regs.push(b.local(ValType::I64));
    }

    let pc = b.local(ValType::I32);
    let tmp_p = b.local(ValType::I32);
    let tmp_i = b.local(ValType::I32);
    let call_buf = b.local(ValType::I32);

    // Load parameters (and closure/spawn captures if any) from linear-memory `args_ptr`.
    let arg_slots = (func.num_captures + func.params.len()).min(num_regs);
    for (slot, &reg) in regs.iter().enumerate().take(arg_slots) {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(slot as i32));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I64Load((slot * 8) as u32));
        b.emit(WInstr::LocalSet(reg));
        b.emit(WInstr::End);
    }

    if func.blocks.is_empty() {
        b.emit(WInstr::Call(rt.new_unit));
        return b.build(&func.name, None, Some(ValType::I64));
    }

    b.emit(WInstr::I32Const(func.blocks[0].id as i32));
    b.emit(WInstr::LocalSet(pc));

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));

    for block in &func.blocks {
        b.emit(WInstr::LocalGet(pc));
        b.emit(WInstr::I32Const(block.id as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));

        for instr in &block.instrs {
            emit_ir_instr(
                &mut b,
                instr,
                &regs,
                tmp_p,
                tmp_i,
                call_buf,
                pool,
                fn_map,
                table_map,
                rt,
            );
        }

        match &block.terminator {
            Terminator::Jump(next) => {
                b.emit(WInstr::I32Const(*next as i32));
                b.emit(WInstr::LocalSet(pc));
                b.emit(WInstr::Br(1));
            }
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                b.emit(WInstr::LocalGet(regs[*cond]));
                b.emit(WInstr::Call(rt.is_truthy));
                b.emit(WInstr::If(BlockType::Val(ValType::I32)));
                b.emit(WInstr::I32Const(*then_bb as i32));
                b.emit(WInstr::Else);
                b.emit(WInstr::I32Const(*else_bb as i32));
                b.emit(WInstr::End);
                b.emit(WInstr::LocalSet(pc));
                b.emit(WInstr::Br(1));
            }
            Terminator::Return(Some(r)) => {
                b.emit(WInstr::LocalGet(regs[*r]));
                b.emit(WInstr::Return);
            }
            Terminator::Return(None) => {
                b.emit(WInstr::Call(rt.new_unit));
                b.emit(WInstr::Return);
            }
        }

        b.emit(WInstr::End);
    }

    // Break out of loop if pc didn't match any block
    b.emit(WInstr::Br(1));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::Call(rt.new_unit));
    b.build(&func.name, None, Some(ValType::I64))
}

#[allow(clippy::too_many_arguments)]
fn emit_pack_args(
    b: &mut FnBuilder,
    args: &[usize],
    regs: &[u32],
    call_buf: u32,
    rt: &RtIndices,
) {
    if args.is_empty() {
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(call_buf));
        return;
    }
    b.emit(WInstr::I32Const((args.len() * 8) as i32));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(call_buf));
    for (idx, r) in args.iter().enumerate() {
        b.emit(WInstr::LocalGet(call_buf));
        b.emit(WInstr::LocalGet(regs[*r]));
        b.emit(WInstr::I64Store((idx * 8) as u32));
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_ir_instr(
    b: &mut FnBuilder,
    instr: &IrInstr,
    regs: &[u32],
    tmp_p: u32,
    tmp_i: u32,
    call_buf: u32,
    pool: &NamePool,
    fn_map: &HashMap<String, u32>,
    table_map: &HashMap<String, usize>,
    rt: &RtIndices,
) {
    match instr {
        IrInstr::LoadConst { dst, value } => match value {
            IrConst::Int(v) => {
                b.emit(WInstr::I64Const(*v));
                b.emit(WInstr::Call(rt.new_int));
                b.emit(WInstr::LocalSet(regs[*dst]));
            }
            IrConst::Float(v) => {
                b.emit(WInstr::F64Const(*v));
                b.emit(WInstr::Call(rt.new_float));
                b.emit(WInstr::LocalSet(regs[*dst]));
            }
            IrConst::Bool(v) => {
                b.emit(WInstr::I32Const(if *v { 1 } else { 0 }));
                b.emit(WInstr::Call(rt.new_bool));
                b.emit(WInstr::LocalSet(regs[*dst]));
            }
            IrConst::Char(c) => {
                b.emit(WInstr::I32Const(*c as i32));
                b.emit(WInstr::Call(rt.new_char));
                b.emit(WInstr::LocalSet(regs[*dst]));
            }
            IrConst::String(s) => {
                let id = pool.ids.get(s.as_str()).copied().unwrap_or(0);
                b.emit(WInstr::I32Const(id));
                b.emit(WInstr::Call(rt.str_from_name));
                b.emit(WInstr::LocalSet(regs[*dst]));
            }
            IrConst::Nothing => {
                b.emit(WInstr::Call(rt.new_unit));
                b.emit(WInstr::LocalSet(regs[*dst]));
            }
        },
        IrInstr::Copy { dst, src }
        | IrInstr::Move { dst, src }
        | IrInstr::Borrow { dst, src, .. } => {
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::Clone { dst, src } => {
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::Call(rt.val_clone));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::BinOp {
            dst,
            op,
            left,
            right,
        } => {
            let code = match op {
                BinaryOp::Add => OP_ADD,
                BinaryOp::Sub => OP_SUB,
                BinaryOp::Mul => OP_MUL,
                BinaryOp::Div => OP_DIV,
                BinaryOp::Mod => OP_MOD,
                BinaryOp::Pow => OP_POW,
                BinaryOp::Eq => OP_EQ,
                BinaryOp::NotEq => OP_NE,
                BinaryOp::Lt => OP_LT,
                BinaryOp::LtEq => OP_LE,
                BinaryOp::Gt => OP_GT,
                BinaryOp::GtEq => OP_GE,
                BinaryOp::And => OP_AND,
                BinaryOp::Or => OP_OR,
            };
            b.emit(WInstr::I32Const(code));
            b.emit(WInstr::LocalGet(regs[*left]));
            b.emit(WInstr::LocalGet(regs[*right]));
            b.emit(WInstr::Call(rt.binop));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::UnaryOp { dst, op, src } => {
            let code = match op {
                UnaryOp::Neg => 0,
                UnaryOp::Not => 1,
            };
            b.emit(WInstr::I32Const(code));
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::Call(rt.unary));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::Cast { dst, src, target } => {
            let code = match target {
                CastKind::Int => CAST_INT,
                CastKind::Float => CAST_FLOAT,
                CastKind::Bool => CAST_BOOL,
                CastKind::String => CAST_STR,
                CastKind::Char => CAST_CHAR,
            };
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::I32Const(code));
            b.emit(WInstr::Call(rt.cast));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::MakeList { dst, items } => {
            b.emit(WInstr::I32Const(items.len() as i32));
            b.emit(WInstr::Call(rt.new_list));
            b.emit(WInstr::LocalSet(regs[*dst]));
            for r in items {
                b.emit(WInstr::LocalGet(regs[*dst]));
                b.emit(WInstr::LocalGet(regs[*r]));
                b.emit(WInstr::Call(rt.list_push));
            }
        }
        IrInstr::MakeMap { dst, pairs } => {
            b.emit(WInstr::I32Const(pairs.len() as i32));
            b.emit(WInstr::Call(rt.new_map));
            b.emit(WInstr::LocalSet(regs[*dst]));
            for (k, v) in pairs {
                b.emit(WInstr::LocalGet(regs[*dst]));
                b.emit(WInstr::LocalGet(regs[*k]));
                b.emit(WInstr::LocalGet(regs[*v]));
                b.emit(WInstr::Call(rt.map_insert));
            }
        }
        IrInstr::MakeTuple { dst, items } => {
            b.emit(WInstr::I32Const(items.len() as i32));
            b.emit(WInstr::Call(rt.new_tuple));
            b.emit(WInstr::LocalSet(regs[*dst]));
            // Tuples are fixed-size sequences: record the arity in the value's
            // `aux` field (offset 4), which the runtime uses for structural
            // equality, length and display. Without it a tuple compares equal to
            // every other tuple and renders as `()`.
            b.emit(WInstr::LocalGet(regs[*dst]));
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::I32Const(items.len() as i32));
            b.emit(WInstr::I32Store(4));
            if !items.is_empty() {
                b.emit(WInstr::LocalGet(regs[*dst]));
                b.emit(WInstr::I32WrapI64);
                b.emit(WInstr::I64Load(8));
                b.emit(WInstr::I32WrapI64);
                b.emit(WInstr::LocalSet(tmp_p));
                for (idx, r) in items.iter().enumerate() {
                    b.emit(WInstr::LocalGet(tmp_p));
                    b.emit(WInstr::LocalGet(regs[*r]));
                    b.emit(WInstr::I64Store((idx * 8) as u32));
                }
            }
        }
        IrInstr::MakeRecord { dst, name, fields } => {
            let tid = pool.ids.get(name.as_str()).copied().unwrap_or(0);
            b.emit(WInstr::I32Const(tid));
            b.emit(WInstr::I32Const(fields.len() as i32));
            b.emit(WInstr::Call(rt.new_record));
            b.emit(WInstr::LocalSet(regs[*dst]));
            if !fields.is_empty() {
                b.emit(WInstr::LocalGet(regs[*dst]));
                b.emit(WInstr::I32WrapI64);
                b.emit(WInstr::I64Load(8));
                b.emit(WInstr::I32WrapI64);
                b.emit(WInstr::LocalSet(tmp_p));
                for (idx, (fname, r)) in fields.iter().enumerate() {
                    let fid = pool.ids.get(fname.as_str()).copied().unwrap_or(0);
                    let off = (idx * 16) as u32;
                    b.emit(WInstr::LocalGet(tmp_p));
                    b.emit(WInstr::I64Const(fid as i64));
                    b.emit(WInstr::I64Store(off));
                    b.emit(WInstr::LocalGet(tmp_p));
                    b.emit(WInstr::LocalGet(regs[*r]));
                    b.emit(WInstr::I64Store(off + 8));
                }
            }
        }
        IrInstr::MakeVariant {
            dst,
            choice,
            variant,
            payload,
        } => {
            let vid = pool.ids.get(variant.as_str()).copied().unwrap_or(0);
            let cid = pool.ids.get(choice.as_str()).copied().unwrap_or(0);
            b.emit(WInstr::I32Const(vid));
            b.emit(WInstr::I32Const(cid));
            b.emit(WInstr::I32Const(payload.len() as i32));
            b.emit(WInstr::Call(rt.new_variant));
            b.emit(WInstr::LocalSet(regs[*dst]));
            if !payload.is_empty() {
                b.emit(WInstr::LocalGet(regs[*dst]));
                b.emit(WInstr::I32WrapI64);
                b.emit(WInstr::I64Load(8));
                b.emit(WInstr::I32WrapI64);
                b.emit(WInstr::LocalSet(tmp_p));
                for (idx, r) in payload.iter().enumerate() {
                    b.emit(WInstr::LocalGet(tmp_p));
                    b.emit(WInstr::LocalGet(regs[*r]));
                    b.emit(WInstr::I64Store((idx * 8) as u32));
                }
            }
        }
        IrInstr::MakeClosure {
            dst,
            fn_name,
            captures,
        } => {
            let tidx = table_map.get(fn_name.as_str()).copied().unwrap_or(0) as i32;
            b.emit(WInstr::I32Const(tidx));
            b.emit(WInstr::I32Const(captures.len() as i32));
            b.emit(WInstr::Call(rt.new_closure));
            b.emit(WInstr::LocalSet(regs[*dst]));
            if !captures.is_empty() {
                b.emit(WInstr::LocalGet(regs[*dst]));
                b.emit(WInstr::I32WrapI64);
                b.emit(WInstr::I64Load(8));
                b.emit(WInstr::I32WrapI64);
                b.emit(WInstr::LocalSet(tmp_p));
                for (idx, r) in captures.iter().enumerate() {
                    b.emit(WInstr::LocalGet(tmp_p));
                    b.emit(WInstr::LocalGet(regs[*r]));
                    b.emit(WInstr::I64Store((idx * 8) as u32));
                }
            }
        }
        IrInstr::GetField { dst, obj, field } => {
            let fid = pool.ids.get(field.as_str()).copied().unwrap_or(0);
            let tuple_idx = field.parse::<i32>().unwrap_or(-1);
            b.emit(WInstr::LocalGet(regs[*obj]));
            b.emit(WInstr::I32Const(fid));
            b.emit(WInstr::I32Const(tuple_idx));
            b.emit(WInstr::Call(rt.get_field));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::SetField { obj, field, value } => {
            let fid = pool.ids.get(field.as_str()).copied().unwrap_or(0);
            b.emit(WInstr::LocalGet(regs[*obj]));
            b.emit(WInstr::I32Const(fid));
            b.emit(WInstr::LocalGet(regs[*value]));
            b.emit(WInstr::Call(rt.set_field));
        }
        IrInstr::GetIndex { dst, obj, index } => {
            b.emit(WInstr::LocalGet(regs[*obj]));
            b.emit(WInstr::LocalGet(regs[*index]));
            b.emit(WInstr::Call(rt.get_index));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::SetIndex { obj, index, value } => {
            b.emit(WInstr::LocalGet(regs[*obj]));
            b.emit(WInstr::LocalGet(regs[*index]));
            b.emit(WInstr::LocalGet(regs[*value]));
            b.emit(WInstr::Call(rt.set_index));
        }
        IrInstr::IsVariant { dst, src, variant } => {
            let vid = pool.ids.get(variant.as_str()).copied().unwrap_or(-1);
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::I32Const(vid));
            b.emit(WInstr::Call(rt.is_variant));
            b.emit(WInstr::Call(rt.new_bool));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::UnwrapVariantField { dst, src, index } => {
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::I32Const(*index as i32));
            b.emit(WInstr::Call(rt.variant_field));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::UnwrapOrReturn { dst, src } => {
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalTee(tmp_p));
            b.emit(WInstr::I32Load(0));
            b.emit(WInstr::I32Const(TAG_VARIANT));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(tmp_p));
            b.emit(WInstr::I32Load(4));
            b.emit(WInstr::LocalTee(tmp_i));
            b.emit(WInstr::I32Const(NAME_OK));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(NAME_SOME));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::I32Or);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::Call(rt.variant_field));
            b.emit(WInstr::LocalSet(regs[*dst]));
            b.emit(WInstr::Else);
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(NAME_ERR));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(NAME_NONE));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::I32Or);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::Return);
            b.emit(WInstr::Else);
            b.emit(WInstr::Unreachable);
            b.emit(WInstr::End);
            b.emit(WInstr::End);
            b.emit(WInstr::Else);
            b.emit(WInstr::Unreachable);
            b.emit(WInstr::End);
        }
        IrInstr::Call { dst, callee, args } => {
            emit_pack_args(b, args, regs, call_buf, rt);
            match callee {
                CallTarget::Named(name) => {
                    if let Some(&fidx) = fn_map.get(name.as_str()) {
                        b.emit(WInstr::LocalGet(call_buf));
                        b.emit(WInstr::I32Const(args.len() as i32));
                        b.emit(WInstr::Call(fidx));
                    } else {
                        let bid = pool.ids.get(name.as_str()).copied().unwrap_or(-1);
                        b.emit(WInstr::I32Const(bid));
                        b.emit(WInstr::LocalGet(call_buf));
                        b.emit(WInstr::I32Const(args.len() as i32));
                        b.emit(WInstr::Call(rt.call_builtin));
                    }
                    b.emit(WInstr::LocalSet(regs[*dst]));
                }
                CallTarget::Dynamic(creg) => {
                    b.emit(WInstr::LocalGet(regs[*creg]));
                    b.emit(WInstr::LocalGet(call_buf));
                    b.emit(WInstr::I32Const(args.len() as i32));
                    b.emit(WInstr::Call(rt.call_closure));
                    b.emit(WInstr::LocalSet(regs[*dst]));
                }
            }
        }
        IrInstr::CallMethod {
            dst,
            receiver,
            method,
            args,
        } => {
            emit_pack_args(b, args, regs, call_buf, rt);
            let mid = pool.ids.get(method.as_str()).copied().unwrap_or(-1);
            b.emit(WInstr::LocalGet(regs[*receiver]));
            b.emit(WInstr::I32Const(mid));
            b.emit(WInstr::LocalGet(call_buf));
            b.emit(WInstr::I32Const(args.len() as i32));
            b.emit(WInstr::Call(rt.call_method));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::Spawn {
            dst,
            fn_name,
            captures,
        } => {
            emit_pack_args(b, captures, regs, call_buf, rt);
            if let Some(&fidx) = fn_map.get(fn_name.as_str()) {
                b.emit(WInstr::LocalGet(call_buf));
                b.emit(WInstr::I32Const(captures.len() as i32));
                b.emit(WInstr::Call(fidx));
            } else {
                b.emit(WInstr::Call(rt.new_unit));
            }
            b.emit(WInstr::Call(rt.new_task));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::Await { dst, task } => {
            b.emit(WInstr::LocalGet(regs[*task]));
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::I64Load(8));
            b.emit(WInstr::LocalSet(regs[*dst]));
        }
        IrInstr::Yield { src } => {
            b.emit(WInstr::LocalGet(regs[*src]));
            b.emit(WInstr::Call(rt.yield_val));
        }
        IrInstr::Assert { cond, .. } => {
            b.emit(WInstr::LocalGet(regs[*cond]));
            b.emit(WInstr::Call(rt.is_truthy));
            b.emit(WInstr::I32Eqz);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::Unreachable);
            b.emit(WInstr::End);
        }
        IrInstr::Drop { .. } | IrInstr::Nop => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use syla_ir::BasicBlock;

    fn sample_ir_module(blocks: Vec<BasicBlock>, functions: Vec<IrFunction>) -> IrModule {
        let mut all_fns = functions;
        let main_idx = all_fns.len();
        all_fns.push(IrFunction {
            name: "main".to_string(),
            params: vec![],
            num_captures: 0,
            num_regs: 16,
            blocks,
        });
        IrModule {
            functions: all_fns,
            main_fn: main_idx,
            capabilities: HashSet::new(),
            extern_fns: vec![],
            extern_sigs: vec![],
            tests: vec![],
            exports: vec![],
        }
    }

    #[test]
    fn wasm_magic_and_wat_exports() {
        let ir = sample_ir_module(
            vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::LoadConst { dst: 0, value: IrConst::Int(20) },
                    IrInstr::LoadConst { dst: 1, value: IrConst::Int(22) },
                    IrInstr::BinOp {
                        dst: 2,
                        op: BinaryOp::Add,
                        left: 0,
                        right: 1,
                    },
                    IrInstr::Yield { src: 2 },
                ],
                terminator: Terminator::Return(Some(2)),
            }],
            vec![],
        );
        let wat = emit_wat(&ir);
        let bin = emit_wasm_binary(&ir);
        assert_eq!(&bin[0..4], b"\0asm");
        assert_eq!(&bin[4..8], &[1, 0, 0, 0]);
        assert!(wat.contains("(module"));
        assert!(wat.contains("syla_yield_i64"));
        assert!(wat.contains("_start"));
    }

    #[test]
    fn wasm_lowers_closures_variants_and_collections() {
        let dbl = IrFunction {
            name: "dbl".to_string(),
            params: vec!["x".to_string()],
            num_captures: 0,
            num_regs: 2,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::LoadConst { dst: 1, value: IrConst::Int(2) },
                    IrInstr::BinOp {
                        dst: 0,
                        op: BinaryOp::Mul,
                        left: 0,
                        right: 1,
                    },
                ],
                terminator: Terminator::Return(Some(0)),
            }],
        };
        let ir = sample_ir_module(
            vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::MakeClosure {
                        dst: 0,
                        fn_name: "dbl".to_string(),
                        captures: vec![],
                    },
                    IrInstr::LoadConst { dst: 1, value: IrConst::Int(21) },
                    IrInstr::Call {
                        dst: 2,
                        callee: CallTarget::Dynamic(0),
                        args: vec![1],
                    },
                    IrInstr::MakeVariant {
                        dst: 3,
                        choice: "Option".to_string(),
                        variant: "Some".to_string(),
                        payload: vec![2],
                    },
                    IrInstr::LoadConst { dst: 4, value: IrConst::String("k".into()) },
                    IrInstr::MakeMap { dst: 5, pairs: vec![(4, 2)] },
                    IrInstr::Call {
                        dst: 6,
                        callee: CallTarget::Named("Set::new".to_string()),
                        args: vec![],
                    },
                    IrInstr::CallMethod {
                        dst: 7,
                        receiver: 6,
                        method: "insert".to_string(),
                        args: vec![4],
                    },
                    IrInstr::UnwrapOrReturn { dst: 8, src: 3 },
                    IrInstr::Yield { src: 8 },
                ],
                terminator: Terminator::Return(Some(8)),
            }],
            vec![dbl],
        );
        let wat = emit_wat(&ir);
        let bin = emit_wasm_binary(&ir);
        assert!(bin.len() > 200);
        assert!(wat.contains("call_indirect"));
        assert!(wat.contains("syla_yield_str"));
    }

    fn run_wasm_in_node(wasm: &[u8]) -> Result<Vec<String>, String> {
        use std::process::Command;
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("syla_wasm_unit_{}_{}", std::process::id(), nanos));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let wasm_path = dir.join("prog.wasm");
        let js_path = dir.join("runner.js");
        std::fs::write(&wasm_path, wasm).map_err(|e| e.to_string())?;
        let runner = r#"
const fs = require('fs');
const bytes = fs.readFileSync(process.argv[2]);
let mem;
const out = [];
const imports = {
  env: {
    syla_yield_i64(v) { out.push(String(v)); },
    syla_yield_f64(v) { out.push(String(v)); },
    syla_yield_bool(v) { out.push(v ? 'true' : 'false'); },
    syla_yield_str(ptr, len) {
      const buf = new Uint8Array(mem.buffer, ptr >>> 0, len >>> 0);
      out.push(new TextDecoder('utf8').decode(buf));
    }
  }
};
WebAssembly.instantiate(bytes, imports).then(({ instance }) => {
  mem = instance.exports.memory;
  instance.exports._start();
  process.stdout.write(JSON.stringify(out));
}).catch(err => {
  process.stderr.write(String(err));
  process.exit(1);
});
"#;
        std::fs::write(&js_path, runner).map_err(|e| e.to_string())?;
        let output = Command::new("node")
            .args([js_path.to_str().unwrap(), wasm_path.to_str().unwrap()])
            .output()
            .map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        if output.status.success() {
            let txt = String::from_utf8_lossy(&output.stdout);
            let inner = txt.trim();
            // Simple JSON array parser over emitted string tokens for unit check.
            Ok(vec![inner.to_string()])
        } else {
            Err(String::from_utf8_lossy(&output.stderr).to_string())
        }
    }

    #[test]
    fn wasm_reactive_dynamic_signals_and_cycle_trap_execute_in_node() {
        // Test dynamic branch switching (Boolean + String), diamond recomputation, dispose, and cycle trap.
        let compute_branch = IrFunction {
            name: "compute_branch".into(),
            params: vec![],
            num_captures: 3, // [flag_sig, left_sig, right_sig]
            num_regs: 8,
            blocks: vec![
                BasicBlock {
                    id: 0,
                    instrs: vec![IrInstr::Call {
                        dst: 3,
                        callee: CallTarget::Named("reactive::get".into()),
                        args: vec![0],
                    }],
                    terminator: Terminator::Branch {
                        cond: 3,
                        then_bb: 1,
                        else_bb: 2,
                    },
                },
                BasicBlock {
                    id: 1,
                    instrs: vec![IrInstr::Call {
                        dst: 4,
                        callee: CallTarget::Named("reactive::get".into()),
                        args: vec![1],
                    }],
                    terminator: Terminator::Return(Some(4)),
                },
                BasicBlock {
                    id: 2,
                    instrs: vec![IrInstr::Call {
                        dst: 4,
                        callee: CallTarget::Named("reactive::get".into()),
                        args: vec![2],
                    }],
                    terminator: Terminator::Return(Some(4)),
                },
            ],
        };
        let ir = sample_ir_module(
            vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::LoadConst { dst: 0, value: IrConst::Bool(true) },
                    IrInstr::Call { dst: 1, callee: CallTarget::Named("reactive::cell".into()), args: vec![0] },
                    IrInstr::LoadConst { dst: 2, value: IrConst::String("L1".into()) },
                    IrInstr::Call { dst: 3, callee: CallTarget::Named("reactive::cell".into()), args: vec![2] },
                    IrInstr::LoadConst { dst: 4, value: IrConst::String("R1".into()) },
                    IrInstr::Call { dst: 5, callee: CallTarget::Named("reactive::cell".into()), args: vec![4] },
                    IrInstr::MakeClosure { dst: 6, fn_name: "compute_branch".into(), captures: vec![1, 3, 5] },
                    IrInstr::Call { dst: 7, callee: CallTarget::Named("reactive::computed".into()), args: vec![6] },
                    IrInstr::Call { dst: 8, callee: CallTarget::Named("reactive::get".into()), args: vec![7] },
                    IrInstr::Yield { src: 8 },
                    // Switch branch flag -> false (now tracks right_sig!)
                    IrInstr::LoadConst { dst: 9, value: IrConst::Bool(false) },
                    IrInstr::Call { dst: 10, callee: CallTarget::Named("reactive::set".into()), args: vec![1, 9] },
                    IrInstr::Call { dst: 8, callee: CallTarget::Named("reactive::get".into()), args: vec![7] },
                    IrInstr::Yield { src: 8 },
                    // Update right_sig -> "R2"
                    IrInstr::LoadConst { dst: 11, value: IrConst::String("R2".into()) },
                    IrInstr::Call { dst: 10, callee: CallTarget::Named("reactive::set".into()), args: vec![5, 11] },
                    IrInstr::Call { dst: 8, callee: CallTarget::Named("reactive::get".into()), args: vec![7] },
                    IrInstr::Yield { src: 8 },
                    IrInstr::Call { dst: 10, callee: CallTarget::Named("reactive::dispose".into()), args: vec![7] },
                ],
                terminator: Terminator::Return(Some(10)),
            }],
            vec![compute_branch],
        );
        let wasm = emit_wasm_binary(&ir);
        let out = run_wasm_in_node(&wasm).expect("WASM dynamic Signal execution failed");
        assert_eq!(out[0], r#"["L1","R1","R2"]"#);

        // Self-referential computed signal must trap on cycle detection
        let cycle_fn = IrFunction {
            name: "cycle_fn".into(),
            params: vec![],
            num_captures: 1, // box list containing signal handle
            num_regs: 4,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::LoadConst { dst: 1, value: IrConst::Int(0) },
                    IrInstr::GetIndex { dst: 2, obj: 0, index: 1 },
                    IrInstr::Call { dst: 3, callee: CallTarget::Named("reactive::get".into()), args: vec![2] },
                ],
                terminator: Terminator::Return(Some(3)),
            }],
        };
        let cycle_ir = sample_ir_module(
            vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::LoadConst { dst: 1, value: IrConst::Int(0) },
                    IrInstr::Call { dst: 0, callee: CallTarget::Named("reactive::cell".into()), args: vec![1] },
                    IrInstr::MakeList { dst: 2, items: vec![0] },
                    IrInstr::MakeClosure { dst: 3, fn_name: "cycle_fn".into(), captures: vec![2] },
                    IrInstr::Call { dst: 4, callee: CallTarget::Named("reactive::computed".into()), args: vec![3] },
                    IrInstr::SetIndex { obj: 2, index: 1, value: 4 },
                    IrInstr::Call { dst: 5, callee: CallTarget::Named("reactive::get".into()), args: vec![4] },
                ],
                terminator: Terminator::Return(Some(5)),
            }],
            vec![cycle_fn],
        );
        let cycle_wasm = emit_wasm_binary(&cycle_ir);
        let res = run_wasm_in_node(&cycle_wasm);
        assert!(res.is_err(), "WASM reactive cycle must trap cleanly");
    }

    #[test]
    fn wasm_cooperative_async_executes_in_node() {
        let ir = sample_ir_module(
            vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::Call { dst: 0, callee: CallTarget::Named("FutureExecutor::new".into()), args: vec![] },
                    IrInstr::LoadConst { dst: 1, value: IrConst::Int(1) },
                    IrInstr::Call { dst: 2, callee: CallTarget::Named("Channel::bounded".into()), args: vec![1] },
                    IrInstr::CallMethod { dst: 3, receiver: 2, method: "recv_async".into(), args: vec![] },
                    IrInstr::CallMethod { dst: 4, receiver: 0, method: "spawn".into(), args: vec![3] },
                    IrInstr::LoadConst { dst: 5, value: IrConst::Int(77) },
                    IrInstr::CallMethod { dst: 6, receiver: 2, method: "send_async".into(), args: vec![5] },
                    IrInstr::CallMethod { dst: 7, receiver: 0, method: "spawn".into(), args: vec![6] },
                    IrInstr::Call { dst: 8, callee: CallTarget::Named("async::join".into()), args: vec![4, 7] },
                    IrInstr::CallMethod { dst: 9, receiver: 0, method: "block_on".into(), args: vec![8] },
                    IrInstr::GetField { dst: 10, obj: 9, field: "0".into() },
                    IrInstr::UnwrapOrReturn { dst: 11, src: 10 },
                    IrInstr::Yield { src: 11 },
                ],
                terminator: Terminator::Return(Some(11)),
            }],
            vec![],
        );
        let wasm = emit_wasm_binary(&ir);
        let out = run_wasm_in_node(&wasm).expect("WASM async execution failed");
        assert_eq!(out[0], r#"["77"]"#);
    }
}
