//! Portable, statically-validated stack/CFG bytecode format (`.sylabc`) and VM.
//!
//! Format version 1 (`MAGIC = b"SYLABC\0\0"`, `VERSION = 1`):
//! - Header (16 bytes): magic (8), version u32 LE (4), flags u32 LE (4)
//! - Constant pool: ints, floats (IEEE-754 bits), bools, chars, UTF-8 strings, unit
//! - Module metadata: `main_fn` index and declared capability names
//! - Function table: parameters, capture count, register frame size, max operand stack,
//!   and basic blocks with linear stack-bytecode streams + explicit CFG terminators.
//!
//! Every `.sylabc` binary is strictly validated by [`decode_and_validate`] BEFORE any
//! instruction executes: magic, version, truncation, trailing bytes, opcodes, constant
//! pool tags/indices, function/register/block bounds, and static operand-stack height
//! (underflow/overflow and block-exit balance) are all checked deterministically.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use syla_ast::{BinaryOp, UnaryOp};
use syla_ir::{CallTarget, CastKind, IrConst, IrFunction, IrInstr, IrModule, Terminator};
use syla_stdlib::{
    RuntimePolicy, SylaTaskScope, TaskHandle, Value, call_builtin, compare_values,
    current_cancel_token, enter_cancel_token, make_err, make_none, make_ok, make_some,
    set_contains_val, set_insert_val, set_remove_val, set_to_list_val, try_acquire_task_slot,
};
use syla_types::Capability;

use crate::VmResult;

/// Magic header for SYLA portable bytecode files (`.sylabc`).
pub const MAGIC: [u8; 8] = *b"SYLABC\x00\x00";
/// Current `.sylabc` container format version.
pub const VERSION: u32 = 1;

const MAX_CONSTS: usize = 1_000_000;
const MAX_STRING_BYTES: usize = 16 * 1024 * 1024;
const MAX_CAPS: usize = 64;
const MAX_FNS: usize = 65_536;
const MAX_PARAMS: usize = 4_096;
const MAX_REGS: usize = 65_536;
const MAX_STACK_LIMIT: usize = 16_384;
const MAX_BLOCKS: usize = 65_536;
const MAX_CODE_BYTES: usize = 4 * 1024 * 1024;

// Constant pool tags
const CONST_UNIT: u8 = 0x00;
const CONST_INT: u8 = 0x01;
const CONST_FLOAT: u8 = 0x02;
const CONST_BOOL: u8 = 0x03;
const CONST_CHAR: u8 = 0x04;
const CONST_STRING: u8 = 0x05;

// Bytecode opcodes
const OP_NOP: u8 = 0x01;
const OP_PUSH_CONST: u8 = 0x02;
const OP_POP: u8 = 0x03;
const OP_DUP: u8 = 0x04;
const OP_LOAD_LOCAL: u8 = 0x05;
const OP_STORE_LOCAL: u8 = 0x06;
const OP_DROP_LOCAL: u8 = 0x07;
const OP_MAKE_REF: u8 = 0x08;
const OP_DEEP_CLONE: u8 = 0x09;

const OP_BINOP: u8 = 0x10;
const OP_UNARYOP: u8 = 0x11;
const OP_CAST: u8 = 0x12;

const OP_MAKE_LIST: u8 = 0x20;
const OP_MAKE_MAP: u8 = 0x21;
const OP_MAKE_TUPLE: u8 = 0x22;
const OP_MAKE_RECORD: u8 = 0x23;
const OP_MAKE_VARIANT: u8 = 0x24;
const OP_MAKE_CLOSURE: u8 = 0x25;
const OP_GET_FIELD: u8 = 0x26;
const OP_SET_FIELD: u8 = 0x27;
const OP_GET_INDEX: u8 = 0x28;
const OP_SET_INDEX: u8 = 0x29;
const OP_IS_VARIANT: u8 = 0x2A;
const OP_UNWRAP_VARIANT_FIELD: u8 = 0x2B;
const OP_UNWRAP_OR_RETURN: u8 = 0x2C;

const OP_CALL_FN: u8 = 0x30;
const OP_CALL_BUILTIN: u8 = 0x31;
const OP_CALL_DYNAMIC: u8 = 0x32;
const OP_CALL_METHOD: u8 = 0x33;
const OP_SPAWN_FN: u8 = 0x34;
const OP_AWAIT_TASK: u8 = 0x35;

const OP_YIELD: u8 = 0x40;
const OP_ASSERT: u8 = 0x41;

// Terminator tags
const TERM_JUMP: u8 = 0x00;
const TERM_BRANCH: u8 = 0x01;
const TERM_RETURN_VOID: u8 = 0x02;
const TERM_RETURN_VAL: u8 = 0x03;
const TERM_TRAP: u8 = 0x04;

/// A constant entry stored in a `.sylabc` module's constant pool.
#[derive(Debug, Clone, PartialEq)]
pub enum BytecodeConst {
    Unit,
    Int(i64),
    Float(f64),
    Bool(bool),
    Char(char),
    String(String),
}

/// A decoded stack-bytecode instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BytecodeOp {
    Nop,
    PushConst(u32),
    Pop,
    Dup,
    LoadLocal(u32),
    StoreLocal(u32),
    DropLocal(u32),
    MakeRef(bool),
    DeepClone,
    BinOp(u8),
    UnaryOp(u8),
    Cast(u8),
    MakeList(u32),
    MakeMap(u32),
    MakeTuple(u32),
    MakeRecord { type_const: u32, field_consts: Vec<u32> },
    MakeVariant { choice_const: u32, variant_const: u32, payload_count: u32 },
    MakeClosure { fn_idx: u32, cap_count: u32 },
    GetField(u32),
    SetField(u32),
    GetIndex,
    SetIndex,
    IsVariant(u32),
    UnwrapVariantField(u32),
    UnwrapOrReturn,
    CallFn { fn_idx: u32, argc: u32 },
    CallBuiltin { name_const: u32, argc: u32 },
    CallDynamic(u32),
    CallMethod { method_const: u32, argc: u32 },
    SpawnFn { fn_idx: u32, cap_count: u32 },
    AwaitTask,
    Yield,
    Assert(Option<u32>),
}

/// A decoded CFG basic-block terminator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BytecodeTerm {
    Jump(u32),
    Branch { then_bb: u32, else_bb: u32 },
    ReturnVoid,
    ReturnVal,
    Trap,
}

/// A decoded and validated basic block.
#[derive(Debug, Clone)]
pub struct BytecodeBlock {
    pub ops: Vec<BytecodeOp>,
    pub raw_code: Vec<u8>,
    pub term: BytecodeTerm,
}

/// A decoded and validated function.
#[derive(Debug, Clone)]
pub struct BytecodeFunction {
    pub name: String,
    pub name_const: u32,
    pub params: Vec<u32>,
    pub num_captures: u32,
    pub num_regs: u32,
    pub max_stack: u32,
    pub blocks: Vec<BytecodeBlock>,
}

/// A complete validated `.sylabc` module ready for deterministic execution or encoding.
#[derive(Debug, Clone)]
pub struct BytecodeModule {
    pub consts: Vec<BytecodeConst>,
    pub main_fn: u32,
    pub cap_consts: Vec<u32>,
    pub capabilities: HashSet<Capability>,
    pub functions: Vec<BytecodeFunction>,
}

/// Compiles a verified [`IrModule`] into a validated `.sylabc` binary payload.
pub fn compile_to_bytecode(module: &IrModule) -> Result<Vec<u8>, String> {
    if module.functions.is_empty() {
        return Err("cannot compile empty IR module to bytecode".to_string());
    }
    if module.main_fn >= module.functions.len() {
        return Err(format!(
            "invalid main_fn index {} for {} functions",
            module.main_fn,
            module.functions.len()
        ));
    }

    let mut consts = ConstInterner::default();
    let mut cap_consts = Vec::new();
    let mut cap_names: Vec<&str> = module.capabilities.iter().map(|c| c.canonical_name()).collect();
    cap_names.sort_unstable();
    for cname in cap_names {
        cap_consts.push(consts.intern_string(cname));
    }

    let fn_indices: HashMap<String, u32> = module
        .functions
        .iter()
        .enumerate()
        .map(|(i, f)| (f.name.clone(), i as u32))
        .collect();
    let fn_expected_argc: Vec<u32> = module
        .functions
        .iter()
        .map(|f| (f.num_captures + f.params.len()) as u32)
        .collect();
    let fn_expected_caps: Vec<u32> = module
        .functions
        .iter()
        .map(|f| f.num_captures as u32)
        .collect();
    let extern_set: HashSet<String> = module
        .extern_fns
        .iter()
        .cloned()
        .chain(module.extern_sigs.iter().map(|s| s.name.clone()))
        .collect();

    let mut bc_funcs = Vec::with_capacity(module.functions.len());
    for func in &module.functions {
        bc_funcs.push(lower_ir_fn(
            func,
            &fn_indices,
            &fn_expected_argc,
            &fn_expected_caps,
            &extern_set,
            &mut consts,
        )?);
    }

    let bc_mod = BytecodeModule {
        consts: consts.items,
        main_fn: module.main_fn as u32,
        cap_consts,
        capabilities: module.capabilities.clone(),
        functions: bc_funcs,
    };

    let bytes = encode_module(&bc_mod);
    // Validate our own emitted output as an invariant check.
    let _ = decode_and_validate(&bytes)?;
    Ok(bytes)
}

/// Encodes a [`BytecodeModule`] into `.sylabc` binary bytes.
pub fn encode_module(module: &BytecodeModule) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&MAGIC);
    push_u32(&mut out, VERSION);
    push_u32(&mut out, 0); // flags

    push_u32(&mut out, module.consts.len() as u32);
    for c in &module.consts {
        match c {
            BytecodeConst::Unit => out.push(CONST_UNIT),
            BytecodeConst::Int(v) => {
                out.push(CONST_INT);
                out.extend_from_slice(&v.to_le_bytes());
            }
            BytecodeConst::Float(v) => {
                out.push(CONST_FLOAT);
                out.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            BytecodeConst::Bool(b) => {
                out.push(CONST_BOOL);
                out.push(if *b { 1 } else { 0 });
            }
            BytecodeConst::Char(ch) => {
                out.push(CONST_CHAR);
                push_u32(&mut out, *ch as u32);
            }
            BytecodeConst::String(s) => {
                out.push(CONST_STRING);
                push_u32(&mut out, s.len() as u32);
                out.extend_from_slice(s.as_bytes());
            }
        }
    }

    push_u32(&mut out, module.main_fn);
    push_u32(&mut out, module.cap_consts.len() as u32);
    for &cidx in &module.cap_consts {
        push_u32(&mut out, cidx);
    }

    push_u32(&mut out, module.functions.len() as u32);
    for f in &module.functions {
        push_u32(&mut out, f.name_const);
        push_u32(&mut out, f.params.len() as u32);
        for &p in &f.params {
            push_u32(&mut out, p);
        }
        push_u32(&mut out, f.num_captures);
        push_u32(&mut out, f.num_regs);
        push_u32(&mut out, f.max_stack);
        push_u32(&mut out, f.blocks.len() as u32);
        for b in &f.blocks {
            push_u32(&mut out, b.raw_code.len() as u32);
            out.extend_from_slice(&b.raw_code);
            match b.term {
                BytecodeTerm::Jump(t) => {
                    out.push(TERM_JUMP);
                    push_u32(&mut out, t);
                }
                BytecodeTerm::Branch { then_bb, else_bb } => {
                    out.push(TERM_BRANCH);
                    push_u32(&mut out, then_bb);
                    push_u32(&mut out, else_bb);
                }
                BytecodeTerm::ReturnVoid => {
                    out.push(TERM_RETURN_VOID);
                }
                BytecodeTerm::ReturnVal => {
                    out.push(TERM_RETURN_VAL);
                }
                BytecodeTerm::Trap => {
                    out.push(TERM_TRAP);
                }
            }
        }
    }

    out
}

