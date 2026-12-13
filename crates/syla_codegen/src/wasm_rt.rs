//! Boxed-value linear-memory runtime functions emitted into compiled SYLA WebAssembly modules.

use std::collections::HashMap;
use crate::wasm_asm::{BlockType, ValType, WInstr, WasmFunc, WasmGlobal, WasmImport, WasmModule};

// Value tags stored at offset 0 of every 24-byte boxed value cell.
pub const TAG_UNIT: i32 = 0;
pub const TAG_INT: i32 = 1;
pub const TAG_FLOAT: i32 = 2;
pub const TAG_BOOL: i32 = 3;
pub const TAG_CHAR: i32 = 4;
pub const TAG_STR: i32 = 5;
pub const TAG_LIST: i32 = 6;
pub const TAG_MAP: i32 = 7;
pub const TAG_TUPLE: i32 = 8;
pub const TAG_RECORD: i32 = 9;
pub const TAG_VARIANT: i32 = 10;
pub const TAG_CLOSURE: i32 = 11;
pub const TAG_SET: i32 = 12;
pub const TAG_TASK: i32 = 13;
pub const TAG_CHANNEL: i32 = 14;
pub const TAG_TASK_SCOPE: i32 = 16;
pub const TAG_CANCEL_TOKEN: i32 = 17;
pub const TAG_BYTES: i32 = 18;
pub const TAG_SIGNAL: i32 = 19;
pub const TAG_FUTURE: i32 = 20;
pub const TAG_EXECUTOR: i32 = 21;
pub const TAG_WAKER: i32 = 22;

// BinaryOp codes passed to `$rt_binop`
pub const OP_ADD: i32 = 0;
pub const OP_SUB: i32 = 1;
pub const OP_MUL: i32 = 2;
pub const OP_DIV: i32 = 3;
pub const OP_MOD: i32 = 4;
pub const OP_POW: i32 = 5;
pub const OP_EQ: i32 = 6;
pub const OP_NE: i32 = 7;
pub const OP_LT: i32 = 8;
pub const OP_LE: i32 = 9;
pub const OP_GT: i32 = 10;
pub const OP_GE: i32 = 11;
pub const OP_AND: i32 = 12;
pub const OP_OR: i32 = 13;

// Cast targets passed to `$rt_cast`
pub const CAST_INT: i32 = 0;
pub const CAST_FLOAT: i32 = 1;
pub const CAST_BOOL: i32 = 2;
pub const CAST_STR: i32 = 3;
pub const CAST_CHAR: i32 = 4;

/// Static string & name metadata pool laid out in linear memory starting at offset 16.
pub struct NamePool {
    pub data: Vec<u8>,
    pub ids: HashMap<String, i32>,
    pub entries: Vec<(u32, u32)>,
    pub table_offset: u32,
}

impl NamePool {
    pub fn new() -> Self {
        let mut p = Self {
            // Reserve 0..16 so 0 is never a valid heap or string address.
            data: vec![0u8; 16],
            ids: HashMap::new(),
            entries: Vec::new(),
            table_offset: 0,
        };
        // Intern well-known fixed strings (IDs 0..=19)
        for s in [
            "",         // 0
            "nothing",  // 1
            "true",     // 2
            "false",    // 3
            "Some",     // 4
            "None",     // 5
            "Ok",       // 6
            "Err",      // 7
            "Option",   // 8
            "Result",   // 9
            "null",     // 10
            ", ",       // 11
            "[",        // 12
            "]",        // 13
            "{",        // 14
            "}",        // 15
            "(",        // 16
            ")",        // 17
            ": ",       // 18
            "Set",      // 19
            "Integer",  // 20
            "Float",    // 21
            "Boolean",  // 22
            "Character",// 23
            "String",   // 24
            "Unit",     // 25
            "List",     // 26
            "Map",      // 27
            "Tuple",    // 28
            "Record",   // 29
            "Choice",   // 30
            "Function", // 31
            "Task",     // 32
            "Channel",  // 33
            "wasm32",   // 34
            "Channel closed", // 35
            "Channel full",   // 36
            "Cancelled",      // 37
            "<Bytes ",        // 38
            ">",              // 39
            "invalid UTF-8",  // 40
            "invalid byte slice bounds", // 41
            "odd hex length", // 42
            "invalid hex",    // 43
            "byte out of range", // 44
            "binary file operations are not supported on the wasm32 backend", // 45
            // Bytes method delegation targets must always have stable ids, even
            // when a program only uses the `.hex()` / `.to_text()` method form.
            "bytes::hex",     // 46
            "bytes::to_text", // 47
            "Poll",           // 48
            "Ready",          // 49
            "Pending",        // 50
            "Signal",         // 51
            "Future",         // 52
            "FutureExecutor", // 53
            "Waker",          // 54
            "poll",           // 55
            "<Signal>",       // 56
            "<Future>",       // 57
            "<FutureExecutor>", // 58
            "<Waker>",        // 59
        ] {
            p.intern(s);
        }
        p
    }

    pub fn intern(&mut self, s: &str) -> i32 {
        if let Some(&id) = self.ids.get(s) {
            return id;
        }
        let id = self.entries.len() as i32;
        let ptr = self.data.len() as u32;
        let len = s.len() as u32;
        self.data.extend_from_slice(s.as_bytes());
        self.ids.insert(s.to_string(), id);
        self.entries.push((ptr, len));
        id
    }

    pub fn finalize(&mut self) -> u32 {
        while !self.data.len().is_multiple_of(8) {
            self.data.push(0);
        }
        self.table_offset = self.data.len() as u32;
        for &(ptr, len) in &self.entries {
            self.data.extend_from_slice(&ptr.to_le_bytes());
            self.data.extend_from_slice(&len.to_le_bytes());
        }
        while !self.data.len().is_multiple_of(16) {
            self.data.push(0);
        }
        self.data.len() as u32
    }
}

pub const NAME_EMPTY: i32 = 0;
pub const NAME_NOTHING: i32 = 1;
pub const NAME_TRUE: i32 = 2;
pub const NAME_FALSE: i32 = 3;
pub const NAME_SOME: i32 = 4;
pub const NAME_NONE: i32 = 5;
pub const NAME_OK: i32 = 6;
pub const NAME_ERR: i32 = 7;
pub const NAME_OPTION: i32 = 8;
pub const NAME_RESULT: i32 = 9;
pub const NAME_NULL: i32 = 10;
pub const NAME_COMMA_SP: i32 = 11;
pub const NAME_LBRACK: i32 = 12;
pub const NAME_RBRACK: i32 = 13;
pub const NAME_LBRACE: i32 = 14;
pub const NAME_RBRACE: i32 = 15;
pub const NAME_LPAREN: i32 = 16;
pub const NAME_RPAREN: i32 = 17;
pub const NAME_COLON_SP: i32 = 18;
#[allow(dead_code)]
pub const NAME_SET: i32 = 19;
pub const NAME_WASM32: i32 = 34;
pub const NAME_CH_CLOSED: i32 = 35;
pub const NAME_CH_FULL: i32 = 36;
pub const NAME_CANCELLED: i32 = 37;
pub const NAME_BYTES_PREFIX: i32 = 38;
pub const NAME_GT: i32 = 39;
pub const NAME_ERR_UTF8: i32 = 40;
pub const NAME_ERR_SLICE: i32 = 41;
pub const NAME_ERR_ODD_HEX: i32 = 42;
pub const NAME_ERR_HEX: i32 = 43;
pub const NAME_ERR_BYTE_RANGE: i32 = 44;
pub const NAME_ERR_WASM_FS: i32 = 45;
pub const NAME_POLL: i32 = 48;
pub const NAME_READY: i32 = 49;
pub const NAME_PENDING: i32 = 50;
pub const NAME_SIG_DISPLAY: i32 = 56;
pub const NAME_FUT_DISPLAY: i32 = 57;
pub const NAME_EXEC_DISPLAY: i32 = 58;
pub const NAME_WAKER_DISPLAY: i32 = 59;

/// Function indices of runtime helpers inside the assembled `WasmModule`.
pub struct RtIndices {
    pub alloc: u32,
    pub memcpy: u32,
    pub memeq: u32,
    pub memcmp_lex: u32,
    pub new_val: u32,
    pub new_int: u32,
    pub new_float: u32,
    pub new_bool: u32,
    pub new_char: u32,
    pub new_str_copy: u32,
    pub new_str_static: u32,
    pub new_unit: u32,
    pub new_list: u32,
    pub new_tuple: u32,
    pub new_map: u32,
    pub new_set: u32,
    pub new_record: u32,
    pub new_variant: u32,
    pub new_closure: u32,
    pub new_channel: u32,
    pub new_task: u32,
    pub str_from_name: u32,
    pub str_concat: u32,
    pub i64_to_str: u32,
    pub f64_to_str: u32,
    pub val_to_str: u32,
    pub val_eq: u32,
    pub val_cmp: u32,
    pub val_clone: u32,
    pub is_truthy: u32,
    pub yield_val: u32,
    pub binop: u32,
    pub unary: u32,
    pub cast: u32,
    pub get_field: u32,
    pub set_field: u32,
    pub get_index: u32,
    pub set_index: u32,
    pub is_variant: u32,
    pub variant_field: u32,
    pub list_push: u32,
    pub map_insert: u32,
    pub set_insert: u32,
    pub call_closure: u32,
    pub json_stringify: u32,
    pub json_parse: u32,
    pub call_builtin: u32,
    pub call_method: u32,
    /// Index of the first user function in the function index space (i.e. the module's
    /// import count). Table slot `k` maps to function index `user_fn_base + k`.
    pub user_fn_base: u32,
    /// Optional 5th import index for `env.syla_read_line(prompt_ptr, prompt_len, out_ptr, out_cap) -> i32`.
    pub read_line_import: Option<u32>,
    /// Bytes helpers (SYLA-006 binary-data runtime).
    pub new_bytes: u32,
    pub utf8_valid: u32,
    pub bytes_concat: u32,
    /// Dynamic reactive signals & cooperative async helpers.
    pub vec32_push_uniq: u32,
    pub vec32_remove: u32,
    pub q32_push: u32,
    pub q32_pop: u32,
    pub reactive_get: u32,
    pub reactive_invalidate: u32,
    pub waker_wake: u32,
    pub ch_wake_waiters: u32,
    pub tok_is_cancelled: u32,
    pub tok_cancel: u32,
    pub cancel_future: u32,
    pub poll_future: u32,
    pub exec_spawn: u32,
    pub exec_step: u32,
    pub exec_block_on: u32,
}

/// Small helper to assemble a `WasmFunc` body ergonomically.
pub struct FnBuilder {
    pub params: Vec<ValType>,
    pub locals: Vec<ValType>,
    pub body: Vec<WInstr>,
}

impl FnBuilder {
    pub fn new(params: Vec<ValType>) -> Self {
        Self {
            params,
            locals: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn local(&mut self, ty: ValType) -> u32 {
        let idx = (self.params.len() + self.locals.len()) as u32;
        self.locals.push(ty);
        idx
    }

    pub fn emit(&mut self, ins: WInstr) {
        self.body.push(ins);
    }

    pub fn build(self, name: &str, export: Option<&str>, result: Option<ValType>) -> WasmFunc {
        WasmFunc {
            name: name.to_string(),
            export: export.map(|s| s.to_string()),
            params: self.params,
            locals: self.locals,
            result,
            body: self.body,
        }
    }
}

pub fn base_imports() -> Vec<WasmImport> {
    use crate::wasm_asm::FuncSig;
    vec![
        WasmImport {
            module: "env".into(),
            name: "syla_yield_i64".into(),
            sig: FuncSig {
                params: vec![ValType::I64],
                result: None,
            },
        },
        WasmImport {
            module: "env".into(),
            name: "syla_yield_f64".into(),
            sig: FuncSig {
                params: vec![ValType::F64],
                result: None,
            },
        },
        WasmImport {
            module: "env".into(),
            name: "syla_yield_bool".into(),
            sig: FuncSig {
                params: vec![ValType::I32],
                result: None,
            },
        },
        WasmImport {
            module: "env".into(),
            name: "syla_yield_str".into(),
            sig: FuncSig {
                params: vec![ValType::I32, ValType::I32],
                result: None,
            },
        },
    ]
}

pub fn imports_for(with_read_line: bool) -> Vec<WasmImport> {
    use crate::wasm_asm::FuncSig;
    let mut imports = base_imports();
    if with_read_line {
        imports.push(WasmImport {
            module: "env".into(),
            name: "syla_read_line".into(),
            sig: FuncSig {
                params: vec![ValType::I32, ValType::I32, ValType::I32, ValType::I32],
                result: Some(ValType::I32),
            },
        });
    }
    imports
}

/// Appends all runtime helper functions to `module`, returning their resolved indices.
/// Must be called after `pool.finalize()` and after placing IR user functions or computing `tramp_type_idx`.
pub fn emit_runtime_helpers(
    module: &mut WasmModule,
    pool: &NamePool,
    tramp_type_idx: u32,
    record_methods: &[(i32, i32, u32)], // (type_name_id, method_name_id, table_idx)
) -> RtIndices {
    let user_fn_base = module.imports.len() as u32;
    let read_line_import = module
        .imports
        .iter()
        .position(|imp| imp.name == "syla_read_line")
        .map(|i| i as u32);
    let base_fn_idx = (module.imports.len() + module.funcs.len()) as u32;
    let alloc_idx = base_fn_idx;
    let memcpy_idx = base_fn_idx + 1;
    let memeq_idx = base_fn_idx + 2;
    let memcmp_idx = base_fn_idx + 3;
    let new_val_idx = base_fn_idx + 4;
    let new_int_idx = base_fn_idx + 5;
    let new_float_idx = base_fn_idx + 6;
    let new_bool_idx = base_fn_idx + 7;
    let new_char_idx = base_fn_idx + 8;
    let new_str_copy_idx = base_fn_idx + 9;
    let new_str_static_idx = base_fn_idx + 10;
    let new_unit_idx = base_fn_idx + 11;
    let new_list_idx = base_fn_idx + 12;
    let new_tuple_idx = base_fn_idx + 13;
    let new_map_idx = base_fn_idx + 14;
    let new_set_idx = base_fn_idx + 15;
    let new_record_idx = base_fn_idx + 16;
    let new_variant_idx = base_fn_idx + 17;
    let new_closure_idx = base_fn_idx + 18;
    let new_channel_idx = base_fn_idx + 19;
    let new_task_idx = base_fn_idx + 20;
    let str_from_name_idx = base_fn_idx + 21;
    let str_concat_idx = base_fn_idx + 22;
    let i64_to_str_idx = base_fn_idx + 23;
    let f64_to_str_idx = base_fn_idx + 24;
    let val_to_str_idx = base_fn_idx + 25;
    let val_eq_idx = base_fn_idx + 26;
    let val_cmp_idx = base_fn_idx + 27;
    let val_clone_idx = base_fn_idx + 28;
    let is_truthy_idx = base_fn_idx + 29;
    let yield_val_idx = base_fn_idx + 30;
    let binop_idx = base_fn_idx + 31;
    let unary_idx = base_fn_idx + 32;
    let cast_idx = base_fn_idx + 33;
    let get_field_idx = base_fn_idx + 34;
    let set_field_idx = base_fn_idx + 35;
    let get_index_idx = base_fn_idx + 36;
    let set_index_idx = base_fn_idx + 37;
    let is_variant_idx = base_fn_idx + 38;
    let variant_field_idx = base_fn_idx + 39;
    let list_push_idx = base_fn_idx + 40;
    let map_insert_idx = base_fn_idx + 41;
    let set_insert_idx = base_fn_idx + 42;
    let call_closure_idx = base_fn_idx + 43;
    let json_stringify_idx = base_fn_idx + 44;
    let json_parse_idx = base_fn_idx + 45;
    let call_builtin_idx = base_fn_idx + 46;
    let call_method_idx = base_fn_idx + 47;
    let new_bytes_idx = base_fn_idx + 48;
    let utf8_valid_idx = base_fn_idx + 49;
    let bytes_concat_idx = base_fn_idx + 50;
    let vec32_push_uniq_idx = base_fn_idx + 51;
    let vec32_remove_idx = base_fn_idx + 52;
    let q32_push_idx = base_fn_idx + 53;
    let q32_pop_idx = base_fn_idx + 54;
    let reactive_get_idx = base_fn_idx + 55;
    let reactive_invalidate_idx = base_fn_idx + 56;
    let waker_wake_idx = base_fn_idx + 57;
    let ch_wake_waiters_idx = base_fn_idx + 58;
    let tok_is_cancelled_idx = base_fn_idx + 59;
    let tok_cancel_idx = base_fn_idx + 60;
    let cancel_future_idx = base_fn_idx + 61;
    let poll_future_idx = base_fn_idx + 62;
    let exec_spawn_idx = base_fn_idx + 63;
    let exec_step_idx = base_fn_idx + 64;
    let exec_block_on_idx = base_fn_idx + 65;

    let rt = RtIndices {
        alloc: alloc_idx,
        memcpy: memcpy_idx,
        memeq: memeq_idx,
        memcmp_lex: memcmp_idx,
        new_val: new_val_idx,
        new_int: new_int_idx,
        new_float: new_float_idx,
        new_bool: new_bool_idx,
        new_char: new_char_idx,
        new_str_copy: new_str_copy_idx,
        new_str_static: new_str_static_idx,
        new_unit: new_unit_idx,
        new_list: new_list_idx,
        new_tuple: new_tuple_idx,
        new_map: new_map_idx,
        new_set: new_set_idx,
        new_record: new_record_idx,
        new_variant: new_variant_idx,
        new_closure: new_closure_idx,
        new_channel: new_channel_idx,
        new_task: new_task_idx,
        str_from_name: str_from_name_idx,
        str_concat: str_concat_idx,
        i64_to_str: i64_to_str_idx,
        f64_to_str: f64_to_str_idx,
        val_to_str: val_to_str_idx,
        val_eq: val_eq_idx,
        val_cmp: val_cmp_idx,
        val_clone: val_clone_idx,
        is_truthy: is_truthy_idx,
        yield_val: yield_val_idx,
        binop: binop_idx,
        unary: unary_idx,
        cast: cast_idx,
        get_field: get_field_idx,
        set_field: set_field_idx,
        get_index: get_index_idx,
        set_index: set_index_idx,
        is_variant: is_variant_idx,
        variant_field: variant_field_idx,
        list_push: list_push_idx,
        map_insert: map_insert_idx,
        set_insert: set_insert_idx,
        call_closure: call_closure_idx,
        json_stringify: json_stringify_idx,
        json_parse: json_parse_idx,
        call_builtin: call_builtin_idx,
        call_method: call_method_idx,
        new_bytes: new_bytes_idx,
        utf8_valid: utf8_valid_idx,
        bytes_concat: bytes_concat_idx,
        vec32_push_uniq: vec32_push_uniq_idx,
        vec32_remove: vec32_remove_idx,
        q32_push: q32_push_idx,
        q32_pop: q32_pop_idx,
        reactive_get: reactive_get_idx,
        reactive_invalidate: reactive_invalidate_idx,
        waker_wake: waker_wake_idx,
        ch_wake_waiters: ch_wake_waiters_idx,
        tok_is_cancelled: tok_is_cancelled_idx,
        tok_cancel: tok_cancel_idx,
        cancel_future: cancel_future_idx,
        poll_future: poll_future_idx,
        exec_spawn: exec_spawn_idx,
        exec_step: exec_step_idx,
        exec_block_on: exec_block_on_idx,
        user_fn_base,
        read_line_import,
    };

    // Global 0 = $heap_ptr (i32), Global 1 = $reactive_eval_stack (i32), Global 2 = $current_exec (i32)
    module.globals = vec![
        WasmGlobal {
            name: "heap_ptr".into(),
            ty: ValType::I32,
            mutable: true,
            init_i32: (pool.data.len() as i32).max(256),
        },
        WasmGlobal {
            name: "reactive_eval_stack".into(),
            ty: ValType::I32,
            mutable: true,
            init_i32: 0,
        },
        WasmGlobal {
            name: "current_exec".into(),
            ty: ValType::I32,
            mutable: true,
            init_i32: 0,
        },
    ];

    // 0: __rt_alloc(bytes: i32) -> i32
    module.funcs.push(build_alloc());
    // 1: __rt_memcpy(dst: i32, src: i32, len: i32)
    module.funcs.push(build_memcpy());
    // 2: __rt_memeq(p1: i32, l1: i32, p2: i32, l2: i32) -> i32
    module.funcs.push(build_memeq());
    // 3: __rt_memcmp(p1: i32, l1: i32, p2: i32, l2: i32) -> i32
    module.funcs.push(build_memcmp());
    // 4: __rt_new_val(tag: i32, aux: i32, pa: i64, pb: i64) -> i64
    module.funcs.push(build_new_val(&rt));
    // 5..11: scalar/str constructors
    module.funcs.push(build_new_scalar("new_int", TAG_INT, ValType::I64, false, &rt));
    module.funcs.push(build_new_scalar("new_float", TAG_FLOAT, ValType::F64, true, &rt));
    module.funcs.push(build_new_bool(&rt));
    module.funcs.push(build_new_char(&rt));
    module.funcs.push(build_new_str_copy(&rt));
    module.funcs.push(build_new_str_static(&rt));
    module.funcs.push(build_new_unit(&rt));
    // 12..20: composite constructors
    module.funcs.push(build_new_seq("new_list", TAG_LIST, &rt));
    module.funcs.push(build_new_seq("new_tuple", TAG_TUPLE, &rt));
    module.funcs.push(build_new_map(&rt));
    module.funcs.push(build_new_seq("new_set", TAG_SET, &rt));
    module.funcs.push(build_new_record(&rt));
    module.funcs.push(build_new_variant(&rt));
    module.funcs.push(build_new_closure(&rt));
    module.funcs.push(build_new_channel(&rt));
    module.funcs.push(build_new_task(&rt));
    // 21..30: string/display/eq/cmp/clone/truthy/yield
    module.funcs.push(build_str_from_name(pool.table_offset, &rt));
    module.funcs.push(build_str_concat(&rt));
    module.funcs.push(build_i64_to_str(&rt));
    module.funcs.push(build_f64_to_str(&rt));
    module.funcs.push(build_val_to_str(pool.table_offset, &rt));
    module.funcs.push(build_val_eq(&rt));
    module.funcs.push(build_val_cmp(&rt));
    module.funcs.push(build_val_clone(&rt));
    module.funcs.push(build_is_truthy());
    module.funcs.push(build_yield_val(&rt));
    // 31..43: ops, fields, indices, variants, mutators, closures
    module.funcs.push(build_binop(&rt));
    module.funcs.push(build_unary(&rt));
    module.funcs.push(build_cast(&rt));
    module.funcs.push(build_get_field(&rt));
    module.funcs.push(build_set_field(&rt));
    module.funcs.push(build_get_index(&rt));
    module.funcs.push(build_set_index(&rt));
    module.funcs.push(build_is_variant());
    module.funcs.push(build_variant_field(&rt));
    module.funcs.push(build_list_push(&rt));
    module.funcs.push(build_map_insert(&rt));
    module.funcs.push(build_set_insert(&rt));
    module.funcs.push(build_call_closure(tramp_type_idx, &rt));
    // 44..47: json + builtins + methods
    module.funcs.push(build_json_stringify(pool.table_offset, &rt));
    module.funcs.push(build_json_parse(&rt));
    module.funcs.push(build_call_builtin(pool, &rt));
    module.funcs.push(build_call_method(pool, record_methods, &rt));
    // 48..50: binary-data runtime helpers.
    module.funcs.push(build_new_bytes_copy(&rt));
    module.funcs.push(build_utf8_valid());
    module.funcs.push(build_bytes_concat(&rt));
    // 51..65: reactive signal graph + cooperative async executor helpers.
    module.funcs.push(build_vec32_push_uniq(&rt));
    module.funcs.push(build_vec32_remove());
    module.funcs.push(build_q32_push(&rt));
    module.funcs.push(build_q32_pop());
    module.funcs.push(build_reactive_get(&rt));
    module.funcs.push(build_reactive_invalidate(&rt));
    module.funcs.push(build_waker_wake(&rt));
    module.funcs.push(build_ch_wake_waiters(&rt));
    module.funcs.push(build_tok_is_cancelled());
    module.funcs.push(build_tok_cancel(&rt));
    module.funcs.push(build_cancel_future(&rt));
    module.funcs.push(build_poll_future(&rt));
    module.funcs.push(build_exec_spawn(&rt));
    module.funcs.push(build_exec_step(&rt));
    module.funcs.push(build_exec_block_on(&rt));

    rt
}

// Helper emitters for reading/writing the 24-byte Value cell (`ptr = i32.wrap_i64(val)`)
fn load_tag(b: &mut FnBuilder, val: u32) {
    b.emit(WInstr::LocalGet(val));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Load(0));
}

fn load_aux(b: &mut FnBuilder, val: u32) {
    b.emit(WInstr::LocalGet(val));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Load(4));
}

fn load_pa(b: &mut FnBuilder, val: u32) {
    b.emit(WInstr::LocalGet(val));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I64Load(8));
}

fn load_pb(b: &mut FnBuilder, val: u32) {
    b.emit(WInstr::LocalGet(val));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I64Load(16));
}

fn store_aux(b: &mut FnBuilder, val: u32) {
    // expects value i32 already on stack? No, write helper taking value emission or use local
    b.emit(WInstr::LocalGet(val));
    b.emit(WInstr::I32WrapI64);
}

fn emit_name_ptr_len(b: &mut FnBuilder, table_off: u32, name_id_local: u32, out_ptr: u32, out_len: u32) {
    let off = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(name_id_local));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Const(table_off as i32));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(off));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(out_ptr));
    b.emit(WInstr::LocalGet(off));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(out_len));
}

fn build_alloc() -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let aligned = b.local(ValType::I32);
    let ptr = b.local(ValType::I32);
    let new_end = b.local(ValType::I32);
    let cur_bytes = b.local(ValType::I32);
    let needed_pages = b.local(ValType::I32);

    // aligned = (size + 7) & !7; minimum 8
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(7));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Const(-8));
    b.emit(WInstr::I32And);
    b.emit(WInstr::LocalTee(aligned));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::LocalSet(aligned));
    b.emit(WInstr::End);

    b.emit(WInstr::GlobalGet(0));
    b.emit(WInstr::LocalTee(ptr));
    b.emit(WInstr::LocalGet(aligned));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(new_end));

    b.emit(WInstr::MemorySize);
    b.emit(WInstr::I32Const(65536));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::LocalTee(cur_bytes));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(new_end));
    b.emit(WInstr::LocalGet(cur_bytes));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Const(65535));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Const(65536));
    b.emit(WInstr::I32DivU);
    b.emit(WInstr::LocalTee(needed_pages));
    b.emit(WInstr::MemoryGrow);
    b.emit(WInstr::I32Const(-1));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(new_end));
    b.emit(WInstr::GlobalSet(0));
    b.emit(WInstr::LocalGet(ptr));
    b.build("__rt_alloc", None, Some(ValType::I32))
}

fn build_memcpy() -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32, ValType::I32]);
    let i = b.local(ValType::I32);
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.build("__rt_memcpy", None, None)
}

fn build_memeq() -> WasmFunc {
    // (p1, l1, p2, l2) -> i32
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32, ValType::I32, ValType::I32]);
    let i = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(3));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(1));
    b.build("__rt_memeq", None, Some(ValType::I32))
}

fn build_memcmp() -> WasmFunc {
    // (p1, l1, p2, l2) -> i32 (-1, 0, 1)
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32, ValType::I32, ValType::I32]);
    let min_l = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    let c1 = b.local(ValType::I32);
    let c2 = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(3));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(3));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalSet(min_l));

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(min_l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(c1));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(c2));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(c1));
    b.emit(WInstr::LocalGet(c2));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(-1));
    b.emit(WInstr::Return);
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(3));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(-1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(3));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(0));
    b.build("__rt_memcmp", None, Some(ValType::I32))
}

fn build_new_val(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32, ValType::I64, ValType::I64]);
    let ptr = b.local(ValType::I32);
    b.emit(WInstr::I32Const(24));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(ptr));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I64Store(8));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(3));
    b.emit(WInstr::I64Store(16));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::I64ExtendI32U);
    b.build("__rt_new_val", None, Some(ValType::I64))
}

fn build_new_scalar(name: &str, tag: i32, param_ty: ValType, reinterpret: bool, rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![param_ty]);
    b.emit(WInstr::I32Const(tag));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalGet(0));
    if reinterpret {
        b.emit(WInstr::I64ReinterpretF64);
    }
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build(&format!("__rt_{}", name), None, Some(ValType::I64))
}

fn build_new_bool(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I32]);
    b.emit(WInstr::I32Const(TAG_BOOL));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_bool", None, Some(ValType::I64))
}

fn build_new_char(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I32]);
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_char", None, Some(ValType::I64))
}

fn build_new_str_copy(rt: &RtIndices) -> WasmFunc {
    // (src_ptr: i32, len: i32) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let dst = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(dst));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.memcpy));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(dst));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_str_copy", None, Some(ValType::I64))
}

fn build_new_str_static(rt: &RtIndices) -> WasmFunc {
    // (ptr: i32, len: i32) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_str_static", None, Some(ValType::I64))
}

fn build_new_unit(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![]);
    b.emit(WInstr::I32Const(TAG_UNIT));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_unit", None, Some(ValType::I64))
}

fn build_new_seq(name: &str, tag: i32, rt: &RtIndices) -> WasmFunc {
    // (cap_or_len: i32) -> val: i64 (allocates array of max(cap, 4) * 8 bytes, len=0)
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let cap = b.local(ValType::I32);
    let buf = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalTee(cap));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::I32Const(tag));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::Call(rt.new_val));
    b.build(&format!("__rt_{}", name), None, Some(ValType::I64))
}

fn build_new_map(rt: &RtIndices) -> WasmFunc {
    // (cap: i32) -> val: i64 (entries are 16 bytes: key_val i64, val i64)
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let cap = b.local(ValType::I32);
    let buf = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalTee(cap));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::I32Const(TAG_MAP));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_map", None, Some(ValType::I64))
}

fn build_new_record(rt: &RtIndices) -> WasmFunc {
    // (type_name_id: i32, field_count: i32) -> val: i64 (entries: [field_name_id: i64, val: i64])
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let buf = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::I32Const(TAG_RECORD));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_record", None, Some(ValType::I64))
}

fn build_new_variant(rt: &RtIndices) -> WasmFunc {
    // (variant_id: i32, choice_id: i32, payload_len: i32) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32, ValType::I32]);
    let buf = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::I32Const(TAG_VARIANT));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I64ExtendI32U);
    // pack choice_id in upper 32 bits, payload_len in lower 32 bits of payload_b!
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Const(32));
    b.emit(WInstr::I64Shl);
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Or);
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_variant", None, Some(ValType::I64))
}

fn build_new_closure(rt: &RtIndices) -> WasmFunc {
    // (table_idx: i32, cap_count: i32) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let buf = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::I32Const(TAG_CLOSURE));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_closure", None, Some(ValType::I64))
}

fn build_new_channel(rt: &RtIndices) -> WasmFunc {
    // param 0 = bound_cap (i32): 0 = unbounded, >0 = bounded capacity
    // pa = hdr_ptr (32 bytes): [0]=buf_ptr, [4]=buf_cap, [8]=head, [12]=len, [16]=bound_cap, [20]=closed, [24]=recv_waiters_q, [28]=send_waiters_q
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let bcap = b.local(ValType::I32);
    let buf = b.local(ValType::I32);
    let hdr = b.local(ValType::I32);
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::LocalSet(bcap));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtS);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(64));
    b.emit(WInstr::I32LtS);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalSet(bcap));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(bcap));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(buf));

    b.emit(WInstr::I32Const(32));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(hdr));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::LocalGet(bcap));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(12));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Store(16));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(20));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(24));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(28));

    b.emit(WInstr::I32Const(TAG_CHANNEL));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_channel", None, Some(ValType::I64))
}

fn build_new_task(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64]);
    b.emit(WInstr::I32Const(TAG_TASK));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_task", None, Some(ValType::I64))
}

fn build_str_from_name(table_off: u32, rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let p = b.local(ValType::I32);
    let l = b.local(ValType::I32);
    emit_name_ptr_len(&mut b, table_off, 0, p, l);
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::Call(rt.new_str_static));
    b.build("__rt_str_from_name", None, Some(ValType::I64))
}

fn build_str_concat(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I64]);
    let l1 = b.local(ValType::I32);
    let l2 = b.local(ValType::I32);
    let total = b.local(ValType::I32);
    let buf = b.local(ValType::I32);

    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(l1));
    load_aux(&mut b, 1);
    b.emit(WInstr::LocalSet(l2));
    b.emit(WInstr::LocalGet(l1));
    b.emit(WInstr::LocalGet(l2));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(total));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(buf));

    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(l1));
    b.emit(WInstr::Call(rt.memcpy));

    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(l1));
    b.emit(WInstr::I32Add);
    load_pa(&mut b, 1);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(l2));
    b.emit(WInstr::Call(rt.memcpy));

    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::LocalGet(total));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_str_concat", None, Some(ValType::I64))
}

fn build_i64_to_str(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64]);
    let buf = b.local(ValType::I32);
    let pos = b.local(ValType::I32);
    let neg = b.local(ValType::I32);
    let n = b.local(ValType::I64);
    let digit = b.local(ValType::I32);

    b.emit(WInstr::I32Const(32));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::I32Const(32));
    b.emit(WInstr::LocalSet(pos));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64LtS);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(neg));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Sub);
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::End);

    // Handle i64::MIN safely via unsigned remainder/div loop? Actually use simple loop when n > 0
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I64Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(pos));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(pos));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I64Const(10));
    b.emit(WInstr::I64RemS);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(digit));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(pos));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(digit));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I64Const(10));
    b.emit(WInstr::I64DivS);
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(neg));
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pos));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(pos));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(pos));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Const(b'-' as i32));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(pos));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Const(32));
    b.emit(WInstr::LocalGet(pos));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::Call(rt.new_str_static));
    b.build("__rt_i64_to_str", None, Some(ValType::I64))
}

fn build_f64_to_str(rt: &RtIndices) -> WasmFunc {
    // Clean decimal formatter for f64 (handles negative, integer part, up to 8 decimal places trimmed with .0 fallback).
    let mut b = FnBuilder::new(vec![ValType::F64]);
    let f = b.local(ValType::F64);
    let is_neg = b.local(ValType::I32);
    let int_part = b.local(ValType::I64);
    let frac = b.local(ValType::F64);
    let scaled = b.local(ValType::I64);
    let buf = b.local(ValType::I32);
    let len = b.local(ValType::I32);
    let s_int = b.local(ValType::I64);
    let s_dot = b.local(ValType::I64);
    let i = b.local(ValType::I32);
    let d = b.local(ValType::I64);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Lt);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(is_neg));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::F64Neg);
    b.emit(WInstr::LocalSet(f));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalSet(f));
    b.emit(WInstr::End);

    // Round to 8 decimal places: scaled = trunc(f * 100_000_000.0 + 0.5)
    b.emit(WInstr::LocalGet(f));
    b.emit(WInstr::F64Const(100_000_000.0));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::F64Const(0.5));
    b.emit(WInstr::F64Add);
    b.emit(WInstr::I64TruncF64S);
    b.emit(WInstr::LocalTee(scaled));

    b.emit(WInstr::I64Const(100_000_000));
    b.emit(WInstr::I64DivS);
    b.emit(WInstr::LocalSet(int_part));

    b.emit(WInstr::LocalGet(scaled));
    b.emit(WInstr::I64Const(100_000_000));
    b.emit(WInstr::I64RemS);
    b.emit(WInstr::LocalSet(d)); // fractional 8 digits

    b.emit(WInstr::LocalGet(int_part));
    b.emit(WInstr::Call(rt.i64_to_str));
    b.emit(WInstr::LocalSet(s_int));

    let _ = frac;
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I32Const(b'.' as i32));
    b.emit(WInstr::I32Store8(0));

    // Write 8 digits at buf[1..9]
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(d));
    b.emit(WInstr::I64Const(10));
    b.emit(WInstr::I64RemS);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(d));
    b.emit(WInstr::I64Const(10));
    b.emit(WInstr::I64DivS);
    b.emit(WInstr::LocalSet(d));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Trim trailing zeros down to minimum len=2 (`.0`)
    b.emit(WInstr::I32Const(9));
    b.emit(WInstr::LocalSet(len));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32LeS);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(len));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::LocalSet(s_dot));

    b.emit(WInstr::LocalGet(s_int));
    b.emit(WInstr::LocalGet(s_dot));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(s_int));

    b.emit(WInstr::LocalGet(is_neg));
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(i));
    b.emit(WInstr::I32Const(b'-' as i32));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::LocalGet(s_int));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(s_int));
    b.build("__rt_f64_to_str", None, Some(ValType::I64))
}

fn emit_debug_item_str(b: &mut FnBuilder, item: u32, rt: &RtIndices) {
    // Quotes String/Char inside collections, otherwise calls val_to_str
    let t = b.local(ValType::I32);
    let q = b.local(ValType::I32);
    let qs = b.local(ValType::I64);
    load_tag(b, item);
    b.emit(WInstr::LocalTee(t));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Val(ValType::I64)));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(q));
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(b'"' as i32));
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(b'\'' as i32));
    b.emit(WInstr::End);
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::LocalTee(qs));
    b.emit(WInstr::LocalGet(item));
    b.emit(WInstr::Call(rt.val_to_str));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalGet(qs));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(item));
    b.emit(WInstr::Call(rt.val_to_str));
    b.emit(WInstr::End);
}

fn build_val_to_str(table_off: u32, rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64]);
    let tag = b.local(ValType::I32);
    let aux = b.local(ValType::I32);
    let pa = b.local(ValType::I64);
    let pb = b.local(ValType::I64);
    let out = b.local(ValType::I64);
    let i = b.local(ValType::I32);
    let n = b.local(ValType::I32);
    let ptr = b.local(ValType::I32);
    let item = b.local(ValType::I64);
    let comma = b.local(ValType::I64);
    let p_tmp = b.local(ValType::I32);
    let l_tmp = b.local(ValType::I32);
    let nid = b.local(ValType::I32);

    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(tag));
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(aux));
    load_pa(&mut b, 0);
    b.emit(WInstr::LocalSet(pa));
    load_pb(&mut b, 0);
    b.emit(WInstr::LocalSet(pb));

    // String -> return self
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Int
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::Call(rt.i64_to_str));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Float
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::Call(rt.f64_to_str));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Bool
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_BOOL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(NAME_TRUE));
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(NAME_FALSE));
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Char (ASCII/basic UTF-8 byte)
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(ptr));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Unit
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_UNIT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(NAME_NOTHING));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Bytes -> "<Bytes n>" (matches VM/native/C99 display)
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_BYTES));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(NAME_BYTES_PREFIX));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::Call(rt.i64_to_str));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::I32Const(NAME_GT));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::I32Const(NAME_COMMA_SP));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(comma));

    // List / Set / Tuple
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_LIST));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_SET));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_TUPLE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_TUPLE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(NAME_LPAREN));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_SET));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(NAME_LBRACE));
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(NAME_LBRACK));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(out));

    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(comma));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalSet(item));
    b.emit(WInstr::LocalGet(out));
    emit_debug_item_str(&mut b, item, rt);
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_TUPLE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(NAME_RPAREN));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_SET));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(NAME_RBRACE));
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(NAME_RBRACK));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(item));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(item));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Map
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_MAP));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(NAME_LBRACE));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(comma));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(p_tmp));
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalSet(item));
    b.emit(WInstr::LocalGet(out));
    emit_debug_item_str(&mut b, item, rt);
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::I32Const(NAME_COLON_SP));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::LocalSet(item));
    emit_debug_item_str(&mut b, item, rt);
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::I32Const(NAME_RBRACE));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Variant
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_VARIANT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(pb));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalTee(n));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::I32Const(NAME_LPAREN));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(comma));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalSet(item));
    b.emit(WInstr::LocalGet(out));
    emit_debug_item_str(&mut b, item, rt);
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::I32Const(NAME_RPAREN));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Record
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_RECORD));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(p_tmp));
    b.emit(WInstr::I32Const(b' ' as i32));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I32Const(b'{' as i32));
    b.emit(WInstr::I32Store8(1));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I32Const(b' ' as i32));
    b.emit(WInstr::I32Store8(2));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));

    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));
    b.emit(WInstr::LocalGet(pb));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(comma));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(p_tmp));
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(nid));
    let _ = (table_off, l_tmp);
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(nid));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::I32Const(NAME_COLON_SP));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::LocalSet(item));
    emit_debug_item_str(&mut b, item, rt);
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(p_tmp));
    b.emit(WInstr::I32Const(b' ' as i32));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I32Const(b'}' as i32));
    b.emit(WInstr::I32Store8(1));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Signal / Future / FutureExecutor / Waker display strings
    for (t, nid) in [
        (TAG_SIGNAL, NAME_SIG_DISPLAY),
        (TAG_FUTURE, NAME_FUT_DISPLAY),
        (TAG_EXECUTOR, NAME_EXEC_DISPLAY),
        (TAG_WAKER, NAME_WAKER_DISPLAY),
    ] {
        b.emit(WInstr::LocalGet(tag));
        b.emit(WInstr::I32Const(t));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(nid));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // Fallback: "<value>"
    b.emit(WInstr::I32Const(NAME_NOTHING));
    b.emit(WInstr::Call(rt.str_from_name));
    b.build("__rt_val_to_str", None, Some(ValType::I64))
}

fn build_val_eq(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I64]);
    let t1 = b.local(ValType::I32);
    let t2 = b.local(ValType::I32);
    let a1 = b.local(ValType::I32);
    let a2 = b.local(ValType::I32);
    let pa1 = b.local(ValType::I64);
    let pa2 = b.local(ValType::I64);
    let pb1 = b.local(ValType::I64);
    let pb2 = b.local(ValType::I64);
    let i = b.local(ValType::I32);
    let j = b.local(ValType::I32);
    let found = b.local(ValType::I32);
    let p1 = b.local(ValType::I32);
    let p2 = b.local(ValType::I32);

    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(t1));
    load_tag(&mut b, 1);
    b.emit(WInstr::LocalSet(t2));
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::LocalGet(t2));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Same cell optimization applies only to non-Float types (since NaN != NaN)
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64Eq);
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(a1));
    load_aux(&mut b, 1);
    b.emit(WInstr::LocalSet(a2));
    load_pa(&mut b, 0);
    b.emit(WInstr::LocalSet(pa1));
    load_pa(&mut b, 1);
    b.emit(WInstr::LocalSet(pa2));
    load_pb(&mut b, 0);
    b.emit(WInstr::LocalSet(pb1));
    load_pb(&mut b, 1);
    b.emit(WInstr::LocalSet(pb2));

    // Unit
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_UNIT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Int / Bool / Char
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_BOOL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I64Eq);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Float
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::F64Eq);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // String
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(a1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(a2));
    b.emit(WInstr::Call(rt.memeq));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Bytes (byte-exact comparison; length is part of the value)
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_BYTES));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(a1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(a2));
    b.emit(WInstr::Call(rt.memeq));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // List / Tuple (ordered)
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_LIST));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_TUPLE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(a1));
    b.emit(WInstr::LocalGet(a2));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(p1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(p2));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(a1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalGet(p2));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Call(rt.val_eq));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Set (unordered cardinality + membership check)
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_SET));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(a1));
    b.emit(WInstr::LocalGet(a2));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(p1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(p2));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(a1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(found));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(j));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::LocalGet(a2));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalGet(p2));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Call(rt.val_eq));
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(found));
    b.emit(WInstr::Br(2));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(j));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(found));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Variant
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_VARIANT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(a1));
    b.emit(WInstr::LocalGet(a2));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::LocalGet(pb1));
    b.emit(WInstr::LocalGet(pb2));
    b.emit(WInstr::I64Ne);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(p1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(p2));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(pb1));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalGet(p2));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Call(rt.val_eq));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Map / Record (order-independent key lookup)
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_MAP));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_RECORD));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(a1));
    b.emit(WInstr::LocalGet(a2));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    let count_l = b.local(ValType::I32);
    let count_r = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_MAP));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::LocalGet(a1));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(pb1));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalSet(count_l));
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_MAP));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::LocalGet(a2));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(pb2));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalSet(count_r));
    b.emit(WInstr::LocalGet(count_l));
    b.emit(WInstr::LocalGet(count_r));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(p1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(p2));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(count_l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(found));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(j));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::LocalGet(count_r));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalGet(p2));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Call(rt.val_eq));
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(p1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::LocalGet(p2));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::Call(rt.val_eq));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(found));
    b.emit(WInstr::Br(2));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(j));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(found));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::I32Const(0));
    b.build("__rt_val_eq", None, Some(ValType::I32))
}

fn build_val_cmp(rt: &RtIndices) -> WasmFunc {
    // Total ordering returning -1, 0, 1
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I64]);
    let t1 = b.local(ValType::I32);
    let t2 = b.local(ValType::I32);
    let pa1 = b.local(ValType::I64);
    let pa2 = b.local(ValType::I64);
    let f1 = b.local(ValType::F64);
    let f2 = b.local(ValType::F64);

    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(t1));
    load_tag(&mut b, 1);
    b.emit(WInstr::LocalSet(t2));
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::LocalGet(t2));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::LocalGet(t2));
    b.emit(WInstr::I32LtS);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(-1));
    b.emit(WInstr::Return);
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    load_pa(&mut b, 0);
    b.emit(WInstr::LocalSet(pa1));
    load_pa(&mut b, 1);
    b.emit(WInstr::LocalSet(pa2));

    // Int / Char / Bool
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_BOOL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I64LtS);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(-1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I64GtS);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Float
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::LocalTee(f1));
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::LocalTee(f2));
    b.emit(WInstr::F64Lt);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(-1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(f1));
    b.emit(WInstr::LocalGet(f2));
    b.emit(WInstr::F64Gt);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // String
    b.emit(WInstr::LocalGet(t1));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa1));
    b.emit(WInstr::I32WrapI64);
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(pa2));
    b.emit(WInstr::I32WrapI64);
    load_aux(&mut b, 1);
    b.emit(WInstr::Call(rt.memcmp_lex));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Fallback: compare string representations
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.val_to_str));
    let s1 = b.local(ValType::I64);
    let s2 = b.local(ValType::I64);
    b.emit(WInstr::LocalSet(s1));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.val_to_str));
    b.emit(WInstr::LocalSet(s2));
    load_pa(&mut b, s1);
    b.emit(WInstr::I32WrapI64);
    load_aux(&mut b, s1);
    load_pa(&mut b, s2);
    b.emit(WInstr::I32WrapI64);
    load_aux(&mut b, s2);
    b.emit(WInstr::Call(rt.memcmp_lex));
    b.build("__rt_val_cmp", None, Some(ValType::I32))
}

fn build_val_clone(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64]);
    let tag = b.local(ValType::I32);
    let aux = b.local(ValType::I32);
    let pa = b.local(ValType::I64);
    let pb = b.local(ValType::I64);
    let out = b.local(ValType::I64);
    let i = b.local(ValType::I32);
    let src_p = b.local(ValType::I32);
    let dst_p = b.local(ValType::I32);

    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(tag));
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(aux));
    load_pa(&mut b, 0);
    b.emit(WInstr::LocalSet(pa));
    load_pb(&mut b, 0);
    b.emit(WInstr::LocalSet(pb));

    // Bytes: deep copy so an owned clone never aliases the source buffer.
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_BYTES));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::Call(rt.new_bytes));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_LIST));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_SET));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::Call(rt.new_list));
    b.emit(WInstr::LocalTee(out));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(src_p));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(src_p));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Call(rt.val_clone));
    b.emit(WInstr::Call(rt.list_push));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_RECORD));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::LocalGet(pb));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::Call(rt.new_record));
    b.emit(WInstr::LocalSet(out));
    load_pa(&mut b, out);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(dst_p));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(src_p));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(pb));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(dst_p));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(src_p));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(dst_p));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(src_p));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::Call(rt.val_clone));
    b.emit(WInstr::I64Store(8));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.build("__rt_val_clone", None, Some(ValType::I64))
}

fn build_is_truthy() -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64]);
    let tag = b.local(ValType::I32);
    load_tag(&mut b, 0);
    b.emit(WInstr::LocalTee(tag));
    b.emit(WInstr::I32Const(TAG_BOOL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::End);
    b.build("__rt_is_truthy", None, Some(ValType::I32))
}

fn build_yield_val(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64]);
    let t = b.local(ValType::I32);
    let s = b.local(ValType::I64);

    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(t));

    // Int -> call import 0
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    load_pa(&mut b, 0);
    b.emit(WInstr::Call(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Float -> call import 1
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    load_pa(&mut b, 0);
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::Call(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Bool -> call import 2
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_BOOL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::Call(2));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Otherwise format via val_to_str and call import 3 (syla_yield_str)
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.val_to_str));
    b.emit(WInstr::LocalSet(s));
    load_pa(&mut b, s);
    b.emit(WInstr::I32WrapI64);
    load_aux(&mut b, s);
    b.emit(WInstr::Call(3));
    b.build("__rt_yield_val", None, None)
}

fn build_binop(rt: &RtIndices) -> WasmFunc {
    // (op: i32, left: i64, right: i64) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I64, ValType::I64]);
    let lt = b.local(ValType::I32);
    let rt_t = b.local(ValType::I32);
    let a = b.local(ValType::I64);
    let b_v = b.local(ValType::I64);
    let fa = b.local(ValType::F64);
    let fb = b.local(ValType::F64);
    let acc = b.local(ValType::I64);
    let base = b.local(ValType::I64);
    let exp = b.local(ValType::I64);

    // Eq / NotEq work across any value type
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(OP_EQ));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::Call(rt.val_eq));
    b.emit(WInstr::Call(rt.new_bool));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(OP_NE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::Call(rt.val_eq));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::Call(rt.new_bool));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    load_tag(&mut b, 1);
    b.emit(WInstr::LocalSet(lt));
    load_tag(&mut b, 2);
    b.emit(WInstr::LocalSet(rt_t));
    load_pa(&mut b, 1);
    b.emit(WInstr::LocalSet(a));
    load_pa(&mut b, 2);
    b.emit(WInstr::LocalSet(b_v));

    // Int + Int
    b.emit(WInstr::LocalGet(lt));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(rt_t));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    for (op_code, ins) in [
        (OP_ADD, WInstr::I64Add),
        (OP_SUB, WInstr::I64Sub),
        (OP_MUL, WInstr::I64Mul),
    ] {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(op_code));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(a));
        b.emit(WInstr::LocalGet(b_v));
        b.emit(ins);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    // Div / Mod trap on zero cleanly
    for (op_code, ins) in [(OP_DIV, WInstr::I64DivS), (OP_MOD, WInstr::I64RemS)] {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(op_code));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(b_v));
        b.emit(WInstr::I64Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(a));
        b.emit(WInstr::LocalGet(b_v));
        b.emit(ins);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    // Int Pow: trap on negative exponent, O(log b) binary squaring
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(OP_POW));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(b_v));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64LtS);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::I64Const(1));
    b.emit(WInstr::LocalSet(acc));
    b.emit(WInstr::LocalGet(a));
    b.emit(WInstr::LocalSet(base));
    b.emit(WInstr::LocalGet(b_v));
    b.emit(WInstr::LocalSet(exp));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(exp));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64LeS);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(exp));
    b.emit(WInstr::I64Const(1));
    b.emit(WInstr::I64And);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::LocalGet(base));
    b.emit(WInstr::I64Mul);
    b.emit(WInstr::LocalSet(acc));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(exp));
    b.emit(WInstr::I64Const(1));
    b.emit(WInstr::I64ShrU);
    b.emit(WInstr::LocalSet(exp));
    b.emit(WInstr::LocalGet(exp));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64GtS);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(base));
    b.emit(WInstr::LocalGet(base));
    b.emit(WInstr::I64Mul);
    b.emit(WInstr::LocalSet(base));
    b.emit(WInstr::End);
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::Call(rt.new_int));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    for (op_code, ins) in [
        (OP_LT, WInstr::I64LtS),
        (OP_LE, WInstr::I64LeS),
        (OP_GT, WInstr::I64GtS),
        (OP_GE, WInstr::I64GeS),
    ] {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(op_code));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(a));
        b.emit(WInstr::LocalGet(b_v));
        b.emit(ins);
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Float + Float
    b.emit(WInstr::LocalGet(lt));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(rt_t));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(a));
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::LocalSet(fa));
    b.emit(WInstr::LocalGet(b_v));
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::LocalSet(fb));
    for (op_code, ins) in [
        (OP_ADD, WInstr::F64Add),
        (OP_SUB, WInstr::F64Sub),
        (OP_MUL, WInstr::F64Mul),
    ] {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(op_code));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(fa));
        b.emit(WInstr::LocalGet(fb));
        b.emit(ins);
        b.emit(WInstr::Call(rt.new_float));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    // Float Div: trap on 0.0 matching VM/Native/C99
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(OP_DIV));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Div);
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Float Mod: fmod(fa, fb)
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(OP_MOD));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::F64Const(f64::NAN));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::F64Sub);
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::F64Const(f64::NAN));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Sub);
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Div);
    b.emit(WInstr::F64Trunc);
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::F64Sub);
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Float Pow: IEEE double precision pow(fa, fb)
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(OP_POW));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    emit_f64_pow_return(&mut b, fa, fb, rt);
    b.emit(WInstr::End);
    for (op_code, ins) in [
        (OP_LT, WInstr::F64Lt),
        (OP_LE, WInstr::F64Le),
        (OP_GT, WInstr::F64Gt),
        (OP_GE, WInstr::F64Ge),
    ] {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(op_code));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(fa));
        b.emit(WInstr::LocalGet(fb));
        b.emit(ins);
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Char + Char ordering
    b.emit(WInstr::LocalGet(lt));
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(rt_t));
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    for (op_code, ins) in [
        (OP_LT, WInstr::I64LtS),
        (OP_LE, WInstr::I64LeS),
        (OP_GT, WInstr::I64GtS),
        (OP_GE, WInstr::I64GeS),
    ] {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(op_code));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(a));
        b.emit(WInstr::LocalGet(b_v));
        b.emit(ins);
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // String + String or ordering
    b.emit(WInstr::LocalGet(lt));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(rt_t));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(OP_ADD));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    let cmp = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::Call(rt.val_cmp));
    b.emit(WInstr::LocalSet(cmp));
    for (op_code, ins) in [
        (OP_LT, WInstr::I32LtS),
        (OP_LE, WInstr::I32LeS),
        (OP_GT, WInstr::I32GtS),
        (OP_GE, WInstr::I32GeS),
    ] {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(op_code));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cmp));
        b.emit(WInstr::I32Const(0));
        b.emit(ins);
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Bool AND / OR
    b.emit(WInstr::LocalGet(lt));
    b.emit(WInstr::I32Const(TAG_BOOL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(OP_AND));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(a));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(b_v));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32And);
    b.emit(WInstr::Call(rt.new_bool));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(OP_OR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(a));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(b_v));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::Call(rt.new_bool));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::Call(rt.new_unit));
    b.build("__rt_binop", None, Some(ValType::I64))
}