/// Decodes and strictly validates a `.sylabc` binary buffer BEFORE any execution.
pub fn decode_and_validate(bytes: &[u8]) -> Result<BytecodeModule, String> {
    let mut r = Reader::new(bytes);

    let magic = r.read_bytes(8).map_err(|_| {
        "bytecode validation error: truncated header (expected 8-byte SYLABC magic)".to_string()
    })?;
    if magic != MAGIC {
        return Err(format!(
            "bytecode validation error: bad magic bytes {:?} (expected {:?})",
            magic, MAGIC
        ));
    }

    let version = r.read_u32("version")?;
    if version != VERSION {
        return Err(format!(
            "bytecode validation error: unsupported bytecode version {} (expected {})",
            version, VERSION
        ));
    }
    let flags = r.read_u32("flags")?;
    if flags != 0 {
        return Err(format!(
            "bytecode validation error: unsupported non-zero flags 0x{:08X}",
            flags
        ));
    }

    let const_count = r.read_u32("const_count")? as usize;
    if const_count > MAX_CONSTS {
        return Err(format!(
            "bytecode validation error: constant pool size {} exceeds limit {}",
            const_count, MAX_CONSTS
        ));
    }
    let mut consts = Vec::with_capacity(const_count);
    for idx in 0..const_count {
        let tag = r.read_u8(&format!("const[{}].tag", idx))?;
        let entry = match tag {
            CONST_UNIT => BytecodeConst::Unit,
            CONST_INT => BytecodeConst::Int(r.read_i64(&format!("const[{}].int", idx))?),
            CONST_FLOAT => BytecodeConst::Float(f64::from_bits(
                r.read_u64(&format!("const[{}].float", idx))?,
            )),
            CONST_BOOL => {
                let b = r.read_u8(&format!("const[{}].bool", idx))?;
                match b {
                    0 => BytecodeConst::Bool(false),
                    1 => BytecodeConst::Bool(true),
                    _ => {
                        return Err(format!(
                            "bytecode validation error: invalid boolean constant byte {} at const[{}]",
                            b, idx
                        ))
                    }
                }
            }
            CONST_CHAR => {
                let code = r.read_u32(&format!("const[{}].char", idx))?;
                let ch = char::from_u32(code).ok_or_else(|| {
                    format!(
                        "bytecode validation error: invalid Unicode scalar 0x{:X} at const[{}]",
                        code, idx
                    )
                })?;
                BytecodeConst::Char(ch)
            }
            CONST_STRING => {
                let slen = r.read_u32(&format!("const[{}].str_len", idx))? as usize;
                if slen > MAX_STRING_BYTES {
                    return Err(format!(
                        "bytecode validation error: string constant length {} exceeds limit {}",
                        slen, MAX_STRING_BYTES
                    ));
                }
                let raw = r.read_bytes(slen).map_err(|_| {
                    format!(
                        "bytecode validation error: truncated chunk reading string const[{}]",
                        idx
                    )
                })?;
                let s = std::str::from_utf8(raw).map_err(|e| {
                    format!(
                        "bytecode validation error: invalid UTF-8 in string const[{}]: {}",
                        idx, e
                    )
                })?;
                BytecodeConst::String(s.to_string())
            }
            other => {
                return Err(format!(
                    "bytecode validation error: invalid constant tag 0x{:02X} at const[{}]",
                    other, idx
                ))
            }
        };
        consts.push(entry);
    }

    let main_fn = r.read_u32("main_fn")?;
    let cap_count = r.read_u32("cap_count")? as usize;
    if cap_count > MAX_CAPS {
        return Err(format!(
            "bytecode validation error: capability count {} exceeds limit {}",
            cap_count, MAX_CAPS
        ));
    }
    let mut cap_consts = Vec::with_capacity(cap_count);
    let mut capabilities = HashSet::new();
    for i in 0..cap_count {
        let cidx = r.read_u32(&format!("cap[{}]", i))?;
        let cname = expect_string_const(&consts, cidx, "capability name")?;
        let cap = Capability::from_name(cname).ok_or_else(|| {
            format!(
                "bytecode validation error: unknown capability `{}` in module header",
                cname
            )
        })?;
        capabilities.insert(cap);
        cap_consts.push(cidx);
    }

    let fn_count = r.read_u32("fn_count")? as usize;
    if fn_count == 0 || fn_count > MAX_FNS {
        return Err(format!(
            "bytecode validation error: invalid function count {} (must be 1..={})",
            fn_count, MAX_FNS
        ));
    }
    if (main_fn as usize) >= fn_count {
        return Err(format!(
            "bytecode validation error: main_fn index {} out of bounds for {} functions",
            main_fn, fn_count
        ));
    }

    let mut raw_funcs = Vec::with_capacity(fn_count);
    let mut seen_names = HashSet::new();
    for fi in 0..fn_count {
        let name_const = r.read_u32(&format!("fn[{}].name_const", fi))?;
        let name = expect_string_const(&consts, name_const, "function name")?.to_string();
        if name.is_empty() {
            return Err(format!(
                "bytecode validation error: function {} has empty name",
                fi
            ));
        }
        if !seen_names.insert(name.clone()) {
            return Err(format!(
                "bytecode validation error: duplicate function name `{}`",
                name
            ));
        }

        let param_count = r.read_u32(&format!("fn[{}].param_count", fi))? as usize;
        if param_count > MAX_PARAMS {
            return Err(format!(
                "bytecode validation error: fn `{}` param_count {} exceeds limit {}",
                name, param_count, MAX_PARAMS
            ));
        }
        let mut params = Vec::with_capacity(param_count);
        for pi in 0..param_count {
            let pconst = r.read_u32(&format!("fn[{}].param[{}]", fi, pi))?;
            let _ = expect_string_const(&consts, pconst, "parameter name")?;
            params.push(pconst);
        }

        let num_captures = r.read_u32(&format!("fn[{}].num_captures", fi))?;
        let num_regs = r.read_u32(&format!("fn[{}].num_regs", fi))?;
        let needed_regs = (param_count as u64) + (num_captures as u64);
        if (num_regs as usize) > MAX_REGS || (num_regs as u64) < needed_regs {
            return Err(format!(
                "bytecode validation error: fn `{}` invalid num_regs {} (needed >= {}, max {})",
                name, num_regs, needed_regs, MAX_REGS
            ));
        }

        let max_stack = r.read_u32(&format!("fn[{}].max_stack", fi))?;
        if (max_stack as usize) > MAX_STACK_LIMIT {
            return Err(format!(
                "bytecode validation error: fn `{}` max_stack {} exceeds limit {}",
                name, max_stack, MAX_STACK_LIMIT
            ));
        }

        let block_count = r.read_u32(&format!("fn[{}].block_count", fi))? as usize;
        if block_count == 0 || block_count > MAX_BLOCKS {
            return Err(format!(
                "bytecode validation error: fn `{}` invalid block_count {} (must be 1..={})",
                name, block_count, MAX_BLOCKS
            ));
        }

        let mut raw_blocks = Vec::with_capacity(block_count);
        for bi in 0..block_count {
            let code_len = r.read_u32(&format!("fn[{}].bb[{}].code_len", fi, bi))? as usize;
            if code_len > MAX_CODE_BYTES {
                return Err(format!(
                    "bytecode validation error: fn `{}` bb{} code_len {} exceeds limit {}",
                    name, bi, code_len, MAX_CODE_BYTES
                ));
            }
            let raw_code = r
                .read_bytes(code_len)
                .map_err(|_| {
                    format!(
                        "bytecode validation error: truncated chunk in fn `{}` bb{} code stream",
                        name, bi
                    )
                })?
                .to_vec();
            let term_tag = r.read_u8(&format!("fn[{}].bb[{}].term_tag", fi, bi))?;
            let term = match term_tag {
                TERM_JUMP => {
                    let target = r.read_u32(&format!("fn[{}].bb[{}].jump", fi, bi))?;
                    BytecodeTerm::Jump(target)
                }
                TERM_BRANCH => {
                    let then_bb = r.read_u32(&format!("fn[{}].bb[{}].then_bb", fi, bi))?;
                    let else_bb = r.read_u32(&format!("fn[{}].bb[{}].else_bb", fi, bi))?;
                    BytecodeTerm::Branch { then_bb, else_bb }
                }
                TERM_RETURN_VOID => BytecodeTerm::ReturnVoid,
                TERM_RETURN_VAL => BytecodeTerm::ReturnVal,
                TERM_TRAP => BytecodeTerm::Trap,
                other => {
                    return Err(format!(
                        "bytecode validation error: invalid terminator tag 0x{:02X} in fn `{}` bb{}",
                        other, name, bi
                    ))
                }
            };
            raw_blocks.push((raw_code, term));
        }

        raw_funcs.push((
            name,
            name_const,
            params,
            num_captures,
            num_regs,
            max_stack,
            raw_blocks,
        ));
    }

    if !r.is_eof() {
        return Err(format!(
            "bytecode validation error: {} trailing bytes after end of module",
            r.remaining()
        ));
    }

    // Second pass: decode every instruction stream and statically verify opcodes,
    // all cross-references (consts, fns, locals, blocks), and operand-stack depth.
    let sigs: Vec<(u32, u32)> = raw_funcs
        .iter()
        .map(|(_, _, params, num_captures, _, _, _)| {
            ((params.len() as u32) + *num_captures, *num_captures)
        })
        .collect();

    let mut functions = Vec::with_capacity(raw_funcs.len());
    for (name, name_const, params, num_captures, num_regs, max_stack, raw_blocks) in raw_funcs {
        let block_count = raw_blocks.len() as u32;
        let mut blocks = Vec::with_capacity(raw_blocks.len());
        for (bi, (raw_code, term)) in raw_blocks.into_iter().enumerate() {
            let ops = decode_and_verify_block(
                &name,
                bi,
                &raw_code,
                &term,
                &consts,
                &sigs,
                num_regs,
                max_stack,
                block_count,
            )?;
            blocks.push(BytecodeBlock {
                ops,
                raw_code,
                term,
            });
        }
        functions.push(BytecodeFunction {
            name,
            name_const,
            params,
            num_captures,
            num_regs,
            max_stack,
            blocks,
        });
    }

    Ok(BytecodeModule {
        consts,
        main_fn,
        cap_consts,
        capabilities,
        functions,
    })
}

/// Validates and executes a `.sylabc` binary buffer with the given [`RuntimePolicy`].
pub fn execute_bytecode(
    bytes: &[u8],
    policy: RuntimePolicy,
    print_live: bool,
) -> Result<VmResult, String> {
    let module = decode_and_validate(bytes)?;
    execute_validated(&module, policy, print_live)
}

/// Executes an already-validated [`BytecodeModule`].
pub fn execute_validated(
    module: &BytecodeModule,
    policy: RuntimePolicy,
    print_live: bool,
) -> Result<VmResult, String> {
    let mut effective_policy = policy;
    for cap in &module.capabilities {
        if !effective_policy.denied.contains(cap) {
            effective_policy.allowed.insert(*cap);
        }
    }
    let fn_indices: Arc<HashMap<String, usize>> = Arc::new(
        module
            .functions
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name.clone(), i))
            .collect(),
    );
    let vm = BytecodeVm {
        module: Arc::new(module.clone()),
        fn_indices,
        policy: Arc::new(effective_policy),
        outputs: Arc::new(Mutex::new(Vec::new())),
        dropped_count: Arc::new(Mutex::new(0)),
        reactive: Arc::new(Mutex::new(ReactiveGraph::default())),
        print_live,
    };
    let ret = vm.exec_fn(module.main_fn as usize, Vec::new(), 0)?;
    let yielded = vm.outputs.lock().unwrap().clone();
    let dropped_count = *vm.dropped_count.lock().unwrap();
    Ok(VmResult {
        yielded,
        return_value: ret,
        dropped_count,
    })
}