fn emit_f64_pow_return(b: &mut FnBuilder, fa: u32, fb: u32, rt: &RtIndices) {
    let neg_e = b.local(ValType::I32);
    let e_int = b.local(ValType::I64);
    let b_cur = b.local(ValType::F64);
    let prod = b.local(ValType::F64);
    let m = b.local(ValType::F64);
    let k = b.local(ValType::I32);
    let u = b.local(ValType::F64);
    let u2 = b.local(ValType::F64);
    let acc = b.local(ValType::F64);
    let ln_x = b.local(ValType::F64);
    let y = b.local(ValType::F64);
    let kf = b.local(ValType::F64);
    let r = b.local(ValType::F64);

    // b == 0.0 -> 1.0 ; a == 1.0 -> 1.0
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Eq);
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::F64Const(1.0));
    b.emit(WInstr::F64Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::F64Const(1.0));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // NaN propagation
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::F64Ne);
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Ne);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::F64Const(f64::NAN));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Exact finite integer exponent path
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Trunc);
    b.emit(WInstr::F64Eq);
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Abs);
    b.emit(WInstr::F64Const(4503599627370496.0));
    b.emit(WInstr::F64Lt);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Lt);
    b.emit(WInstr::LocalSet(neg_e));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Abs);
    b.emit(WInstr::I64TruncF64S);
    b.emit(WInstr::LocalSet(e_int));
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::LocalSet(b_cur));
    b.emit(WInstr::F64Const(1.0));
    b.emit(WInstr::LocalSet(prod));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(e_int));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64LeS);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(e_int));
    b.emit(WInstr::I64Const(1));
    b.emit(WInstr::I64And);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(prod));
    b.emit(WInstr::LocalGet(b_cur));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(prod));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(e_int));
    b.emit(WInstr::I64Const(1));
    b.emit(WInstr::I64ShrU);
    b.emit(WInstr::LocalSet(e_int));
    b.emit(WInstr::LocalGet(e_int));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64GtS);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(b_cur));
    b.emit(WInstr::LocalGet(b_cur));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(b_cur));
    b.emit(WInstr::End);
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(neg_e));
    b.emit(WInstr::If(BlockType::Val(ValType::F64)));
    b.emit(WInstr::F64Const(1.0));
    b.emit(WInstr::LocalGet(prod));
    b.emit(WInstr::F64Div);
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(prod));
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Non-integer exponent with negative base -> NaN
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Lt);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::F64Const(f64::NAN));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Base == 0.0 -> 0.0 or +Inf
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Gt);
    b.emit(WInstr::If(BlockType::Val(ValType::F64)));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::Else);
    b.emit(WInstr::F64Const(f64::INFINITY));
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Base == +Inf -> +Inf or 0.0
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::F64Const(f64::INFINITY));
    b.emit(WInstr::F64Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::F64Gt);
    b.emit(WInstr::If(BlockType::Val(ValType::F64)));
    b.emit(WInstr::F64Const(f64::INFINITY));
    b.emit(WInstr::Else);
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Range reduce m = fa into [sqrt(0.5), sqrt(2)]
    b.emit(WInstr::LocalGet(fa));
    b.emit(WInstr::LocalSet(m));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(k));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(m));
    b.emit(WInstr::F64Const(std::f64::consts::SQRT_2));
    b.emit(WInstr::F64Lt);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(m));
    b.emit(WInstr::F64Const(0.5));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(m));
    b.emit(WInstr::LocalGet(k));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(k));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(m));
    b.emit(WInstr::F64Const(std::f64::consts::FRAC_1_SQRT_2));
    b.emit(WInstr::F64Ge);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(m));
    b.emit(WInstr::F64Const(2.0));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(m));
    b.emit(WInstr::LocalGet(k));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(k));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // ln(m) = 2 * u * (1 + u^2/3 + u^4/5 + ... + u^14/15)
    b.emit(WInstr::LocalGet(m));
    b.emit(WInstr::F64Const(1.0));
    b.emit(WInstr::F64Sub);
    b.emit(WInstr::LocalGet(m));
    b.emit(WInstr::F64Const(1.0));
    b.emit(WInstr::F64Add);
    b.emit(WInstr::F64Div);
    b.emit(WInstr::LocalTee(u));
    b.emit(WInstr::LocalGet(u));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(u2));
    b.emit(WInstr::F64Const(1.0 / 15.0));
    b.emit(WInstr::LocalSet(acc));
    for denom in [13.0_f64, 11.0, 9.0, 7.0, 5.0, 3.0, 1.0] {
        b.emit(WInstr::LocalGet(acc));
        b.emit(WInstr::LocalGet(u2));
        b.emit(WInstr::F64Mul);
        b.emit(WInstr::F64Const(1.0 / denom));
        b.emit(WInstr::F64Add);
        b.emit(WInstr::LocalSet(acc));
    }
    b.emit(WInstr::LocalGet(k));
    b.emit(WInstr::F64ConvertI32S);
    b.emit(WInstr::F64Const(0.6931471803691238));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::F64Const(2.0));
    b.emit(WInstr::LocalGet(u));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::F64Add);
    b.emit(WInstr::LocalGet(k));
    b.emit(WInstr::F64ConvertI32S);
    b.emit(WInstr::F64Const(1.9082149292705877e-10));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::F64Add);
    b.emit(WInstr::LocalSet(ln_x));

    b.emit(WInstr::LocalGet(fb));
    b.emit(WInstr::LocalGet(ln_x));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(y));

    b.emit(WInstr::LocalGet(y));
    b.emit(WInstr::LocalGet(y));
    b.emit(WInstr::F64Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::F64Const(f64::NAN));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(y));
    b.emit(WInstr::F64Const(709.782712893384));
    b.emit(WInstr::F64Ge);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::F64Const(f64::INFINITY));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(y));
    b.emit(WInstr::F64Const(-745.1332191019412));
    b.emit(WInstr::F64Le);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(y));
    b.emit(WInstr::F64Const(std::f64::consts::LN_2));
    b.emit(WInstr::F64Div);
    b.emit(WInstr::F64Nearest);
    b.emit(WInstr::LocalSet(kf));

    b.emit(WInstr::LocalGet(y));
    b.emit(WInstr::LocalGet(kf));
    b.emit(WInstr::F64Const(0.6931471803691238));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::F64Sub);
    b.emit(WInstr::LocalGet(kf));
    b.emit(WInstr::F64Const(1.9082149292705877e-10));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::F64Sub);
    b.emit(WInstr::LocalSet(r));

    b.emit(WInstr::F64Const(1.0));
    b.emit(WInstr::LocalSet(acc));
    for denom in (1..=14).rev() {
        b.emit(WInstr::F64Const(1.0));
        b.emit(WInstr::LocalGet(r));
        b.emit(WInstr::LocalGet(acc));
        b.emit(WInstr::F64Mul);
        b.emit(WInstr::F64Const(denom as f64));
        b.emit(WInstr::F64Div);
        b.emit(WInstr::F64Add);
        b.emit(WInstr::LocalSet(acc));
    }

    b.emit(WInstr::LocalGet(kf));
    b.emit(WInstr::I32TruncF64S);
    b.emit(WInstr::LocalSet(k));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(k));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32LeS);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::F64Const(2.0));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(acc));
    b.emit(WInstr::LocalGet(k));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(k));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(k));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GeS);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::F64Const(0.5));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(acc));
    b.emit(WInstr::LocalGet(k));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(k));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
}

fn build_unary(rt: &RtIndices) -> WasmFunc {
    // (op: i32 [0=Neg, 1=Not], val: i64) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I64]);
    let t = b.local(ValType::I32);
    let pa = b.local(ValType::I64);
    load_tag(&mut b, 1);
    b.emit(WInstr::LocalSet(t));
    load_pa(&mut b, 1);
    b.emit(WInstr::LocalSet(pa));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Eqz); // Neg
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I64Sub);
    b.emit(WInstr::Call(rt.new_int));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::F64Neg);
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::Else); // Not
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::Call(rt.new_bool));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::Call(rt.new_unit));
    b.build("__rt_unary", None, Some(ValType::I64))
}

#[allow(clippy::too_many_arguments)]
fn emit_parse_i64_str(
    b: &mut FnBuilder,
    p: u32,
    l: u32,
    idx: u32,
    acc: u32,
    neg: u32,
    ok: u32,
    ch: u32,
) {
    let emit_is_ws = |b: &mut FnBuilder, ch_local: u32| {
        b.emit(WInstr::LocalGet(ch_local));
        b.emit(WInstr::I32Const(32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(ch_local));
        b.emit(WInstr::I32Const(9));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(ch_local));
        b.emit(WInstr::I32Const(10));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(ch_local));
        b.emit(WInstr::I32Const(13));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
    };

    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::LocalSet(acc));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(neg));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(ok));

    // Skip leading ASCII whitespace
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalSet(ch));
    emit_is_ws(b, ch);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Skip trailing ASCII whitespace
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32LeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalSet(ch));
    emit_is_ws(b, ch);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(l));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(ok));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'-' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(neg));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'+' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(ok));
    b.emit(WInstr::Else);
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'9' as i32));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(ok));
    b.emit(WInstr::Br(2));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::I64Const(10));
    b.emit(WInstr::I64Mul);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Add);
    b.emit(WInstr::LocalSet(acc));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
}

fn build_cast(rt: &RtIndices) -> WasmFunc {
    // (val: i64, target: i32) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I32]);
    let t = b.local(ValType::I32);
    let pa = b.local(ValType::I64);
    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(t));
    load_pa(&mut b, 0);
    b.emit(WInstr::LocalSet(pa));

    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(CAST_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.val_to_str));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(CAST_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::F64ConvertI64S);
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let fp = b.local(ValType::I32);
    let fl = b.local(ValType::I32);
    let fidx = b.local(ValType::I32);
    let fch = b.local(ValType::I32);
    let fneg = b.local(ValType::I32);
    let fman = b.local(ValType::F64);
    let fscale = b.local(ValType::F64);
    let fsaw = b.local(ValType::I32);
    let fe_neg = b.local(ValType::I32);
    let fe_val = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(fp));
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(fl));
    emit_parse_f64_str(
        &mut b, fp, fl, fidx, fch, fneg, fman, fscale, fsaw, fe_neg, fe_val,
    );
    b.emit(WInstr::LocalGet(fsaw));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(fman));
    b.emit(WInstr::Call(rt.new_float));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(CAST_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::F64ReinterpretI64);
    b.emit(WInstr::I64TruncF64S);
    b.emit(WInstr::Call(rt.new_int));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_BOOL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::Call(rt.new_int));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let sp = b.local(ValType::I32);
    let sl = b.local(ValType::I32);
    let sidx = b.local(ValType::I32);
    let sacc = b.local(ValType::I64);
    let sneg = b.local(ValType::I32);
    let sok = b.local(ValType::I32);
    let sch = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(sp));
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(sl));
    emit_parse_i64_str(&mut b, sp, sl, sidx, sacc, sneg, sok, sch);
    b.emit(WInstr::LocalGet(sok));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(sneg));
    b.emit(WInstr::If(BlockType::Val(ValType::I64)));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::LocalGet(sacc));
    b.emit(WInstr::I64Sub);
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(sacc));
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.new_int));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(CAST_BOOL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64Ne);
    b.emit(WInstr::Call(rt.new_bool));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(CAST_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::I64LtS);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I64Const(0x10FFFF));
    b.emit(WInstr::I64GtS);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I64Const(0xD800));
    b.emit(WInstr::I64GeS);
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I64Const(0xDFFF));
    b.emit(WInstr::I64LeS);
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::Call(rt.new_char));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.build("__rt_cast", None, Some(ValType::I64))
}

#[allow(clippy::too_many_arguments)]
fn emit_parse_f64_str(
    b: &mut FnBuilder,
    p: u32,
    l: u32,
    idx: u32,
    ch: u32,
    neg: u32,
    man: u32,
    scale: u32,
    ok: u32,
    e_neg: u32,
    e_val: u32,
) {
    let emit_is_ws = |b: &mut FnBuilder, ch_local: u32| {
        b.emit(WInstr::LocalGet(ch_local));
        b.emit(WInstr::I32Const(32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(ch_local));
        b.emit(WInstr::I32Const(9));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(ch_local));
        b.emit(WInstr::I32Const(10));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(ch_local));
        b.emit(WInstr::I32Const(13));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
    };

    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(neg));
    b.emit(WInstr::F64Const(0.0));
    b.emit(WInstr::LocalSet(man));
    b.emit(WInstr::F64Const(0.1));
    b.emit(WInstr::LocalSet(scale));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(ok));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(e_neg));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(e_val));

    // Skip leading whitespace
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalSet(ch));
    emit_is_ws(b, ch);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Optional sign
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'-' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(neg));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'+' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Integer digits
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'9' as i32));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(ok));
    b.emit(WInstr::LocalGet(man));
    b.emit(WInstr::F64Const(10.0));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::F64ConvertI32S);
    b.emit(WInstr::F64Add);
    b.emit(WInstr::LocalSet(man));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Optional fractional part
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::I32Const(b'.' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'9' as i32));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(ok));
    b.emit(WInstr::LocalGet(man));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::F64ConvertI32S);
    b.emit(WInstr::LocalGet(scale));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::F64Add);
    b.emit(WInstr::LocalSet(man));
    b.emit(WInstr::LocalGet(scale));
    b.emit(WInstr::F64Const(0.1));
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(scale));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Optional exponent e/E
    b.emit(WInstr::LocalGet(ok));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'e' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'E' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'-' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(e_neg));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'+' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    let e_digits = e_neg; // wait: reuse `ok` cleanly by setting `ok = 0` until digit seen!
    let _ = e_digits;
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(ok));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'9' as i32));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(ok));
    b.emit(WInstr::LocalGet(e_val));
    b.emit(WInstr::I32Const(10));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(e_val));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(e_val));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32LeS);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(man));
    b.emit(WInstr::LocalGet(e_neg));
    b.emit(WInstr::If(BlockType::Val(ValType::F64)));
    b.emit(WInstr::F64Const(0.1));
    b.emit(WInstr::Else);
    b.emit(WInstr::F64Const(10.0));
    b.emit(WInstr::End);
    b.emit(WInstr::F64Mul);
    b.emit(WInstr::LocalSet(man));
    b.emit(WInstr::LocalGet(e_val));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(e_val));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Trailing whitespace only
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalSet(ch));
    emit_is_ws(b, ch);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(ok));
    b.emit(WInstr::Br(2));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(neg));
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(man));
    b.emit(WInstr::F64Neg);
    b.emit(WInstr::LocalSet(man));
    b.emit(WInstr::End);
}

fn build_get_field(rt: &RtIndices) -> WasmFunc {
    // (obj: i64, field_id: i32, tuple_idx: i32) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I32, ValType::I32]);
    let tag = b.local(ValType::I32);
    let ptr = b.local(ValType::I32);
    let n = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(tag));
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_TUPLE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));
    load_pb(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.new_unit));
    b.build("__rt_get_field", None, Some(ValType::I64))
}

fn build_set_field(_rt: &RtIndices) -> WasmFunc {
    // (obj: i64, field_id: i32, new_val: i64)
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I32, ValType::I64]);
    let ptr = b.local(ValType::I32);
    let n = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));
    load_pb(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I64Store(8));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.build("__rt_set_field", None, None)
}

fn build_get_index(rt: &RtIndices) -> WasmFunc {
    // (obj: i64, idx_val: i64) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I64]);
    let t = b.local(ValType::I32);
    let len = b.local(ValType::I32);
    let idx = b.local(ValType::I32);
    let ptr = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    let key = b.local(ValType::I64);

    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(t));
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(len));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));

    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_LIST));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_SET));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_TUPLE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    load_pa(&mut b, 1);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalTee(idx));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // String indexing -> Char
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    load_pa(&mut b, 1);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalTee(idx));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::Call(rt.new_char));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Map indexing
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.val_to_str));
    b.emit(WInstr::LocalSet(key));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalGet(key));
    b.emit(WInstr::Call(rt.val_eq));
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::Unreachable);
    b.build("__rt_get_index", None, Some(ValType::I64))
}

fn build_set_index(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I64, ValType::I64]);
    let t = b.local(ValType::I32);
    let len = b.local(ValType::I32);
    let idx = b.local(ValType::I32);
    let ptr = b.local(ValType::I32);
    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(t));
    b.emit(WInstr::LocalGet(t));
    b.emit(WInstr::I32Const(TAG_LIST));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(len));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));
    load_pa(&mut b, 1);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalTee(idx));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(idx));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::Call(rt.map_insert));
    b.build("__rt_set_index", None, None)
}

fn build_is_variant() -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I32]);
    load_tag(&mut b, 0);
    b.emit(WInstr::I32Const(TAG_VARIANT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::End);
    b.build("__rt_is_variant", None, Some(ValType::I32))
}

fn build_variant_field(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I32]);
    let len = b.local(ValType::I32);
    load_pb(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(len));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Call(rt.new_unit));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.build("__rt_variant_field", None, Some(ValType::I64))
}

fn build_list_push(rt: &RtIndices) -> WasmFunc {
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I64]);
    let len = b.local(ValType::I32);
    let cap = b.local(ValType::I32);
    let ptr = b.local(ValType::I32);
    let new_cap = b.local(ValType::I32);
    let new_ptr = b.local(ValType::I32);

    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(len));
    load_pb(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(cap));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));

    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::LocalTee(new_cap));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(new_ptr));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.memcpy));
    b.emit(WInstr::LocalGet(new_ptr));
    b.emit(WInstr::LocalSet(ptr));
    store_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Store(8));
    store_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(new_cap));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Store(16));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64Store(0));

    store_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(4));
    b.build("__rt_list_push", None, None)
}

fn build_map_insert(rt: &RtIndices) -> WasmFunc {
    // Inserts/updates (map, key, val) keeping keys sorted by val_cmp
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I64, ValType::I64]);
    let key = b.local(ValType::I64);
    let len = b.local(ValType::I32);
    let cap = b.local(ValType::I32);
    let ptr = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    let j = b.local(ValType::I32);
    let c = b.local(ValType::I32);
    let new_cap = b.local(ValType::I32);
    let new_ptr = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.val_to_str));
    b.emit(WInstr::LocalSet(key));

    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(len));
    load_pb(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(cap));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalGet(key));
    b.emit(WInstr::Call(rt.val_cmp));
    b.emit(WInstr::LocalTee(c));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I64Store(8));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtS);
    b.emit(WInstr::BrIf(1)); // insertion point is i!
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Ensure capacity
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::LocalTee(new_cap));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(new_ptr));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.memcpy));
    b.emit(WInstr::LocalGet(new_ptr));
    b.emit(WInstr::LocalSet(ptr));
    store_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Store(8));
    store_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(new_cap));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Store(16));
    b.emit(WInstr::End);

    // Shift elements i..len right by 1
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::LocalSet(j));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32LeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::I64Store(0));

    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::I64Store(8));

    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(j));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Store at i
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(key));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I64Store(8));

    store_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(4));
    b.build("__rt_map_insert", None, None)
}

fn build_set_insert(rt: &RtIndices) -> WasmFunc {
    // (set: i64, val: i64) -> inserted: i32 (1 if new, 0 if present)
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I64]);
    let len = b.local(ValType::I32);
    let cap = b.local(ValType::I32);
    let ptr = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    let j = b.local(ValType::I32);
    let c = b.local(ValType::I32);
    let new_cap = b.local(ValType::I32);
    let new_ptr = b.local(ValType::I32);

    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(len));
    load_pb(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(cap));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.val_cmp));
    b.emit(WInstr::LocalTee(c));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtS);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::LocalTee(new_cap));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(new_ptr));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.memcpy));
    b.emit(WInstr::LocalGet(new_ptr));
    b.emit(WInstr::LocalSet(ptr));
    store_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Store(8));
    store_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(new_cap));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Store(16));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::LocalSet(j));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32LeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(j));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(j));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64Store(0));

    store_aux(&mut b, 0);
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::I32Const(1));
    b.build("__rt_set_insert", None, Some(ValType::I32))
}

fn build_call_closure(tramp_type_idx: u32, rt: &RtIndices) -> WasmFunc {
    // (closure: i64, args_ptr: i32, argc: i32) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I32, ValType::I32]);
    let table_idx = b.local(ValType::I32);
    let caps_ptr = b.local(ValType::I32);
    let cap_n = b.local(ValType::I32);
    let total = b.local(ValType::I32);
    let buf = b.local(ValType::I32);

    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(table_idx));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(caps_ptr));
    load_pb(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalTee(cap_n));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::LocalGet(table_idx));
    b.emit(WInstr::CallIndirect(tramp_type_idx));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(cap_n));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(total));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(buf));
    b.emit(WInstr::LocalGet(caps_ptr));
    b.emit(WInstr::LocalGet(cap_n));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.memcpy));

    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(cap_n));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.memcpy));

    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(total));
    b.emit(WInstr::LocalGet(table_idx));
    b.emit(WInstr::CallIndirect(tramp_type_idx));
    b.build("__rt_call_closure", None, Some(ValType::I64))
}

fn build_json_stringify(_table_off: u32, rt: &RtIndices) -> WasmFunc {
    // Emits compact JSON matching `syla_stdlib::to_json`
    let mut b = FnBuilder::new(vec![ValType::I64]);
    let tag = b.local(ValType::I32);
    let aux = b.local(ValType::I32);
    let pa = b.local(ValType::I64);
    let pb = b.local(ValType::I64);
    let out = b.local(ValType::I64);
    let i = b.local(ValType::I32);
    let n = b.local(ValType::I32);
    let ptr = b.local(ValType::I32);
    let p_tmp = b.local(ValType::I32);
    let q = b.local(ValType::I64);
    let comma = b.local(ValType::I64);
    let colon = b.local(ValType::I64);

    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(tag));
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(aux));
    load_pa(&mut b, 0);
    b.emit(WInstr::LocalSet(pa));
    load_pb(&mut b, 0);
    b.emit(WInstr::LocalSet(pb));

    // Int / Float / Bool
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_INT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_FLOAT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_BOOL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.val_to_str));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Unit -> "null"
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_UNIT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(NAME_NULL));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Quote char (`"`)
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(p_tmp));
    b.emit(WInstr::I32Const(b'"' as i32));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::LocalSet(q));

    // String / Char
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_CHAR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.val_to_str));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Comma "," and colon ":"
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(p_tmp));
    b.emit(WInstr::I32Const(b',' as i32));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::LocalSet(comma));

    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(p_tmp));
    b.emit(WInstr::I32Const(b':' as i32));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_str_static));
    b.emit(WInstr::LocalSet(colon));

    // List / Set / Tuple -> [...]
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_LIST));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_SET));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_TUPLE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(NAME_LBRACK));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(comma));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Call(rt.json_stringify));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::I32Const(NAME_RBRACK));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Map -> {...}
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_MAP));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(NAME_LBRACE));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ptr));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::LocalSet(n));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(n));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(comma));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ptr));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(p_tmp));
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalGet(colon));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalGet(p_tmp));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::Call(rt.json_stringify));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(out));
    b.emit(WInstr::I32Const(NAME_RBRACE));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Call(rt.str_concat));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Variant -> Ok(v)/Some(v) unwrap, None -> null
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_VARIANT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(aux));
    b.emit(WInstr::I32Const(NAME_NONE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(NAME_NULL));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(pb));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pa));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Call(rt.json_stringify));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::I32Const(NAME_NULL));
    b.emit(WInstr::Call(rt.str_from_name));
    b.build("__rt_json_stringify", None, Some(ValType::I64))
}

fn build_json_parse(rt: &RtIndices) -> WasmFunc {
    // Recursive-descent JSON parser taking (ptr: i32, len: i32, pos_ptr: i32) -> Result<val, err> OR raw val!
    // Wait: let's parse internal value from `(ptr: i32, len: i32, pos_ptr: i32) -> val: i64` (returns 0 on error!).
    // Wait: if `pos_ptr == 0`, parse top-level and wrap in Ok/Err!
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32, ValType::I32]);
    let pos_p = b.local(ValType::I32);
    let p = b.local(ValType::I32);
    let ch = b.local(ValType::I32);
    let res = b.local(ValType::I64);
    let top = b.local(ValType::I32);
    let v = b.local(ValType::I64);
    let err_v = b.local(ValType::I64);

    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(top));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(pos_p));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::LocalSet(pos_p));
    b.emit(WInstr::End);

    // Skip whitespace
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(p));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b' ' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'\n' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'\r' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'\t' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // EOF check
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(p));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(top));
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(NAME_ERR));
    b.emit(WInstr::I32Const(NAME_RESULT));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_variant));
    b.emit(WInstr::LocalTee(err_v));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Const(NAME_EMPTY));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(err_v));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalSet(ch));

    // String "..."
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'"' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let start_s = b.local(ValType::I32);
    let q = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(q));
    b.emit(WInstr::LocalSet(start_s));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::I32Const(b'\\' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(q));
    b.emit(WInstr::Br(1));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::I32Const(b'"' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(q));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(start_s));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::LocalGet(start_s));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::Call(rt.new_str_copy));
    b.emit(WInstr::LocalSet(res));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Else);

    // true / false / null
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b't' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_bool));
    b.emit(WInstr::LocalSet(res));
    b.emit(WInstr::Else);

    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'f' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(5));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.new_bool));
    b.emit(WInstr::LocalSet(res));
    b.emit(WInstr::Else);

    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'n' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Call(rt.new_unit));
    b.emit(WInstr::LocalSet(res));
    b.emit(WInstr::Else);

    // Array `[...]`
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'[' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let arr = b.local(ValType::I64);
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::Call(rt.new_list));
    b.emit(WInstr::LocalSet(arr));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    // skip ws
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(p));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b' ' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b',' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::I32Const(b']' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Br(2));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::Call(rt.json_parse));
    b.emit(WInstr::LocalTee(v));
    b.emit(WInstr::I64Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(arr));
    b.emit(WInstr::LocalGet(v));
    b.emit(WInstr::Call(rt.list_push));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(arr));
    b.emit(WInstr::LocalSet(res));
    b.emit(WInstr::Else);

    // Object `{...}`
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'{' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let obj = b.local(ValType::I64);
    let k = b.local(ValType::I64);
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::Call(rt.new_map));
    b.emit(WInstr::LocalSet(obj));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    // skip ws / , / :
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(p));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b' ' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b',' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b':' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::I32Const(b'}' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Br(2));
    b.emit(WInstr::End);

    // key
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::Call(rt.json_parse));
    b.emit(WInstr::LocalTee(k));
    b.emit(WInstr::I64Eqz);
    b.emit(WInstr::BrIf(1));

    // skip ws and ':'
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(p));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b' ' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b':' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // val
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::Call(rt.json_parse));
    b.emit(WInstr::LocalTee(v));
    b.emit(WInstr::I64Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(obj));
    b.emit(WInstr::LocalGet(k));
    b.emit(WInstr::LocalGet(v));
    b.emit(WInstr::Call(rt.map_insert));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(obj));
    b.emit(WInstr::LocalSet(res));
    b.emit(WInstr::Else);

    // Integer / negative number
    let acc = b.local(ValType::I64);
    let is_neg = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'-' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(is_neg));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(p));
    b.emit(WInstr::End);

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'9' as i32));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::I64Const(10));
    b.emit(WInstr::I64Mul);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Add);
    b.emit(WInstr::LocalSet(acc));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(p));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(pos_p));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(is_neg));
    b.emit(WInstr::If(BlockType::Val(ValType::I64)));
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::I64Sub);
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(acc));
    b.emit(WInstr::End);
    b.emit(WInstr::Call(rt.new_int));
    b.emit(WInstr::LocalSet(res));

    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(top));
    b.emit(WInstr::If(BlockType::Void));
    let ok_v = b.local(ValType::I64);
    b.emit(WInstr::I32Const(NAME_OK));
    b.emit(WInstr::I32Const(NAME_RESULT));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_variant));
    b.emit(WInstr::LocalTee(ok_v));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(ok_v));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(res));
    b.build("__rt_json_parse", None, Some(ValType::I64))
}

fn build_new_bytes_copy(rt: &RtIndices) -> WasmFunc {
    // (src_ptr: i32, len: i32) -> Bytes value
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let dst = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(dst));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.memcpy));
    b.emit(WInstr::I32Const(TAG_BYTES));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::LocalGet(dst));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_new_bytes", None, Some(ValType::I64))
}