/// Validates and disassembles a `.sylabc` binary buffer into readable text.
pub fn disassemble_bytecode(bytes: &[u8]) -> Result<String, String> {
    let module = decode_and_validate(bytes)?;
    let mut out = String::new();
    let _ = writeln!(out, "; SYLA Portable Bytecode (.sylabc) v{}", VERSION);
    let mut caps: Vec<&str> = module
        .capabilities
        .iter()
        .map(|c| c.canonical_name())
        .collect();
    caps.sort_unstable();
    let _ = writeln!(out, "; capabilities: [{}]", caps.join(", "));
    let _ = writeln!(out, "; main_fn: #{}", module.main_fn);
    let _ = writeln!(out, "; constants ({}):", module.consts.len());
    for (idx, c) in module.consts.iter().enumerate() {
        let _ = writeln!(out, ";   c{} = {:?}", idx, c);
    }
    for (fi, func) in module.functions.iter().enumerate() {
        let _ = writeln!(
            out,
            "\nfn #{} {} [params={}, captures={}, regs={}, max_stack={}]:",
            fi,
            func.name,
            func.params.len(),
            func.num_captures,
            func.num_regs,
            func.max_stack
        );
        for (bi, bb) in func.blocks.iter().enumerate() {
            let _ = writeln!(out, "  bb{}:", bi);
            for op in &bb.ops {
                let _ = writeln!(out, "    {:?}", op);
            }
            let _ = writeln!(out, "    {:?}", bb.term);
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn decode_and_verify_block(
    fn_name: &str,
    bb_idx: usize,
    raw_code: &[u8],
    term: &BytecodeTerm,
    consts: &[BytecodeConst],
    fn_sigs: &[(u32, u32)], // (expected_argc, expected_captures)
    num_regs: u32,
    max_stack: u32,
    block_count: u32,
) -> Result<Vec<BytecodeOp>, String> {
    let mut r = Reader::new(raw_code);
    let mut ops = Vec::new();
    let mut stack: usize = 0;

    while !r.is_eof() {
        let opcode = r.read_u8(&format!("fn `{}` bb{} opcode", fn_name, bb_idx))?;
        let op = match opcode {
            OP_NOP => BytecodeOp::Nop,
            OP_PUSH_CONST => {
                let cidx = r.read_u32("PushConst.cidx")?;
                check_const_idx(consts, cidx, fn_name, bb_idx)?;
                BytecodeOp::PushConst(cidx)
            }
            OP_POP => BytecodeOp::Pop,
            OP_DUP => BytecodeOp::Dup,
            OP_LOAD_LOCAL => {
                let reg = r.read_u32("LoadLocal.reg")?;
                check_reg_idx(reg, num_regs, fn_name, bb_idx)?;
                BytecodeOp::LoadLocal(reg)
            }
            OP_STORE_LOCAL => {
                let reg = r.read_u32("StoreLocal.reg")?;
                check_reg_idx(reg, num_regs, fn_name, bb_idx)?;
                BytecodeOp::StoreLocal(reg)
            }
            OP_DROP_LOCAL => {
                let reg = r.read_u32("DropLocal.reg")?;
                check_reg_idx(reg, num_regs, fn_name, bb_idx)?;
                BytecodeOp::DropLocal(reg)
            }
            OP_MAKE_REF => {
                let m = r.read_u8("MakeRef.mutable")?;
                if m > 1 {
                    return Err(format!(
                        "bytecode validation error: invalid MakeRef mutability {} in fn `{}` bb{}",
                        m, fn_name, bb_idx
                    ));
                }
                BytecodeOp::MakeRef(m == 1)
            }
            OP_DEEP_CLONE => BytecodeOp::DeepClone,
            OP_BINOP => {
                let code = r.read_u8("BinOp.op")?;
                if binop_from_code(code).is_none() {
                    return Err(format!(
                        "bytecode validation error: invalid BinOp code {} in fn `{}` bb{}",
                        code, fn_name, bb_idx
                    ));
                }
                BytecodeOp::BinOp(code)
            }
            OP_UNARYOP => {
                let code = r.read_u8("UnaryOp.op")?;
                if unaryop_from_code(code).is_none() {
                    return Err(format!(
                        "bytecode validation error: invalid UnaryOp code {} in fn `{}` bb{}",
                        code, fn_name, bb_idx
                    ));
                }
                BytecodeOp::UnaryOp(code)
            }
            OP_CAST => {
                let code = r.read_u8("Cast.kind")?;
                if cast_from_code(code).is_none() {
                    return Err(format!(
                        "bytecode validation error: invalid Cast kind {} in fn `{}` bb{}",
                        code, fn_name, bb_idx
                    ));
                }
                BytecodeOp::Cast(code)
            }
            OP_MAKE_LIST => {
                let count = r.read_u32("MakeList.count")?;
                if (count as usize) > MAX_STACK_LIMIT {
                    return Err(format!(
                        "bytecode validation error: stack overflow MakeList({}) in fn `{}` bb{}",
                        count, fn_name, bb_idx
                    ));
                }
                BytecodeOp::MakeList(count)
            }
            OP_MAKE_MAP => {
                let pairs = r.read_u32("MakeMap.pairs")?;
                if (pairs as usize).saturating_mul(2) > MAX_STACK_LIMIT {
                    return Err(format!(
                        "bytecode validation error: stack overflow MakeMap({}) in fn `{}` bb{}",
                        pairs, fn_name, bb_idx
                    ));
                }
                BytecodeOp::MakeMap(pairs)
            }
            OP_MAKE_TUPLE => {
                let count = r.read_u32("MakeTuple.count")?;
                if (count as usize) > MAX_STACK_LIMIT {
                    return Err(format!(
                        "bytecode validation error: stack overflow MakeTuple({}) in fn `{}` bb{}",
                        count, fn_name, bb_idx
                    ));
                }
                BytecodeOp::MakeTuple(count)
            }
            OP_MAKE_RECORD => {
                let type_const = r.read_u32("MakeRecord.type_const")?;
                let _ = expect_string_const(consts, type_const, "record type")?;
                let count = r.read_u32("MakeRecord.count")?;
                if (count as usize) > MAX_STACK_LIMIT {
                    return Err(format!(
                        "bytecode validation error: stack overflow MakeRecord({}) in fn `{}` bb{}",
                        count, fn_name, bb_idx
                    ));
                }
                let mut field_consts = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    let fconst = r.read_u32("MakeRecord.field_const")?;
                    let _ = expect_string_const(consts, fconst, "record field")?;
                    field_consts.push(fconst);
                }
                BytecodeOp::MakeRecord {
                    type_const,
                    field_consts,
                }
            }
            OP_MAKE_VARIANT => {
                let choice_const = r.read_u32("MakeVariant.choice")?;
                let variant_const = r.read_u32("MakeVariant.variant")?;
                let _ = expect_string_const(consts, choice_const, "choice name")?;
                let _ = expect_string_const(consts, variant_const, "variant name")?;
                let payload_count = r.read_u32("MakeVariant.payload_count")?;
                if (payload_count as usize) > MAX_STACK_LIMIT {
                    return Err(format!(
                        "bytecode validation error: stack overflow MakeVariant({}) in fn `{}` bb{}",
                        payload_count, fn_name, bb_idx
                    ));
                }
                BytecodeOp::MakeVariant {
                    choice_const,
                    variant_const,
                    payload_count,
                }
            }
            OP_MAKE_CLOSURE => {
                let fn_idx = r.read_u32("MakeClosure.fn_idx")?;
                let cap_count = r.read_u32("MakeClosure.cap_count")?;
                let (_, exp_caps) = check_fn_idx(fn_sigs, fn_idx, fn_name, bb_idx)?;
                if cap_count != exp_caps {
                    return Err(format!(
                        "bytecode validation error: MakeClosure capture count {} != fn #{} captures {} in fn `{}` bb{}",
                        cap_count, fn_idx, exp_caps, fn_name, bb_idx
                    ));
                }
                BytecodeOp::MakeClosure { fn_idx, cap_count }
            }
            OP_GET_FIELD => {
                let fconst = r.read_u32("GetField.field")?;
                let _ = expect_string_const(consts, fconst, "field name")?;
                BytecodeOp::GetField(fconst)
            }
            OP_SET_FIELD => {
                let fconst = r.read_u32("SetField.field")?;
                let _ = expect_string_const(consts, fconst, "field name")?;
                BytecodeOp::SetField(fconst)
            }
            OP_GET_INDEX => BytecodeOp::GetIndex,
            OP_SET_INDEX => BytecodeOp::SetIndex,
            OP_IS_VARIANT => {
                let vconst = r.read_u32("IsVariant.variant")?;
                let _ = expect_string_const(consts, vconst, "variant name")?;
                BytecodeOp::IsVariant(vconst)
            }
            OP_UNWRAP_VARIANT_FIELD => {
                let idx = r.read_u32("UnwrapVariantField.index")?;
                BytecodeOp::UnwrapVariantField(idx)
            }
            OP_UNWRAP_OR_RETURN => BytecodeOp::UnwrapOrReturn,
            OP_CALL_FN => {
                let fn_idx = r.read_u32("CallFn.fn_idx")?;
                let argc = r.read_u32("CallFn.argc")?;
                let (exp_argc, _) = check_fn_idx(fn_sigs, fn_idx, fn_name, bb_idx)?;
                if argc != exp_argc {
                    return Err(format!(
                        "bytecode validation error: CallFn arity {} != fn #{} expected {} in fn `{}` bb{}",
                        argc, fn_idx, exp_argc, fn_name, bb_idx
                    ));
                }
                BytecodeOp::CallFn { fn_idx, argc }
            }
            OP_CALL_BUILTIN => {
                let name_const = r.read_u32("CallBuiltin.name")?;
                let _ = expect_string_const(consts, name_const, "builtin name")?;
                let argc = r.read_u32("CallBuiltin.argc")?;
                if (argc as usize) > MAX_STACK_LIMIT {
                    return Err(format!(
                        "bytecode validation error: stack overflow CallBuiltin argc {} in fn `{}` bb{}",
                        argc, fn_name, bb_idx
                    ));
                }
                BytecodeOp::CallBuiltin { name_const, argc }
            }
            OP_CALL_DYNAMIC => {
                let argc = r.read_u32("CallDynamic.argc")?;
                if (argc as usize) > MAX_STACK_LIMIT {
                    return Err(format!(
                        "bytecode validation error: stack overflow CallDynamic argc {} in fn `{}` bb{}",
                        argc, fn_name, bb_idx
                    ));
                }
                BytecodeOp::CallDynamic(argc)
            }
            OP_CALL_METHOD => {
                let method_const = r.read_u32("CallMethod.method")?;
                let _ = expect_string_const(consts, method_const, "method name")?;
                let argc = r.read_u32("CallMethod.argc")?;
                if (argc as usize) > MAX_STACK_LIMIT {
                    return Err(format!(
                        "bytecode validation error: stack overflow CallMethod argc {} in fn `{}` bb{}",
                        argc, fn_name, bb_idx
                    ));
                }
                BytecodeOp::CallMethod { method_const, argc }
            }
            OP_SPAWN_FN => {
                let fn_idx = r.read_u32("SpawnFn.fn_idx")?;
                let cap_count = r.read_u32("SpawnFn.cap_count")?;
                let (_, exp_caps) = check_fn_idx(fn_sigs, fn_idx, fn_name, bb_idx)?;
                if cap_count != exp_caps {
                    return Err(format!(
                        "bytecode validation error: SpawnFn capture count {} != fn #{} captures {} in fn `{}` bb{}",
                        cap_count, fn_idx, exp_caps, fn_name, bb_idx
                    ));
                }
                BytecodeOp::SpawnFn { fn_idx, cap_count }
            }
            OP_AWAIT_TASK => BytecodeOp::AwaitTask,
            OP_YIELD => BytecodeOp::Yield,
            OP_ASSERT => {
                let msg_const = r.read_u32("Assert.msg")?;
                if msg_const == u32::MAX {
                    BytecodeOp::Assert(None)
                } else {
                    let _ = expect_string_const(consts, msg_const, "assert message")?;
                    BytecodeOp::Assert(Some(msg_const))
                }
            }
            other => {
                return Err(format!(
                    "bytecode validation error: invalid opcode 0x{:02X} in fn `{}` bb{}",
                    other, fn_name, bb_idx
                ))
            }
        };

        let (pops, pushes) = op_stack_effect(&op);
        if stack < pops {
            return Err(format!(
                "bytecode validation error: stack underflow before {:?} in fn `{}` bb{} (depth={}, needs={})",
                op, fn_name, bb_idx, stack, pops
            ));
        }
        stack = stack - pops + pushes;
        if stack > max_stack as usize {
            return Err(format!(
                "bytecode validation error: stack overflow after {:?} in fn `{}` bb{} (depth={} > max_stack={})",
                op, fn_name, bb_idx, stack, max_stack
            ));
        }
        ops.push(op);
    }

    match term {
        BytecodeTerm::Jump(target) => {
            if *target >= block_count {
                return Err(format!(
                    "bytecode validation error: Jump target bb{} out of bounds (blocks={}) in fn `{}` bb{}",
                    target, block_count, fn_name, bb_idx
                ));
            }
            if stack != 0 {
                return Err(format!(
                    "bytecode validation error: stack overflow/imbalance at Jump in fn `{}` bb{} (depth={}, expected 0)",
                    fn_name, bb_idx, stack
                ));
            }
        }
        BytecodeTerm::Branch { then_bb, else_bb } => {
            if *then_bb >= block_count || *else_bb >= block_count {
                return Err(format!(
                    "bytecode validation error: Branch target out of bounds ({}, {}) for blocks={} in fn `{}` bb{}",
                    then_bb, else_bb, block_count, fn_name, bb_idx
                ));
            }
            if stack < 1 {
                return Err(format!(
                    "bytecode validation error: stack underflow at Branch in fn `{}` bb{} (depth=0, needs=1)",
                    fn_name, bb_idx
                ));
            }
            if stack != 1 {
                return Err(format!(
                    "bytecode validation error: stack overflow/imbalance at Branch in fn `{}` bb{} (depth={}, expected 1)",
                    fn_name, bb_idx, stack
                ));
            }
        }
        BytecodeTerm::ReturnVoid | BytecodeTerm::Trap => {
            if stack != 0 {
                return Err(format!(
                    "bytecode validation error: stack overflow/imbalance at {:?} in fn `{}` bb{} (depth={}, expected 0)",
                    term, fn_name, bb_idx, stack
                ));
            }
        }
        BytecodeTerm::ReturnVal => {
            if stack < 1 {
                return Err(format!(
                    "bytecode validation error: stack underflow at ReturnVal in fn `{}` bb{} (depth=0, needs=1)",
                    fn_name, bb_idx
                ));
            }
            if stack != 1 {
                return Err(format!(
                    "bytecode validation error: stack overflow/imbalance at ReturnVal in fn `{}` bb{} (depth={}, expected 1)",
                    fn_name, bb_idx, stack
                ));
            }
        }
    }

    Ok(ops)
}

fn op_stack_effect(op: &BytecodeOp) -> (usize, usize) {
    match op {
        BytecodeOp::Nop | BytecodeOp::DropLocal(_) => (0, 0),
        BytecodeOp::PushConst(_) | BytecodeOp::LoadLocal(_) => (0, 1),
        BytecodeOp::Pop | BytecodeOp::StoreLocal(_) | BytecodeOp::Yield | BytecodeOp::Assert(_) => (1, 0),
        BytecodeOp::Dup => (1, 2),
        BytecodeOp::MakeRef(_)
        | BytecodeOp::DeepClone
        | BytecodeOp::UnaryOp(_)
        | BytecodeOp::Cast(_)
        | BytecodeOp::GetField(_)
        | BytecodeOp::IsVariant(_)
        | BytecodeOp::UnwrapVariantField(_)
        | BytecodeOp::UnwrapOrReturn
        | BytecodeOp::AwaitTask => (1, 1),
        BytecodeOp::BinOp(_) | BytecodeOp::GetIndex => (2, 1),
        BytecodeOp::SetField(_) => (2, 0),
        BytecodeOp::SetIndex => (3, 0),
        BytecodeOp::MakeList(n) | BytecodeOp::MakeTuple(n) => (*n as usize, 1),
        BytecodeOp::MakeMap(pairs) => ((*pairs as usize) * 2, 1),
        BytecodeOp::MakeRecord { field_consts, .. } => (field_consts.len(), 1),
        BytecodeOp::MakeVariant { payload_count, .. } => (*payload_count as usize, 1),
        BytecodeOp::MakeClosure { cap_count, .. } | BytecodeOp::SpawnFn { cap_count, .. } => {
            (*cap_count as usize, 1)
        }
        BytecodeOp::CallFn { argc, .. } | BytecodeOp::CallBuiltin { argc, .. } => (*argc as usize, 1),
        BytecodeOp::CallDynamic(argc) | BytecodeOp::CallMethod { argc, .. } => {
            (1 + *argc as usize, 1)
        }
    }
}

fn check_const_idx(
    consts: &[BytecodeConst],
    idx: u32,
    fn_name: &str,
    bb_idx: usize,
) -> Result<(), String> {
    if (idx as usize) >= consts.len() {
        Err(format!(
            "bytecode validation error: constant index {} out of bounds (len={}) in fn `{}` bb{}",
            idx,
            consts.len(),
            fn_name,
            bb_idx
        ))
    } else {
        Ok(())
    }
}

fn expect_string_const<'a>(
    consts: &'a [BytecodeConst],
    idx: u32,
    role: &str,
) -> Result<&'a str, String> {
    match consts.get(idx as usize) {
        Some(BytecodeConst::String(s)) => Ok(s.as_str()),
        Some(_) => Err(format!(
            "bytecode validation error: const[{}] used as {} is not a String constant",
            idx, role
        )),
        None => Err(format!(
            "bytecode validation error: constant index {} for {} out of bounds (len={})",
            idx,
            role,
            consts.len()
        )),
    }
}

fn check_reg_idx(reg: u32, num_regs: u32, fn_name: &str, bb_idx: usize) -> Result<(), String> {
    if reg >= num_regs {
        Err(format!(
            "bytecode validation error: register/local index {} out of bounds (num_regs={}) in fn `{}` bb{}",
            reg, num_regs, fn_name, bb_idx
        ))
    } else {
        Ok(())
    }
}

fn check_fn_idx(
    fn_sigs: &[(u32, u32)],
    idx: u32,
    fn_name: &str,
    bb_idx: usize,
) -> Result<(u32, u32), String> {
    fn_sigs.get(idx as usize).copied().ok_or_else(|| {
        format!(
            "bytecode validation error: function index {} out of bounds (fn_count={}) in fn `{}` bb{}",
            idx,
            fn_sigs.len(),
            fn_name,
            bb_idx
        )
    })
}

// -----------------------------------------------------------------------------
// IR -> .sylabc lowering
// -----------------------------------------------------------------------------

#[derive(Default)]
struct ConstInterner {
    items: Vec<BytecodeConst>,
    int_map: HashMap<i64, u32>,
    float_map: HashMap<u64, u32>,
    bool_map: HashMap<bool, u32>,
    char_map: HashMap<char, u32>,
    str_map: HashMap<String, u32>,
    unit_idx: Option<u32>,
}

impl ConstInterner {
    fn intern_unit(&mut self) -> u32 {
        if let Some(i) = self.unit_idx {
            return i;
        }
        let i = self.items.len() as u32;
        self.items.push(BytecodeConst::Unit);
        self.unit_idx = Some(i);
        i
    }

    fn intern_int(&mut self, v: i64) -> u32 {
        if let Some(&i) = self.int_map.get(&v) {
            return i;
        }
        let i = self.items.len() as u32;
        self.items.push(BytecodeConst::Int(v));
        self.int_map.insert(v, i);
        i
    }

    fn intern_float(&mut self, v: f64) -> u32 {
        let bits = v.to_bits();
        if let Some(&i) = self.float_map.get(&bits) {
            return i;
        }
        let i = self.items.len() as u32;
        self.items.push(BytecodeConst::Float(v));
        self.float_map.insert(bits, i);
        i
    }

    fn intern_bool(&mut self, v: bool) -> u32 {
        if let Some(&i) = self.bool_map.get(&v) {
            return i;
        }
        let i = self.items.len() as u32;
        self.items.push(BytecodeConst::Bool(v));
        self.bool_map.insert(v, i);
        i
    }

    fn intern_char(&mut self, c: char) -> u32 {
        if let Some(&i) = self.char_map.get(&c) {
            return i;
        }
        let i = self.items.len() as u32;
        self.items.push(BytecodeConst::Char(c));
        self.char_map.insert(c, i);
        i
    }

    fn intern_string(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.str_map.get(s) {
            return i;
        }
        let i = self.items.len() as u32;
        self.items.push(BytecodeConst::String(s.to_string()));
        self.str_map.insert(s.to_string(), i);
        i
    }
}