fn build_bytes_concat(rt: &RtIndices) -> WasmFunc {
    // (a: Bytes, b: Bytes) -> Bytes
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I64]);
    let la = b.local(ValType::I32);
    let lb = b.local(ValType::I32);
    let total = b.local(ValType::I32);
    let dst = b.local(ValType::I32);
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(la));
    load_aux(&mut b, 1);
    b.emit(WInstr::LocalSet(lb));
    b.emit(WInstr::LocalGet(la));
    b.emit(WInstr::LocalGet(lb));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(total));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(dst));
    b.emit(WInstr::LocalGet(dst));
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(la));
    b.emit(WInstr::Call(rt.memcpy));
    b.emit(WInstr::LocalGet(dst));
    b.emit(WInstr::LocalGet(la));
    b.emit(WInstr::I32Add);
    load_pa(&mut b, 1);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(lb));
    b.emit(WInstr::Call(rt.memcpy));
    b.emit(WInstr::I32Const(TAG_BYTES));
    b.emit(WInstr::LocalGet(total));
    b.emit(WInstr::LocalGet(dst));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::LocalGet(total));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_bytes_concat", None, Some(ValType::I64))
}

fn build_utf8_valid() -> WasmFunc {
    // (ptr: i32, len: i32) -> i32 (1 = well-formed UTF-8, RFC 3629)
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let i = b.local(ValType::I32);
    let c = b.local(ValType::I32);
    let need = b.local(ValType::I32);
    let lo = b.local(ValType::I32);
    let hi = b.local(ValType::I32);
    let cc = b.local(ValType::I32);

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    // End of input: well-formed so far.
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalSet(c));
    // ASCII fast path.
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0x80));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(1));
    b.emit(WInstr::End);
    // 0x80..0xC1: bare continuation byte or overlong lead.
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0xC2));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(0x80));
    b.emit(WInstr::LocalSet(lo));
    b.emit(WInstr::I32Const(0xBF));
    b.emit(WInstr::LocalSet(hi));

    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0xE0));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(need));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0xF0));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::LocalSet(need));
    // E0 A0..BF (reject overlong), ED 80..9F (reject surrogates).
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0xE0));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0xA0));
    b.emit(WInstr::LocalSet(lo));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0xED));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0x9F));
    b.emit(WInstr::LocalSet(hi));
    b.emit(WInstr::End);
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0xF5));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::LocalSet(need));
    // F0 90..BF (reject overlong), F4 80..8F (keep <= U+10FFFF).
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0xF0));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0x90));
    b.emit(WInstr::LocalSet(lo));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(c));
    b.emit(WInstr::I32Const(0xF4));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0x8F));
    b.emit(WInstr::LocalSet(hi));
    b.emit(WInstr::End);
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Truncated sequence.
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(need));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // First continuation byte must respect the lead-specific range.
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(1));
    b.emit(WInstr::LocalSet(cc));
    b.emit(WInstr::LocalGet(cc));
    b.emit(WInstr::LocalGet(lo));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::LocalGet(cc));
    b.emit(WInstr::LocalGet(hi));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Remaining continuation bytes are plain 0x80..0xBF.
    b.emit(WInstr::LocalGet(need));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(2));
    b.emit(WInstr::LocalSet(cc));
    b.emit(WInstr::LocalGet(cc));
    b.emit(WInstr::I32Const(0x80));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::LocalGet(cc));
    b.emit(WInstr::I32Const(0xBF));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(need));
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(3));
    b.emit(WInstr::LocalSet(cc));
    b.emit(WInstr::LocalGet(cc));
    b.emit(WInstr::I32Const(0x80));
    b.emit(WInstr::I32LtU);
    b.emit(WInstr::LocalGet(cc));
    b.emit(WInstr::I32Const(0xBF));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(need));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(0));
    b.build("__rt_utf8_valid", None, Some(ValType::I32))
}

/// Pushes 1 when `ch` is an ASCII whitespace byte, else 0.
fn emit_is_space_test(b: &mut FnBuilder, ch: u32) {
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b' ' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'\t' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'\n' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'\r' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
}

/// Stores the hexadecimal value of `ch` in `out`, or -1 when `ch` is not a hex digit.
fn emit_hex_char_value(b: &mut FnBuilder, ch: u32, out: u32) {
    b.emit(WInstr::I32Const(-1));
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'9' as i32));
    b.emit(WInstr::I32LeU);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'0' as i32));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'a' as i32));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'f' as i32));
    b.emit(WInstr::I32LeU);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'a' as i32 - 10));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'A' as i32));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'F' as i32));
    b.emit(WInstr::I32LeU);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'A' as i32 - 10));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(out));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
}

fn build_call_builtin(pool: &NamePool, rt: &RtIndices) -> WasmFunc {
    // (builtin_name_id: i32, args_ptr: i32, argc: i32) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32, ValType::I32]);
    let arg0 = b.local(ValType::I64);
    let arg1 = b.local(ValType::I64);
    let arg2 = b.local(ValType::I64);
    let tmp_i = b.local(ValType::I32);
    let tmp_v = b.local(ValType::I64);

    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalSet(arg0));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::LocalSet(arg1));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64Load(16));
    b.emit(WInstr::LocalSet(arg2));
    b.emit(WInstr::End);

    let id_of = |name: &str| pool.ids.get(name).copied().unwrap_or(-1);

    // len / text::len
    for n in ["len", "text::len"] {
        let id = id_of(n);
        if id >= 0 {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            load_tag(&mut b, arg0);
            b.emit(WInstr::I32Const(TAG_CHANNEL));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            load_pa(&mut b, arg0);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::I32Load(12));
            b.emit(WInstr::I64ExtendI32U);
            b.emit(WInstr::Call(rt.new_int));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
            load_aux(&mut b, arg0);
            b.emit(WInstr::I64ExtendI32U);
            b.emit(WInstr::Call(rt.new_int));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // str / to_string
    for n in ["str", "to_string"] {
        let id = id_of(n);
        if id >= 0 {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(arg0));
            b.emit(WInstr::Call(rt.val_to_str));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // to_int / to_float
    if let Some(&id) = pool.ids.get("to_int") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I32Const(CAST_INT));
        b.emit(WInstr::Call(rt.cast));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("to_float") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I32Const(CAST_FLOAT));
        b.emit(WInstr::Call(rt.cast));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // parse_int | text::parse_int
    let parse_int_ids: Vec<i32> = ["parse_int", "text::parse_int"]
        .iter()
        .filter_map(|k| pool.ids.get(*k).copied())
        .collect();
    if !parse_int_ids.is_empty() {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(parse_int_ids[0]));
        b.emit(WInstr::I32Eq);
        for &pid in &parse_int_ids[1..] {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(pid));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::I32Or);
        }
        b.emit(WInstr::If(BlockType::Void));
        let p = b.local(ValType::I32);
        let l = b.local(ValType::I32);
        let acc = b.local(ValType::I64);
        let neg = b.local(ValType::I32);
        let ch = b.local(ValType::I32);
        let ok = b.local(ValType::I32);
        let res = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(l));
        emit_parse_i64_str(&mut b, p, l, tmp_i, acc, neg, ok, ch);

        b.emit(WInstr::LocalGet(ok));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(NAME_OK));
        b.emit(WInstr::I32Const(NAME_RESULT));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::LocalTee(res));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(neg));
        b.emit(WInstr::If(BlockType::Val(ValType::I64)));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::LocalGet(acc));
        b.emit(WInstr::I64Sub);
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(acc));
        b.emit(WInstr::End);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(res));
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        b.emit(WInstr::I32Const(NAME_ERR));
        b.emit(WInstr::I32Const(NAME_RESULT));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::LocalTee(res));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(res));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }

    // range(start, end)
    if let Some(&id) = pool.ids.get("range") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let cur = b.local(ValType::I64);
        let end_v = b.local(ValType::I64);
        let list = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::LocalSet(cur));
        load_pa(&mut b, arg1);
        b.emit(WInstr::LocalSet(end_v));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(list));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(cur));
        b.emit(WInstr::LocalGet(end_v));
        b.emit(WInstr::I64GeS);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(list));
        b.emit(WInstr::LocalGet(cur));
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(cur));
        b.emit(WInstr::I64Const(1));
        b.emit(WInstr::I64Add);
        b.emit(WInstr::LocalSet(cur));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(list));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // channel / Channel::new
    for n in ["channel", "Channel::new"] {
        if let Some(&id) = pool.ids.get(n) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::Call(rt.new_channel));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }
    if let Some(&id) = pool.ids.get("Channel::bounded") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_pa(&mut b, arg0);
        b.emit(WInstr::LocalTee(tmp_v));
        b.emit(WInstr::I64Const(1));
        b.emit(WInstr::I64LtS);
        b.emit(WInstr::LocalGet(tmp_v));
        b.emit(WInstr::I64Const(1_000_000));
        b.emit(WInstr::I64GtS);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_v));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::Call(rt.new_channel));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // CancellationToken::new (16 bytes: [0]=cancelled, [4]=parent, [8]=waiters_vec, [12]=children_vec)
    if let Some(&id) = pool.ids.get("CancellationToken::new") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let thdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(thdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(8));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(12));
        b.emit(WInstr::I32Const(TAG_CANCEL_TOKEN));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // Concurrency introspection & cancellation checks
    if let Some(&id) = pool.ids.get("Concurrency::active_tasks") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("Concurrency::max_tasks") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I64Const(1024));
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("Concurrency::max_channel_capacity") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I64Const(1_000_000));
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    for cname in ["Concurrency::is_cancelled", "Concurrency::check_cancelled"] {
        if let Some(&id) = pool.ids.get(cname) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let cur = b.local(ValType::I32);
            let is_c = b.local(ValType::I32);
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::LocalSet(is_c));
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::I32Load(0));
            b.emit(WInstr::LocalSet(cur));
            b.emit(WInstr::Block(BlockType::Void));
            b.emit(WInstr::Loop(BlockType::Void));
            b.emit(WInstr::LocalGet(cur));
            b.emit(WInstr::I32Eqz);
            b.emit(WInstr::BrIf(1));
            b.emit(WInstr::LocalGet(cur));
            b.emit(WInstr::I32Load(0));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32Ne);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::LocalSet(is_c));
            b.emit(WInstr::Br(2));
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(cur));
            b.emit(WInstr::I32Load(4));
            b.emit(WInstr::LocalSet(cur));
            b.emit(WInstr::Br(0));
            b.emit(WInstr::End);
            b.emit(WInstr::End);
            if cname == "Concurrency::is_cancelled" {
                b.emit(WInstr::LocalGet(is_c));
                b.emit(WInstr::Call(rt.new_bool));
                b.emit(WInstr::Return);
            } else {
                b.emit(WInstr::LocalGet(is_c));
                b.emit(WInstr::If(BlockType::Void));
                b.emit(WInstr::I32Const(NAME_CANCELLED));
                b.emit(WInstr::Call(rt.str_from_name));
                b.emit(WInstr::LocalSet(tmp_v));
                emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, tmp_v);
                b.emit(WInstr::Return);
                b.emit(WInstr::End);
                b.emit(WInstr::Call(rt.new_unit));
                b.emit(WInstr::LocalSet(tmp_v));
                emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, tmp_v);
                b.emit(WInstr::Return);
            }
            b.emit(WInstr::End);
        }
    }

    // TaskScope::run / TaskScope::run_limited
    for sname in ["TaskScope::run", "TaskScope::run_limited"] {
        if let Some(&id) = pool.ids.get(sname) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let lim = b.local(ValType::I32);
            let clos = b.local(ValType::I64);
            let prev_tok = b.local(ValType::I32);
            let thdr = b.local(ValType::I32);
            let shdr = b.local(ValType::I32);
            let s_val = b.local(ValType::I64);
            let cbuf = b.local(ValType::I32);
            let r_val = b.local(ValType::I64);
            if sname == "TaskScope::run_limited" {
                load_pa(&mut b, arg0);
                b.emit(WInstr::LocalTee(tmp_v));
                b.emit(WInstr::I64Const(1));
                b.emit(WInstr::I64LtS);
                b.emit(WInstr::LocalGet(tmp_v));
                b.emit(WInstr::I64Const(1024));
                b.emit(WInstr::I64GtS);
                b.emit(WInstr::I32Or);
                b.emit(WInstr::If(BlockType::Void));
                b.emit(WInstr::Unreachable);
                b.emit(WInstr::End);
                b.emit(WInstr::LocalGet(tmp_v));
                b.emit(WInstr::I32WrapI64);
                b.emit(WInstr::LocalSet(lim));
                b.emit(WInstr::LocalGet(arg1));
                b.emit(WInstr::LocalSet(clos));
            } else {
                b.emit(WInstr::I32Const(0));
                b.emit(WInstr::LocalSet(lim));
                b.emit(WInstr::LocalGet(arg0));
                b.emit(WInstr::LocalSet(clos));
            }
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::I32Load(0));
            b.emit(WInstr::LocalSet(prev_tok));
            b.emit(WInstr::I32Const(16));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalTee(thdr));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32Store(0));
            b.emit(WInstr::LocalGet(thdr));
            b.emit(WInstr::LocalGet(prev_tok));
            b.emit(WInstr::I32Store(4));
            b.emit(WInstr::LocalGet(thdr));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32Store(8));
            b.emit(WInstr::LocalGet(thdr));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32Store(12));
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::LocalGet(thdr));
            b.emit(WInstr::I32Store(0));

            b.emit(WInstr::I32Const(16));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalTee(shdr));
            b.emit(WInstr::LocalGet(thdr));
            b.emit(WInstr::I32Store(0));
            b.emit(WInstr::LocalGet(shdr));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::I32Store(4));
            b.emit(WInstr::LocalGet(shdr));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32Store(8));
            b.emit(WInstr::LocalGet(shdr));
            b.emit(WInstr::LocalGet(lim));
            b.emit(WInstr::I32Store(12));

            b.emit(WInstr::I32Const(TAG_TASK_SCOPE));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::LocalGet(shdr));
            b.emit(WInstr::I64ExtendI32U);
            b.emit(WInstr::I64Const(0));
            b.emit(WInstr::Call(rt.new_val));
            b.emit(WInstr::LocalSet(s_val));

            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalTee(cbuf));
            b.emit(WInstr::LocalGet(s_val));
            b.emit(WInstr::I64Store(0));
            b.emit(WInstr::LocalGet(clos));
            b.emit(WInstr::LocalGet(cbuf));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::Call(rt.call_closure));
            b.emit(WInstr::LocalSet(r_val));

            b.emit(WInstr::LocalGet(shdr));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32Store(4));
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::LocalGet(prev_tok));
            b.emit(WInstr::I32Store(0));

            emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, r_val);
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // join(task)
    if let Some(&id) = pool.ids.get("join") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_pa(&mut b, arg0);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // Set::new / collections::set_new
    for n in ["Set::new", "collections::set_new"] {
        if let Some(&id) = pool.ids.get(n) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::I32Const(4));
            b.emit(WInstr::Call(rt.new_set));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // Map::new / collections::map_new
    for n in ["Map::new", "collections::map_new"] {
        if let Some(&id) = pool.ids.get(n) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::Call(rt.new_map));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // collections::union / intersection
    if let Some(&id) = pool.ids.get("collections::union") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let out_s = b.local(ValType::I64);
        let ptr = b.local(ValType::I32);
        let n = b.local(ValType::I32);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.new_set));
        b.emit(WInstr::LocalSet(out_s));
        for set_arg in [arg0, arg1] {
            load_aux(&mut b, set_arg);
            b.emit(WInstr::LocalSet(n));
            load_pa(&mut b, set_arg);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(ptr));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Block(BlockType::Void));
            b.emit(WInstr::Loop(BlockType::Void));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::LocalGet(n));
            b.emit(WInstr::I32GeU);
            b.emit(WInstr::BrIf(1));
            b.emit(WInstr::LocalGet(out_s));
            b.emit(WInstr::LocalGet(ptr));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::I32Mul);
            b.emit(WInstr::I32Add);
            b.emit(WInstr::I64Load(0));
            b.emit(WInstr::Call(rt.set_insert));
            b.emit(WInstr::Drop);
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Br(0));
            b.emit(WInstr::End);
            b.emit(WInstr::End);
        }
        b.emit(WInstr::LocalGet(out_s));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    if let Some(&id) = pool.ids.get("collections::intersection") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let out_s = b.local(ValType::I64);
        let p1 = b.local(ValType::I32);
        let n1 = b.local(ValType::I32);
        let p2 = b.local(ValType::I32);
        let n2 = b.local(ValType::I32);
        let j = b.local(ValType::I32);
        let item = b.local(ValType::I64);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.new_set));
        b.emit(WInstr::LocalSet(out_s));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(n1));
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p1));
        load_aux(&mut b, arg1);
        b.emit(WInstr::LocalSet(n2));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p2));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(n1));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(p1));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(item));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(j));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::LocalGet(n2));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(p2));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalGet(item));
        b.emit(WInstr::Call(rt.val_eq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(out_s));
        b.emit(WInstr::LocalGet(item));
        b.emit(WInstr::Call(rt.set_insert));
        b.emit(WInstr::Drop);
        b.emit(WInstr::Br(2));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(j));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_s));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // collections::sum
    if let Some(&id) = pool.ids.get("collections::sum") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let n = b.local(ValType::I32);
        let acc = b.local(ValType::I64);
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(n));
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::LocalSet(acc));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::LocalGet(acc));
        b.emit(WInstr::I64Add);
        b.emit(WInstr::LocalSet(acc));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(acc));
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // math::sqrt, math::abs, math::floor, math::ceil, math::round, math::abs_int, math::min, math::max
    for (name, ins) in [
        ("math::sqrt", WInstr::F64Sqrt),
        ("math::abs", WInstr::F64Abs),
        ("math::floor", WInstr::F64Floor),
        ("math::ceil", WInstr::F64Ceil),
        ("math::round", WInstr::F64Nearest),
    ] {
        if let Some(&id) = pool.ids.get(name) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            load_pa(&mut b, arg0);
            b.emit(WInstr::F64ReinterpretI64);
            b.emit(ins);
            b.emit(WInstr::Call(rt.new_float));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    if let Some(&id) = pool.ids.get("math::abs_int") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_pa(&mut b, arg0);
        b.emit(WInstr::LocalTee(tmp_v));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64LtS);
        b.emit(WInstr::If(BlockType::Val(ValType::I64)));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::LocalGet(tmp_v));
        b.emit(WInstr::I64Sub);
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(tmp_v));
        b.emit(WInstr::End);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    if let Some(&id) = pool.ids.get("math::pow") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(OP_POW));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::LocalGet(arg1));
        b.emit(WInstr::Call(rt.binop));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    for (name, is_min) in [("math::min", true), ("math::max", false)] {
        if let Some(&id) = pool.ids.get(name) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let va = b.local(ValType::I64);
            let vb = b.local(ValType::I64);
            load_pa(&mut b, arg0);
            b.emit(WInstr::LocalSet(va));
            load_pa(&mut b, arg1);
            b.emit(WInstr::LocalSet(vb));
            b.emit(WInstr::LocalGet(va));
            b.emit(WInstr::LocalGet(vb));
            b.emit(if is_min { WInstr::I64LtS } else { WInstr::I64GtS });
            b.emit(WInstr::If(BlockType::Val(ValType::I64)));
            b.emit(WInstr::LocalGet(va));
            b.emit(WInstr::Else);
            b.emit(WInstr::LocalGet(vb));
            b.emit(WInstr::End);
            b.emit(WInstr::Call(rt.new_int));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // text::split(s, sep)
    if let Some(&id) = pool.ids.get("text::split") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let p = b.local(ValType::I32);
        let l = b.local(ValType::I32);
        let sp = b.local(ValType::I32);
        let sl = b.local(ValType::I32);
        let start = b.local(ValType::I32);
        let list = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(l));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(sp));
        load_aux(&mut b, arg1);
        b.emit(WInstr::LocalSet(sl));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(list));
        // Empty separator: Rust `str::split("")` yields the leading empty piece,
        // each Unicode scalar value, then the trailing empty piece. Without this
        // branch the loop below never matches and the whole string is returned as
        // a single piece, which is a silent divergence from the other backends.
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        let adv = b.local(ValType::I32);
        b.emit(WInstr::LocalGet(list));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::LocalSet(adv));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        // Stop when the next byte is not a continuation byte (`0b10xxxxxx`).
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(adv));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(adv));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::I32Const(0xC0));
        b.emit(WInstr::I32And);
        b.emit(WInstr::I32Const(0x80));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(adv));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(adv));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(list));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(adv));
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(adv));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(list));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(list));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(start));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::Call(rt.memeq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(list));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalTee(start));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(2));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(list));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(list));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // text::join(list, sep)
    if let Some(&id) = pool.ids.get("text::join") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let out = b.local(ValType::I64);
        let ptr = b.local(ValType::I32);
        let n = b.local(ValType::I32);
        b.emit(WInstr::I32Const(NAME_EMPTY));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::LocalSet(out));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(n));
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::LocalGet(arg1));
        b.emit(WInstr::Call(rt.str_concat));
        b.emit(WInstr::LocalSet(out));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::Call(rt.val_to_str));
        b.emit(WInstr::Call(rt.str_concat));
        b.emit(WInstr::LocalSet(out));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // text::upper / text::lower / text::trim / text::repeat / text::contains / text::index_of
    for (name, is_upper) in [("text::upper", true), ("text::lower", false)] {
        if let Some(&id) = pool.ids.get(name) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let p = b.local(ValType::I32);
            let l = b.local(ValType::I32);
            let dst = b.local(ValType::I32);
            let ch = b.local(ValType::I32);
            load_pa(&mut b, arg0);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(p));
            load_aux(&mut b, arg0);
            b.emit(WInstr::LocalTee(l));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalSet(dst));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Block(BlockType::Void));
            b.emit(WInstr::Loop(BlockType::Void));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::LocalGet(l));
            b.emit(WInstr::I32GeU);
            b.emit(WInstr::BrIf(1));
            b.emit(WInstr::LocalGet(p));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::I32Load8U(0));
            b.emit(WInstr::LocalTee(ch));
            if is_upper {
                b.emit(WInstr::I32Const(b'a' as i32));
                b.emit(WInstr::I32GeU);
                b.emit(WInstr::LocalGet(ch));
                b.emit(WInstr::I32Const(b'z' as i32));
                b.emit(WInstr::I32LeU);
                b.emit(WInstr::I32And);
                b.emit(WInstr::If(BlockType::Void));
                b.emit(WInstr::LocalGet(ch));
                b.emit(WInstr::I32Const(32));
                b.emit(WInstr::I32Sub);
                b.emit(WInstr::LocalSet(ch));
                b.emit(WInstr::End);
            } else {
                b.emit(WInstr::I32Const(b'A' as i32));
                b.emit(WInstr::I32GeU);
                b.emit(WInstr::LocalGet(ch));
                b.emit(WInstr::I32Const(b'Z' as i32));
                b.emit(WInstr::I32LeU);
                b.emit(WInstr::I32And);
                b.emit(WInstr::If(BlockType::Void));
                b.emit(WInstr::LocalGet(ch));
                b.emit(WInstr::I32Const(32));
                b.emit(WInstr::I32Add);
                b.emit(WInstr::LocalSet(ch));
                b.emit(WInstr::End);
            }
            b.emit(WInstr::LocalGet(dst));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalGet(ch));
            b.emit(WInstr::I32Store8(0));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Br(0));
            b.emit(WInstr::End);
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(dst));
            b.emit(WInstr::LocalGet(l));
            b.emit(WInstr::Call(rt.new_str_static));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    if let Some(&id) = pool.ids.get("text::repeat") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let cnt = b.local(ValType::I32);
        let out = b.local(ValType::I64);
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(cnt));
        b.emit(WInstr::I32Const(NAME_EMPTY));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::LocalSet(out));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(cnt));
        b.emit(WInstr::I32GeS);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.str_concat));
        b.emit(WInstr::LocalSet(out));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    if let Some(&id) = pool.ids.get("text::contains") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let p = b.local(ValType::I32);
        let l = b.local(ValType::I32);
        let sp = b.local(ValType::I32);
        let sl = b.local(ValType::I32);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(l));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(sp));
        load_aux(&mut b, arg1);
        b.emit(WInstr::LocalSet(sl));
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::Call(rt.memeq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    if let Some(&id) = pool.ids.get("text::index_of") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let p = b.local(ValType::I32);
        let l = b.local(ValType::I32);
        let sp = b.local(ValType::I32);
        let sl = b.local(ValType::I32);
        let some_v = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(l));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(sp));
        load_aux(&mut b, arg1);
        b.emit(WInstr::LocalSet(sl));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(sl));
        b.emit(WInstr::Call(rt.memeq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Const(NAME_OPTION));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::LocalTee(some_v));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(some_v));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(NAME_NONE));
        b.emit(WInstr::I32Const(NAME_OPTION));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // text::trim
    if let Some(&id) = pool.ids.get("text::trim") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let sp = b.local(ValType::I32);
        let slen = b.local(ValType::I32);
        let lo = b.local(ValType::I32);
        let hi = b.local(ValType::I32);
        let ch = b.local(ValType::I32);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(sp));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalTee(slen));
        b.emit(WInstr::LocalSet(hi));
        // advance lo while whitespace (' ', '\t', '\n', '\r')
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::LocalGet(hi));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalTee(ch));
        b.emit(WInstr::I32Const(b' ' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\t' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\n' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\r' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(lo));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        // shrink hi while whitespace
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(hi));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32LeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(hi));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalTee(ch));
        b.emit(WInstr::I32Const(b' ' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\t' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\n' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\r' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(hi));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalSet(hi));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(hi));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalSet(slen));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // text::upper / text::lower (ASCII)
    for (name, is_upper) in [("text::upper", true), ("text::lower", false)] {
        if let Some(&id) = pool.ids.get(name) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let sp = b.local(ValType::I32);
            let slen = b.local(ValType::I32);
            let out_p = b.local(ValType::I32);
            let ch = b.local(ValType::I32);
            load_pa(&mut b, arg0);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(sp));
            load_aux(&mut b, arg0);
            b.emit(WInstr::LocalTee(slen));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalSet(out_p));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Block(BlockType::Void));
            b.emit(WInstr::Loop(BlockType::Void));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::LocalGet(slen));
            b.emit(WInstr::I32GeU);
            b.emit(WInstr::BrIf(1));
            b.emit(WInstr::LocalGet(sp));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::I32Load8U(0));
            b.emit(WInstr::LocalTee(ch));
            let (lo_c, hi_c, delta) = if is_upper { (b'a' as i32, b'z' as i32, -32) } else { (b'A' as i32, b'Z' as i32, 32) };
            b.emit(WInstr::I32Const(lo_c));
            b.emit(WInstr::I32GeU);
            b.emit(WInstr::LocalGet(ch));
            b.emit(WInstr::I32Const(hi_c));
            b.emit(WInstr::I32LeU);
            b.emit(WInstr::I32And);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(ch));
            b.emit(WInstr::I32Const(delta));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalSet(ch));
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(out_p));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalGet(ch));
            b.emit(WInstr::I32Store8(0));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Br(0));
            b.emit(WInstr::End);
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(out_p));
            b.emit(WInstr::LocalGet(slen));
            b.emit(WInstr::Call(rt.new_str_static));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // text::starts_with / text::ends_with
    for (name, is_start) in [("text::starts_with", true), ("text::ends_with", false)] {
        if let Some(&id) = pool.ids.get(name) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let sp = b.local(ValType::I32);
            let slen = b.local(ValType::I32);
            let pp = b.local(ValType::I32);
            let plen = b.local(ValType::I32);
            load_pa(&mut b, arg0);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(sp));
            load_aux(&mut b, arg0);
            b.emit(WInstr::LocalSet(slen));
            load_pa(&mut b, arg1);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(pp));
            load_aux(&mut b, arg1);
            b.emit(WInstr::LocalSet(plen));
            b.emit(WInstr::LocalGet(slen));
            b.emit(WInstr::LocalGet(plen));
            b.emit(WInstr::I32LtU);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::Call(rt.new_bool));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(sp));
            if !is_start {
                b.emit(WInstr::LocalGet(slen));
                b.emit(WInstr::LocalGet(plen));
                b.emit(WInstr::I32Sub);
                b.emit(WInstr::I32Add);
            }
            b.emit(WInstr::LocalGet(plen));
            b.emit(WInstr::LocalGet(pp));
            b.emit(WInstr::LocalGet(plen));
            b.emit(WInstr::Call(rt.memeq));
            b.emit(WInstr::Call(rt.new_bool));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // text::pad_left / text::pad_right
    for (name, pad_left) in [("text::pad_left", true), ("text::pad_right", false)] {
        if let Some(&id) = pool.ids.get(name) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let sp = b.local(ValType::I32);
            let slen = b.local(ValType::I32);
            let width = b.local(ValType::I32);
            let pp = b.local(ValType::I32);
            let plen = b.local(ValType::I32);
            let diff = b.local(ValType::I32);
            let out_p = b.local(ValType::I32);
            let wv = b.local(ValType::I64);
            load_pa(&mut b, arg0);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(sp));
            load_aux(&mut b, arg0);
            b.emit(WInstr::LocalSet(slen));
            load_pa(&mut b, arg1);
            b.emit(WInstr::LocalTee(wv));
            b.emit(WInstr::I64Const(0));
            b.emit(WInstr::I64LeS);
            b.emit(WInstr::If(BlockType::Val(ValType::I32)));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::Else);
            b.emit(WInstr::LocalGet(wv));
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::End);
            b.emit(WInstr::LocalSet(width));
            load_pa(&mut b, arg2);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(pp));
            load_aux(&mut b, arg2);
            b.emit(WInstr::LocalSet(plen));
            b.emit(WInstr::LocalGet(slen));
            b.emit(WInstr::LocalGet(width));
            b.emit(WInstr::I32GeU);
            b.emit(WInstr::LocalGet(plen));
            b.emit(WInstr::I32Eqz);
            b.emit(WInstr::I32Or);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(arg0));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(width));
            b.emit(WInstr::LocalGet(slen));
            b.emit(WInstr::I32Sub);
            b.emit(WInstr::LocalSet(diff));
            b.emit(WInstr::LocalGet(width));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalSet(out_p));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Block(BlockType::Void));
            b.emit(WInstr::Loop(BlockType::Void));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::LocalGet(diff));
            b.emit(WInstr::I32GeU);
            b.emit(WInstr::BrIf(1));
            b.emit(WInstr::LocalGet(out_p));
            b.emit(WInstr::LocalGet(tmp_i));
            if !pad_left {
                b.emit(WInstr::LocalGet(slen));
                b.emit(WInstr::I32Add);
            }
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalGet(pp));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::LocalGet(plen));
            b.emit(WInstr::I32RemU);
            b.emit(WInstr::I32Add);
            b.emit(WInstr::I32Load8U(0));
            b.emit(WInstr::I32Store8(0));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Br(0));
            b.emit(WInstr::End);
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(out_p));
            if pad_left {
                b.emit(WInstr::LocalGet(diff));
                b.emit(WInstr::I32Add);
            }
            b.emit(WInstr::LocalGet(sp));
            b.emit(WInstr::LocalGet(slen));
            b.emit(WInstr::Call(rt.memcpy));
            b.emit(WInstr::LocalGet(out_p));
            b.emit(WInstr::LocalGet(width));
            b.emit(WInstr::Call(rt.new_str_static));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // text::lines(s)
    if let Some(&id) = pool.ids.get("text::lines") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let sp = b.local(ValType::I32);
        let slen = b.local(ValType::I32);
        let out_l = b.local(ValType::I64);
        let start = b.local(ValType::I32);
        let end_i = b.local(ValType::I32);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(sp));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(slen));
        b.emit(WInstr::I32Const(4));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(start));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::I32Const(b'\n' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalSet(end_i));
        b.emit(WInstr::LocalGet(end_i));
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(end_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::I32Const(b'\r' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(end_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalSet(end_i));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(end_i));
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(start));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::I32LtU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::LocalGet(start));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // collections::reverse(list)
    if let Some(&id) = pool.ids.get("collections::reverse") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let n = b.local(ValType::I32);
        let out_l = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalTee(n));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // collections::sort(list)
    if let Some(&id) = pool.ids.get("collections::sort") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let op = b.local(ValType::I32);
        let n = b.local(ValType::I32);
        let i = b.local(ValType::I32);
        let j = b.local(ValType::I32);
        let key_v = b.local(ValType::I64);
        let out_l = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalTee(n));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        load_pa(&mut b, out_l);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(op));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::LocalSet(i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(op));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(key_v));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::LocalSet(j));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(op));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalTee(tmp_v));
        b.emit(WInstr::LocalGet(key_v));
        b.emit(WInstr::Call(rt.val_cmp));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32LeS);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(op));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(tmp_v));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalSet(j));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(op));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(key_v));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // json::stringify & json::parse
    if let Some(&id) = pool.ids.get("json::stringify") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.json_stringify));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("json::parse") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        load_aux(&mut b, arg0);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.json_parse));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // sys::platform
    if let Some(&id) = pool.ids.get("sys::platform") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(NAME_WASM32));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // sys::read_line / sys::read_line_opt (conditional 5th import
    // `env.syla_read_line(prompt_ptr, prompt_len, out_ptr, out_cap) -> i32`).
    // The import returns the number of bytes written, or a negative value at EOF.
    for (name, opt) in [("sys::read_line", false), ("sys::read_line_opt", true)] {
        if let (Some(&id), Some(imp_idx)) = (pool.ids.get(name), rt.read_line_import) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            emit_read_line_body(&mut b, rt, imp_idx, arg0, opt);
            b.emit(WInstr::End);
        }
    }

    // text::split_once(s, sep)
    if let Some(&id) = pool.ids.get("text::split_once") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let sp = b.local(ValType::I32);
        let slen = b.local(ValType::I32);
        let sepp = b.local(ValType::I32);
        let seplen = b.local(ValType::I32);
        let lim = b.local(ValType::I32);
        let lval = b.local(ValType::I64);
        let rval = b.local(ValType::I64);
        let tup = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(sp));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(slen));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(sepp));
        load_aux(&mut b, arg1);
        b.emit(WInstr::LocalSet(seplen));
        b.emit(WInstr::LocalGet(seplen));
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::I32LeU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::LocalGet(seplen));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(lim));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(lim));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(seplen));
        b.emit(WInstr::LocalGet(sepp));
        b.emit(WInstr::LocalGet(seplen));
        b.emit(WInstr::Call(rt.memeq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::LocalSet(lval));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(seplen));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalGet(seplen));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::LocalSet(rval));
        emit_make_pair_tuple(&mut b, rt, lval, rval);
        b.emit(WInstr::LocalSet(tup));
        emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, tup);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        emit_make_none(&mut b, rt);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // path::join(base, part)
    if let Some(&id) = pool.ids.get("path::join") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let bp = b.local(ValType::I32);
        let blen = b.local(ValType::I32);
        let pp = b.local(ValType::I32);
        let plen = b.local(ValType::I32);
        let outp = b.local(ValType::I32);
        let ch = b.local(ValType::I32);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(bp));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(blen));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(pp));
        load_aux(&mut b, arg1);
        b.emit(WInstr::LocalSet(plen));

        // Normalize backslash to slash when returning `arg0` (`plen == 0`) or `arg1` (empty base or abs `part`)
        b.emit(WInstr::LocalGet(plen));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        emit_copy_norm_path_str(&mut b, rt, bp, blen);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);

        // part starts with '/', '\', or drive letter `X:`
        let use_part = b.local(ValType::I32);
        b.emit(WInstr::LocalGet(blen));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::LocalSet(use_part));
        b.emit(WInstr::LocalGet(pp));
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalTee(ch));
        b.emit(WInstr::I32Const(b'/' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\\' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(use_part));
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalSet(use_part));
        b.emit(WInstr::LocalGet(plen));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(pp));
        b.emit(WInstr::I32Load8U(1));
        b.emit(WInstr::I32Const(b':' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(use_part));
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalSet(use_part));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(use_part));
        b.emit(WInstr::If(BlockType::Void));
        emit_copy_norm_path_str(&mut b, rt, pp, plen);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);

        emit_trim_trailing_slashes(&mut b, bp, blen);
        b.emit(WInstr::LocalGet(blen));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(plen));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(outp));
        emit_write_norm_bytes(&mut b, bp, blen, outp, tmp_i, ch);
        b.emit(WInstr::LocalGet(outp));
        b.emit(WInstr::LocalGet(blen));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Const(b'/' as i32));
        b.emit(WInstr::I32Store8(0));
        // write `part` at outp + blen + 1
        let dst2 = b.local(ValType::I32);
        b.emit(WInstr::LocalGet(outp));
        b.emit(WInstr::LocalGet(blen));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(dst2));
        emit_write_norm_bytes(&mut b, pp, plen, dst2, tmp_i, ch);
        b.emit(WInstr::LocalGet(outp));
        b.emit(WInstr::LocalGet(blen));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(plen));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::Call(rt.new_str_static));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // path::basename / path::dirname / path::extension
    for pkind in ["path::basename", "path::dirname", "path::extension"] {
        if let Some(&id) = pool.ids.get(pkind) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let sp = b.local(ValType::I32);
            let orig_len = b.local(ValType::I32);
            let tlen = b.local(ValType::I32);
            let slash = b.local(ValType::I32);
            load_pa(&mut b, arg0);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(sp));
            load_aux(&mut b, arg0);
            b.emit(WInstr::LocalTee(orig_len));
            b.emit(WInstr::LocalSet(tlen));
            emit_trim_trailing_slashes(&mut b, sp, tlen);
            emit_find_last_slash(&mut b, sp, tlen, slash, tmp_i);
            if pkind == "path::dirname" {
                b.emit(WInstr::LocalGet(tlen));
                b.emit(WInstr::I32Eqz);
                b.emit(WInstr::If(BlockType::Void));
                b.emit(WInstr::LocalGet(orig_len));
                b.emit(WInstr::I32Const(0));
                b.emit(WInstr::I32GtU);
                b.emit(WInstr::If(BlockType::Void));
                let c0 = b.local(ValType::I32);
                b.emit(WInstr::LocalGet(sp));
                b.emit(WInstr::I32Load8U(0));
                b.emit(WInstr::LocalTee(c0));
                b.emit(WInstr::I32Const(b'/' as i32));
                b.emit(WInstr::I32Eq);
                b.emit(WInstr::LocalGet(c0));
                b.emit(WInstr::I32Const(b'\\' as i32));
                b.emit(WInstr::I32Eq);
                b.emit(WInstr::I32Or);
                b.emit(WInstr::If(BlockType::Void));
                emit_single_char_str(&mut b, rt, b'/' as i32);
                b.emit(WInstr::Return);
                b.emit(WInstr::End);
                b.emit(WInstr::End);
                b.emit(WInstr::I32Const(NAME_EMPTY));
                b.emit(WInstr::Call(rt.str_from_name));
                b.emit(WInstr::Return);
                b.emit(WInstr::End);

                b.emit(WInstr::LocalGet(slash));
                b.emit(WInstr::I32Const(0));
                b.emit(WInstr::I32LtS);
                b.emit(WInstr::If(BlockType::Void));
                b.emit(WInstr::I32Const(NAME_EMPTY));
                b.emit(WInstr::Call(rt.str_from_name));
                b.emit(WInstr::Return);
                b.emit(WInstr::End);

                b.emit(WInstr::LocalGet(slash));
                b.emit(WInstr::I32Eqz);
                b.emit(WInstr::If(BlockType::Void));
                emit_single_char_str(&mut b, rt, b'/' as i32);
                b.emit(WInstr::Return);
                b.emit(WInstr::End);

                emit_copy_norm_path_str(&mut b, rt, sp, slash);
                b.emit(WInstr::Return);
            } else {
                let bstart = b.local(ValType::I32);
                let blen = b.local(ValType::I32);
                b.emit(WInstr::LocalGet(tlen));
                b.emit(WInstr::I32Eqz);
                b.emit(WInstr::If(BlockType::Void));
                if pkind == "path::basename" {
                    b.emit(WInstr::I32Const(NAME_EMPTY));
                    b.emit(WInstr::Call(rt.str_from_name));
                    b.emit(WInstr::Return);
                } else {
                    emit_make_none(&mut b, rt);
                    b.emit(WInstr::Return);
                }
                b.emit(WInstr::End);

                b.emit(WInstr::LocalGet(slash));
                b.emit(WInstr::I32Const(0));
                b.emit(WInstr::I32LtS);
                b.emit(WInstr::If(BlockType::Val(ValType::I32)));
                b.emit(WInstr::I32Const(0));
                b.emit(WInstr::Else);
                b.emit(WInstr::LocalGet(slash));
                b.emit(WInstr::I32Const(1));
                b.emit(WInstr::I32Add);
                b.emit(WInstr::End);
                b.emit(WInstr::LocalTee(bstart));
                b.emit(WInstr::LocalSet(tmp_i));
                b.emit(WInstr::LocalGet(tlen));
                b.emit(WInstr::LocalGet(bstart));
                b.emit(WInstr::I32Sub);
                b.emit(WInstr::LocalSet(blen));

                if pkind == "path::basename" {
                    b.emit(WInstr::LocalGet(sp));
                    b.emit(WInstr::LocalGet(bstart));
                    b.emit(WInstr::I32Add);
                    b.emit(WInstr::LocalGet(blen));
                    b.emit(WInstr::Call(rt.new_str_copy));
                    b.emit(WInstr::Return);
                } else {
                    let dot = b.local(ValType::I32);
                    let bs_ptr = b.local(ValType::I32);
                    let idx = b.local(ValType::I32);
                    b.emit(WInstr::LocalGet(sp));
                    b.emit(WInstr::LocalGet(bstart));
                    b.emit(WInstr::I32Add);
                    b.emit(WInstr::LocalSet(bs_ptr));
                    b.emit(WInstr::I32Const(-1));
                    b.emit(WInstr::LocalSet(dot));
                    b.emit(WInstr::I32Const(0));
                    b.emit(WInstr::LocalSet(idx));
                    b.emit(WInstr::Block(BlockType::Void));
                    b.emit(WInstr::Loop(BlockType::Void));
                    b.emit(WInstr::LocalGet(idx));
                    b.emit(WInstr::LocalGet(blen));
                    b.emit(WInstr::I32GeU);
                    b.emit(WInstr::BrIf(1));
                    b.emit(WInstr::LocalGet(bs_ptr));
                    b.emit(WInstr::LocalGet(idx));
                    b.emit(WInstr::I32Add);
                    b.emit(WInstr::I32Load8U(0));
                    b.emit(WInstr::I32Const(b'.' as i32));
                    b.emit(WInstr::I32Eq);
                    b.emit(WInstr::If(BlockType::Void));
                    b.emit(WInstr::LocalGet(idx));
                    b.emit(WInstr::LocalSet(dot));
                    b.emit(WInstr::End);
                    b.emit(WInstr::LocalGet(idx));
                    b.emit(WInstr::I32Const(1));
                    b.emit(WInstr::I32Add);
                    b.emit(WInstr::LocalSet(idx));
                    b.emit(WInstr::Br(0));
                    b.emit(WInstr::End);
                    b.emit(WInstr::End);

                    b.emit(WInstr::LocalGet(dot));
                    b.emit(WInstr::I32Const(0));
                    b.emit(WInstr::I32GtS);
                    b.emit(WInstr::LocalGet(dot));
                    b.emit(WInstr::I32Const(1));
                    b.emit(WInstr::I32Add);
                    b.emit(WInstr::LocalGet(blen));
                    b.emit(WInstr::I32LtS);
                    b.emit(WInstr::I32And);
                    b.emit(WInstr::If(BlockType::Void));
                    b.emit(WInstr::LocalGet(bs_ptr));
                    b.emit(WInstr::LocalGet(dot));
                    b.emit(WInstr::I32Add);
                    b.emit(WInstr::I32Const(1));
                    b.emit(WInstr::I32Add);
                    b.emit(WInstr::LocalGet(blen));
                    b.emit(WInstr::LocalGet(dot));
                    b.emit(WInstr::I32Sub);
                    b.emit(WInstr::I32Const(1));
                    b.emit(WInstr::I32Sub);
                    b.emit(WInstr::Call(rt.new_str_copy));
                    b.emit(WInstr::LocalSet(tmp_v));
                    emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, tmp_v);
                    b.emit(WInstr::Return);
                    b.emit(WInstr::End);
                    emit_make_none(&mut b, rt);
                    b.emit(WInstr::Return);
                }
            }
            b.emit(WInstr::End);
        }
    }

    // path::normalize(p)
    if let Some(&id) = pool.ids.get("path::normalize") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let sp = b.local(ValType::I32);
        let slen = b.local(ValType::I32);
        let is_abs = b.local(ValType::I32);
        let segs_buf = b.local(ValType::I32);
        let seg_count = b.local(ValType::I32);
        let sstart = b.local(ValType::I32);
        let seglen = b.local(ValType::I32);
        let ch = b.local(ValType::I32);
        let k = b.local(ValType::I32);
        let out_len = b.local(ValType::I32);
        let out_p = b.local(ValType::I32);
        let wpos = b.local(ValType::I32);

        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(sp));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(slen));

        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(is_abs));
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalTee(ch));
        b.emit(WInstr::I32Const(b'/' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\\' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalSet(is_abs));
        b.emit(WInstr::End);

        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(segs_buf));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(seg_count));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));

        // Segment split loop
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        // Skip slashes
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalTee(ch));
        b.emit(WInstr::I32Const(b'/' as i32));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\\' as i32));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::I32And);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);

        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));

        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalSet(sstart));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(slen));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalTee(ch));
        b.emit(WInstr::I32Const(b'/' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(ch));
        b.emit(WInstr::I32Const(b'\\' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);

        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(sstart));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalSet(seglen));

        // Skip "."
        let is_dot = b.local(ValType::I32);
        b.emit(WInstr::LocalGet(seglen));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Val(ValType::I32)));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(sstart));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::I32Const(b'.' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::Else);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalSet(is_dot));
        b.emit(WInstr::LocalGet(is_dot));
        b.emit(WInstr::BrIf(0));

        // Check ".."
        let is_dotdot = b.local(ValType::I32);
        b.emit(WInstr::LocalGet(seglen));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Val(ValType::I32)));
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(sstart));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::I32Const(b'.' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(sstart));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(1));
        b.emit(WInstr::I32Const(b'.' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32And);
        b.emit(WInstr::Else);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalSet(is_dotdot));

        b.emit(WInstr::LocalGet(is_dotdot));
        b.emit(WInstr::If(BlockType::Void));
        let prev_is_dd = b.local(ValType::I32);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(prev_is_dd));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        let last_off = b.local(ValType::I32);
        let lp = b.local(ValType::I32);
        b.emit(WInstr::LocalGet(segs_buf));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalTee(last_off));
        b.emit(WInstr::I32Load(4));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(last_off));
        b.emit(WInstr::I32Load(0));
        b.emit(WInstr::LocalTee(lp));
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::I32Const(b'.' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(lp));
        b.emit(WInstr::I32Load8U(1));
        b.emit(WInstr::I32Const(b'.' as i32));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32And);
        b.emit(WInstr::LocalSet(prev_is_dd));
        b.emit(WInstr::End);
        b.emit(WInstr::End);

        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::LocalGet(prev_is_dd));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::I32And);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalSet(seg_count));
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(is_abs));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(segs_buf));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(sstart));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(segs_buf));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(seg_count));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::Else);
        // Normal segment
        b.emit(WInstr::LocalGet(segs_buf));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(sp));
        b.emit(WInstr::LocalGet(sstart));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(segs_buf));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(seglen));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(seg_count));
        b.emit(WInstr::End);

        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);

        // If !is_abs && seg_count == 0 => "."
        b.emit(WInstr::LocalGet(is_abs));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::I32And);
        b.emit(WInstr::If(BlockType::Void));
        emit_single_char_str(&mut b, rt, b'.' as i32);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);

        // Compute output length
        b.emit(WInstr::LocalGet(is_abs));
        b.emit(WInstr::LocalSet(out_len));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(k));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(k));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(k));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(out_len));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(out_len));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_len));
        b.emit(WInstr::LocalGet(segs_buf));
        b.emit(WInstr::LocalGet(k));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load(4));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(out_len));
        b.emit(WInstr::LocalGet(k));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(k));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);

        b.emit(WInstr::LocalGet(out_len));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(out_p));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(wpos));
        b.emit(WInstr::LocalGet(is_abs));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(out_p));
        b.emit(WInstr::I32Const(b'/' as i32));
        b.emit(WInstr::I32Store8(0));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::LocalSet(wpos));
        b.emit(WInstr::End);

        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(k));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(k));
        b.emit(WInstr::LocalGet(seg_count));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(k));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(out_p));
        b.emit(WInstr::LocalGet(wpos));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Const(b'/' as i32));
        b.emit(WInstr::I32Store8(0));
        b.emit(WInstr::LocalGet(wpos));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(wpos));
        b.emit(WInstr::End);
        let cur_l = b.local(ValType::I32);
        b.emit(WInstr::LocalGet(segs_buf));
        b.emit(WInstr::LocalGet(k));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load(4));
        b.emit(WInstr::LocalSet(cur_l));
        b.emit(WInstr::LocalGet(out_p));
        b.emit(WInstr::LocalGet(wpos));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(segs_buf));
        b.emit(WInstr::LocalGet(k));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load(0));
        b.emit(WInstr::LocalGet(cur_l));
        b.emit(WInstr::Call(rt.memcpy));
        b.emit(WInstr::LocalGet(wpos));
        b.emit(WInstr::LocalGet(cur_l));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(wpos));
        b.emit(WInstr::LocalGet(k));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(k));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);

        b.emit(WInstr::LocalGet(out_p));
        b.emit(WInstr::LocalGet(out_len));
        b.emit(WInstr::Call(rt.new_str_static));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // bytes::from_text(text) -> Bytes
    if let Some(&id) = pool.ids.get("bytes::from_text") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let p = b.local(ValType::I32);
        let l = b.local(ValType::I32);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(l));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::Call(rt.new_bytes));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // bytes::to_text(data) -> Result<String, String>
    if let Some(&id) = pool.ids.get("bytes::to_text") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let p = b.local(ValType::I32);
        let l = b.local(ValType::I32);
        let ok = b.local(ValType::I32);
        let sv = b.local(ValType::I64);
        let ev = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(l));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::Call(rt.utf8_valid));
        b.emit(WInstr::LocalSet(ok));
        b.emit(WInstr::LocalGet(ok));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::Call(rt.new_str_copy));
        b.emit(WInstr::LocalSet(sv));
        emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, sv);
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        b.emit(WInstr::I32Const(NAME_ERR_UTF8));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::LocalSet(ev));
        emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, ev);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }

    // bytes::hex(data) -> String (lowercase)
    if let Some(&id) = pool.ids.get("bytes::hex") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let p = b.local(ValType::I32);
        let l = b.local(ValType::I32);
        let out = b.local(ValType::I32);
        let i = b.local(ValType::I32);
        let byte = b.local(ValType::I32);
        let nib = b.local(ValType::I32);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(l));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(out));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalSet(byte));
        // High nibble.
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(byte));
        b.emit(WInstr::I32Const(4));
        b.emit(WInstr::I32ShrU);
        b.emit(WInstr::LocalTee(nib));
        b.emit(WInstr::I32Const(10));
        b.emit(WInstr::I32LtU);
        b.emit(WInstr::If(BlockType::Val(ValType::I32)));
        b.emit(WInstr::I32Const(b'0' as i32));
        b.emit(WInstr::LocalGet(nib));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::Else);
        b.emit(WInstr::I32Const(b'a' as i32 - 10));
        b.emit(WInstr::LocalGet(nib));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Store8(0));
        // Low nibble.
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(byte));
        b.emit(WInstr::I32Const(0x0f));
        b.emit(WInstr::I32And);
        b.emit(WInstr::LocalTee(nib));
        b.emit(WInstr::I32Const(10));
        b.emit(WInstr::I32LtU);
        b.emit(WInstr::If(BlockType::Val(ValType::I32)));
        b.emit(WInstr::I32Const(b'0' as i32));
        b.emit(WInstr::LocalGet(nib));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::Else);
        b.emit(WInstr::I32Const(b'a' as i32 - 10));
        b.emit(WInstr::LocalGet(nib));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Store8(1));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::Call(rt.new_str_static));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // bytes::from_hex(hex) -> Result<Bytes, String>
    if let Some(&id) = pool.ids.get("bytes::from_hex") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let p = b.local(ValType::I32);
        let l = b.local(ValType::I32);
        let lo = b.local(ValType::I32);
        let hi = b.local(ValType::I32);
        let n = b.local(ValType::I32);
        let out = b.local(ValType::I64);
        let outp = b.local(ValType::I32);
        let i = b.local(ValType::I32);
        let c1 = b.local(ValType::I32);
        let c2 = b.local(ValType::I32);
        let v1 = b.local(ValType::I32);
        let v2 = b.local(ValType::I32);
        let ev = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(l));
        // Trim leading ASCII whitespace.
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalSet(c1));
        emit_is_space_test(&mut b, c1);
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(lo));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        // Trim trailing ASCII whitespace.
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::LocalSet(hi));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(hi));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32LeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(hi));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalSet(c1));
        emit_is_space_test(&mut b, c1);
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(hi));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalSet(hi));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        // Reject odd digit counts.
        b.emit(WInstr::LocalGet(hi));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalTee(n));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32And);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(NAME_ERR_ODD_HEX));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::LocalSet(ev));
        emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, ev);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32DivU);
        b.emit(WInstr::LocalSet(n));
        // Allocate the decoded buffer.
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::Call(rt.new_bytes));
        b.emit(WInstr::LocalTee(out));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Load(8));
        b.emit(WInstr::LocalSet(outp));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        // First digit.
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::LocalSet(c1));
        emit_hex_char_value(&mut b, c1, v1);
        b.emit(WInstr::LocalGet(v1));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32LtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(NAME_ERR_HEX));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::LocalSet(ev));
        emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, ev);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        // Second digit.
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(lo));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(1));
        b.emit(WInstr::LocalSet(c2));
        emit_hex_char_value(&mut b, c2, v2);
        b.emit(WInstr::LocalGet(v2));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32LtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(NAME_ERR_HEX));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::LocalSet(ev));
        emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, ev);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(outp));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(v1));
        b.emit(WInstr::I32Const(4));
        b.emit(WInstr::I32Shl);
        b.emit(WInstr::LocalGet(v2));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Store8(0));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::LocalSet(ev));
        emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, ev);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // bytes::to_list(data) -> List<Integer>
    if let Some(&id) = pool.ids.get("bytes::to_list") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let p = b.local(ValType::I32);
        let l = b.local(ValType::I32);
        let lst = b.local(ValType::I64);
        let i = b.local(ValType::I32);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(p));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(l));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(lst));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::LocalGet(l));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(lst));
        b.emit(WInstr::LocalGet(p));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(lst));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // bytes::from_list(values) -> Result<Bytes, String>
    if let Some(&id) = pool.ids.get("bytes::from_list") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let lp = b.local(ValType::I32);
        let n = b.local(ValType::I32);
        let out = b.local(ValType::I64);
        let outp = b.local(ValType::I32);
        let i = b.local(ValType::I32);
        let item = b.local(ValType::I64);
        let v = b.local(ValType::I64);
        let ev = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(lp));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(n));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::Call(rt.new_bytes));
        b.emit(WInstr::LocalTee(out));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Load(8));
        b.emit(WInstr::LocalSet(outp));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(lp));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(item));
        // Integer payload lives at offset 8 of the boxed cell.
        b.emit(WInstr::LocalGet(item));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::LocalSet(v));
        b.emit(WInstr::LocalGet(v));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64LtS);
        b.emit(WInstr::LocalGet(v));
        b.emit(WInstr::I64Const(255));
        b.emit(WInstr::I64GtS);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(NAME_ERR_BYTE_RANGE));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::LocalSet(ev));
        emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, ev);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(outp));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(v));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Store8(0));
        b.emit(WInstr::LocalGet(i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out));
        b.emit(WInstr::LocalSet(ev));
        emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, ev);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // Binary file I/O has no wasm32 host import: fail explicitly instead of
    // silently returning Unit where a Result is expected.
    for name in ["fs::read_bytes", "fs::write_bytes"] {
        if let Some(&id) = pool.ids.get(name) {
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I32Const(id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let ev = b.local(ValType::I64);
            b.emit(WInstr::I32Const(NAME_ERR_WASM_FS));
            b.emit(WInstr::Call(rt.str_from_name));
            b.emit(WInstr::LocalSet(ev));
            emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, ev);
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }

    // Reactive signal graph (dynamic dependency tracking & cycle detection)
    if let Some(&id) = pool.ids.get("reactive::cell") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let shdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(40));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(shdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(16));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(20));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(24));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(28));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::I32Const(TAG_SIGNAL));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("reactive::get") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_SIGNAL));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::Call(rt.reactive_get));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("reactive::set") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let shdr = b.local(ValType::I32);
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_SIGNAL));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalTee(shdr));
        b.emit(WInstr::I32Load(16));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Load(20));
        b.emit(WInstr::I32Const(4));
        b.emit(WInstr::I32And);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::LocalGet(arg1));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::Call(rt.reactive_invalidate));
        b.emit(WInstr::Call(rt.new_unit));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("reactive::derive") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let dep_hdr = b.local(ValType::I32);
        let shdr = b.local(ValType::I32);
        let dvec = b.local(ValType::I32);
        let svec = b.local(ValType::I32);
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_SIGNAL));
        b.emit(WInstr::I32Ne);
        load_tag(&mut b, arg1);
        b.emit(WInstr::I32Const(TAG_CLOSURE));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalTee(dep_hdr));
        b.emit(WInstr::I32Load(20));
        b.emit(WInstr::I32Const(4));
        b.emit(WInstr::I32And);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(12));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(dvec));
        b.emit(WInstr::I32Const(40));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(shdr));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::LocalGet(arg1));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Store(16));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Store(20));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::LocalGet(dep_hdr));
        b.emit(WInstr::I32Store(24));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::LocalGet(dvec));
        b.emit(WInstr::I32Store(28));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::LocalGet(dvec));
        b.emit(WInstr::LocalGet(dep_hdr));
        b.emit(WInstr::Call(rt.vec32_push_uniq));
        b.emit(WInstr::LocalGet(dep_hdr));
        b.emit(WInstr::I32Load(32));
        b.emit(WInstr::LocalTee(svec));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(12));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(svec));
        b.emit(WInstr::LocalGet(dep_hdr));
        b.emit(WInstr::LocalGet(svec));
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(svec));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::Call(rt.vec32_push_uniq));
        b.emit(WInstr::I32Const(TAG_SIGNAL));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("reactive::computed") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let shdr = b.local(ValType::I32);
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_CLOSURE));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(40));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(shdr));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Store(16));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Store(20));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(24));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(28));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::I32Const(TAG_SIGNAL));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("reactive::dispose") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let shdr = b.local(ValType::I32);
        let dvec = b.local(ValType::I32);
        let dlen = b.local(ValType::I32);
        let dbuf = b.local(ValType::I32);
        let di = b.local(ValType::I32);
        let dep = b.local(ValType::I32);
        let dsubs = b.local(ValType::I32);
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_SIGNAL));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalTee(shdr));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Load(20));
        b.emit(WInstr::I32Const(-4));
        b.emit(WInstr::I32And);
        b.emit(WInstr::I32Const(4));
        b.emit(WInstr::I32Or);
        b.emit(WInstr::I32Store(20));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Load(28));
        b.emit(WInstr::LocalTee(dvec));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(dvec));
        b.emit(WInstr::I32Load(0));
        b.emit(WInstr::LocalSet(dlen));
        b.emit(WInstr::LocalGet(dvec));
        b.emit(WInstr::I32Load(8));
        b.emit(WInstr::LocalSet(dbuf));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(di));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(di));
        b.emit(WInstr::LocalGet(dlen));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(dbuf));
        b.emit(WInstr::LocalGet(di));
        b.emit(WInstr::I32Const(4));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load(0));
        b.emit(WInstr::LocalTee(dep));
        b.emit(WInstr::I32Load(32));
        b.emit(WInstr::LocalTee(dsubs));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(dsubs));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::Call(rt.vec32_remove));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(di));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(di));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(dvec));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::End);
        b.emit(WInstr::Call(rt.new_unit));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // Cooperative async runtime constructors & combinators
    if let Some(&id) = pool.ids.get("__async_make_future") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let alen = b.local(ValType::I32);
        let abuf = b.local(ValType::I32);
        let nregs = b.local(ValType::I32);
        let flen = b.local(ValType::I32);
        let flist = b.local(ValType::I64);
        let slist = b.local(ValType::I64);
        let fi = b.local(ValType::I32);
        let fhdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(alen));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(abuf));
        load_tag(&mut b, arg1);
        b.emit(WInstr::I32Const(TAG_LIST));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_aux(&mut b, arg1);
        b.emit(WInstr::LocalSet(alen));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(abuf));
        b.emit(WInstr::End);
        load_pa(&mut b, arg2);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(nregs));
        b.emit(WInstr::LocalGet(nregs));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32LtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(nregs));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(nregs));
        b.emit(WInstr::LocalGet(alen));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Val(ValType::I32)));
        b.emit(WInstr::LocalGet(nregs));
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(alen));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalTee(flen));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(flist));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(fi));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(fi));
        b.emit(WInstr::LocalGet(flen));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(fi));
        b.emit(WInstr::LocalGet(alen));
        b.emit(WInstr::I32LtU);
        b.emit(WInstr::If(BlockType::Val(ValType::I64)));
        b.emit(WInstr::LocalGet(abuf));
        b.emit(WInstr::LocalGet(fi));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::Else);
        b.emit(WInstr::Call(rt.new_unit));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalSet(tmp_v));
        b.emit(WInstr::LocalGet(flist));
        b.emit(WInstr::LocalGet(tmp_v));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(fi));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(fi));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(3));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalTee(slist));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(slist));
        b.emit(WInstr::LocalGet(flist));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(slist));
        b.emit(WInstr::Call(rt.new_unit));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(slist));
        b.emit(WInstr::I64Store(16));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("FutureExecutor::new") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ehdr = b.local(ValType::I32);
        let tvec = b.local(ValType::I32);
        let rq = b.local(ValType::I32);
        b.emit(WInstr::I32Const(12));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(tvec));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(rq));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(ehdr));
        b.emit(WInstr::LocalGet(tvec));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::LocalGet(rq));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(8));
        b.emit(WInstr::I32Const(TAG_EXECUTOR));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("Waker::noop") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let whdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(whdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(whdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::LocalGet(whdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(8));
        b.emit(WInstr::LocalGet(whdr));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Store(12));
        b.emit(WInstr::I32Const(TAG_WAKER));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(whdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("async::yield_now") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let fhdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("async::ready") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let fhdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("async::from_poll") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let fhdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(3));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("async::block_on") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ehdr = b.local(ValType::I32);
        let tvec = b.local(ValType::I32);
        let rq = b.local(ValType::I32);
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(12));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(tvec));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(rq));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(ehdr));
        b.emit(WInstr::LocalGet(tvec));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::LocalGet(rq));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(8));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.exec_block_on));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("async::spawn") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::GlobalGet(2));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::GlobalGet(2));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.exec_spawn));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("async::join") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let pair = b.local(ValType::I32);
        let fhdr = b.local(ValType::I32);
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        load_tag(&mut b, arg1);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(32));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(pair));
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(pair));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(6));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(pair));
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("async::join_all") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let cnt = b.local(ValType::I32);
        let lbuf = b.local(ValType::I32);
        let ebuf = b.local(ValType::I32);
        let ja = b.local(ValType::I32);
        let ji = b.local(ValType::I32);
        let item = b.local(ValType::I64);
        let fhdr = b.local(ValType::I32);
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_LIST));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(cnt));
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(lbuf));
        b.emit(WInstr::LocalGet(cnt));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(ebuf));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(ji));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(ji));
        b.emit(WInstr::LocalGet(cnt));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(lbuf));
        b.emit(WInstr::LocalGet(ji));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(item));
        load_tag(&mut b, item);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(ebuf));
        b.emit(WInstr::LocalGet(ji));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        load_pa(&mut b, item);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(ji));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(ji));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(ja));
        b.emit(WInstr::LocalGet(cnt));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(ja));
        b.emit(WInstr::LocalGet(ebuf));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(7));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(ja));
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("async::select") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let fhdr = b.local(ValType::I32);
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        load_tag(&mut b, arg1);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::LocalGet(fhdr));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Store(36));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if let Some(&id) = pool.ids.get("async::with_cancel") {
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(id));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let fhdr = b.local(ValType::I32);
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        load_tag(&mut b, arg1);
        b.emit(WInstr::I32Const(TAG_CANCEL_TOKEN));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(9));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::LocalGet(fhdr));
        load_pa(&mut b, arg1);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Store(36));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }

    // A builtin with no branch above has no wasm32 implementation. Trap rather
    // than return `Unit`: the declared result is usually `String`, `List` or
    // `Result`, so a `Unit` fallback would fabricate a plausible-looking wrong
    // value instead of failing (AGENTS.md no-placeholder policy).
    b.emit(WInstr::Unreachable);
    b.build("__rt_call_builtin", None, Some(ValType::I64))
}