#[allow(unreachable_patterns)]
fn lower_ir_fn(
    func: &IrFunction,
    fn_indices: &HashMap<String, u32>,
    fn_expected_argc: &[u32],
    fn_expected_caps: &[u32],
    extern_set: &HashSet<String>,
    consts: &mut ConstInterner,
) -> Result<BytecodeFunction, String> {
    if func.blocks.is_empty() {
        return Err(format!("IR function `{}` has no basic blocks", func.name));
    }
    let block_map: HashMap<usize, u32> = func
        .blocks
        .iter()
        .enumerate()
        .map(|(dense, b)| (b.id, dense as u32))
        .collect();
    let num_regs = func.num_regs.max(func.num_captures + func.params.len()) as u32;
    let name_const = consts.intern_string(&func.name);
    let params: Vec<u32> = func
        .params
        .iter()
        .map(|p| consts.intern_string(p))
        .collect();

    let mut max_stack: usize = 1;
    let mut blocks = Vec::with_capacity(func.blocks.len());

    for bb in &func.blocks {
        let mut ops = Vec::new();
        let mut raw_code = Vec::new();
        let mut stack: usize = 0;

        let mut emit = |op: BytecodeOp| {
            let (pops, pushes) = op_stack_effect(&op);
            debug_assert!(stack >= pops);
            stack = stack - pops + pushes;
            if stack > max_stack {
                max_stack = stack;
            }
            encode_op(&mut raw_code, &op);
            ops.push(op);
        };

        for instr in &bb.instrs {
            #[allow(unreachable_patterns)]
            match instr {
                IrInstr::LoadConst { dst, value } => {
                    let cidx = match value {
                        IrConst::Int(v) => consts.intern_int(*v),
                        IrConst::Float(v) => consts.intern_float(*v),
                        IrConst::Bool(v) => consts.intern_bool(*v),
                        IrConst::Char(c) => consts.intern_char(*c),
                        IrConst::String(s) => consts.intern_string(s),
                        IrConst::Nothing => consts.intern_unit(),
                    };
                    emit(BytecodeOp::PushConst(cidx));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::Copy { dst, src } | IrInstr::Move { dst, src } => {
                    emit(BytecodeOp::LoadLocal(*src as u32));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::Borrow { dst, src, mutable } => {
                    emit(BytecodeOp::LoadLocal(*src as u32));
                    emit(BytecodeOp::MakeRef(*mutable));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::Clone { dst, src } => {
                    emit(BytecodeOp::LoadLocal(*src as u32));
                    emit(BytecodeOp::DeepClone);
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::BinOp {
                    dst,
                    op,
                    left,
                    right,
                } => {
                    emit(BytecodeOp::LoadLocal(*left as u32));
                    emit(BytecodeOp::LoadLocal(*right as u32));
                    emit(BytecodeOp::BinOp(binop_to_code(*op)));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::UnaryOp { dst, op, src } => {
                    emit(BytecodeOp::LoadLocal(*src as u32));
                    emit(BytecodeOp::UnaryOp(unaryop_to_code(*op)));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::Cast { dst, src, target } => {
                    emit(BytecodeOp::LoadLocal(*src as u32));
                    emit(BytecodeOp::Cast(cast_to_code(target)));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::MakeList { dst, items } => {
                    for &r in items {
                        emit(BytecodeOp::LoadLocal(r as u32));
                    }
                    emit(BytecodeOp::MakeList(items.len() as u32));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::MakeMap { dst, pairs } => {
                    for &(kr, vr) in pairs {
                        emit(BytecodeOp::LoadLocal(kr as u32));
                        emit(BytecodeOp::LoadLocal(vr as u32));
                    }
                    emit(BytecodeOp::MakeMap(pairs.len() as u32));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::MakeTuple { dst, items } => {
                    for &r in items {
                        emit(BytecodeOp::LoadLocal(r as u32));
                    }
                    emit(BytecodeOp::MakeTuple(items.len() as u32));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::MakeRecord { dst, name, fields } => {
                    let type_const = consts.intern_string(name);
                    let mut field_consts = Vec::with_capacity(fields.len());
                    for (fname, reg) in fields {
                        field_consts.push(consts.intern_string(fname));
                        emit(BytecodeOp::LoadLocal(*reg as u32));
                    }
                    emit(BytecodeOp::MakeRecord {
                        type_const,
                        field_consts,
                    });
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::MakeVariant {
                    dst,
                    choice,
                    variant,
                    payload,
                } => {
                    let choice_const = consts.intern_string(choice);
                    let variant_const = consts.intern_string(variant);
                    for &r in payload {
                        emit(BytecodeOp::LoadLocal(r as u32));
                    }
                    emit(BytecodeOp::MakeVariant {
                        choice_const,
                        variant_const,
                        payload_count: payload.len() as u32,
                    });
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::MakeClosure {
                    dst,
                    fn_name,
                    captures,
                } => {
                    let &fn_idx = fn_indices.get(fn_name).ok_or_else(|| {
                        format!(
                            "bytecode lowering error: closure target `{}` not found",
                            fn_name
                        )
                    })?;
                    let exp_caps = fn_expected_caps[fn_idx as usize];
                    if captures.len() as u32 != exp_caps {
                        return Err(format!(
                            "bytecode lowering error: MakeClosure `{}` capture count {} != {}",
                            fn_name,
                            captures.len(),
                            exp_caps
                        ));
                    }
                    for &r in captures {
                        emit(BytecodeOp::LoadLocal(r as u32));
                    }
                    emit(BytecodeOp::MakeClosure {
                        fn_idx,
                        cap_count: captures.len() as u32,
                    });
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::GetField { dst, obj, field } => {
                    let fconst = consts.intern_string(field);
                    emit(BytecodeOp::LoadLocal(*obj as u32));
                    emit(BytecodeOp::GetField(fconst));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::SetField { obj, field, value } => {
                    let fconst = consts.intern_string(field);
                    emit(BytecodeOp::LoadLocal(*obj as u32));
                    emit(BytecodeOp::LoadLocal(*value as u32));
                    emit(BytecodeOp::SetField(fconst));
                }
                IrInstr::GetIndex { dst, obj, index } => {
                    emit(BytecodeOp::LoadLocal(*obj as u32));
                    emit(BytecodeOp::LoadLocal(*index as u32));
                    emit(BytecodeOp::GetIndex);
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::SetIndex { obj, index, value } => {
                    emit(BytecodeOp::LoadLocal(*obj as u32));
                    emit(BytecodeOp::LoadLocal(*index as u32));
                    emit(BytecodeOp::LoadLocal(*value as u32));
                    emit(BytecodeOp::SetIndex);
                }
                IrInstr::IsVariant { dst, src, variant } => {
                    let vconst = consts.intern_string(variant);
                    emit(BytecodeOp::LoadLocal(*src as u32));
                    emit(BytecodeOp::IsVariant(vconst));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::UnwrapVariantField { dst, src, index } => {
                    emit(BytecodeOp::LoadLocal(*src as u32));
                    emit(BytecodeOp::UnwrapVariantField(*index as u32));
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::UnwrapOrReturn { dst, src } => {
                    emit(BytecodeOp::LoadLocal(*src as u32));
                    emit(BytecodeOp::UnwrapOrReturn);
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::Call { dst, callee, args } => {
                    match callee {
                        CallTarget::Named(name) => {
                            if extern_set.contains(name) {
                                return Err(format!(
                                    "unsupported IR instruction in portable bytecode: extern FFI call `{}`",
                                    name
                                ));
                            }
                            for &r in args {
                                emit(BytecodeOp::LoadLocal(r as u32));
                            }
                            if let Some(&fn_idx) = fn_indices.get(name)
                                && !matches!(name.as_str(), "TaskScope::run" | "TaskScope::run_limited")
                                && !name.starts_with("reactive::")
                            {
                                let exp = fn_expected_argc[fn_idx as usize];
                                if args.len() as u32 != exp {
                                    return Err(format!(
                                        "bytecode lowering error: call to `{}` arity {} != expected {}",
                                        name,
                                        args.len(),
                                        exp
                                    ));
                                }
                                emit(BytecodeOp::CallFn {
                                    fn_idx,
                                    argc: args.len() as u32,
                                });
                            } else {
                                let name_const = consts.intern_string(name);
                                emit(BytecodeOp::CallBuiltin {
                                    name_const,
                                    argc: args.len() as u32,
                                });
                            }
                        }
                        CallTarget::Dynamic(creg) => {
                            emit(BytecodeOp::LoadLocal(*creg as u32));
                            for &r in args {
                                emit(BytecodeOp::LoadLocal(r as u32));
                            }
                            emit(BytecodeOp::CallDynamic(args.len() as u32));
                        }
                    }
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::CallMethod {
                    dst,
                    receiver,
                    method,
                    args,
                } => {
                    let method_const = consts.intern_string(method);
                    emit(BytecodeOp::LoadLocal(*receiver as u32));
                    for &r in args {
                        emit(BytecodeOp::LoadLocal(r as u32));
                    }
                    emit(BytecodeOp::CallMethod {
                        method_const,
                        argc: args.len() as u32,
                    });
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::Spawn {
                    dst,
                    fn_name,
                    captures,
                } => {
                    let &fn_idx = fn_indices.get(fn_name).ok_or_else(|| {
                        format!(
                            "bytecode lowering error: spawn target `{}` not found",
                            fn_name
                        )
                    })?;
                    let exp_caps = fn_expected_caps[fn_idx as usize];
                    if captures.len() as u32 != exp_caps {
                        return Err(format!(
                            "bytecode lowering error: spawn `{}` capture count {} != {}",
                            fn_name,
                            captures.len(),
                            exp_caps
                        ));
                    }
                    for &r in captures {
                        emit(BytecodeOp::LoadLocal(r as u32));
                    }
                    emit(BytecodeOp::SpawnFn {
                        fn_idx,
                        cap_count: captures.len() as u32,
                    });
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::Await { dst, task } => {
                    emit(BytecodeOp::LoadLocal(*task as u32));
                    emit(BytecodeOp::AwaitTask);
                    emit(BytecodeOp::StoreLocal(*dst as u32));
                }
                IrInstr::Yield { src } => {
                    emit(BytecodeOp::LoadLocal(*src as u32));
                    emit(BytecodeOp::Yield);
                }
                IrInstr::Assert { cond, message } => {
                    let mconst = message.as_ref().map(|m| consts.intern_string(m));
                    emit(BytecodeOp::LoadLocal(*cond as u32));
                    emit(BytecodeOp::Assert(mconst));
                }
                IrInstr::Drop { reg } => {
                    emit(BytecodeOp::DropLocal(*reg as u32));
                }
                IrInstr::Nop => {}
                other => {
                    return Err(format!(
                        "unsupported IR instruction for bytecode backend: {:?}",
                        other
                    ))
                }
            }
        }

        let term = match &bb.terminator {
            Terminator::Jump(next) => {
                let &target = block_map.get(next).ok_or_else(|| {
                    format!(
                        "bytecode lowering error: Jump target bb{} missing in `{}`",
                        next, func.name
                    )
                })?;
                BytecodeTerm::Jump(target)
            }
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                let &t = block_map.get(then_bb).ok_or_else(|| {
                    format!(
                        "bytecode lowering error: Branch target bb{} missing in `{}`",
                        then_bb, func.name
                    )
                })?;
                let &e = block_map.get(else_bb).ok_or_else(|| {
                    format!(
                        "bytecode lowering error: Branch target bb{} missing in `{}`",
                        else_bb, func.name
                    )
                })?;
                emit(BytecodeOp::LoadLocal(*cond as u32));
                BytecodeTerm::Branch {
                    then_bb: t,
                    else_bb: e,
                }
            }
            Terminator::Return(Some(r)) => {
                emit(BytecodeOp::LoadLocal(*r as u32));
                BytecodeTerm::ReturnVal
            }
            Terminator::Return(None) => BytecodeTerm::ReturnVoid,
            other => {
                return Err(format!(
                    "unsupported IR terminator for bytecode backend: {:?}",
                    other
                ))
            }
        };

        blocks.push(BytecodeBlock {
            ops,
            raw_code,
            term,
        });
    }

    Ok(BytecodeFunction {
        name: func.name.clone(),
        name_const,
        params,
        num_captures: func.num_captures as u32,
        num_regs,
        max_stack: max_stack as u32,
        blocks,
    })
}

fn encode_op(out: &mut Vec<u8>, op: &BytecodeOp) {
    match op {
        BytecodeOp::Nop => out.push(OP_NOP),
        BytecodeOp::PushConst(c) => {
            out.push(OP_PUSH_CONST);
            push_u32(out, *c);
        }
        BytecodeOp::Pop => out.push(OP_POP),
        BytecodeOp::Dup => out.push(OP_DUP),
        BytecodeOp::LoadLocal(r) => {
            out.push(OP_LOAD_LOCAL);
            push_u32(out, *r);
        }
        BytecodeOp::StoreLocal(r) => {
            out.push(OP_STORE_LOCAL);
            push_u32(out, *r);
        }
        BytecodeOp::DropLocal(r) => {
            out.push(OP_DROP_LOCAL);
            push_u32(out, *r);
        }
        BytecodeOp::MakeRef(m) => {
            out.push(OP_MAKE_REF);
            out.push(if *m { 1 } else { 0 });
        }
        BytecodeOp::DeepClone => out.push(OP_DEEP_CLONE),
        BytecodeOp::BinOp(c) => {
            out.push(OP_BINOP);
            out.push(*c);
        }
        BytecodeOp::UnaryOp(c) => {
            out.push(OP_UNARYOP);
            out.push(*c);
        }
        BytecodeOp::Cast(c) => {
            out.push(OP_CAST);
            out.push(*c);
        }
        BytecodeOp::MakeList(n) => {
            out.push(OP_MAKE_LIST);
            push_u32(out, *n);
        }
        BytecodeOp::MakeMap(n) => {
            out.push(OP_MAKE_MAP);
            push_u32(out, *n);
        }
        BytecodeOp::MakeTuple(n) => {
            out.push(OP_MAKE_TUPLE);
            push_u32(out, *n);
        }
        BytecodeOp::MakeRecord {
            type_const,
            field_consts,
        } => {
            out.push(OP_MAKE_RECORD);
            push_u32(out, *type_const);
            push_u32(out, field_consts.len() as u32);
            for &fc in field_consts {
                push_u32(out, fc);
            }
        }
        BytecodeOp::MakeVariant {
            choice_const,
            variant_const,
            payload_count,
        } => {
            out.push(OP_MAKE_VARIANT);
            push_u32(out, *choice_const);
            push_u32(out, *variant_const);
            push_u32(out, *payload_count);
        }
        BytecodeOp::MakeClosure { fn_idx, cap_count } => {
            out.push(OP_MAKE_CLOSURE);
            push_u32(out, *fn_idx);
            push_u32(out, *cap_count);
        }
        BytecodeOp::GetField(f) => {
            out.push(OP_GET_FIELD);
            push_u32(out, *f);
        }
        BytecodeOp::SetField(f) => {
            out.push(OP_SET_FIELD);
            push_u32(out, *f);
        }
        BytecodeOp::GetIndex => out.push(OP_GET_INDEX),
        BytecodeOp::SetIndex => out.push(OP_SET_INDEX),
        BytecodeOp::IsVariant(v) => {
            out.push(OP_IS_VARIANT);
            push_u32(out, *v);
        }
        BytecodeOp::UnwrapVariantField(i) => {
            out.push(OP_UNWRAP_VARIANT_FIELD);
            push_u32(out, *i);
        }
        BytecodeOp::UnwrapOrReturn => out.push(OP_UNWRAP_OR_RETURN),
        BytecodeOp::CallFn { fn_idx, argc } => {
            out.push(OP_CALL_FN);
            push_u32(out, *fn_idx);
            push_u32(out, *argc);
        }
        BytecodeOp::CallBuiltin { name_const, argc } => {
            out.push(OP_CALL_BUILTIN);
            push_u32(out, *name_const);
            push_u32(out, *argc);
        }
        BytecodeOp::CallDynamic(argc) => {
            out.push(OP_CALL_DYNAMIC);
            push_u32(out, *argc);
        }
        BytecodeOp::CallMethod { method_const, argc } => {
            out.push(OP_CALL_METHOD);
            push_u32(out, *method_const);
            push_u32(out, *argc);
        }
        BytecodeOp::SpawnFn { fn_idx, cap_count } => {
            out.push(OP_SPAWN_FN);
            push_u32(out, *fn_idx);
            push_u32(out, *cap_count);
        }
        BytecodeOp::AwaitTask => out.push(OP_AWAIT_TASK),
        BytecodeOp::Yield => out.push(OP_YIELD),
        BytecodeOp::Assert(m) => {
            out.push(OP_ASSERT);
            push_u32(out, m.unwrap_or(u32::MAX));
        }
    }
}

// -----------------------------------------------------------------------------
// Bytecode VM runtime
// -----------------------------------------------------------------------------

#[derive(Clone)]
struct ReactiveCompute {
    fn_name: String,
    captures: Vec<Value>,
}

struct ReactiveNode {
    value: Value,
    compute: Option<ReactiveCompute>,
    deps: Vec<u64>,
    dependents: Vec<u64>,
    dirty: bool,
    evaluating: bool,
}

#[derive(Default)]
struct ReactiveGraph {
    nodes: BTreeMap<u64, ReactiveNode>,
    next_id: u64,
}

#[derive(Clone)]
struct BytecodeVm {
    module: Arc<BytecodeModule>,
    fn_indices: Arc<HashMap<String, usize>>,
    policy: Arc<RuntimePolicy>,
    outputs: Arc<Mutex<Vec<String>>>,
    dropped_count: Arc<Mutex<usize>>,
    reactive: Arc<Mutex<ReactiveGraph>>,
    print_live: bool,
}

impl BytecodeVm {
    fn const_val(&self, idx: u32) -> Value {
        match &self.module.consts[idx as usize] {
            BytecodeConst::Unit => Value::Unit,
            BytecodeConst::Int(v) => Value::Int(*v),
            BytecodeConst::Float(v) => Value::Float(*v),
            BytecodeConst::Bool(v) => Value::Bool(*v),
            BytecodeConst::Char(c) => Value::Char(*c),
            BytecodeConst::String(s) => Value::String(s.clone()),
        }
    }

    fn const_str(&self, idx: u32) -> &str {
        match &self.module.consts[idx as usize] {
            BytecodeConst::String(s) => s.as_str(),
            _ => "",
        }
    }

    fn exec_fn(&self, fn_idx: usize, args: Vec<Value>, depth: usize) -> Result<Value, String> {
        let func = &self.module.functions[fn_idx];
        if depth > 512 {
            return Err(format!("Stack overflow calling `{}`", func.name));
        }
        let mut locals = vec![Value::Unit; (func.num_regs as usize).max(args.len())];
        for (i, v) in args.into_iter().enumerate() {
            locals[i] = v;
        }
        let mut stack: Vec<Value> = Vec::with_capacity(func.max_stack as usize);
        let mut bb_id: usize = 0;
        let mut steps: usize = 0;
        const MAX_STEPS: usize = 50_000_000;

        loop {
            let bb = &func.blocks[bb_id];
            for op in &bb.ops {
                steps += 1;
                if steps > MAX_STEPS {
                    return Err("Execution step limit exceeded (possible infinite loop)".into());
                }
                match op {
                    BytecodeOp::Nop => {}
                    BytecodeOp::PushConst(cidx) => stack.push(self.const_val(*cidx)),
                    BytecodeOp::Pop => {
                        stack.pop();
                    }
                    BytecodeOp::Dup => {
                        let top = stack.last().cloned().ok_or("Bytecode stack underflow")?;
                        stack.push(top);
                    }
                    BytecodeOp::LoadLocal(reg) => stack.push(locals[*reg as usize].clone()),
                    BytecodeOp::StoreLocal(reg) => {
                        locals[*reg as usize] = stack.pop().ok_or("Bytecode stack underflow")?;
                    }
                    BytecodeOp::DropLocal(reg) => {
                        locals[*reg as usize] = Value::Unit;
                        *self.dropped_count.lock().unwrap() += 1;
                    }
                    BytecodeOp::MakeRef(mutable) => {
                        let inner = Arc::new(Mutex::new(
                            stack.pop().ok_or("Bytecode stack underflow")?,
                        ));
                        stack.push(Value::Ref {
                            mutable: *mutable,
                            inner,
                        });
                    }
                    BytecodeOp::DeepClone => {
                        let v = stack.pop().ok_or("Bytecode stack underflow")?;
                        stack.push(v.deep_clone());
                    }
                    BytecodeOp::BinOp(code) => {
                        let right = stack.pop().ok_or("Bytecode stack underflow")?;
                        let left = stack.pop().ok_or("Bytecode stack underflow")?;
                        let bop = binop_from_code(*code).ok_or("Invalid BinOp code")?;
                        stack.push(eval_binop(bop, &left, &right)?);
                    }
                    BytecodeOp::UnaryOp(code) => {
                        let v = stack.pop().ok_or("Bytecode stack underflow")?;
                        let uop = unaryop_from_code(*code).ok_or("Invalid UnaryOp code")?;
                        stack.push(eval_unary(uop, &v)?);
                    }
                    BytecodeOp::Cast(code) => {
                        let v = stack.pop().ok_or("Bytecode stack underflow")?;
                        let target = cast_from_code(*code).ok_or("Invalid Cast code")?;
                        stack.push(eval_cast(&v, &target)?);
                    }
                    BytecodeOp::MakeList(count) => {
                        let n = *count as usize;
                        let start = stack.len() - n;
                        let items: Vec<Value> = stack.drain(start..).collect();
                        stack.push(Value::List(Arc::new(Mutex::new(items))));
                    }
                    BytecodeOp::MakeMap(pairs) => {
                        let n = (*pairs as usize) * 2;
                        let start = stack.len() - n;
                        let raw: Vec<Value> = stack.drain(start..).collect();
                        let mut map = BTreeMap::new();
                        for pair in raw.as_chunks::<2>().0 {
                            let k = pair[0].map_key_str()?;
                            map.insert(k, pair[1].clone());
                        }
                        stack.push(Value::Map(Arc::new(Mutex::new(map))));
                    }
                    BytecodeOp::MakeTuple(count) => {
                        let n = *count as usize;
                        let start = stack.len() - n;
                        let items: Vec<Value> = stack.drain(start..).collect();
                        stack.push(Value::Tuple(items));
                    }
                    BytecodeOp::MakeRecord {
                        type_const,
                        field_consts,
                    } => {
                        let n = field_consts.len();
                        let start = stack.len() - n;
                        let vals: Vec<Value> = stack.drain(start..).collect();
                        let mut fields = BTreeMap::new();
                        for (&fc, v) in field_consts.iter().zip(vals) {
                            fields.insert(self.const_str(fc).to_string(), v);
                        }
                        stack.push(Value::Record {
                            type_name: self.const_str(*type_const).to_string(),
                            fields: Arc::new(Mutex::new(fields)),
                        });
                    }
                    BytecodeOp::MakeVariant {
                        choice_const,
                        variant_const,
                        payload_count,
                    } => {
                        let n = *payload_count as usize;
                        let start = stack.len() - n;
                        let payload: Vec<Value> = stack.drain(start..).collect();
                        stack.push(Value::Variant {
                            choice: self.const_str(*choice_const).to_string(),
                            variant: self.const_str(*variant_const).to_string(),
                            payload,
                        });
                    }
                    BytecodeOp::MakeClosure { fn_idx, cap_count } => {
                        let n = *cap_count as usize;
                        let start = stack.len() - n;
                        let captures: Vec<Value> = stack.drain(start..).collect();
                        let target_name = self.module.functions[*fn_idx as usize].name.clone();
                        stack.push(Value::Closure {
                            fn_name: target_name,
                            captures,
                        });
                    }
                    BytecodeOp::GetField(fconst) => {
                        let obj = stack.pop().ok_or("Bytecode stack underflow")?;
                        let field = self.const_str(*fconst);
                        let res = match obj.deref_inner() {
                            Value::Record { fields, .. } => fields
                                .lock()
                                .unwrap()
                                .get(field)
                                .cloned()
                                .ok_or_else(|| format!("Missing field `{}`", field))?,
                            Value::Tuple(elems) => {
                                let idx: usize = field
                                    .parse()
                                    .map_err(|_| format!("Invalid tuple index `{}`", field))?;
                                elems
                                    .get(idx)
                                    .cloned()
                                    .ok_or_else(|| format!("Tuple index {} out of bounds", idx))?
                            }
                            other => {
                                return Err(format!(
                                    "Cannot access field `{}` on `{}`",
                                    field,
                                    other.type_name()
                                ))
                            }
                        };
                        stack.push(res);
                    }
                    BytecodeOp::SetField(fconst) => {
                        let new_val = stack.pop().ok_or("Bytecode stack underflow")?;
                        let obj = stack.pop().ok_or("Bytecode stack underflow")?;
                        let field = self.const_str(*fconst);
                        match obj.deref_inner() {
                            Value::Record { fields, .. } => {
                                fields.lock().unwrap().insert(field.to_string(), new_val);
                            }
                            other => {
                                return Err(format!(
                                    "Cannot set field `{}` on `{}`",
                                    field,
                                    other.type_name()
                                ))
                            }
                        }
                    }
                    BytecodeOp::GetIndex => {
                        let index = stack.pop().ok_or("Bytecode stack underflow")?;
                        let obj = stack.pop().ok_or("Bytecode stack underflow")?;
                        let res = match (obj.deref_inner(), index.deref_inner()) {
                            (Value::List(l), Value::Int(i)) => {
                                let guard = l.lock().unwrap();
                                if i < 0 || (i as usize) >= guard.len() {
                                    return Err(format!(
                                        "Index {} out of bounds for List of length {}",
                                        i,
                                        guard.len()
                                    ));
                                }
                                guard[i as usize].clone()
                            }
                            (Value::String(s), Value::Int(i)) => {
                                if i < 0 {
                                    return Err(format!(
                                        "Index {} out of bounds for String of length {}",
                                        i,
                                        s.chars().count()
                                    ));
                                }
                                let ch = s.chars().nth(i as usize).ok_or_else(|| {
                                    format!(
                                        "Index {} out of bounds for String of length {}",
                                        i,
                                        s.chars().count()
                                    )
                                })?;
                                Value::Char(ch)
                            }
                            (Value::Map(m), key_val) => {
                                let k = key_val.map_key_str()?;
                                m.lock()
                                    .unwrap()
                                    .get(&k)
                                    .cloned()
                                    .ok_or_else(|| format!("Key `{}` not found in Map", k))?
                            }
                            (o, idx) => {
                                return Err(format!(
                                    "Invalid indexing `{}` with `{}`",
                                    o.type_name(),
                                    idx.type_name()
                                ))
                            }
                        };
                        stack.push(res);
                    }
                    BytecodeOp::SetIndex => {
                        let val = stack.pop().ok_or("Bytecode stack underflow")?;
                        let index = stack.pop().ok_or("Bytecode stack underflow")?;
                        let obj = stack.pop().ok_or("Bytecode stack underflow")?;
                        match (obj.deref_inner(), index.deref_inner()) {
                            (Value::List(l), Value::Int(i)) => {
                                let mut guard = l.lock().unwrap();
                                if i < 0 || (i as usize) >= guard.len() {
                                    return Err(format!(
                                        "Index {} out of bounds for List of length {}",
                                        i,
                                        guard.len()
                                    ));
                                }
                                guard[i as usize] = val;
                            }
                            (Value::Map(m), key_val) => {
                                let k = key_val.map_key_str()?;
                                m.lock().unwrap().insert(k, val);
                            }
                            _ => return Err("Invalid indexed assignment".into()),
                        }
                    }
                    BytecodeOp::IsVariant(vconst) => {
                        let src = stack.pop().ok_or("Bytecode stack underflow")?;
                        let target_v = self.const_str(*vconst);
                        let matched = match src.deref_inner() {
                            Value::Variant { variant, .. } => variant == target_v,
                            _ => false,
                        };
                        stack.push(Value::Bool(matched));
                    }
                    BytecodeOp::UnwrapVariantField(index) => {
                        let src = stack.pop().ok_or("Bytecode stack underflow")?;
                        let res = match src.deref_inner() {
                            Value::Variant { payload, .. } => payload
                                .get(*index as usize)
                                .cloned()
                                .ok_or_else(|| format!("Variant field {} missing", index))?,
                            _ => return Err("Expected choice variant in unwrap".into()),
                        };
                        stack.push(res);
                    }
                    BytecodeOp::UnwrapOrReturn => {
                        let src = stack.pop().ok_or("Bytecode stack underflow")?;
                        let val = src.deref_inner();
                        match &val {
                            Value::Variant {
                                variant, payload, ..
                            } if variant == "Ok" || variant == "Some" => {
                                stack.push(payload.first().cloned().unwrap_or(Value::Unit));
                            }
                            Value::Variant { variant, .. }
                                if variant == "Err" || variant == "None" =>
                            {
                                return Ok(val);
                            }
                            _ => {
                                return Err("Operator `?` expected Option or Result value".into());
                            }
                        }
                    }
                    BytecodeOp::CallFn { fn_idx, argc } => {
                        let n = *argc as usize;
                        let start = stack.len() - n;
                        let arg_vals: Vec<Value> = stack.drain(start..).collect();
                        let res = self.exec_fn(*fn_idx as usize, arg_vals, depth + 1)?;
                        stack.push(res);
                    }
                    BytecodeOp::CallBuiltin { name_const, argc } => {
                        let n = *argc as usize;
                        let start = stack.len() - n;
                        let arg_vals: Vec<Value> = stack.drain(start..).collect();
                        let bname = self.const_str(*name_const);
                        let res = self.dispatch_call(bname, arg_vals, depth)?;
                        stack.push(res);
                    }
                    BytecodeOp::CallDynamic(argc) => {
                        let n = *argc as usize;
                        let start = stack.len() - n;
                        let arg_vals: Vec<Value> = stack.drain(start..).collect();
                        let callee = stack.pop().ok_or("Bytecode stack underflow")?;
                        let res = match callee.deref_inner() {
                            Value::Closure { fn_name, captures } => {
                                let mut full_args = captures;
                                full_args.extend(arg_vals);
                                self.dispatch_call(&fn_name, full_args, depth)?
                            }
                            other => {
                                return Err(format!(
                                    "Cannot call value of type `{}`",
                                    other.type_name()
                                ))
                            }
                        };
                        stack.push(res);
                    }
                    BytecodeOp::CallMethod { method_const, argc } => {
                        let n = *argc as usize;
                        let start = stack.len() - n;
                        let arg_vals: Vec<Value> = stack.drain(start..).collect();
                        let receiver = stack.pop().ok_or("Bytecode stack underflow")?;
                        let mname = self.const_str(*method_const);
                        let res = self.dispatch_method(&receiver, mname, arg_vals, depth)?;
                        stack.push(res);
                    }
                    BytecodeOp::SpawnFn { fn_idx, cap_count } => {
                        if self.policy.denied.contains(&Capability::Concurrency) {
                            return Err(
                                "Security error [E0403]: Capability `Concurrency` was explicitly denied."
                                    .into(),
                            );
                        }
                        let slot_guard = try_acquire_task_slot()?;
                        let parent_tok = current_cancel_token();
                        let n = *cap_count as usize;
                        let start = stack.len() - n;
                        let cap_vals: Vec<Value> =
                            stack.drain(start..).map(|v| v.deep_clone()).collect();
                        let vm_clone = self.clone();
                        let target_idx = *fn_idx as usize;
                        let handle = std::thread::spawn(move || {
                            let _task_slot = slot_guard;
                            let _cancel_guard = enter_cancel_token(parent_tok);
                            vm_clone.exec_fn(target_idx, cap_vals, 0)
                        });
                        stack.push(Value::Task(Arc::new(Mutex::new(Some(handle)))));
                    }
                    BytecodeOp::AwaitTask => {
                        let t = stack.pop().ok_or("Bytecode stack underflow")?;
                        stack.push(call_builtin("join", vec![t], &self.policy)?);
                    }
                    BytecodeOp::Yield => {
                        let v = stack.pop().ok_or("Bytecode stack underflow")?;
                        let rendered = v.display_str();
                        if self.print_live {
                            println!("{}", rendered);
                        }
                        self.outputs.lock().unwrap().push(rendered);
                    }
                    BytecodeOp::Assert(msg_const) => {
                        let cond = stack.pop().ok_or("Bytecode stack underflow")?;
                        match cond.deref_inner() {
                            Value::Bool(true) => {}
                            Value::Bool(false) => {
                                let msg = msg_const
                                    .map(|c| self.const_str(c).to_string())
                                    .unwrap_or_else(|| "Assertion failed".to_string());
                                return Err(format!("Assertion failure: {}", msg));
                            }
                            other => {
                                return Err(format!(
                                    "Assert expected Boolean condition, found `{}`",
                                    other.type_name()
                                ))
                            }
                        }
                    }
                }
            }

            match &bb.term {
                BytecodeTerm::Jump(next) => bb_id = *next as usize,
                BytecodeTerm::Branch { then_bb, else_bb } => {
                    let cond = stack.pop().ok_or("Bytecode stack underflow")?;
                    match cond.deref_inner() {
                        Value::Bool(true) => bb_id = *then_bb as usize,
                        Value::Bool(false) => bb_id = *else_bb as usize,
                        other => {
                            return Err(format!(
                                "Condition expected Boolean, found `{}`",
                                other.type_name()
                            ))
                        }
                    }
                }
                BytecodeTerm::ReturnVal => {
                    return Ok(stack.pop().ok_or("Bytecode stack underflow")?);
                }
                BytecodeTerm::ReturnVoid => return Ok(Value::Unit),
                BytecodeTerm::Trap => {
                    return Err(format!(
                        "Runtime error: reached unreachable bytecode in `{}`",
                        func.name
                    ))
                }
            }
        }
    }

    fn dispatch_call(&self, name: &str, args: Vec<Value>, depth: usize) -> Result<Value, String> {
        if matches!(name, "TaskScope::run" | "TaskScope::run_limited") {
            if self.policy.denied.contains(&Capability::Concurrency) {
                return Err(
                    "Security error [E0403]: Capability `Concurrency` was explicitly denied."
                        .to_string(),
                );
            }
            let (limit, closure) = if name == "TaskScope::run_limited" {
                let Value::Int(m) = args[0].deref_inner() else {
                    return Err("`TaskScope::run_limited` expects Integer limit".into());
                };
                (Some(m), &args[1])
            } else {
                (None, &args[0])
            };
            let scope = match SylaTaskScope::new(limit) {
                Ok(s) => s,
                Err(e) => return Ok(make_err(e)),
            };
            let Value::Closure { fn_name, captures } = closure.deref_inner() else {
                return Err(format!("`{}` requires a function argument", name));
            };
            let mut call_args = captures;
            call_args.push(Value::TaskScope(scope.clone()));
            let body_res = {
                let _guard = enter_cancel_token(Some(scope.token.clone()));
                self.dispatch_call(&fn_name, call_args, depth + 1)
            };
            if body_res.is_err() {
                scope.token.cancel();
            }
            scope
                .active
                .store(false, std::sync::atomic::Ordering::SeqCst);
            loop {
                let batch = std::mem::take(&mut *scope.children.lock().unwrap());
                if batch.is_empty() {
                    break;
                }
                for th in batch {
                    let jh_opt = th.lock().unwrap().take();
                    if let Some(jh) = jh_opt {
                        match jh.join() {
                            Ok(Ok(_)) => {}
                            Ok(Err(e)) => scope.record_error(e),
                            Err(_) => scope.record_error("Spawned task panicked".to_string()),
                        }
                    }
                }
            }
            if let Err(e) = body_res {
                return Ok(make_err(e));
            }
            if let Some(child_err) = scope.first_error.lock().unwrap().take() {
                return Ok(make_err(child_err));
            }
            return body_res.map(make_ok);
        }
        if name.starts_with("reactive::") {
            return self.dispatch_reactive(name, args, depth);
        }
        if let Some(&idx) = self.fn_indices.get(name) {
            return self.exec_fn(idx, args, depth + 1);
        }
        call_builtin(name, args, &self.policy)
    }

    fn dispatch_reactive(
        &self,
        name: &str,
        args: Vec<Value>,
        depth: usize,
    ) -> Result<Value, String> {
        match name {
            "reactive::cell" => {
                let initial = reactive_int(args.first(), name)?;
                let mut graph = self.reactive.lock().unwrap();
                let id = graph.next_id;
                graph.next_id += 1;
                graph.nodes.insert(
                    id,
                    ReactiveNode {
                        value: Value::Int(initial),
                        compute: None,
                        deps: Vec::new(),
                        dependents: Vec::new(),
                        dirty: false,
                        evaluating: false,
                    },
                );
                Ok(Value::Signal(id))
            }
            "reactive::get" => {
                let id = reactive_signal_id(args.first(), name)?;
                self.reactive_get(id, depth)
            }
            "reactive::set" => {
                let id = reactive_signal_id(args.first(), name)?;
                let value = reactive_int(args.get(1), name)?;
                let known = {
                    let mut graph = self.reactive.lock().unwrap();
                    match graph.nodes.get_mut(&id) {
                        Some(node) => {
                            node.value = Value::Int(value);
                            node.dirty = false;
                            true
                        }
                        None => false,
                    }
                };
                if !known {
                    return Err(format!("Reactive signal {} does not exist", id));
                }
                self.reactive_invalidate(id);
                Ok(Value::Unit)
            }
            "reactive::derive" => {
                let dep = reactive_signal_id(args.first(), name)?;
                let compute = match args.get(1).map(Value::deref_inner) {
                    Some(Value::Closure { fn_name, captures }) => ReactiveCompute {
                        fn_name,
                        captures,
                    },
                    _ => {
                        return Err(
                            "`reactive::derive` requires a function of one Integer argument"
                                .to_string(),
                        )
                    }
                };
                let id = {
                    let mut graph = self.reactive.lock().unwrap();
                    if !graph.nodes.contains_key(&dep) {
                        return Err(format!("Reactive signal {} does not exist", dep));
                    }
                    let id = graph.next_id;
                    graph.next_id += 1;
                    graph.nodes.insert(
                        id,
                        ReactiveNode {
                            value: Value::Int(0),
                            compute: Some(compute),
                            deps: vec![dep],
                            dependents: Vec::new(),
                            dirty: true,
                            evaluating: false,
                        },
                    );
                    if let Some(source) = graph.nodes.get_mut(&dep) {
                        source.dependents.push(id);
                    }
                    id
                };
                match self.reactive_get(id, depth) {
                    Ok(_) => Ok(Value::Signal(id)),
                    Err(e) => {
                        let mut graph = self.reactive.lock().unwrap();
                        graph.nodes.remove(&id);
                        if let Some(source) = graph.nodes.get_mut(&dep) {
                            source.dependents.retain(|d| *d != id);
                        }
                        Err(e)
                    }
                }
            }
            other => Err(format!("Unknown reactive operation `{}`", other)),
        }
    }

    fn reactive_get(&self, id: u64, depth: usize) -> Result<Value, String> {
        if depth > 512 {
            return Err("Reactive evaluation depth exceeded (possible dependency cycle)".into());
        }
        let (dirty, evaluating, has_compute, deps, compute, cached) = {
            let graph = self.reactive.lock().unwrap();
            let node = graph
                .nodes
                .get(&id)
                .ok_or_else(|| format!("Reactive signal {} does not exist", id))?;
            (
                node.dirty,
                node.evaluating,
                node.compute.is_some(),
                node.deps.clone(),
                node.compute.clone(),
                node.value.clone(),
            )
        };
        if evaluating {
            return Err(format!("Reactive dependency cycle detected at signal {}", id));
        }
        if !has_compute || !dirty {
            return Ok(cached);
        }
        {
            let mut graph = self.reactive.lock().unwrap();
            if let Some(node) = graph.nodes.get_mut(&id) {
                node.evaluating = true;
            }
        }
        let dep_values: Result<Vec<Value>, String> = deps
            .iter()
            .map(|dep| self.reactive_get(*dep, depth + 1))
            .collect();
        let result = match (compute, dep_values) {
            (Some(compute), Ok(values)) => {
                let mut call_args = compute.captures;
                call_args.extend(values);
                self.dispatch_call(&compute.fn_name, call_args, depth + 1)
            }
            (_, Err(e)) => Err(e),
            (None, Ok(_)) => Err(format!("Reactive signal {} has no derivation", id)),
        };
        let mut graph = self.reactive.lock().unwrap();
        let Some(node) = graph.nodes.get_mut(&id) else {
            return Err(format!("Reactive signal {} does not exist", id));
        };
        node.evaluating = false;
        let value = result?;
        node.value = value.clone();
        node.dirty = false;
        Ok(value)
    }

    fn reactive_invalidate(&self, root: u64) {
        let mut graph = self.reactive.lock().unwrap();
        let mut queue = VecDeque::new();
        let mut seen = BTreeSet::new();
        queue.push_back(root);
        seen.insert(root);
        while let Some(id) = queue.pop_front() {
            let dependents = graph
                .nodes
                .get(&id)
                .map(|n| n.dependents.clone())
                .unwrap_or_default();
            for dependent in dependents {
                if seen.insert(dependent) {
                    if let Some(node) = graph.nodes.get_mut(&dependent) {
                        node.dirty = true;
                    }
                    queue.push_back(dependent);
                }
            }
        }
    }

    fn dispatch_method(
        &self,
        receiver: &Value,
        method: &str,
        args: Vec<Value>,
        depth: usize,
    ) -> Result<Value, String> {
        let inner = receiver.deref_inner();
        let user_type = match &inner {
            Value::Record { type_name, .. } => Some(type_name.as_str()),
            Value::Variant { choice, .. } => Some(choice.as_str()),
            _ => None,
        };
        if let Some(tname) = user_type {
            let mangled = format!("{}::{}", tname, method);
            if let Some(&fidx) = self.fn_indices.get(&mangled) {
                let mut full_args = vec![inner];
                full_args.extend(args);
                return self.exec_fn(fidx, full_args, depth + 1);
            }
        }
        match inner {
            Value::String(s) => match method {
                "len" => Ok(Value::Int(s.chars().count() as i64)),
                "uppercase" | "upper" => Ok(Value::String(s.to_uppercase())),
                "lowercase" | "lower" => Ok(Value::String(s.to_lowercase())),
                "trim" => Ok(Value::String(s.trim().to_string())),
                "contains" => {
                    call_builtin("text::contains", vec![Value::String(s), args[0].clone()], &self.policy)
                }
                "starts_with" => call_builtin(
                    "text::starts_with",
                    vec![Value::String(s), args[0].clone()],
                    &self.policy,
                ),
                "ends_with" => {
                    call_builtin("text::ends_with", vec![Value::String(s), args[0].clone()], &self.policy)
                }
                "split" => {
                    call_builtin("text::split", vec![Value::String(s), args[0].clone()], &self.policy)
                }
                "replace" => call_builtin(
                    "text::replace",
                    vec![Value::String(s), args[0].clone(), args[1].clone()],
                    &self.policy,
                ),
                "lines" => call_builtin("text::lines", vec![Value::String(s)], &self.policy),
                "repeat" => {
                    call_builtin("text::repeat", vec![Value::String(s), args[0].clone()], &self.policy)
                }
                "pad_left" => call_builtin(
                    "text::pad_left",
                    vec![Value::String(s), args[0].clone(), args[1].clone()],
                    &self.policy,
                ),
                "pad_right" => call_builtin(
                    "text::pad_right",
                    vec![Value::String(s), args[0].clone(), args[1].clone()],
                    &self.policy,
                ),
                "index_of" => {
                    call_builtin("text::index_of", vec![Value::String(s), args[0].clone()], &self.policy)
                }
                "split_once" => call_builtin(
                    "text::split_once",
                    vec![Value::String(s), args[0].clone()],
                    &self.policy,
                ),
                _ => Err(format!("Unknown String method `{}`", method)),
            },
            Value::Bytes(b) => match method {
                "len" => Ok(Value::Int(b.len() as i64)),
                "is_empty" => Ok(Value::Bool(b.is_empty())),
                "get" => {
                    let Value::Int(idx) = args[0].deref_inner() else {
                        return Err("`bytes.get` expects an Integer index".into());
                    };
                    if idx >= 0 && (idx as usize) < b.len() {
                        Ok(make_some(Value::Int(b[idx as usize] as i64)))
                    } else {
                        Ok(make_none())
                    }
                }
                "slice" => {
                    let Value::Int(s) = args[0].deref_inner() else {
                        return Err("`bytes.slice` expects Integer start".into());
                    };
                    let Value::Int(e) = args[1].deref_inner() else {
                        return Err("`bytes.slice` expects Integer end".into());
                    };
                    let s = s.max(0) as usize;
                    let e = e.max(0) as usize;
                    if s > b.len() || e > b.len() || s > e {
                        return Ok(make_err(format!(
                            "invalid byte slice bounds {}..{} for length {}",
                            s,
                            e,
                            b.len()
                        )));
                    }
                    Ok(make_ok(Value::Bytes(b[s..e].to_vec())))
                }
                "concat" => {
                    let Value::Bytes(other) = args[0].deref_inner() else {
                        return Err("`bytes.concat` expects Bytes".into());
                    };
                    let mut out = b.clone();
                    out.extend_from_slice(&other);
                    Ok(Value::Bytes(out))
                }
                "to_text" => {
                    call_builtin("bytes::to_text", vec![Value::Bytes(b)], &self.policy)
                }
                "hex" => call_builtin("bytes::hex", vec![Value::Bytes(b)], &self.policy),
                _ => Err(format!("Unknown Bytes method `{}`", method)),
            },
            Value::List(l) => match method {
                "len" => Ok(Value::Int(l.lock().unwrap().len() as i64)),
                "is_empty" => Ok(Value::Bool(l.lock().unwrap().is_empty())),
                "push" => {
                    l.lock().unwrap().push(args[0].clone());
                    Ok(Value::Unit)
                }
                "pop" => Ok(match l.lock().unwrap().pop() {
                    Some(v) => make_some(v),
                    None => make_none(),
                }),
                "contains" => {
                    let target = &args[0];
                    let found = l.lock().unwrap().iter().any(|x| x == target);
                    Ok(Value::Bool(found))
                }
                "reverse" => {
                    let mut v = l.lock().unwrap().clone();
                    v.reverse();
                    Ok(Value::List(Arc::new(Mutex::new(v))))
                }
                "sort" => {
                    let mut v = l.lock().unwrap().clone();
                    v.sort_by(compare_values);
                    Ok(Value::List(Arc::new(Mutex::new(v))))
                }
                "join" => {
                    let sep = args[0].display_str();
                    let parts: Vec<String> =
                        l.lock().unwrap().iter().map(|v| v.display_str()).collect();
                    Ok(Value::String(parts.join(&sep)))
                }
                "map" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.map` requires a function argument".into());
                    };
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item);
                        out.push(self.dispatch_call(&fn_name, call_args, depth)?);
                    }
                    Ok(Value::List(Arc::new(Mutex::new(out))))
                }
                "filter" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.filter` requires a function argument".into());
                    };
                    let mut out = Vec::new();
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item.clone());
                        if let Value::Bool(true) =
                            self.dispatch_call(&fn_name, call_args, depth)?
                        {
                            out.push(item);
                        }
                    }
                    Ok(Value::List(Arc::new(Mutex::new(out))))
                }
                "get" => {
                    let Value::Int(idx) = args[0].deref_inner() else {
                        return Err("`list.get` expects an Integer index".into());
                    };
                    let items = l.lock().unwrap();
                    if idx >= 0 && (idx as usize) < items.len() {
                        Ok(make_some(items[idx as usize].clone()))
                    } else {
                        Ok(make_none())
                    }
                }
                "first" => {
                    let items = l.lock().unwrap();
                    Ok(items.first().cloned().map(make_some).unwrap_or_else(make_none))
                }
                "last" => {
                    let items = l.lock().unwrap();
                    Ok(items.last().cloned().map(make_some).unwrap_or_else(make_none))
                }
                "slice" => {
                    let (Value::Int(s), Value::Int(e)) =
                        (args[0].deref_inner(), args[1].deref_inner())
                    else {
                        return Err("`list.slice` expects Integer start and end".into());
                    };
                    let items = l.lock().unwrap();
                    let len = items.len();
                    let start = (s.max(0) as usize).min(len);
                    let end = (e.max(0) as usize).min(len).max(start);
                    Ok(Value::List(Arc::new(Mutex::new(items[start..end].to_vec()))))
                }
                "fold" => {
                    let items = l.lock().unwrap().clone();
                    let mut acc = args[0].clone();
                    let Value::Closure { fn_name, captures } = args[1].deref_inner() else {
                        return Err("`list.fold` requires a function argument".into());
                    };
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(acc);
                        call_args.push(item);
                        acc = self.dispatch_call(&fn_name, call_args, depth)?;
                    }
                    Ok(acc)
                }
                "any" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.any` requires a predicate".into());
                    };
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item);
                        if matches!(
                            self.dispatch_call(&fn_name, call_args, depth)?,
                            Value::Bool(true)
                        ) {
                            return Ok(Value::Bool(true));
                        }
                    }
                    Ok(Value::Bool(false))
                }
                "all" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.all` requires a predicate".into());
                    };
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item);
                        if !matches!(
                            self.dispatch_call(&fn_name, call_args, depth)?,
                            Value::Bool(true)
                        ) {
                            return Ok(Value::Bool(false));
                        }
                    }
                    Ok(Value::Bool(true))
                }
                "find" => {
                    let items = l.lock().unwrap().clone();
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err("`list.find` requires a predicate".into());
                    };
                    for item in items {
                        let mut call_args = captures.clone();
                        call_args.push(item.clone());
                        if matches!(
                            self.dispatch_call(&fn_name, call_args, depth)?,
                            Value::Bool(true)
                        ) {
                            return Ok(make_some(item));
                        }
                    }
                    Ok(make_none())
                }
                "enumerate" => {
                    let items = l.lock().unwrap();
                    let pairs: Vec<Value> = items
                        .iter()
                        .enumerate()
                        .map(|(i, v)| Value::Tuple(vec![Value::Int(i as i64), v.clone()]))
                        .collect();
                    Ok(Value::List(Arc::new(Mutex::new(pairs))))
                }
                "zip" => {
                    let Value::List(other) = args[0].deref_inner() else {
                        return Err("`list.zip` expects a List".into());
                    };
                    let a = l.lock().unwrap().clone();
                    let b = other.lock().unwrap().clone();
                    let pairs: Vec<Value> = a
                        .into_iter()
                        .zip(b)
                        .map(|(x, y)| Value::Tuple(vec![x, y]))
                        .collect();
                    Ok(Value::List(Arc::new(Mutex::new(pairs))))
                }
                _ => Err(format!("Unknown List method `{}`", method)),
            },
            Value::Map(m) => match method {
                "len" => Ok(Value::Int(m.lock().unwrap().len() as i64)),
                "contains_key" => {
                    let k = args[0].map_key_str()?;
                    Ok(Value::Bool(m.lock().unwrap().contains_key(&k)))
                }
                "get" => {
                    let k = args[0].map_key_str()?;
                    Ok(match m.lock().unwrap().get(&k).cloned() {
                        Some(v) => make_some(v),
                        None => make_none(),
                    })
                }
                "insert" => {
                    let k = args[0].map_key_str()?;
                    m.lock().unwrap().insert(k, args[1].clone());
                    Ok(Value::Unit)
                }
                "keys" => {
                    let ks: Vec<Value> =
                        m.lock().unwrap().keys().cloned().map(Value::String).collect();
                    Ok(Value::List(Arc::new(Mutex::new(ks))))
                }
                "values" => {
                    let vs: Vec<Value> = m.lock().unwrap().values().cloned().collect();
                    Ok(Value::List(Arc::new(Mutex::new(vs))))
                }
                "remove" => {
                    let k = args[0].map_key_str()?;
                    Ok(match m.lock().unwrap().remove(&k) {
                        Some(v) => make_some(v),
                        None => make_none(),
                    })
                }
                "is_empty" => Ok(Value::Bool(m.lock().unwrap().is_empty())),
                "entries" => {
                    let es: Vec<Value> = m
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|(k, v)| Value::Tuple(vec![Value::String(k.clone()), v.clone()]))
                        .collect();
                    Ok(Value::List(Arc::new(Mutex::new(es))))
                }
                _ => Err(format!("Unknown Map method `{}`", method)),
            },
            Value::Set(s) => match method {
                "insert" => Ok(Value::Bool(set_insert_val(&s, args[0].clone()))),
                "contains" => Ok(Value::Bool(set_contains_val(&s, &args[0]))),
                "remove" => Ok(Value::Bool(set_remove_val(&s, &args[0]))),
                "len" => Ok(Value::Int(s.lock().unwrap().len() as i64)),
                "is_empty" => Ok(Value::Bool(s.lock().unwrap().is_empty())),
                "to_list" => Ok(set_to_list_val(&s)),
                _ => Err(format!("Unknown Set method `{}`", method)),
            },
            Value::Channel(ch) => ch.dispatch_method(method, &args),
            Value::TaskScope(scope) => match method {
                "spawn" => {
                    if self.policy.denied.contains(&Capability::Concurrency) {
                        return Err(
                            "Security error [E0403]: Capability `Concurrency` was explicitly denied."
                                .into(),
                        );
                    }
                    scope.acquire_child_slot()?;
                    let global_slot = match try_acquire_task_slot() {
                        Ok(g) => g,
                        Err(e) => {
                            scope.release_child_slot();
                            return Err(e);
                        }
                    };
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        scope.release_child_slot();
                        return Err("`TaskScope.spawn` requires a function argument".into());
                    };
                    let cap_vals: Vec<Value> =
                        captures.into_iter().map(|v| v.deep_clone()).collect();
                    let vm_clone = self.clone();
                    let sc = scope.clone();
                    let jh = std::thread::spawn(move || {
                        struct SlotGuard {
                            sc: Arc<SylaTaskScope>,
                            _g: syla_stdlib::ActiveTaskGuard,
                        }
                        impl Drop for SlotGuard {
                            fn drop(&mut self) {
                                self.sc.release_child_slot();
                            }
                        }
                        let _slot = SlotGuard {
                            sc: sc.clone(),
                            _g: global_slot,
                        };
                        let _cg = enter_cancel_token(Some(sc.token.clone()));
                        let res = vm_clone.dispatch_call(&fn_name, cap_vals, 0);
                        if let Err(ref e) = res {
                            sc.record_error(e.clone());
                        }
                        res
                    });
                    let th: TaskHandle = Arc::new(Mutex::new(Some(jh)));
                    scope.children.lock().unwrap().push(th.clone());
                    Ok(Value::Task(th))
                }
                "cancel" => Ok(Value::Bool(scope.token.cancel())),
                "is_cancelled" => Ok(Value::Bool(scope.token.is_cancelled())),
                "token" => Ok(Value::CancelToken(scope.token.clone())),
                "active_tasks" => Ok(Value::Int(
                    scope.in_flight.load(std::sync::atomic::Ordering::SeqCst) as i64,
                )),
                _ => Err(format!("Unknown TaskScope method `{}`", method)),
            },
            Value::CancelToken(tok) => match method {
                "cancel" => Ok(Value::Bool(tok.cancel())),
                "is_cancelled" => Ok(Value::Bool(tok.is_cancelled())),
                "check" => {
                    if tok.is_cancelled() {
                        Ok(make_err("Cancelled"))
                    } else {
                        Ok(make_ok(Value::Unit))
                    }
                }
                "child" => Ok(Value::CancelToken(tok.child())),
                "run" => {
                    let Value::Closure { fn_name, captures } = args[0].deref_inner() else {
                        return Err(
                            "`CancellationToken.run` requires a function argument".into()
                        );
                    };
                    let _cg = enter_cancel_token(Some(tok.clone()));
                    self.dispatch_call(&fn_name, captures, depth + 1)
                }
                _ => Err(format!("Unknown CancellationToken method `{}`", method)),
            },
            Value::Variant {
                choice,
                variant,
                payload,
            } => match method {
                "is_some" => Ok(Value::Bool(variant == "Some")),
                "is_none" => Ok(Value::Bool(variant == "None")),
                "is_ok" => Ok(Value::Bool(variant == "Ok")),
                "is_err" => Ok(Value::Bool(variant == "Err")),
                "unwrap" => {
                    if variant == "Some" || variant == "Ok" {
                        Ok(payload.first().cloned().unwrap_or(Value::Unit))
                    } else if variant == "None" {
                        Err("Called `unwrap()` on `None`".into())
                    } else {
                        let msg = payload
                            .first()
                            .map(|v| v.display_str())
                            .unwrap_or_default();
                        Err(format!("Called `unwrap()` on `Err({})`", msg))
                    }
                }
                "unwrap_or" => {
                    if variant == "Some" || variant == "Ok" {
                        Ok(payload.first().cloned().unwrap_or(Value::Unit))
                    } else {
                        Ok(args[0].clone())
                    }
                }
                "map" => {
                    if variant == "Some" || variant == "Ok" {
                        let inner = payload.first().cloned().unwrap_or(Value::Unit);
                        let mapped = self.invoke_closure(&args[0], inner, depth, "map")?;
                        Ok(if variant == "Some" {
                            make_some(mapped)
                        } else {
                            make_ok(mapped)
                        })
                    } else {
                        Ok(Value::Variant {
                            choice,
                            variant,
                            payload,
                        })
                    }
                }
                "map_err" => {
                    if variant == "Err" {
                        let inner = payload.first().cloned().unwrap_or(Value::Unit);
                        let mapped = self.invoke_closure(&args[0], inner, depth, "map_err")?;
                        Ok(Value::Variant {
                            choice: "Result".into(),
                            variant: "Err".into(),
                            payload: vec![mapped],
                        })
                    } else {
                        Ok(Value::Variant {
                            choice,
                            variant,
                            payload,
                        })
                    }
                }
                "and_then" => {
                    if variant == "Some" || variant == "Ok" {
                        let inner = payload.first().cloned().unwrap_or(Value::Unit);
                        self.invoke_closure(&args[0], inner, depth, "and_then")
                    } else {
                        Ok(Value::Variant {
                            choice,
                            variant,
                            payload,
                        })
                    }
                }
                "ok_or" => {
                    if variant == "Some" {
                        Ok(make_ok(payload.first().cloned().unwrap_or(Value::Unit)))
                    } else {
                        Ok(Value::Variant {
                            choice: "Result".into(),
                            variant: "Err".into(),
                            payload: vec![args[0].clone()],
                        })
                    }
                }
                "ok" => {
                    if variant == "Ok" {
                        Ok(make_some(payload.first().cloned().unwrap_or(Value::Unit)))
                    } else {
                        Ok(make_none())
                    }
                }
                "err" => {
                    if variant == "Err" {
                        Ok(make_some(payload.first().cloned().unwrap_or(Value::Unit)))
                    } else {
                        Ok(make_none())
                    }
                }
                "expect" => {
                    let msg = args[0].display_str();
                    if variant == "Some" || variant == "Ok" {
                        Ok(payload.first().cloned().unwrap_or(Value::Unit))
                    } else if variant == "None" {
                        Err(msg)
                    } else {
                        let inner = payload
                            .first()
                            .map(|v| v.display_str())
                            .unwrap_or_default();
                        Err(format!("{}: {}", msg, inner))
                    }
                }
                "context" => {
                    if variant == "Ok" {
                        Ok(Value::Variant {
                            choice,
                            variant,
                            payload,
                        })
                    } else {
                        let prefix = args[0].display_str();
                        let inner = payload
                            .first()
                            .map(|v| v.display_str())
                            .unwrap_or_default();
                        Ok(Value::Variant {
                            choice: "Result".into(),
                            variant: "Err".into(),
                            payload: vec![Value::String(format!("{}: {}", prefix, inner))],
                        })
                    }
                }
                _ => Err(format!("Unknown variant method `{}`", method)),
            },
            other => Err(format!(
                "Type `{}` has no method `{}`",
                other.type_name(),
                method
            )),
        }
    }

    fn invoke_closure(
        &self,
        callee: &Value,
        arg: Value,
        depth: usize,
        ctx: &str,
    ) -> Result<Value, String> {
        let Value::Closure { fn_name, captures } = callee.deref_inner() else {
            return Err(format!("`.{}` requires a function argument", ctx));
        };
        let mut call_args = captures;
        call_args.push(arg);
        self.dispatch_call(&fn_name, call_args, depth)
    }
}

// -----------------------------------------------------------------------------
// Helpers & primitive evaluation
// -----------------------------------------------------------------------------

fn reactive_int(value: Option<&Value>, op: &str) -> Result<i64, String> {
    match value.map(Value::deref_inner) {
        Some(Value::Int(i)) => Ok(i),
        Some(other) => Err(format!(
            "`{}` expected an Integer argument, found `{}`",
            op,
            other.type_name()
        )),
        None => Err(format!("`{}` is missing an argument", op)),
    }
}

fn reactive_signal_id(value: Option<&Value>, op: &str) -> Result<u64, String> {
    match value.map(Value::deref_inner) {
        Some(Value::Signal(id)) => Ok(id),
        Some(other) => Err(format!(
            "`{}` expected a Signal argument, found `{}`",
            op,
            other.type_name()
        )),
        None => Err(format!("`{}` is missing an argument", op)),
    }
}

fn eval_unary(op: UnaryOp, v: &Value) -> Result<Value, String> {
    match (op, v.deref_inner()) {
        (UnaryOp::Neg, Value::Int(i)) => Ok(Value::Int(i.wrapping_neg())),
        (UnaryOp::Neg, Value::Float(f)) => Ok(Value::Float(-f)),
        (UnaryOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
        _ => Err(format!("Invalid unary op `{:?}` on `{}`", op, v.type_name())),
    }
}

fn eval_cast(v: &Value, target: &CastKind) -> Result<Value, String> {
    let val = v.deref_inner();
    match target {
        CastKind::Int => match val {
            Value::Int(i) => Ok(Value::Int(i)),
            Value::Float(f) => {
                if !f.is_finite() || f < -9223372036854775808.0 || f >= 9223372036854775808.0 {
                    Err("Runtime error: cannot convert NaN or out-of-range Float to Integer".into())
                } else {
                    Ok(Value::Int(f as i64))
                }
            }
            Value::Bool(b) => Ok(Value::Int(if b { 1 } else { 0 })),
            Value::Char(c) => Ok(Value::Int(c as i64)),
            Value::String(s) => s
                .trim()
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|e| e.to_string()),
            _ => Err(format!("Cannot cast `{}` to Integer", val.type_name())),
        },
        CastKind::Float => match val {
            Value::Float(f) => Ok(Value::Float(f)),
            Value::Int(i) => Ok(Value::Float(i as f64)),
            Value::String(s) => s
                .trim()
                .parse::<f64>()
                .map(Value::Float)
                .map_err(|e| e.to_string()),
            _ => Err(format!("Cannot cast `{}` to Float", val.type_name())),
        },
        CastKind::Bool => match val {
            Value::Bool(b) => Ok(Value::Bool(b)),
            Value::Int(i) => Ok(Value::Bool(i != 0)),
            _ => Err(format!("Cannot cast `{}` to Boolean", val.type_name())),
        },
        CastKind::String => Ok(Value::String(val.display_str())),
        CastKind::Char => match val {
            Value::Char(c) => Ok(Value::Char(c)),
            Value::Int(i) => u32::try_from(i)
                .ok()
                .and_then(char::from_u32)
                .map(Value::Char)
                .ok_or_else(|| "Invalid Unicode scalar value".to_string()),
            _ => Err(format!("Cannot cast `{}` to Character", val.type_name())),
        },
    }
}

fn eval_binop(op: BinaryOp, left: &Value, right: &Value) -> Result<Value, String> {
    let l = left.deref_inner();
    let r = right.deref_inner();
    match (&l, &r) {
        (Value::Int(a), Value::Int(b)) => match op {
            BinaryOp::Add => Ok(Value::Int(a.wrapping_add(*b))),
            BinaryOp::Sub => Ok(Value::Int(a.wrapping_sub(*b))),
            BinaryOp::Mul => Ok(Value::Int(a.wrapping_mul(*b))),
            BinaryOp::Div => {
                if *b == 0 {
                    Err("Runtime error: division by zero".into())
                } else if *a == i64::MIN && *b == -1 {
                    Err("Runtime error: signed integer division overflow".into())
                } else {
                    Ok(Value::Int(a.wrapping_div(*b)))
                }
            }
            BinaryOp::Mod => {
                if *b == 0 {
                    Err("Runtime error: modulo by zero".into())
                } else {
                    Ok(Value::Int(a.wrapping_rem(*b)))
                }
            }
            BinaryOp::Pow => {
                if *b < 0 {
                    Err(
                        "Runtime error: negative exponent for integer power (convert operands to Float)"
                            .into(),
                    )
                } else {
                    let mut base = *a;
                    let mut exp = *b as u64;
                    let mut acc: i64 = 1;
                    while exp > 0 {
                        if (exp & 1) != 0 {
                            acc = acc.wrapping_mul(base);
                        }
                        exp >>= 1;
                        if exp > 0 {
                            base = base.wrapping_mul(base);
                        }
                    }
                    Ok(Value::Int(acc))
                }
            }
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::Lt => Ok(Value::Bool(a < b)),
            BinaryOp::LtEq => Ok(Value::Bool(a <= b)),
            BinaryOp::Gt => Ok(Value::Bool(a > b)),
            BinaryOp::GtEq => Ok(Value::Bool(a >= b)),
            _ => Err(format!("Invalid integer operator `{}`", op.symbol())),
        },
        (Value::Float(a), Value::Float(b)) => match op {
            BinaryOp::Add => Ok(Value::Float(a + b)),
            BinaryOp::Sub => Ok(Value::Float(a - b)),
            BinaryOp::Mul => Ok(Value::Float(a * b)),
            BinaryOp::Div => {
                if *b == 0.0 {
                    Err("Runtime error: floating-point division by zero".into())
                } else {
                    Ok(Value::Float(a / b))
                }
            }
            BinaryOp::Mod => Ok(Value::Float(a % b)),
            BinaryOp::Pow => Ok(Value::Float(a.powf(*b))),
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::Lt => Ok(Value::Bool(a < b)),
            BinaryOp::LtEq => Ok(Value::Bool(a <= b)),
            BinaryOp::Gt => Ok(Value::Bool(a > b)),
            BinaryOp::GtEq => Ok(Value::Bool(a >= b)),
            _ => Err(format!("Invalid float operator `{}`", op.symbol())),
        },
        (Value::String(a), Value::String(b)) => match op {
            BinaryOp::Add => Ok(Value::String(format!("{}{}", a, b))),
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::Lt => Ok(Value::Bool(a < b)),
            BinaryOp::LtEq => Ok(Value::Bool(a <= b)),
            BinaryOp::Gt => Ok(Value::Bool(a > b)),
            BinaryOp::GtEq => Ok(Value::Bool(a >= b)),
            _ => Err(format!("Invalid string operator `{}`", op.symbol())),
        },
        (Value::Char(a), Value::Char(b)) => match op {
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::Lt => Ok(Value::Bool(a < b)),
            BinaryOp::LtEq => Ok(Value::Bool(a <= b)),
            BinaryOp::Gt => Ok(Value::Bool(a > b)),
            BinaryOp::GtEq => Ok(Value::Bool(a >= b)),
            _ => Err(format!("Invalid character operator `{}`", op.symbol())),
        },
        (Value::Bool(a), Value::Bool(b)) => match op {
            BinaryOp::Eq => Ok(Value::Bool(a == b)),
            BinaryOp::NotEq => Ok(Value::Bool(a != b)),
            BinaryOp::And => Ok(Value::Bool(*a && *b)),
            BinaryOp::Or => Ok(Value::Bool(*a || *b)),
            _ => Err(format!("Invalid boolean operator `{}`", op.symbol())),
        },
        _ => match op {
            BinaryOp::Eq => Ok(Value::Bool(l == r)),
            BinaryOp::NotEq => Ok(Value::Bool(l != r)),
            _ => Err(format!(
                "Type mismatch at runtime: `{}` {} `{}`",
                l.type_name(),
                op.symbol(),
                r.type_name()
            )),
        },
    }
}

fn binop_to_code(op: BinaryOp) -> u8 {
    match op {
        BinaryOp::Add => 0,
        BinaryOp::Sub => 1,
        BinaryOp::Mul => 2,
        BinaryOp::Div => 3,
        BinaryOp::Mod => 4,
        BinaryOp::Pow => 5,
        BinaryOp::Eq => 6,
        BinaryOp::NotEq => 7,
        BinaryOp::Lt => 8,
        BinaryOp::LtEq => 9,
        BinaryOp::Gt => 10,
        BinaryOp::GtEq => 11,
        BinaryOp::And => 12,
        BinaryOp::Or => 13,
    }
}

fn binop_from_code(code: u8) -> Option<BinaryOp> {
    match code {
        0 => Some(BinaryOp::Add),
        1 => Some(BinaryOp::Sub),
        2 => Some(BinaryOp::Mul),
        3 => Some(BinaryOp::Div),
        4 => Some(BinaryOp::Mod),
        5 => Some(BinaryOp::Pow),
        6 => Some(BinaryOp::Eq),
        7 => Some(BinaryOp::NotEq),
        8 => Some(BinaryOp::Lt),
        9 => Some(BinaryOp::LtEq),
        10 => Some(BinaryOp::Gt),
        11 => Some(BinaryOp::GtEq),
        12 => Some(BinaryOp::And),
        13 => Some(BinaryOp::Or),
        _ => None,
    }
}

fn unaryop_to_code(op: UnaryOp) -> u8 {
    match op {
        UnaryOp::Neg => 0,
        UnaryOp::Not => 1,
    }
}

fn unaryop_from_code(code: u8) -> Option<UnaryOp> {
    match code {
        0 => Some(UnaryOp::Neg),
        1 => Some(UnaryOp::Not),
        _ => None,
    }
}

fn cast_to_code(kind: &CastKind) -> u8 {
    match kind {
        CastKind::Int => 0,
        CastKind::Float => 1,
        CastKind::Bool => 2,
        CastKind::String => 3,
        CastKind::Char => 4,
    }
}

fn cast_from_code(code: u8) -> Option<CastKind> {
    match code {
        0 => Some(CastKind::Int),
        1 => Some(CastKind::Float),
        2 => Some(CastKind::Bool),
        3 => Some(CastKind::String),
        4 => Some(CastKind::Char),
        _ => None,
    }
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| "bytecode validation error: offset overflow".to_string())?;
        if end > self.bytes.len() {
            return Err(format!(
                "bytecode validation error: truncated chunk at offset {} (needed {} bytes, {} remaining)",
                self.pos,
                n,
                self.remaining()
            ));
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self, ctx: &str) -> Result<u8, String> {
        self.read_bytes(1).map(|b| b[0]).map_err(|_| {
            format!(
                "bytecode validation error: truncated chunk reading {}",
                ctx
            )
        })
    }

    fn read_u32(&mut self, ctx: &str) -> Result<u32, String> {
        let b = self.read_bytes(4).map_err(|_| {
            format!(
                "bytecode validation error: truncated chunk reading {}",
                ctx
            )
        })?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self, ctx: &str) -> Result<u64, String> {
        let b = self.read_bytes(8).map_err(|_| {
            format!(
                "bytecode validation error: truncated chunk reading {}",
                ctx
            )
        })?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_i64(&mut self, ctx: &str) -> Result<i64, String> {
        self.read_u64(ctx).map(|u| u as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syla_ir::BasicBlock;

    fn sample_ir() -> IrModule {
        let add_fn = IrFunction {
            name: "add_mul".into(),
            params: vec!["a".into(), "b".into()],
            num_captures: 0,
            num_regs: 4,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::BinOp {
                        dst: 2,
                        op: BinaryOp::Add,
                        left: 0,
                        right: 1,
                    },
                    IrInstr::LoadConst {
                        dst: 3,
                        value: IrConst::Int(3),
                    },
                    IrInstr::BinOp {
                        dst: 2,
                        op: BinaryOp::Mul,
                        left: 2,
                        right: 3,
                    },
                ],
                terminator: Terminator::Return(Some(2)),
            }],
        };
        let main = IrFunction {
            name: "__main".into(),
            params: vec![],
            num_captures: 0,
            num_regs: 4,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![
                    IrInstr::LoadConst {
                        dst: 0,
                        value: IrConst::Int(4),
                    },
                    IrInstr::LoadConst {
                        dst: 1,
                        value: IrConst::Int(10),
                    },
                    IrInstr::Call {
                        dst: 2,
                        callee: CallTarget::Named("add_mul".into()),
                        args: vec![0, 1],
                    },
                    IrInstr::Yield { src: 2 },
                    IrInstr::LoadConst {
                        dst: 3,
                        value: IrConst::String("ok".into()),
                    },
                    IrInstr::Yield { src: 3 },
                ],
                terminator: Terminator::Return(Some(2)),
            }],
        };
        IrModule {
            functions: vec![add_fn, main],
            main_fn: 1,
            capabilities: HashSet::new(),
            extern_fns: Vec::new(),
            extern_sigs: Vec::new(),
            tests: Vec::new(),
            exports: Vec::new(),
        }
    }

    #[test]
    fn bytecode_roundtrip_parity_and_disassembly() {
        let ir = sample_ir();
        let vm_res = crate::execute(&ir, RuntimePolicy::default(), false).unwrap();
        let bc_bytes = compile_to_bytecode(&ir).unwrap();
        assert_eq!(&bc_bytes[0..8], &MAGIC);
        let bc_res = execute_bytecode(&bc_bytes, RuntimePolicy::default(), false).unwrap();
        assert_eq!(bc_res.yielded, vm_res.yielded);
        assert_eq!(bc_res.return_value, vm_res.return_value);
        let dis = disassemble_bytecode(&bc_bytes).unwrap();
        assert!(dis.contains("add_mul"));
        assert!(dis.contains("CallFn"));
    }

    #[test]
    fn bytecode_validator_rejects_corruptions_before_execution() {
        let valid = compile_to_bytecode(&sample_ir()).unwrap();

        // 1. Bad magic
        let mut bad_magic = valid.clone();
        bad_magic[0] = b'X';
        assert!(decode_and_validate(&bad_magic)
            .unwrap_err()
            .contains("bad magic"));

        // 2. Bad version
        let mut bad_ver = valid.clone();
        bad_ver[8..12].copy_from_slice(&99u32.to_le_bytes());
        assert!(decode_and_validate(&bad_ver)
            .unwrap_err()
            .contains("version"));

        // 3. Truncated chunk
        let truncated = &valid[..valid.len() - 3];
        assert!(decode_and_validate(truncated)
            .unwrap_err()
            .contains("truncated"));

        // 4. Trailing bytes
        let mut trailing = valid.clone();
        trailing.push(0x99);
        assert!(decode_and_validate(&trailing)
            .unwrap_err()
            .contains("trailing"));

        // 5. Invalid opcode
        let mut m = decode_and_validate(&valid).unwrap();
        m.functions[1].blocks[0].raw_code[0] = 0xFE;
        let bad_op_bytes = encode_module(&m);
        assert!(decode_and_validate(&bad_op_bytes)
            .unwrap_err()
            .contains("invalid opcode"));

        // 6. Out-of-bounds const index
        let mut m = decode_and_validate(&valid).unwrap();
        m.functions[1].blocks[0].raw_code = vec![OP_PUSH_CONST, 0xE7, 0x03, 0x00, 0x00];
        let oob_const_bytes = encode_module(&m);
        assert!(decode_and_validate(&oob_const_bytes)
            .unwrap_err()
            .contains("out of bounds"));

        // 7. Out-of-bounds fn index
        let mut m = decode_and_validate(&valid).unwrap();
        m.main_fn = 99;
        let oob_fn_bytes = encode_module(&m);
        assert!(decode_and_validate(&oob_fn_bytes)
            .unwrap_err()
            .contains("main_fn"));

        // 8. Stack underflow BEFORE execution (notice Yield at bb0 with empty stack)
        let mut m = decode_and_validate(&valid).unwrap();
        m.functions[1].blocks[0].raw_code = vec![OP_YIELD];
        m.functions[1].blocks[0].term = BytecodeTerm::ReturnVoid;
        let underflow_bytes = encode_module(&m);
        let err = execute_bytecode(&underflow_bytes, RuntimePolicy::default(), false).unwrap_err();
        assert!(err.contains("stack underflow"), "got: {err}");

        // 9. Stack overflow BEFORE execution (max_stack = 1, push twice)
        let mut m = decode_and_validate(&valid).unwrap();
        m.functions[1].max_stack = 1;
        m.functions[1].blocks[0].raw_code = vec![
            OP_PUSH_CONST, 0, 0, 0, 0,
            OP_PUSH_CONST, 0, 0, 0, 0,
            OP_POP,
            OP_POP,
        ];
        m.functions[1].blocks[0].term = BytecodeTerm::ReturnVoid;
        let overflow_bytes = encode_module(&m);
        let err = execute_bytecode(&overflow_bytes, RuntimePolicy::default(), false).unwrap_err();
        assert!(err.contains("stack overflow"), "got: {err}");
    }
}