fn build_call_method(
    pool: &NamePool,
    record_methods: &[(i32, i32, u32)],
    rt: &RtIndices,
) -> WasmFunc {
    // (recv: i64, method_id: i32, args_ptr: i32, argc: i32) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I64, ValType::I32, ValType::I32, ValType::I32]);
    let tag = b.local(ValType::I32);
    let aux = b.local(ValType::I32);
    let arg0 = b.local(ValType::I64);
    let arg1 = b.local(ValType::I64);
    let tmp_i = b.local(ValType::I32);
    let tmp_v = b.local(ValType::I64);

    b.emit(WInstr::LocalGet(3));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalSet(arg0));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(3));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(2));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::LocalSet(arg1));
    b.emit(WInstr::End);

    load_tag(&mut b, 0);
    b.emit(WInstr::LocalSet(tag));
    load_aux(&mut b, 0);
    b.emit(WInstr::LocalSet(aux));

    // User Record and Choice methods
    if !record_methods.is_empty() {
        b.emit(WInstr::I32Const(-1));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::LocalGet(tag));
        b.emit(WInstr::I32Const(TAG_RECORD));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(tag));
        b.emit(WInstr::I32Const(TAG_VARIANT));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_pb(&mut b, 0);
        b.emit(WInstr::I64Const(32));
        b.emit(WInstr::I64ShrU);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::End);
        b.emit(WInstr::End);

        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GeS);
        b.emit(WInstr::If(BlockType::Void));
        for &(type_id, meth_id, table_idx) in record_methods {
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(type_id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(meth_id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::I32And);
            b.emit(WInstr::If(BlockType::Void));
            let call_buf = b.local(ValType::I32);
            b.emit(WInstr::LocalGet(3));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::I32Mul);
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalTee(call_buf));
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I64Store(0));
            b.emit(WInstr::LocalGet(3));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32GtU);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(call_buf));
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalGet(2));
            b.emit(WInstr::LocalGet(3));
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::I32Mul);
            b.emit(WInstr::Call(rt.memcpy));
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(call_buf));
            b.emit(WInstr::LocalGet(3));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::I32Const(table_idx as i32));
            // Use direct function index = user_fn_base + table_idx since table[k] == func (user_fn_base + k)!
            b.emit(WInstr::Drop);
            b.emit(WInstr::Call(rt.user_fn_base + table_idx));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
        b.emit(WInstr::End);
    }

    let mid = |name: &str| pool.ids.get(name).copied().unwrap_or(-1);

    // .len() / .is_empty() for Str, List, Set, Map (Channels handle these below via hdr)
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_CHANNEL));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    if mid("len") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("len")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("is_empty") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("is_empty")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Bytes methods: get, slice, concat, hex, to_text
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_BYTES));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    if mid("get") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("get")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let idx64 = b.local(ValType::I64);
        let bv = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::LocalSet(idx64));
        b.emit(WInstr::LocalGet(idx64));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64GeS);
        b.emit(WInstr::LocalGet(idx64));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64LtS);
        b.emit(WInstr::I32And);
        b.emit(WInstr::If(BlockType::Void));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(idx64));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Load8U(0));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::LocalSet(bv));
        emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, bv);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        emit_make_none(&mut b, rt);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("slice") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("slice")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let s64 = b.local(ValType::I64);
        let e64 = b.local(ValType::I64);
        let st = b.local(ValType::I32);
        let en = b.local(ValType::I32);
        let out = b.local(ValType::I64);
        let ev = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::LocalSet(s64));
        b.emit(WInstr::LocalGet(s64));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64LtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::LocalSet(s64));
        b.emit(WInstr::End);
        load_pa(&mut b, arg1);
        b.emit(WInstr::LocalSet(e64));
        b.emit(WInstr::LocalGet(e64));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64LtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::LocalSet(e64));
        b.emit(WInstr::End);
        // Reject out-of-range or inverted bounds (no clamping for slices).
        b.emit(WInstr::LocalGet(s64));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64GtS);
        b.emit(WInstr::LocalGet(e64));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64GtS);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::LocalGet(s64));
        b.emit(WInstr::LocalGet(e64));
        b.emit(WInstr::I64GtS);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(NAME_ERR_SLICE));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::LocalSet(ev));
        emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, ev);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(s64));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(st));
        b.emit(WInstr::LocalGet(e64));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(en));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(st));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(en));
        b.emit(WInstr::LocalGet(st));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::Call(rt.new_bytes));
        b.emit(WInstr::LocalSet(out));
        emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, out);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("concat") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("concat")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        // The argument must itself be Bytes; anything else is a type error.
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Load(0));
        b.emit(WInstr::I32Const(TAG_BYTES));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.bytes_concat));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    for (mname, bname) in [("hex", "bytes::hex"), ("to_text", "bytes::to_text")] {
        if mid(mname) >= 0 && mid(bname) >= 0 {
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(mid(mname)));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let bbuf = b.local(ValType::I32);
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalTee(bbuf));
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I64Store(0));
            b.emit(WInstr::I32Const(mid(bname)));
            b.emit(WInstr::LocalGet(bbuf));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::Call(rt.call_builtin));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }
    b.emit(WInstr::End);

    // String methods
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_STR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    for (mname, bname, nargs) in [
        ("uppercase", "text::upper", 1),
        ("upper", "text::upper", 1),
        ("lowercase", "text::lower", 1),
        ("lower", "text::lower", 1),
        ("contains", "text::contains", 2),
        ("split", "text::split", 2),
        ("repeat", "text::repeat", 2),
        ("index_of", "text::index_of", 2),
        ("split_once", "text::split_once", 2),
        ("trim", "text::trim", 1),
        ("upper", "text::upper", 1),
        ("uppercase", "text::upper", 1),
        ("lower", "text::lower", 1),
        ("lowercase", "text::lower", 1),
        ("lines", "text::lines", 1),
        ("starts_with", "text::starts_with", 2),
        ("ends_with", "text::ends_with", 2),
        ("pad_left", "text::pad_left", 3),
        ("pad_right", "text::pad_right", 3),
    ] {
        if mid(mname) >= 0 && mid(bname) >= 0 {
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(mid(mname)));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let bbuf = b.local(ValType::I32);
            b.emit(WInstr::I32Const(nargs * 8));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalTee(bbuf));
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I64Store(0));
            if nargs >= 2 {
                b.emit(WInstr::LocalGet(bbuf));
                b.emit(WInstr::LocalGet(arg0));
                b.emit(WInstr::I64Store(8));
            }
            if nargs >= 3 {
                b.emit(WInstr::LocalGet(bbuf));
                b.emit(WInstr::LocalGet(arg1));
                b.emit(WInstr::I64Store(16));
            }
            b.emit(WInstr::I32Const(mid(bname)));
            b.emit(WInstr::LocalGet(bbuf));
            b.emit(WInstr::I32Const(nargs));
            b.emit(WInstr::Call(rt.call_builtin));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }
    b.emit(WInstr::End);

    // List methods: push, pop, contains, reverse, join, map, filter
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_LIST));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    if mid("push") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("push")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::Call(rt.new_unit));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("pop") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("pop")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(NAME_NONE));
        b.emit(WInstr::I32Const(NAME_OPTION));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        store_aux(&mut b, 0);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::LocalTee(tmp_i));
        b.emit(WInstr::I32Store(4));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(tmp_v));
        let some_v = b.local(ValType::I64);
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Const(NAME_OPTION));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::LocalTee(some_v));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(tmp_v));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(some_v));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("map") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("map")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let out_l = b.local(ValType::I64);
        let ptr = b.local(ValType::I32);
        let cbuf = b.local(ValType::I32);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(cbuf));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.call_closure));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("filter") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("filter")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let out_l = b.local(ValType::I64);
        let ptr = b.local(ValType::I32);
        let cbuf = b.local(ValType::I32);
        let elem = b.local(ValType::I64);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(cbuf));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(elem));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::LocalGet(elem));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.call_closure));
        b.emit(WInstr::Call(rt.is_truthy));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(elem));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("contains") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("contains")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.val_eq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("join") >= 0 && mid("text::join") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("join")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let bbuf = b.local(ValType::I32);
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(bbuf));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(bbuf));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::I32Const(mid("text::join")));
        b.emit(WInstr::LocalGet(bbuf));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::Call(rt.call_builtin));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    for (mname, bname) in [("reverse", "collections::reverse"), ("sort", "collections::sort")] {
        if mid(mname) >= 0 && mid(bname) >= 0 {
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(mid(mname)));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let bbuf = b.local(ValType::I32);
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalTee(bbuf));
            b.emit(WInstr::LocalGet(0));
            b.emit(WInstr::I64Store(0));
            b.emit(WInstr::I32Const(mid(bname)));
            b.emit(WInstr::LocalGet(bbuf));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::Call(rt.call_builtin));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }
    if mid("get") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("get")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let idx64 = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::LocalTee(idx64));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64GeS);
        b.emit(WInstr::LocalGet(idx64));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64LtS);
        b.emit(WInstr::I32And);
        b.emit(WInstr::If(BlockType::Void));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(idx64));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(tmp_v));
        emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, tmp_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        emit_make_none(&mut b, rt);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("first") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("first")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(tmp_v));
        emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, tmp_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        emit_make_none(&mut b, rt);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("last") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("last")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::If(BlockType::Void));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(tmp_v));
        emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, tmp_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        emit_make_none(&mut b, rt);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("slice") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("slice")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let s64 = b.local(ValType::I64);
        let e64 = b.local(ValType::I64);
        let st = b.local(ValType::I32);
        let en = b.local(ValType::I32);
        let ptr = b.local(ValType::I32);
        let out_l = b.local(ValType::I64);
        load_pa(&mut b, arg0);
        b.emit(WInstr::LocalSet(s64));
        b.emit(WInstr::LocalGet(s64));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::I64LtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::LocalSet(s64));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(s64));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64GtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::LocalSet(s64));
        b.emit(WInstr::End);

        load_pa(&mut b, arg1);
        b.emit(WInstr::LocalSet(e64));
        b.emit(WInstr::LocalGet(e64));
        b.emit(WInstr::LocalGet(s64));
        b.emit(WInstr::I64LtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(s64));
        b.emit(WInstr::LocalSet(e64));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(e64));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64GtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::LocalSet(e64));
        b.emit(WInstr::End);

        b.emit(WInstr::LocalGet(s64));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(st));
        b.emit(WInstr::LocalGet(e64));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(en));
        b.emit(WInstr::LocalGet(en));
        b.emit(WInstr::LocalGet(st));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::LocalGet(st));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(en));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("fold") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("fold")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let cbuf = b.local(ValType::I32);
        let acc = b.local(ValType::I64);
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::LocalSet(acc));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(cbuf));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::LocalGet(acc));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::LocalGet(arg1));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::Call(rt.call_closure));
        b.emit(WInstr::LocalSet(acc));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(acc));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    for (pmeth, mode) in [("any", 0), ("all", 1), ("find", 2)] {
        if mid(pmeth) >= 0 {
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(mid(pmeth)));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let ptr = b.local(ValType::I32);
            let cbuf = b.local(ValType::I32);
            load_pa(&mut b, 0);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(ptr));
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::Call(rt.alloc));
            b.emit(WInstr::LocalSet(cbuf));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Block(BlockType::Void));
            b.emit(WInstr::Loop(BlockType::Void));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::LocalGet(aux));
            b.emit(WInstr::I32GeU);
            b.emit(WInstr::BrIf(1));
            b.emit(WInstr::LocalGet(ptr));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(8));
            b.emit(WInstr::I32Mul);
            b.emit(WInstr::I32Add);
            b.emit(WInstr::I64Load(0));
            b.emit(WInstr::LocalSet(tmp_v));
            b.emit(WInstr::LocalGet(cbuf));
            b.emit(WInstr::LocalGet(tmp_v));
            b.emit(WInstr::I64Store(0));
            b.emit(WInstr::LocalGet(arg0));
            b.emit(WInstr::LocalGet(cbuf));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::Call(rt.call_closure));
            b.emit(WInstr::Call(rt.is_truthy));
            if mode == 0 {
                b.emit(WInstr::If(BlockType::Void));
                b.emit(WInstr::I32Const(1));
                b.emit(WInstr::Call(rt.new_bool));
                b.emit(WInstr::Return);
                b.emit(WInstr::End);
            } else if mode == 1 {
                b.emit(WInstr::I32Eqz);
                b.emit(WInstr::If(BlockType::Void));
                b.emit(WInstr::I32Const(0));
                b.emit(WInstr::Call(rt.new_bool));
                b.emit(WInstr::Return);
                b.emit(WInstr::End);
            } else {
                b.emit(WInstr::If(BlockType::Void));
                emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, tmp_v);
                b.emit(WInstr::Return);
                b.emit(WInstr::End);
            }
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Br(0));
            b.emit(WInstr::End);
            b.emit(WInstr::End);
            if mode == 0 {
                b.emit(WInstr::I32Const(0));
                b.emit(WInstr::Call(rt.new_bool));
            } else if mode == 1 {
                b.emit(WInstr::I32Const(1));
                b.emit(WInstr::Call(rt.new_bool));
            } else {
                emit_make_none(&mut b, rt);
            }
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }
    if mid("enumerate") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("enumerate")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let out_l = b.local(ValType::I64);
        let iv = b.local(ValType::I64);
        let tv = b.local(ValType::I64);
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::LocalSet(iv));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(tmp_v));
        emit_make_pair_tuple(&mut b, rt, iv, tmp_v);
        b.emit(WInstr::LocalSet(tv));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(tv));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("zip") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("zip")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let optr = b.local(ValType::I32);
        let olen = b.local(ValType::I32);
        let n = b.local(ValType::I32);
        let out_l = b.local(ValType::I64);
        let v1 = b.local(ValType::I64);
        let v2 = b.local(ValType::I64);
        let tv = b.local(ValType::I64);
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        load_pa(&mut b, arg0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(optr));
        load_aux(&mut b, arg0);
        b.emit(WInstr::LocalSet(olen));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::LocalGet(olen));
        b.emit(WInstr::I32LtU);
        b.emit(WInstr::If(BlockType::Val(ValType::I32)));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(olen));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalTee(n));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(n));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(v1));
        b.emit(WInstr::LocalGet(optr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(v2));
        emit_make_pair_tuple(&mut b, rt, v1, v2);
        b.emit(WInstr::LocalSet(tv));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(tv));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Set methods: insert, contains, remove, to_list
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_SET));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    if mid("insert") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("insert")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.set_insert));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("contains") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("contains")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.val_eq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("to_list") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("to_list")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let out_l = b.local(ValType::I64);
        let ptr = b.local(ValType::I32);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("remove") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("remove")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let j = b.local(ValType::I32);
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.val_eq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalSet(j));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(j));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        store_aux(&mut b, 0);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Map methods: get, insert, contains_key, keys, values
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_MAP));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    if mid("insert") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("insert")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::LocalGet(arg1));
        b.emit(WInstr::Call(rt.map_insert));
        b.emit(WInstr::Call(rt.new_unit));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("get") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("get")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let key = b.local(ValType::I64);
        let some_v = b.local(ValType::I64);
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.val_to_str));
        b.emit(WInstr::LocalSet(key));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalGet(key));
        b.emit(WInstr::Call(rt.val_eq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::LocalSet(tmp_v));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Const(NAME_OPTION));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::LocalTee(some_v));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(tmp_v));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(some_v));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(NAME_NONE));
        b.emit(WInstr::I32Const(NAME_OPTION));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("contains_key") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("contains_key")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let key = b.local(ValType::I64);
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.val_to_str));
        b.emit(WInstr::LocalSet(key));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalGet(key));
        b.emit(WInstr::Call(rt.val_eq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    for (mname, offset) in [("keys", 0i32), ("values", 8i32)] {
        if mid(mname) >= 0 {
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(mid(mname)));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            let ptr = b.local(ValType::I32);
            let out_l = b.local(ValType::I64);
            load_pa(&mut b, 0);
            b.emit(WInstr::I32WrapI64);
            b.emit(WInstr::LocalSet(ptr));
            b.emit(WInstr::LocalGet(aux));
            b.emit(WInstr::Call(rt.new_list));
            b.emit(WInstr::LocalSet(out_l));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Block(BlockType::Void));
            b.emit(WInstr::Loop(BlockType::Void));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::LocalGet(aux));
            b.emit(WInstr::I32GeU);
            b.emit(WInstr::BrIf(1));
            b.emit(WInstr::LocalGet(out_l));
            b.emit(WInstr::LocalGet(ptr));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(16));
            b.emit(WInstr::I32Mul);
            b.emit(WInstr::I32Add);
            b.emit(WInstr::I64Load(offset as u32));
            b.emit(WInstr::Call(rt.list_push));
            b.emit(WInstr::LocalGet(tmp_i));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::I32Add);
            b.emit(WInstr::LocalSet(tmp_i));
            b.emit(WInstr::Br(0));
            b.emit(WInstr::End);
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(out_l));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }
    if mid("entries") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("entries")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let out_l = b.local(ValType::I64);
        let tup = b.local(ValType::I64);
        let tp = b.local(ValType::I32);
        let entry_p = b.local(ValType::I32);
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::Call(rt.new_list));
        b.emit(WInstr::LocalSet(out_l));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(entry_p));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::Call(rt.new_tuple));
        b.emit(WInstr::LocalSet(tup));
        load_pa(&mut b, tup);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalTee(tp));
        b.emit(WInstr::LocalGet(entry_p));
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(tp));
        b.emit(WInstr::LocalGet(entry_p));
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::LocalGet(tup));
        b.emit(WInstr::Call(rt.list_push));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(out_l));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("remove") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("remove")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let ptr = b.local(ValType::I32);
        let key = b.local(ValType::I64);
        let j = b.local(ValType::I32);
        let some_v = b.local(ValType::I64);
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.val_to_str));
        b.emit(WInstr::LocalSet(key));
        load_pa(&mut b, 0);
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalSet(ptr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalGet(key));
        b.emit(WInstr::Call(rt.val_eq));
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::LocalSet(tmp_v));
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::LocalSet(j));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(ptr));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::LocalGet(j));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(j));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        store_aux(&mut b, 0);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Const(NAME_OPTION));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::LocalTee(some_v));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(tmp_v));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(some_v));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(tmp_i));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(tmp_i));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(NAME_NONE));
        b.emit(WInstr::I32Const(NAME_OPTION));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Variant methods: is_some, is_none, is_ok, is_err, unwrap, unwrap_or, map, map_err, and_then
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_VARIANT));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    for (mname, v_id) in [
        ("is_some", NAME_SOME),
        ("is_none", NAME_NONE),
        ("is_ok", NAME_OK),
        ("is_err", NAME_ERR),
    ] {
        if mid(mname) >= 0 {
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(mid(mname)));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(aux));
            b.emit(WInstr::I32Const(v_id));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::Call(rt.new_bool));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }
    if mid("unwrap") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("unwrap")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_OK));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    if mid("unwrap_or") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("unwrap_or")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_OK));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    if mid("map") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("map")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_OK));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        let cbuf = b.local(ValType::I32);
        let mapped = b.local(ValType::I64);
        let out_v = b.local(ValType::I64);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(cbuf));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.call_closure));
        b.emit(WInstr::LocalSet(mapped));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Val(ValType::I32)));
        b.emit(WInstr::I32Const(NAME_OPTION));
        b.emit(WInstr::Else);
        b.emit(WInstr::I32Const(NAME_RESULT));
        b.emit(WInstr::End);
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::LocalTee(out_v));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(mapped));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(out_v));
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    if mid("map_err") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("map_err")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_ERR));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let cbuf = b.local(ValType::I32);
        let mapped = b.local(ValType::I64);
        let out_v = b.local(ValType::I64);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(cbuf));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.call_closure));
        b.emit(WInstr::LocalSet(mapped));
        b.emit(WInstr::I32Const(NAME_ERR));
        b.emit(WInstr::I32Const(NAME_RESULT));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.new_variant));
        b.emit(WInstr::LocalTee(out_v));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::I64Load(8));
        b.emit(WInstr::I32WrapI64);
        b.emit(WInstr::LocalGet(mapped));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(out_v));
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    if mid("and_then") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("and_then")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_OK));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        let cbuf = b.local(ValType::I32);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(cbuf));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.call_closure));
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    if mid("expect") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("expect")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_OK));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    if mid("ok_or") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("ok_or")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_SOME));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::LocalSet(tmp_v));
        emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, tmp_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, arg0);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    if mid("ok") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("ok")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_OK));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::LocalSet(tmp_v));
        emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, tmp_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        emit_make_none(&mut b, rt);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    if mid("err") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("err")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_ERR));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::LocalSet(tmp_v));
        emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, tmp_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        emit_make_none(&mut b, rt);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    if mid("context") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("context")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(aux));
        b.emit(WInstr::I32Const(NAME_ERR));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.val_to_str));
        b.emit(WInstr::I32Const(NAME_COLON_SP));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::Call(rt.str_concat));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.variant_field));
        b.emit(WInstr::Call(rt.val_to_str));
        b.emit(WInstr::Call(rt.str_concat));
        b.emit(WInstr::LocalSet(tmp_v));
        emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, tmp_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::Else);
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Channel methods: send, try_send, send_result, recv, recv_result, try_recv, close, is_closed, len, is_empty, capacity
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_CHANNEL));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let hdr = b.local(ValType::I32);
    let cbuf = b.local(ValType::I32);
    let cbcap = b.local(ValType::I32);
    let chead = b.local(ValType::I32);
    let clen = b.local(ValType::I32);
    let cbound = b.local(ValType::I32);
    let cclosed = b.local(ValType::I32);
    let nbuf = b.local(ValType::I32);
    let nbcap = b.local(ValType::I32);
    let ci = b.local(ValType::I32);
    let cslot = b.local(ValType::I32);
    let out_v = b.local(ValType::I64);
    let opt_v = b.local(ValType::I64);

    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalTee(hdr));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(cbuf));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(cbcap));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(chead));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::LocalSet(clen));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Load(16));
    b.emit(WInstr::LocalSet(cbound));
    b.emit(WInstr::LocalGet(hdr));
    b.emit(WInstr::I32Load(20));
    b.emit(WInstr::LocalSet(cclosed));

    let emit_push_arg0 = |b: &mut FnBuilder| {
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::LocalGet(cbcap));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cbcap));
        b.emit(WInstr::I32Const(2));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::LocalSet(nbcap));
        b.emit(WInstr::LocalGet(cbound));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtS);
        b.emit(WInstr::LocalGet(nbcap));
        b.emit(WInstr::LocalGet(cbound));
        b.emit(WInstr::I32GtU);
        b.emit(WInstr::I32And);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cbound));
        b.emit(WInstr::LocalSet(nbcap));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(nbcap));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(nbuf));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(ci));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(ci));
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(chead));
        b.emit(WInstr::LocalGet(ci));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(cbcap));
        b.emit(WInstr::I32RemU);
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(out_v));
        b.emit(WInstr::LocalGet(nbuf));
        b.emit(WInstr::LocalGet(ci));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(out_v));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(ci));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalSet(ci));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(nbuf));
        b.emit(WInstr::LocalSet(cbuf));
        b.emit(WInstr::LocalGet(nbcap));
        b.emit(WInstr::LocalSet(cbcap));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(chead));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::LocalGet(cbcap));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(8));
        b.emit(WInstr::End);

        b.emit(WInstr::LocalGet(chead));
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(cbcap));
        b.emit(WInstr::I32RemU);
        b.emit(WInstr::LocalSet(cslot));
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::LocalGet(cslot));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I64Store(0));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I32Store(12));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::I32Load(24));
        b.emit(WInstr::LocalTee(cslot));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cslot));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.ch_wake_waiters));
        b.emit(WInstr::End);
    };

    let emit_pop = |b: &mut FnBuilder| {
        b.emit(WInstr::LocalGet(cbuf));
        b.emit(WInstr::LocalGet(chead));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Mul);
        b.emit(WInstr::I32Add);
        b.emit(WInstr::I64Load(0));
        b.emit(WInstr::LocalSet(out_v));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::LocalGet(chead));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalGet(cbcap));
        b.emit(WInstr::I32RemU);
        b.emit(WInstr::I32Store(8));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Store(12));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::I32Load(28));
        b.emit(WInstr::LocalTee(cslot));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cslot));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.ch_wake_waiters));
        b.emit(WInstr::End);
    };

    let emit_err_msg = |b: &mut FnBuilder, name_id: i32| {
        b.emit(WInstr::I32Const(name_id));
        b.emit(WInstr::Call(rt.str_from_name));
        b.emit(WInstr::LocalSet(out_v));
        emit_make_variant1_local(b, rt, NAME_ERR, NAME_RESULT, out_v);
    };

    if mid("send") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("send")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cclosed));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::LocalGet(cbound));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtS);
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::LocalGet(cbound));
        b.emit(WInstr::I32GeU);
        b.emit(WInstr::I32And);
        b.emit(WInstr::I32Or);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        emit_push_arg0(&mut b);
        b.emit(WInstr::Call(rt.new_unit));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    for m in ["try_send", "send_result"] {
        if mid(m) >= 0 {
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(mid(m)));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(cclosed));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32Ne);
            b.emit(WInstr::If(BlockType::Void));
            emit_err_msg(&mut b, NAME_CH_CLOSED);
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(cbound));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32GtS);
            b.emit(WInstr::LocalGet(clen));
            b.emit(WInstr::LocalGet(cbound));
            b.emit(WInstr::I32GeU);
            b.emit(WInstr::I32And);
            b.emit(WInstr::If(BlockType::Void));
            emit_err_msg(&mut b, NAME_CH_FULL);
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
            emit_push_arg0(&mut b);
            b.emit(WInstr::Call(rt.new_unit));
            b.emit(WInstr::LocalSet(out_v));
            emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, out_v);
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }
    if mid("recv") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("recv")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        emit_pop(&mut b);
        b.emit(WInstr::LocalGet(out_v));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("recv_result") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("recv_result")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cclosed));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        emit_err_msg(&mut b, NAME_CH_CLOSED);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        emit_pop(&mut b);
        emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, out_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("try_recv") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("try_recv")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cclosed));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        emit_err_msg(&mut b, NAME_CH_CLOSED);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        emit_make_none(&mut b, rt);
        b.emit(WInstr::LocalSet(opt_v));
        emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, opt_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        emit_pop(&mut b);
        emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, out_v);
        b.emit(WInstr::LocalSet(opt_v));
        emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, opt_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("close") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("close")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Store(20));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::I32Load(24));
        b.emit(WInstr::LocalTee(cslot));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cslot));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.ch_wake_waiters));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::I32Load(28));
        b.emit(WInstr::LocalTee(cslot));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cslot));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::Call(rt.ch_wake_waiters));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(cclosed));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("recv_async") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("recv_async")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let fhdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(4));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("send_async") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("send_async")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let fhdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(5));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I64Store(8));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(hdr));
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("is_closed") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("is_closed")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cclosed));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("len") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("len")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("is_empty") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("is_empty")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(clen));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("capacity") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("capacity")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cbound));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32GtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(cbound));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::LocalSet(out_v));
        emit_make_variant1_local(&mut b, rt, NAME_SOME, NAME_OPTION, out_v);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        emit_make_none(&mut b, rt);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // TaskScope methods: spawn, cancel, is_cancelled, token, active_tasks
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_TASK_SCOPE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let shdr = b.local(ValType::I32);
    let tok_p = b.local(ValType::I32);
    let cur_p = b.local(ValType::I32);
    let was_c = b.local(ValType::I32);
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalTee(shdr));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(tok_p));

    if mid("spawn") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("spawn")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Load(4));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.call_closure));
        b.emit(WInstr::Call(rt.new_task));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("cancel") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("cancel")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(tok_p));
        b.emit(WInstr::Call(rt.tok_cancel));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("is_cancelled") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("is_cancelled")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(was_c));
        b.emit(WInstr::LocalGet(tok_p));
        b.emit(WInstr::LocalSet(cur_p));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(cur_p));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(cur_p));
        b.emit(WInstr::I32Load(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::LocalSet(was_c));
        b.emit(WInstr::Br(2));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(cur_p));
        b.emit(WInstr::I32Load(4));
        b.emit(WInstr::LocalSet(cur_p));
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(was_c));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("token") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("token")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(TAG_CANCEL_TOKEN));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(tok_p));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("active_tasks") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("active_tasks")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(shdr));
        b.emit(WInstr::I32Load(8));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // CancellationToken methods: cancel, is_cancelled, check, child, run
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_CANCEL_TOKEN));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let thdr = b.local(ValType::I32);
    let tcur = b.local(ValType::I32);
    let tc = b.local(ValType::I32);
    let nhdr = b.local(ValType::I32);
    let prev_t = b.local(ValType::I32);
    let r_v = b.local(ValType::I64);
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(thdr));

    if mid("cancel") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("cancel")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::Call(rt.tok_cancel));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    for cm in ["is_cancelled", "check"] {
        if mid(cm) >= 0 {
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(mid(cm)));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::LocalSet(tc));
            b.emit(WInstr::LocalGet(thdr));
            b.emit(WInstr::LocalSet(tcur));
            b.emit(WInstr::Block(BlockType::Void));
            b.emit(WInstr::Loop(BlockType::Void));
            b.emit(WInstr::LocalGet(tcur));
            b.emit(WInstr::I32Eqz);
            b.emit(WInstr::BrIf(1));
            b.emit(WInstr::LocalGet(tcur));
            b.emit(WInstr::I32Load(0));
            b.emit(WInstr::I32Const(0));
            b.emit(WInstr::I32Ne);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::I32Const(1));
            b.emit(WInstr::LocalSet(tc));
            b.emit(WInstr::Br(2));
            b.emit(WInstr::End);
            b.emit(WInstr::LocalGet(tcur));
            b.emit(WInstr::I32Load(4));
            b.emit(WInstr::LocalSet(tcur));
            b.emit(WInstr::Br(0));
            b.emit(WInstr::End);
            b.emit(WInstr::End);
            if cm == "is_cancelled" {
                b.emit(WInstr::LocalGet(tc));
                b.emit(WInstr::Call(rt.new_bool));
                b.emit(WInstr::Return);
            } else {
                b.emit(WInstr::LocalGet(tc));
                b.emit(WInstr::If(BlockType::Void));
                b.emit(WInstr::I32Const(NAME_CANCELLED));
                b.emit(WInstr::Call(rt.str_from_name));
                b.emit(WInstr::LocalSet(r_v));
                emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, r_v);
                b.emit(WInstr::Return);
                b.emit(WInstr::End);
                b.emit(WInstr::Call(rt.new_unit));
                b.emit(WInstr::LocalSet(r_v));
                emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, r_v);
                b.emit(WInstr::Return);
            }
            b.emit(WInstr::End);
        }
    }
    if mid("child") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("child")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let cvec = b.local(ValType::I32);
        b.emit(WInstr::I32Const(16));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(nhdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(nhdr));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::LocalGet(nhdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(8));
        b.emit(WInstr::LocalGet(nhdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(12));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::I32Load(12));
        b.emit(WInstr::LocalTee(cvec));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(12));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalSet(cvec));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::LocalGet(cvec));
        b.emit(WInstr::I32Store(12));
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(cvec));
        b.emit(WInstr::LocalGet(nhdr));
        b.emit(WInstr::Call(rt.vec32_push_uniq));
        b.emit(WInstr::I32Const(TAG_CANCEL_TOKEN));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(nhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("cancelled_async") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("cancelled_async")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let fhdr = b.local(ValType::I32);
        b.emit(WInstr::I32Const(48));
        b.emit(WInstr::Call(rt.alloc));
        b.emit(WInstr::LocalTee(fhdr));
        b.emit(WInstr::I32Const(10));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::I32Store(32));
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::I64Const(0));
        b.emit(WInstr::Call(rt.new_val));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("run") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("run")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::I32Load(0));
        b.emit(WInstr::LocalSet(prev_t));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::Call(rt.call_closure));
        b.emit(WInstr::LocalSet(r_v));
        b.emit(WInstr::I32Const(8));
        b.emit(WInstr::LocalGet(prev_t));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(r_v));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Future methods: poll, cancel, is_cancelled
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_FUTURE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let fhdr = b.local(ValType::I32);
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(fhdr));
    if mid("poll") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("poll")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_WAKER));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.poll_future));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("cancel") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("cancel")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::Call(rt.cancel_future));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("is_cancelled") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("is_cancelled")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(fhdr));
        b.emit(WInstr::I32Load(4));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32And);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // FutureExecutor methods: spawn, block_on, step, run_until_idle, pending_count, ready_count
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_EXECUTOR));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let ehdr = b.local(ValType::I32);
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(ehdr));
    if mid("spawn") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("spawn")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.exec_spawn));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("block_on") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("block_on")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        load_tag(&mut b, arg0);
        b.emit(WInstr::I32Const(TAG_FUTURE));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::LocalGet(arg0));
        b.emit(WInstr::Call(rt.exec_block_on));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("step") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("step")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::Call(rt.exec_step));
        b.emit(WInstr::Call(rt.new_bool));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("run_until_idle") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("run_until_idle")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        let steps = b.local(ValType::I32);
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::LocalSet(steps));
        b.emit(WInstr::Block(BlockType::Void));
        b.emit(WInstr::Loop(BlockType::Void));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::Call(rt.exec_step));
        b.emit(WInstr::I32Eqz);
        b.emit(WInstr::BrIf(1));
        b.emit(WInstr::LocalGet(steps));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Add);
        b.emit(WInstr::LocalTee(steps));
        b.emit(WInstr::I32Const(5_000_000));
        b.emit(WInstr::I32GtS);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::Unreachable);
        b.emit(WInstr::End);
        b.emit(WInstr::Br(0));
        b.emit(WInstr::End);
        b.emit(WInstr::End);
        b.emit(WInstr::LocalGet(steps));
        b.emit(WInstr::I64ExtendI32S);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("pending_count") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("pending_count")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::I32Load(8));
        b.emit(WInstr::I64ExtendI32S);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    if mid("ready_count") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("ready_count")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(ehdr));
        b.emit(WInstr::I32Load(4));
        b.emit(WInstr::I32Load(4));
        b.emit(WInstr::I64ExtendI32S);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Waker methods: wake, wake_by_ref, wake_count
    b.emit(WInstr::LocalGet(tag));
    b.emit(WInstr::I32Const(TAG_WAKER));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    let whdr = b.local(ValType::I32);
    load_pa(&mut b, 0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(whdr));
    for wm in ["wake", "wake_by_ref"] {
        if mid(wm) >= 0 {
            b.emit(WInstr::LocalGet(1));
            b.emit(WInstr::I32Const(mid(wm)));
            b.emit(WInstr::I32Eq);
            b.emit(WInstr::If(BlockType::Void));
            b.emit(WInstr::LocalGet(whdr));
            b.emit(WInstr::Call(rt.waker_wake));
            b.emit(WInstr::Drop);
            b.emit(WInstr::Call(rt.new_unit));
            b.emit(WInstr::Return);
            b.emit(WInstr::End);
        }
    }
    if mid("wake_count") >= 0 {
        b.emit(WInstr::LocalGet(1));
        b.emit(WInstr::I32Const(mid("wake_count")));
        b.emit(WInstr::I32Eq);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(whdr));
        b.emit(WInstr::I32Load(0));
        b.emit(WInstr::I64ExtendI32U);
        b.emit(WInstr::Call(rt.new_int));
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
    }
    b.emit(WInstr::End);

    // Same contract as `__rt_call_builtin`: an unimplemented method traps.
    b.emit(WInstr::Unreachable);
    b.build("__rt_call_method", None, Some(ValType::I64))
}

fn emit_make_none(b: &mut FnBuilder, rt: &RtIndices) {
    b.emit(WInstr::I32Const(NAME_NONE));
    b.emit(WInstr::I32Const(NAME_OPTION));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.new_variant));
}

fn emit_make_variant1_local(
    b: &mut FnBuilder,
    rt: &RtIndices,
    variant_id: i32,
    choice_id: i32,
    val_local: u32,
) {
    let out_v = b.local(ValType::I64);
    b.emit(WInstr::I32Const(variant_id));
    b.emit(WInstr::I32Const(choice_id));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_variant));
    b.emit(WInstr::LocalTee(out_v));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalGet(val_local));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(out_v));
}

fn emit_make_pair_tuple(b: &mut FnBuilder, rt: &RtIndices, first_local: u32, second_local: u32) {
    let tv = b.local(ValType::I64);
    let tptr = b.local(ValType::I32);
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::Call(rt.new_tuple));
    b.emit(WInstr::LocalTee(tv));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(tptr));
    b.emit(WInstr::LocalGet(tptr));
    b.emit(WInstr::LocalGet(first_local));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(tptr));
    b.emit(WInstr::LocalGet(second_local));
    b.emit(WInstr::I64Store(8));
    b.emit(WInstr::LocalGet(tv));
}

fn emit_trim_trailing_slashes(b: &mut FnBuilder, sp_local: u32, len_local: u32) {
    let ch = b.local(ValType::I32);
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(len_local));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(sp_local));
    b.emit(WInstr::LocalGet(len_local));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'/' as i32));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'\\' as i32));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::I32And);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(len_local));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(len_local));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
}

fn emit_find_last_slash(
    b: &mut FnBuilder,
    sp_local: u32,
    len_local: u32,
    out_slash: u32,
    idx_local: u32,
) {
    let ch = b.local(ValType::I32);
    b.emit(WInstr::I32Const(-1));
    b.emit(WInstr::LocalSet(out_slash));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(idx_local));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(idx_local));
    b.emit(WInstr::LocalGet(len_local));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(sp_local));
    b.emit(WInstr::LocalGet(idx_local));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Const(b'/' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(b'\\' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(idx_local));
    b.emit(WInstr::LocalSet(out_slash));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(idx_local));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx_local));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
}

fn emit_write_norm_bytes(
    b: &mut FnBuilder,
    src_local: u32,
    len_local: u32,
    dst_local: u32,
    idx_local: u32,
    ch_local: u32,
) {
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(idx_local));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(idx_local));
    b.emit(WInstr::LocalGet(len_local));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(src_local));
    b.emit(WInstr::LocalGet(idx_local));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(ch_local));
    b.emit(WInstr::I32Const(b'\\' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(b'/' as i32));
    b.emit(WInstr::LocalSet(ch_local));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(dst_local));
    b.emit(WInstr::LocalGet(idx_local));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(ch_local));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(idx_local));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(idx_local));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
}

fn emit_copy_norm_path_str(b: &mut FnBuilder, rt: &RtIndices, src_local: u32, len_local: u32) {
    let outp = b.local(ValType::I32);
    let idx = b.local(ValType::I32);
    let ch = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(len_local));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(outp));
    emit_write_norm_bytes(b, src_local, len_local, outp, idx, ch);
    b.emit(WInstr::LocalGet(outp));
    b.emit(WInstr::LocalGet(len_local));
    b.emit(WInstr::Call(rt.new_str_static));
}

fn emit_single_char_str(b: &mut FnBuilder, rt: &RtIndices, byte_val: i32) {
    let p = b.local(ValType::I32);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(p));
    b.emit(WInstr::I32Const(byte_val));
    b.emit(WInstr::I32Store8(0));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.new_str_static));
}

/// Emits the body of `sys::read_line(prompt)` / `sys::read_line_opt(prompt)`.
///
/// The host import writes at most 4096 bytes of one line into a scratch buffer
/// and returns the byte count, or a negative value when the input stream is
/// exhausted. `sys::read_line` maps EOF to the empty string (compatibility),
/// while `sys::read_line_opt` returns `None`; both strip trailing CR/LF.
fn emit_read_line_body(b: &mut FnBuilder, rt: &RtIndices, imp_idx: u32, arg0: u32, opt: bool) {
    let p = b.local(ValType::I32);
    let l = b.local(ValType::I32);
    let out_ptr = b.local(ValType::I32);
    let nread = b.local(ValType::I32);
    let raw = b.local(ValType::I32);
    let tmp = b.local(ValType::I32);
    let s = b.local(ValType::I64);

    load_pa(b, arg0);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(p));
    load_aux(b, arg0);
    b.emit(WInstr::LocalSet(l));
    b.emit(WInstr::I32Const(4096));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(out_ptr));
    b.emit(WInstr::LocalGet(p));
    b.emit(WInstr::LocalGet(l));
    b.emit(WInstr::LocalGet(out_ptr));
    b.emit(WInstr::I32Const(4096));
    b.emit(WInstr::Call(imp_idx));
    b.emit(WInstr::LocalSet(raw));

    // nread = max(raw, 0)
    b.emit(WInstr::LocalGet(raw));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32LtS);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(raw));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalSet(nread));

    // Clamp to the buffer capacity.
    b.emit(WInstr::LocalGet(nread));
    b.emit(WInstr::I32Const(4096));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(4096));
    b.emit(WInstr::LocalSet(nread));
    b.emit(WInstr::End);

    // Strip trailing CR/LF.
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(nread));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(out_ptr));
    b.emit(WInstr::LocalGet(nread));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load8U(0));
    b.emit(WInstr::LocalTee(tmp));
    b.emit(WInstr::I32Const(b'\n' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::LocalGet(tmp));
    b.emit(WInstr::I32Const(b'\r' as i32));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(nread));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(nread));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(out_ptr));
    b.emit(WInstr::LocalGet(nread));
    b.emit(WInstr::Call(rt.new_str_copy));
    b.emit(WInstr::LocalSet(s));

    if opt {
        b.emit(WInstr::LocalGet(raw));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32LtS);
        b.emit(WInstr::If(BlockType::Void));
        emit_make_none(b, rt);
        b.emit(WInstr::Return);
        b.emit(WInstr::End);
        emit_make_variant1_local(b, rt, NAME_SOME, NAME_OPTION, s);
        b.emit(WInstr::Return);
    } else {
        b.emit(WInstr::LocalGet(s));
        b.emit(WInstr::Return);
    }
}

fn emit_make_poll_ready(b: &mut FnBuilder, rt: &RtIndices, val_local: u32) {
    emit_make_variant1_local(b, rt, NAME_READY, NAME_POLL, val_local);
}

fn emit_make_poll_pending(b: &mut FnBuilder, rt: &RtIndices) {
    b.emit(WInstr::I32Const(NAME_PENDING));
    b.emit(WInstr::I32Const(NAME_POLL));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.new_variant));
}

fn build_vec32_push_uniq(rt: &RtIndices) -> WasmFunc {
    // (vptr: i32, elem: i32) -> ()
    // vptr layout: [0]=len, [4]=cap, [8]=buf
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let len = b.local(ValType::I32);
    let cap = b.local(ValType::I32);
    let buf = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    let ncap = b.local(ValType::I32);
    let nbuf = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(len));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(cap));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(buf));

    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalTee(ncap));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(nbuf));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(nbuf));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.memcpy));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(nbuf));
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(ncap));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));
    b.build("__rt_vec32_push_uniq", None, None)
}

fn build_vec32_remove() -> WasmFunc {
    // (vptr: i32, elem: i32) -> ()
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let len = b.local(ValType::I32);
    let buf = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    let w = b.local(ValType::I32);
    let cur = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(len));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(w));

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(cur));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(w));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(cur));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(w));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(w));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(w));
    b.emit(WInstr::I32Store(0));
    b.build("__rt_vec32_remove", None, None)
}

fn build_q32_push(rt: &RtIndices) -> WasmFunc {
    // (qptr: i32, elem: i32) -> ()
    // qptr layout (16B): [0]=head, [4]=len, [8]=cap, [12]=buf
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let head = b.local(ValType::I32);
    let len = b.local(ValType::I32);
    let cap = b.local(ValType::I32);
    let buf = b.local(ValType::I32);
    let ncap = b.local(ValType::I32);
    let nbuf = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    let slot = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(head));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(len));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(cap));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::LocalSet(buf));

    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Val(ValType::I32)));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalTee(ncap));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(nbuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(nbuf));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(head));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32RemU);
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(head));
    b.emit(WInstr::LocalGet(ncap));
    b.emit(WInstr::LocalSet(cap));
    b.emit(WInstr::LocalGet(nbuf));
    b.emit(WInstr::LocalSet(buf));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::I32Store(12));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(head));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32RemU);
    b.emit(WInstr::LocalSet(slot));
    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(4));
    b.build("__rt_q32_push", None, None)
}

fn build_q32_pop() -> WasmFunc {
    // (qptr: i32) -> elem: i32 (0 if empty)
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let head = b.local(ValType::I32);
    let len = b.local(ValType::I32);
    let cap = b.local(ValType::I32);
    let buf = b.local(ValType::I32);
    let elem = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalTee(len));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(head));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(cap));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::LocalSet(buf));

    b.emit(WInstr::LocalGet(buf));
    b.emit(WInstr::LocalGet(head));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(elem));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(head));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(cap));
    b.emit(WInstr::I32RemU);
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(len));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Store(4));

    b.emit(WInstr::LocalGet(elem));
    b.build("__rt_q32_pop", None, Some(ValType::I32))
}

fn build_reactive_get(rt: &RtIndices) -> WasmFunc {
    // (sig_ptr: i32) -> val: i64
    // SigHdr (40B): [0..8]=cached_val, [8..16]=fn_val, [16]=kind(0=cell,1=derive,2=computed),
    // [20]=flags(1=dirty,2=evaluating,4=disposed), [24]=explicit_dep, [28]=deps_vec, [32]=subs_vec
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let top = b.local(ValType::I32);
    let flags = b.local(ValType::I32);
    let kind = b.local(ValType::I32);
    let rvec = b.local(ValType::I32);
    let frame = b.local(ValType::I32);
    let abuf = b.local(ValType::I32);
    let dep_v = b.local(ValType::I64);
    let new_v = b.local(ValType::I64);
    let old_deps = b.local(ValType::I32);
    let dlen = b.local(ValType::I32);
    let dbuf = b.local(ValType::I32);
    let di = b.local(ValType::I32);
    let ds = b.local(ValType::I32);
    let dsubs = b.local(ValType::I32);

    b.emit(WInstr::GlobalGet(1));
    b.emit(WInstr::LocalTee(top));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(top));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.vec32_push_uniq));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(20));
    b.emit(WInstr::LocalTee(flags));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(16));
    b.emit(WInstr::LocalTee(kind));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(20));

    b.emit(WInstr::I32Const(12));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(rvec));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(frame));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(frame));
    b.emit(WInstr::LocalGet(rvec));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(frame));
    b.emit(WInstr::GlobalGet(1));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::LocalGet(frame));
    b.emit(WInstr::GlobalSet(1));

    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(24));
    b.emit(WInstr::Call(rt.reactive_get));
    b.emit(WInstr::LocalSet(dep_v));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(abuf));
    b.emit(WInstr::LocalGet(dep_v));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::LocalGet(abuf));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.call_closure));
    b.emit(WInstr::LocalSet(new_v));
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.call_closure));
    b.emit(WInstr::LocalSet(new_v));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(frame));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::GlobalSet(1));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(20));
    b.emit(WInstr::LocalTee(flags));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(-4));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Store(20));

    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(rvec));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(24));
    b.emit(WInstr::Call(rt.vec32_push_uniq));
    b.emit(WInstr::End);

    // Unsubscribe from old_deps
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(28));
    b.emit(WInstr::LocalTee(old_deps));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(old_deps));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(dlen));
    b.emit(WInstr::LocalGet(old_deps));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(dbuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(di));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(di));
    b.emit(WInstr::LocalGet(dlen));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(dbuf));
    b.emit(WInstr::LocalGet(di));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(ds));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(dsubs));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(dsubs));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.vec32_remove));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(di));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(di));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // Store rvec as new deps_vec and subscribe to each new dep
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(rvec));
    b.emit(WInstr::I32Store(28));
    b.emit(WInstr::LocalGet(rvec));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(dlen));
    b.emit(WInstr::LocalGet(rvec));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(dbuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(di));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(di));
    b.emit(WInstr::LocalGet(dlen));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(dbuf));
    b.emit(WInstr::LocalGet(di));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(ds));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(dsubs));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(12));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(dsubs));
    b.emit(WInstr::LocalGet(ds));
    b.emit(WInstr::LocalGet(dsubs));
    b.emit(WInstr::I32Store(32));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(dsubs));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.vec32_push_uniq));
    b.emit(WInstr::LocalGet(di));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(di));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(new_v));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(new_v));
    b.build("__rt_reactive_get", None, Some(ValType::I64))
}

fn build_reactive_invalidate(rt: &RtIndices) -> WasmFunc {
    // (sig_ptr: i32) -> ()
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let wl = b.local(ValType::I32);
    let svec = b.local(ValType::I32);
    let slen = b.local(ValType::I32);
    let sbuf = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    let wlen = b.local(ValType::I32);
    let cur = b.local(ValType::I32);
    let flags = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(svec));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::I32Const(12));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(wl));

    b.emit(WInstr::LocalGet(svec));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(slen));
    b.emit(WInstr::LocalGet(svec));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(sbuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(slen));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(wl));
    b.emit(WInstr::LocalGet(sbuf));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::Call(rt.vec32_push_uniq));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(wl));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(wlen));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(wlen));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(wlen));
    b.emit(WInstr::LocalGet(wl));
    b.emit(WInstr::LocalGet(wlen));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(wl));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalGet(wlen));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(cur));
    b.emit(WInstr::I32Load(20));
    b.emit(WInstr::LocalTee(flags));
    b.emit(WInstr::I32Const(5));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cur));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(20));
    b.emit(WInstr::LocalGet(cur));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(svec));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(svec));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(slen));
    b.emit(WInstr::LocalGet(svec));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(sbuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(slen));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(wl));
    b.emit(WInstr::LocalGet(sbuf));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::Call(rt.vec32_push_uniq));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.build("__rt_reactive_invalidate", None, None)
}

fn build_waker_wake(rt: &RtIndices) -> WasmFunc {
    // (whdr: i32) -> i32 (1 if live wake / noop, 0 if dead/cancelled task)
    // whdr (16B): [0]=wake_count, [4]=exec_hdr, [8]=task_hdr, [12]=alive
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let ehdr = b.local(ValType::I32);
    let thdr = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(0));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalTee(ehdr));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalTee(thdr));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::I32Or);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::LocalGet(ehdr));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::Call(rt.q32_push));
    b.emit(WInstr::End);

    b.emit(WInstr::I32Const(1));
    b.build("__rt_waker_wake", None, Some(ValType::I32))
}

fn build_ch_wake_waiters(rt: &RtIndices) -> WasmFunc {
    // (qptr: i32, wake_all: i32) -> ()
    // qptr holds wentry pointers: [0]=whdr, [4]=fut_hdr
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I32]);
    let wentry = b.local(ValType::I32);
    let whdr = b.local(ValType::I32);
    let fhdr = b.local(ValType::I32);
    let did = b.local(ValType::I32);

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.q32_pop));
    b.emit(WInstr::LocalTee(wentry));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(whdr));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalTee(fhdr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(fhdr));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Br(2));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::Call(rt.waker_wake));
    b.emit(WInstr::LocalSet(did));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::LocalGet(did));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.build("__rt_ch_wake_waiters", None, None)
}

fn build_tok_is_cancelled() -> WasmFunc {
    // (tok_hdr: i32) -> i32 (1 or 0)
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let cur = b.local(ValType::I32);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalSet(cur));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(cur));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(cur));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(cur));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(cur));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(0));
    b.build("__rt_tok_is_cancelled", None, Some(ValType::I32))
}

fn build_tok_cancel(rt: &RtIndices) -> WasmFunc {
    // (tok_hdr: i32) -> i32 (was_uncancelled)
    // tok_hdr (16B): [0]=cancelled, [4]=parent, [8]=waiters_vec32, [12]=children_vec32
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let was = b.local(ValType::I32);
    let wl = b.local(ValType::I32);
    let wlen = b.local(ValType::I32);
    let cur = b.local(ValType::I32);
    let wvec = b.local(ValType::I32);
    let cvec = b.local(ValType::I32);
    let vlen = b.local(ValType::I32);
    let vbuf = b.local(ValType::I32);
    let vi = b.local(ValType::I32);
    let wentry = b.local(ValType::I32);
    let fhdr = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::LocalSet(was));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(0));

    b.emit(WInstr::I32Const(12));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(wl));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.vec32_push_uniq));

    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(wl));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(wlen));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(wlen));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::LocalSet(wlen));
    b.emit(WInstr::LocalGet(wl));
    b.emit(WInstr::LocalGet(wlen));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(wl));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalGet(wlen));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(cur));

    b.emit(WInstr::LocalGet(cur));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalTee(wvec));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(wvec));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(vlen));
    b.emit(WInstr::LocalGet(wvec));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(vbuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(vi));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(vi));
    b.emit(WInstr::LocalGet(vlen));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(vbuf));
    b.emit(WInstr::LocalGet(vi));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalTee(wentry));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalTee(fhdr));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::Call(rt.waker_wake));
    b.emit(WInstr::Drop);
    b.emit(WInstr::Else);
    b.emit(WInstr::LocalGet(fhdr));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::Call(rt.waker_wake));
    b.emit(WInstr::Drop);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(vi));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(vi));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(wvec));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(cur));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::LocalTee(cvec));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cvec));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(vlen));
    b.emit(WInstr::LocalGet(cvec));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(vbuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(vi));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(vi));
    b.emit(WInstr::LocalGet(vlen));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(wl));
    b.emit(WInstr::LocalGet(vbuf));
    b.emit(WInstr::LocalGet(vi));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::Call(rt.vec32_push_uniq));
    b.emit(WInstr::LocalGet(vi));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(vi));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(was));
    b.build("__rt_tok_cancel", None, Some(ValType::I32))
}

fn build_cancel_future(rt: &RtIndices) -> WasmFunc {
    // (fut_hdr: i32) -> i32 (was_uncancelled)
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let flags = b.local(ValType::I32);
    let was = b.local(ValType::I32);
    let kind = b.local(ValType::I32);
    let slist = b.local(ValType::I64);
    let child_v = b.local(ValType::I64);
    let pair = b.local(ValType::I32);
    let ja = b.local(ValType::I32);
    let cnt = b.local(ValType::I32);
    let ebuf = b.local(ValType::I32);
    let i = b.local(ValType::I32);
    let slot = b.local(ValType::I32);
    let thdr = b.local(ValType::I32);
    let ehdr = b.local(ValType::I32);
    let whdr = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalTee(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::LocalSet(was));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(kind));

    // 0: StateMachine -> cancel active child future at state[2] if TAG_FUTURE
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(16));
    b.emit(WInstr::LocalSet(slist));
    load_tag(&mut b, slist);
    b.emit(WInstr::I32Const(TAG_LIST));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    load_aux(&mut b, slist);
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    load_pa(&mut b, slist);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I64Load(16));
    b.emit(WInstr::LocalSet(child_v));
    load_tag(&mut b, child_v);
    b.emit(WInstr::I32Const(TAG_FUTURE));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    load_pa(&mut b, child_v);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // 9: WithCancel -> cancel inner
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(9));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::End);

    // 6: JoinPair
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(6));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(pair));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::LocalGet(pair));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::End);

    // 8: SelectPair
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(36));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::End);

    // 7: JoinAll
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(7));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(ja));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(cnt));
    b.emit(WInstr::LocalGet(ja));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(ebuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::LocalGet(cnt));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(ebuf));
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::LocalGet(i));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(i));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    // 11: JoinTask
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(11));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalSet(slot));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(36));
    b.emit(WInstr::LocalSet(thdr));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(12));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(12));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::LocalTee(ehdr));
    b.emit(WInstr::LocalGet(ehdr));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalTee(whdr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::Call(rt.waker_wake));
    b.emit(WInstr::Drop);
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(was));
    b.build("__rt_cancel_future", None, Some(ValType::I32))
}

fn build_poll_future(rt: &RtIndices) -> WasmFunc {
    // (fut_hdr: i32, waker_val: i64) -> poll_val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I64]);
    let flags = b.local(ValType::I32);
    let kind = b.local(ValType::I32);
    let cbuf = b.local(ValType::I32);
    let res = b.local(ValType::I64);
    let tmp_v = b.local(ValType::I64);
    let ch = b.local(ValType::I32);
    let cbufp = b.local(ValType::I32);
    let cbcap = b.local(ValType::I32);
    let chead = b.local(ValType::I32);
    let clen = b.local(ValType::I32);
    let cbound = b.local(ValType::I32);
    let cclosed = b.local(ValType::I32);
    let nbcap = b.local(ValType::I32);
    let nbuf = b.local(ValType::I32);
    let ci = b.local(ValType::I32);
    let q = b.local(ValType::I32);
    let wentry = b.local(ValType::I32);
    let whdr = b.local(ValType::I32);
    let pair = b.local(ValType::I32);
    let mask = b.local(ValType::I32);
    let tv = b.local(ValType::I64);
    let tptr = b.local(ValType::I32);
    let ja = b.local(ValType::I32);
    let cnt = b.local(ValType::I32);
    let ebuf = b.local(ValType::I32);
    let ep = b.local(ValType::I32);
    let alldone = b.local(ValType::I32);
    let outl = b.local(ValType::I64);
    let tok = b.local(ValType::I32);
    let inner = b.local(ValType::I32);
    let wvec = b.local(ValType::I32);
    let slot = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalTee(flags));
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);

    load_pa(&mut b, 1);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(whdr));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(kind));

    // 0: StateMachine
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(cbuf));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(16));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(cbuf));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64Store(8));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::LocalGet(cbuf));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::Call(rt.call_closure));
    b.emit(WInstr::LocalTee(res));
    b.emit(WInstr::I32Const(NAME_READY));
    b.emit(WInstr::Call(rt.is_variant));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 1: YieldNow
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::Call(rt.waker_wake));
    b.emit(WInstr::Drop);
    emit_make_poll_pending(&mut b, rt);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::Call(rt.new_unit));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_poll_ready(&mut b, rt, tmp_v);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 2: ReadyVal
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_poll_ready(&mut b, rt, tmp_v);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 3: CustomPoll
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(cbuf));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::LocalGet(cbuf));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Call(rt.call_closure));
    b.emit(WInstr::LocalTee(res));
    b.emit(WInstr::I32Const(NAME_READY));
    b.emit(WInstr::Call(rt.is_variant));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 4: ChannelRecv
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(4));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::LocalTee(clen));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(cbufp));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(cbcap));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(chead));
    b.emit(WInstr::LocalGet(cbufp));
    b.emit(WInstr::LocalGet(chead));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::LocalSet(tmp_v));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::LocalGet(chead));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(cbcap));
    b.emit(WInstr::I32RemU);
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::LocalGet(clen));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Store(12));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(28));
    b.emit(WInstr::LocalTee(q));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.ch_wake_waiters));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, tmp_v);
    b.emit(WInstr::LocalSet(res));
    emit_make_poll_ready(&mut b, rt, res);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(20));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::I32Const(NAME_CH_CLOSED));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, tmp_v);
    b.emit(WInstr::LocalSet(res));
    emit_make_poll_ready(&mut b, rt, res);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(24));
    b.emit(WInstr::LocalTee(q));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(q));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Store(24));
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(wentry));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::Call(rt.q32_push));
    emit_make_poll_pending(&mut b, rt);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 5: ChannelSend
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(5));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(ch));
    b.emit(WInstr::I32Load(20));
    b.emit(WInstr::LocalSet(cclosed));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::LocalSet(clen));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(16));
    b.emit(WInstr::LocalSet(cbound));
    b.emit(WInstr::LocalGet(cclosed));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::I32Const(NAME_CH_CLOSED));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, tmp_v);
    b.emit(WInstr::LocalSet(res));
    emit_make_poll_ready(&mut b, rt, res);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(cbound));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtS);
    b.emit(WInstr::LocalGet(clen));
    b.emit(WInstr::LocalGet(cbound));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(28));
    b.emit(WInstr::LocalTee(q));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(q));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Store(28));
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(wentry));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::Call(rt.q32_push));
    emit_make_poll_pending(&mut b, rt);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Push into ring buffer (growing if needed)
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(cbufp));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(cbcap));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalSet(chead));
    b.emit(WInstr::LocalGet(clen));
    b.emit(WInstr::LocalGet(cbcap));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cbcap));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::LocalSet(nbcap));
    b.emit(WInstr::LocalGet(cbound));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32GtS);
    b.emit(WInstr::LocalGet(nbcap));
    b.emit(WInstr::LocalGet(cbound));
    b.emit(WInstr::I32GtU);
    b.emit(WInstr::I32And);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cbound));
    b.emit(WInstr::LocalSet(nbcap));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(nbcap));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(nbuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(ci));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::LocalGet(clen));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(nbuf));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(cbufp));
    b.emit(WInstr::LocalGet(chead));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(cbcap));
    b.emit(WInstr::I32RemU);
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(0));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(ci));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(nbuf));
    b.emit(WInstr::LocalSet(cbufp));
    b.emit(WInstr::LocalGet(nbcap));
    b.emit(WInstr::LocalSet(cbcap));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(chead));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::LocalGet(cbufp));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::LocalGet(cbcap));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(cbufp));
    b.emit(WInstr::LocalGet(chead));
    b.emit(WInstr::LocalGet(clen));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(cbcap));
    b.emit(WInstr::I32RemU);
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::LocalGet(clen));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(12));
    b.emit(WInstr::LocalGet(ch));
    b.emit(WInstr::I32Load(24));
    b.emit(WInstr::LocalTee(q));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(q));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.ch_wake_waiters));
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::Call(rt.new_unit));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, tmp_v);
    b.emit(WInstr::LocalSet(res));
    emit_make_poll_ready(&mut b, rt, res);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 6: JoinPair ([0]=a_hdr, [4]=b_hdr, [8]=done_mask, [16]=res_a, [24]=res_b)
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(6));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(pair));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalTee(mask));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pair));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.poll_future));
    b.emit(WInstr::LocalTee(res));
    b.emit(WInstr::I32Const(NAME_READY));
    b.emit(WInstr::Call(rt.is_variant));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pair));
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.variant_field));
    b.emit(WInstr::I64Store(16));
    b.emit(WInstr::LocalGet(mask));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalTee(mask));
    b.emit(WInstr::LocalSet(ci));
    b.emit(WInstr::LocalGet(pair));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(mask));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pair));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.poll_future));
    b.emit(WInstr::LocalTee(res));
    b.emit(WInstr::I32Const(NAME_READY));
    b.emit(WInstr::Call(rt.is_variant));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(pair));
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.variant_field));
    b.emit(WInstr::I64Store(24));
    b.emit(WInstr::LocalGet(mask));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::LocalSet(mask));
    b.emit(WInstr::LocalGet(pair));
    b.emit(WInstr::LocalGet(mask));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(mask));
    b.emit(WInstr::I32Const(3));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::Call(rt.new_tuple));
    b.emit(WInstr::LocalTee(tv));
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Store(4));
    load_pa(&mut b, tv);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalTee(tptr));
    b.emit(WInstr::LocalGet(pair));
    b.emit(WInstr::I64Load(16));
    b.emit(WInstr::I64Store(0));
    b.emit(WInstr::LocalGet(tptr));
    b.emit(WInstr::LocalGet(pair));
    b.emit(WInstr::I64Load(24));
    b.emit(WInstr::I64Store(8));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    emit_make_poll_ready(&mut b, rt, tv);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    emit_make_poll_pending(&mut b, rt);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 7: JoinAll ([0]=cnt, [4]=elems_buf of [0]=fut_hdr, [4]=done, [8..16]=res)
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(7));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(ja));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(cnt));
    b.emit(WInstr::LocalGet(ja));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(ebuf));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(ci));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::LocalSet(alldone));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::LocalGet(cnt));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(ebuf));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(ep));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ep));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.poll_future));
    b.emit(WInstr::LocalTee(res));
    b.emit(WInstr::I32Const(NAME_READY));
    b.emit(WInstr::Call(rt.is_variant));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(ep));
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.variant_field));
    b.emit(WInstr::I64Store(8));
    b.emit(WInstr::LocalGet(ep));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::Else);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(alldone));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(ci));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(alldone));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(cnt));
    b.emit(WInstr::Call(rt.new_list));
    b.emit(WInstr::LocalSet(outl));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(ci));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::LocalGet(cnt));
    b.emit(WInstr::I32GeU);
    b.emit(WInstr::BrIf(1));
    b.emit(WInstr::LocalGet(outl));
    b.emit(WInstr::LocalGet(ebuf));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::I32Mul);
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I64Load(8));
    b.emit(WInstr::Call(rt.list_push));
    b.emit(WInstr::LocalGet(ci));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalSet(ci));
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    emit_make_poll_ready(&mut b, rt, outl);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    emit_make_poll_pending(&mut b, rt);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 8: SelectPair
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.poll_future));
    b.emit(WInstr::LocalTee(res));
    b.emit(WInstr::I32Const(NAME_READY));
    b.emit(WInstr::Call(rt.is_variant));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(36));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.variant_field));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_poll_ready(&mut b, rt, tmp_v);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(36));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.poll_future));
    b.emit(WInstr::LocalTee(res));
    b.emit(WInstr::I32Const(NAME_READY));
    b.emit(WInstr::Call(rt.is_variant));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.variant_field));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_poll_ready(&mut b, rt, tmp_v);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    emit_make_poll_pending(&mut b, rt);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 9: WithCancel
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(9));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalSet(inner));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(36));
    b.emit(WInstr::LocalTee(tok));
    b.emit(WInstr::Call(rt.tok_is_cancelled));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(inner));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::I32Const(NAME_CANCELLED));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, tmp_v);
    b.emit(WInstr::LocalSet(res));
    emit_make_poll_ready(&mut b, rt, res);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(tok));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalTee(wvec));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(12));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(wvec));
    b.emit(WInstr::LocalGet(tok));
    b.emit(WInstr::LocalGet(wvec));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(wentry));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(wvec));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::Call(rt.vec32_push_uniq));
    b.emit(WInstr::LocalGet(inner));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.poll_future));
    b.emit(WInstr::LocalTee(res));
    b.emit(WInstr::I32Const(NAME_READY));
    b.emit(WInstr::Call(rt.is_variant));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.variant_field));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_variant1_local(&mut b, rt, NAME_OK, NAME_RESULT, tmp_v);
    b.emit(WInstr::LocalSet(outl));
    emit_make_poll_ready(&mut b, rt, outl);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(tok));
    b.emit(WInstr::Call(rt.tok_is_cancelled));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(inner));
    b.emit(WInstr::Call(rt.cancel_future));
    b.emit(WInstr::Drop);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::I32Const(NAME_CANCELLED));
    b.emit(WInstr::Call(rt.str_from_name));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_variant1_local(&mut b, rt, NAME_ERR, NAME_RESULT, tmp_v);
    b.emit(WInstr::LocalSet(outl));
    emit_make_poll_ready(&mut b, rt, outl);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    emit_make_poll_pending(&mut b, rt);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 10: CancelWait
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(10));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(tok));
    b.emit(WInstr::Call(rt.tok_is_cancelled));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::Call(rt.new_unit));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_poll_ready(&mut b, rt, tmp_v);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(tok));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalTee(wvec));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(12));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalSet(wvec));
    b.emit(WInstr::LocalGet(tok));
    b.emit(WInstr::LocalGet(wvec));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(8));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(wentry));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(wvec));
    b.emit(WInstr::LocalGet(wentry));
    b.emit(WInstr::Call(rt.vec32_push_uniq));
    emit_make_poll_pending(&mut b, rt);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // 11: JoinTask
    b.emit(WInstr::LocalGet(kind));
    b.emit(WInstr::I32Const(11));
    b.emit(WInstr::I32Eq);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalTee(slot));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(flags));
    b.emit(WInstr::I32Const(2));
    b.emit(WInstr::I32Or);
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I64Load(16));
    b.emit(WInstr::LocalSet(tmp_v));
    emit_make_poll_ready(&mut b, rt, tmp_v);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::I32Store(8));
    emit_make_poll_pending(&mut b, rt);
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::Unreachable);
    b.build("__rt_poll_future", None, Some(ValType::I64))
}

fn build_exec_spawn(rt: &RtIndices) -> WasmFunc {
    // (exec_hdr: i32, fut_val: i64) -> join_future: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I64]);
    let fhdr = b.local(ValType::I32);
    let slot = b.local(ValType::I32);
    let thdr = b.local(ValType::I32);
    let whdr = b.local(ValType::I32);
    let jfhdr = b.local(ValType::I32);

    load_pa(&mut b, 1);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::LocalSet(fhdr));

    // SpawnSlot (24B): [0]=done, [4]=cancelled, [8]=waiter_waker, [12]=exec_hdr, [16..24]=result
    b.emit(WInstr::I32Const(24));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(slot));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Store(12));

    // ExecTaskHdr (24B): [0]=fut_hdr, [4]=waker_hdr, [8]=queued, [12]=finished, [16]=slot
    b.emit(WInstr::I32Const(24));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(thdr));
    b.emit(WInstr::LocalGet(fhdr));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Store(16));

    // WakerHdr (16B): [0]=wake_count, [4]=exec_hdr, [8]=task_hdr, [12]=alive
    b.emit(WInstr::I32Const(16));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(whdr));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Store(4));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(12));

    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::I32Store(4));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::Call(rt.vec32_push_uniq));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::Call(rt.q32_push));

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::I32Store(8));

    b.emit(WInstr::I32Const(48));
    b.emit(WInstr::Call(rt.alloc));
    b.emit(WInstr::LocalTee(jfhdr));
    b.emit(WInstr::I32Const(11));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(jfhdr));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Store(32));
    b.emit(WInstr::LocalGet(jfhdr));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Store(36));

    b.emit(WInstr::I32Const(TAG_FUTURE));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalGet(jfhdr));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.build("__rt_exec_spawn", None, Some(ValType::I64))
}

fn build_exec_step(rt: &RtIndices) -> WasmFunc {
    // (exec_hdr: i32) -> i32 (1 if stepped, 0 if empty)
    let mut b = FnBuilder::new(vec![ValType::I32]);
    let thdr = b.local(ValType::I32);
    let fhdr = b.local(ValType::I32);
    let slot = b.local(ValType::I32);
    let whdr = b.local(ValType::I32);
    let jw = b.local(ValType::I32);
    let wval = b.local(ValType::I64);
    let prev_ex = b.local(ValType::I32);
    let res = b.local(ValType::I64);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::Call(rt.q32_pop));
    b.emit(WInstr::LocalTee(thdr));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(8));

    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Load(12));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::LocalSet(fhdr));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Load(16));
    b.emit(WInstr::LocalSet(slot));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::LocalSet(whdr));

    let emit_finish_cancelled = |b: &mut FnBuilder| {
        b.emit(WInstr::LocalGet(thdr));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Store(12));
        b.emit(WInstr::LocalGet(whdr));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Store(12));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::LocalGet(0));
        b.emit(WInstr::I32Load(8));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Sub);
        b.emit(WInstr::I32Store(8));
        b.emit(WInstr::LocalGet(slot));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Store(4));
        b.emit(WInstr::LocalGet(slot));
        b.emit(WInstr::I32Const(1));
        b.emit(WInstr::I32Store(0));
        b.emit(WInstr::LocalGet(slot));
        b.emit(WInstr::I32Load(8));
        b.emit(WInstr::LocalTee(jw));
        b.emit(WInstr::I32Const(0));
        b.emit(WInstr::I32Ne);
        b.emit(WInstr::If(BlockType::Void));
        b.emit(WInstr::LocalGet(jw));
        b.emit(WInstr::Call(rt.waker_wake));
        b.emit(WInstr::Drop);
        b.emit(WInstr::End);
    };

    b.emit(WInstr::LocalGet(fhdr));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    emit_finish_cancelled(&mut b);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    b.emit(WInstr::I32Const(TAG_WAKER));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::I64ExtendI32U);
    b.emit(WInstr::I64Const(0));
    b.emit(WInstr::Call(rt.new_val));
    b.emit(WInstr::LocalSet(wval));

    b.emit(WInstr::GlobalGet(2));
    b.emit(WInstr::LocalSet(prev_ex));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::GlobalSet(2));
    b.emit(WInstr::LocalGet(fhdr));
    b.emit(WInstr::LocalGet(wval));
    b.emit(WInstr::Call(rt.poll_future));
    b.emit(WInstr::LocalSet(res));
    b.emit(WInstr::LocalGet(prev_ex));
    b.emit(WInstr::GlobalSet(2));

    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::I32Const(NAME_READY));
    b.emit(WInstr::Call(rt.is_variant));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(thdr));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(12));
    b.emit(WInstr::LocalGet(whdr));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Store(12));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Sub);
    b.emit(WInstr::I32Store(8));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::LocalGet(res));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::Call(rt.variant_field));
    b.emit(WInstr::I64Store(16));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Store(0));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Load(8));
    b.emit(WInstr::LocalTee(jw));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(jw));
    b.emit(WInstr::Call(rt.waker_wake));
    b.emit(WInstr::Drop);
    b.emit(WInstr::End);
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);

    // Still pending; check if future was cancelled during poll
    b.emit(WInstr::LocalGet(fhdr));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32And);
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    emit_finish_cancelled(&mut b);
    b.emit(WInstr::End);

    b.emit(WInstr::I32Const(1));
    b.build("__rt_exec_step", None, Some(ValType::I32))
}

fn build_exec_block_on(rt: &RtIndices) -> WasmFunc {
    // (exec_hdr: i32, fut_val: i64) -> val: i64
    let mut b = FnBuilder::new(vec![ValType::I32, ValType::I64]);
    let jf = b.local(ValType::I64);
    let slot = b.local(ValType::I32);
    let steps = b.local(ValType::I32);

    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::LocalGet(1));
    b.emit(WInstr::Call(rt.exec_spawn));
    b.emit(WInstr::LocalSet(jf));
    load_pa(&mut b, jf);
    b.emit(WInstr::I32WrapI64);
    b.emit(WInstr::I32Load(32));
    b.emit(WInstr::LocalSet(slot));

    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::LocalSet(steps));
    b.emit(WInstr::Block(BlockType::Void));
    b.emit(WInstr::Loop(BlockType::Void));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Load(0));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I32Load(4));
    b.emit(WInstr::I32Const(0));
    b.emit(WInstr::I32Ne);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(slot));
    b.emit(WInstr::I64Load(16));
    b.emit(WInstr::Return);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(0));
    b.emit(WInstr::Call(rt.exec_step));
    b.emit(WInstr::I32Eqz);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::LocalGet(steps));
    b.emit(WInstr::I32Const(1));
    b.emit(WInstr::I32Add);
    b.emit(WInstr::LocalTee(steps));
    b.emit(WInstr::I32Const(5_000_000));
    b.emit(WInstr::I32GtS);
    b.emit(WInstr::If(BlockType::Void));
    b.emit(WInstr::Unreachable);
    b.emit(WInstr::End);
    b.emit(WInstr::Br(0));
    b.emit(WInstr::End);
    b.emit(WInstr::End);

    b.emit(WInstr::Unreachable);
    b.build("__rt_exec_block_on", None, Some(ValType::I64))
}
