//! Minimal WebAssembly 1.0 AST, binary (.wasm) encoder, and text (.wat) renderer.

use std::collections::HashMap;
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValType {
    I32,
    I64,
    F64,
}

impl ValType {
    pub fn byte(self) -> u8 {
        match self {
            ValType::I32 => 0x7F,
            ValType::I64 => 0x7E,
            ValType::F64 => 0x7C,
        }
    }

    pub fn wat(self) -> &'static str {
        match self {
            ValType::I32 => "i32",
            ValType::I64 => "i64",
            ValType::F64 => "f64",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockType {
    Void,
    Val(ValType),
}

impl BlockType {
    fn byte(self) -> u8 {
        match self {
            BlockType::Void => 0x40,
            BlockType::Val(vt) => vt.byte(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FuncSig {
    pub params: Vec<ValType>,
    pub result: Option<ValType>,
}

#[derive(Debug, Clone)]
pub enum WInstr {
    Unreachable,
    Nop,
    Block(BlockType),
    Loop(BlockType),
    If(BlockType),
    Else,
    End,
    Br(u32),
    BrIf(u32),
    Return,
    Call(u32),
    CallIndirect(u32), // type_idx
    Drop,
    Select,
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    GlobalGet(u32),
    GlobalSet(u32),
    I32Load(u32),
    I64Load(u32),
    F64Load(u32),
    I32Load8U(u32),
    I32Store(u32),
    I64Store(u32),
    F64Store(u32),
    I32Store8(u32),
    MemorySize,
    MemoryGrow,
    I32Const(i32),
    I64Const(i64),
    F64Const(f64),
    I32Eqz,
    I32Eq,
    I32Ne,
    I32LtS,
    I32LtU,
    I32GtS,
    I32GtU,
    I32LeS,
    I32LeU,
    I32GeS,
    I32GeU,
    I64Eqz,
    I64Eq,
    I64Ne,
    I64LtS,
    I64LtU,
    I64GtS,
    I64GtU,
    I64LeS,
    I64LeU,
    I64GeS,
    I64GeU,
    F64Eq,
    F64Ne,
    F64Lt,
    F64Gt,
    F64Le,
    F64Ge,
    I32Add,
    I32Sub,
    I32Mul,
    I32DivS,
    I32DivU,
    I32RemS,
    I32RemU,
    I32And,
    I32Or,
    I32Xor,
    I32Shl,
    I32ShrS,
    I32ShrU,
    I64Add,
    I64Sub,
    I64Mul,
    I64DivS,
    I64RemS,
    I64And,
    I64Or,
    I64Xor,
    I64Shl,
    I64ShrS,
    I64ShrU,
    F64Abs,
    F64Neg,
    F64Ceil,
    F64Floor,
    F64Trunc,
    F64Nearest,
    F64Sqrt,
    F64Add,
    F64Sub,
    F64Mul,
    F64Div,
    I32WrapI64,
    I32TruncF64S,
    I64ExtendI32S,
    I64ExtendI32U,
    I64TruncF64S,
    F64ConvertI32S,
    F64ConvertI64S,
    I64ReinterpretF64,
    F64ReinterpretI64,
}

pub struct WasmFunc {
    pub name: String,
    pub export: Option<String>,
    pub params: Vec<ValType>,
    pub locals: Vec<ValType>,
    pub result: Option<ValType>,
    pub body: Vec<WInstr>,
}

pub struct WasmImport {
    pub module: String,
    pub name: String,
    pub sig: FuncSig,
}

pub struct WasmGlobal {
    pub name: String,
    pub ty: ValType,
    pub mutable: bool,
    pub init_i32: i32,
}

pub struct WasmModule {
    pub imports: Vec<WasmImport>,
    pub funcs: Vec<WasmFunc>,
    pub globals: Vec<WasmGlobal>,
    pub table_funcs: Vec<u32>,
    pub data_offset: u32,
    pub data: Vec<u8>,
    pub init_pages: u32,
}

impl WasmModule {
    /// Returns the deterministic type-section index for the uniform indirect call signature `(i32, i32) -> i64`.
    pub fn tramp_type_index(&self) -> u32 {
        let mut sigs: Vec<FuncSig> = Vec::new();
        let mut sig_map: HashMap<FuncSig, u32> = HashMap::new();
        let mut intern_sig = |sig: &FuncSig| -> u32 {
            if let Some(&id) = sig_map.get(sig) {
                return id;
            }
            let id = sigs.len() as u32;
            sigs.push(sig.clone());
            sig_map.insert(sig.clone(), id);
            id
        };
        for imp in &self.imports {
            intern_sig(&imp.sig);
        }
        for f in &self.funcs {
            intern_sig(&FuncSig {
                params: f.params.clone(),
                result: f.result,
            });
        }
        intern_sig(&FuncSig {
            params: vec![ValType::I32, ValType::I32],
            result: Some(ValType::I64),
        })
    }

    pub fn encode_binary(&self) -> Vec<u8> {
        let mut sigs: Vec<FuncSig> = Vec::new();
        let mut sig_map: HashMap<FuncSig, u32> = HashMap::new();
        let mut intern_sig = |sig: &FuncSig| -> u32 {
            if let Some(&id) = sig_map.get(sig) {
                return id;
            }
            let id = sigs.len() as u32;
            sigs.push(sig.clone());
            sig_map.insert(sig.clone(), id);
            id
        };

        let mut import_type_ids = Vec::with_capacity(self.imports.len());
        for imp in &self.imports {
            import_type_ids.push(intern_sig(&imp.sig));
        }

        let mut fn_type_ids = Vec::with_capacity(self.funcs.len());
        for f in &self.funcs {
            let sig = FuncSig {
                params: f.params.clone(),
                result: f.result,
            };
            fn_type_ids.push(intern_sig(&sig));
        }

        // Also ensure trampoline indirect call signature is registered if used
        let tramp_sig = FuncSig {
            params: vec![ValType::I32, ValType::I32],
            result: Some(ValType::I64),
        };
        let _ = intern_sig(&tramp_sig);

        let mut wasm = Vec::new();
        wasm.extend_from_slice(&[0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00]);

        // 1. Type section
        let mut sec1 = Vec::new();
        write_leb_u(&mut sec1, sigs.len() as u64);
        for s in &sigs {
            sec1.push(0x60);
            write_leb_u(&mut sec1, s.params.len() as u64);
            for p in &s.params {
                sec1.push(p.byte());
            }
            if let Some(r) = s.result {
                sec1.push(0x01);
                sec1.push(r.byte());
            } else {
                sec1.push(0x00);
            }
        }
        write_section(&mut wasm, 1, &sec1);

        // 2. Import section
        let mut sec2 = Vec::new();
        write_leb_u(&mut sec2, self.imports.len() as u64);
        for (imp, tid) in self.imports.iter().zip(import_type_ids.iter()) {
            write_str(&mut sec2, &imp.module);
            write_str(&mut sec2, &imp.name);
            sec2.push(0x00);
            write_leb_u(&mut sec2, *tid as u64);
        }
        write_section(&mut wasm, 2, &sec2);

        // 3. Function section
        let mut sec3 = Vec::new();
        write_leb_u(&mut sec3, fn_type_ids.len() as u64);
        for tid in &fn_type_ids {
            write_leb_u(&mut sec3, *tid as u64);
        }
        write_section(&mut wasm, 3, &sec3);

        // 4. Table section
        if !self.table_funcs.is_empty() {
            let mut sec4 = Vec::new();
            write_leb_u(&mut sec4, 1);
            sec4.push(0x70); // funcref
            sec4.push(0x00); // min only
            write_leb_u(&mut sec4, self.table_funcs.len() as u64);
            write_section(&mut wasm, 4, &sec4);
        }

        // 5. Memory section
        let mut sec5 = Vec::new();
        write_leb_u(&mut sec5, 1);
        sec5.push(0x00);
        write_leb_u(&mut sec5, self.init_pages as u64);
        write_section(&mut wasm, 5, &sec5);

        // 6. Global section
        if !self.globals.is_empty() {
            let mut sec6 = Vec::new();
            write_leb_u(&mut sec6, self.globals.len() as u64);
            for g in &self.globals {
                sec6.push(g.ty.byte());
                sec6.push(if g.mutable { 0x01 } else { 0x00 });
                sec6.push(0x41); // i32.const
                write_leb_s(&mut sec6, g.init_i32 as i64);
                sec6.push(0x0B); // end
            }
            write_section(&mut wasm, 6, &sec6);
        }

        // 7. Export section
        let exported_funcs: Vec<(usize, &str)> = self
            .funcs
            .iter()
            .enumerate()
            .filter_map(|(i, f)| f.export.as_deref().map(|e| (i + self.imports.len(), e)))
            .collect();
        let mut sec7 = Vec::new();
        write_leb_u(&mut sec7, (1 + exported_funcs.len()) as u64);
        write_str(&mut sec7, "memory");
        sec7.push(0x02);
        write_leb_u(&mut sec7, 0);
        for (fidx, ename) in exported_funcs {
            write_str(&mut sec7, ename);
            sec7.push(0x00);
            write_leb_u(&mut sec7, fidx as u64);
        }
        write_section(&mut wasm, 7, &sec7);

        // 9. Element section
        if !self.table_funcs.is_empty() {
            let mut sec9 = Vec::new();
            write_leb_u(&mut sec9, 1); // 1 segment
            write_leb_u(&mut sec9, 0); // table 0
            sec9.push(0x41); // i32.const 0
            write_leb_s(&mut sec9, 0);
            sec9.push(0x0B);
            write_leb_u(&mut sec9, self.table_funcs.len() as u64);
            for &fidx in &self.table_funcs {
                write_leb_u(&mut sec9, fidx as u64);
            }
            write_section(&mut wasm, 9, &sec9);
        }

        // 10. Code section
        let mut sec10 = Vec::new();
        write_leb_u(&mut sec10, self.funcs.len() as u64);
        for f in &self.funcs {
            let body_bytes = encode_fn_body(f);
            write_leb_u(&mut sec10, body_bytes.len() as u64);
            sec10.extend_from_slice(&body_bytes);
        }
        write_section(&mut wasm, 10, &sec10);

        // 11. Data section
        if !self.data.is_empty() {
            let mut sec11 = Vec::new();
            write_leb_u(&mut sec11, 1);
            sec11.push(0x00); // mem 0
            sec11.push(0x41); // i32.const offset
            write_leb_s(&mut sec11, self.data_offset as i64);
            sec11.push(0x0B);
            write_leb_u(&mut sec11, self.data.len() as u64);
            sec11.extend_from_slice(&self.data);
            write_section(&mut wasm, 11, &sec11);
        }

        wasm
    }

    pub fn render_wat(&self) -> String {
        let mut out = String::new();
        let mut sigs: Vec<FuncSig> = Vec::new();
        let mut sig_map: HashMap<FuncSig, u32> = HashMap::new();
        let mut intern_sig = |sig: &FuncSig| -> u32 {
            if let Some(&id) = sig_map.get(sig) {
                return id;
            }
            let id = sigs.len() as u32;
            sigs.push(sig.clone());
            sig_map.insert(sig.clone(), id);
            id
        };
        for imp in &self.imports {
            intern_sig(&imp.sig);
        }
        for f in &self.funcs {
            intern_sig(&FuncSig {
                params: f.params.clone(),
                result: f.result,
            });
        }
        let tramp_sig = FuncSig {
            params: vec![ValType::I32, ValType::I32],
            result: Some(ValType::I64),
        };
        intern_sig(&tramp_sig);

        let mut all_names: Vec<String> = Vec::new();
        for imp in &self.imports {
            all_names.push(imp.name.clone());
        }
        for f in &self.funcs {
            all_names.push(f.name.clone());
        }

        out.push_str("(module\n");
        for (i, s) in sigs.iter().enumerate() {
            let ps: String = s.params.iter().map(|p| format!(" (param {})", p.wat())).collect();
            let rs = s.result.map(|r| format!(" (result {})", r.wat())).unwrap_or_default();
            let _ = writeln!(out, "  (type $t{} (func{}{}))", i, ps, rs);
        }
        for imp in &self.imports {
            let ps: String = imp.sig.params.iter().map(|p| format!(" (param {})", p.wat())).collect();
            let rs = imp.sig.result.map(|r| format!(" (result {})", r.wat())).unwrap_or_default();
            let _ = writeln!(
                out,
                "  (import {:?} {:?} (func ${}{}{}))",
                imp.module, imp.name, imp.name, ps, rs
            );
        }
        if !self.table_funcs.is_empty() {
            let _ = writeln!(out, "  (table {} funcref)", self.table_funcs.len());
        }
        let _ = writeln!(out, "  (memory (export \"memory\") {})", self.init_pages);
        for g in &self.globals {
            let ty_str = if g.mutable {
                format!("(mut {})", g.ty.wat())
            } else {
                g.ty.wat().to_string()
            };
            let _ = writeln!(
                out,
                "  (global ${} {} ({}.const {}))",
                g.name,
                ty_str,
                g.ty.wat(),
                g.init_i32
            );
        }
        if !self.table_funcs.is_empty() {
            let names: Vec<String> = self
                .table_funcs
                .iter()
                .map(|&idx| format!("${}", all_names[idx as usize]))
                .collect();
            let _ = writeln!(out, "  (elem (i32.const 0) {})", names.join(" "));
        }
        if !self.data.is_empty() {
            let escaped: String = self.data.iter().map(|b| format!("\\{:02x}", b)).collect();
            let _ = writeln!(out, "  (data (i32.const {}) \"{}\")", self.data_offset, escaped);
        }
        for f in &self.funcs {
            let exp = f
                .export
                .as_deref()
                .map(|e| format!(" (export {:?})", e))
                .unwrap_or_default();
            let ps: String = f
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| format!(" (param $p{} {})", i, p.wat()))
                .collect();
            let rs = f.result.map(|r| format!(" (result {})", r.wat())).unwrap_or_default();
            let _ = writeln!(out, "  (func ${}{}{}{}", f.name, exp, ps, rs);
            let pcount = f.params.len();
            for (i, l) in f.locals.iter().enumerate() {
                let _ = writeln!(out, "    (local $l{} {})", pcount + i, l.wat());
            }
            let mut indent = 2usize;
            for ins in &f.body {
                if matches!(ins, WInstr::Else | WInstr::End) && indent > 2 {
                    indent -= 1;
                }
                let pad = "  ".repeat(indent);
                write_wat_instr(&mut out, &pad, ins, &all_names, &self.globals, pcount);
                match ins {
                    WInstr::Block(_) | WInstr::Loop(_) | WInstr::If(_) | WInstr::Else => indent += 1,
                    _ => {}
                }
            }
            out.push_str("  )\n");
        }
        out.push_str(")\n");
        out
    }
}

fn write_wat_instr(
    out: &mut String,
    pad: &str,
    ins: &WInstr,
    fn_names: &[String],
    globals: &[WasmGlobal],
    pcount: usize,
) {
    let local_name = |idx: u32| -> String {
        if (idx as usize) < pcount {
            format!("$p{}", idx)
        } else {
            format!("$l{}", idx)
        }
    };
    let bt_str = |bt: BlockType| -> &'static str {
        match bt {
            BlockType::Void => "",
            BlockType::Val(ValType::I32) => " (result i32)",
            BlockType::Val(ValType::I64) => " (result i64)",
            BlockType::Val(ValType::F64) => " (result f64)",
        }
    };
    match ins {
        WInstr::Unreachable => { let _ = writeln!(out, "{}unreachable", pad); }
        WInstr::Nop => { let _ = writeln!(out, "{}nop", pad); }
        WInstr::Block(bt) => { let _ = writeln!(out, "{}block{}", pad, bt_str(*bt)); }
        WInstr::Loop(bt) => { let _ = writeln!(out, "{}loop{}", pad, bt_str(*bt)); }
        WInstr::If(bt) => { let _ = writeln!(out, "{}if{}", pad, bt_str(*bt)); }
        WInstr::Else => { let _ = writeln!(out, "{}else", pad); }
        WInstr::End => { let _ = writeln!(out, "{}end", pad); }
        WInstr::Br(l) => { let _ = writeln!(out, "{}br {}", pad, l); }
        WInstr::BrIf(l) => { let _ = writeln!(out, "{}br_if {}", pad, l); }
        WInstr::Return => { let _ = writeln!(out, "{}return", pad); }
        WInstr::Call(idx) => { let _ = writeln!(out, "{}call ${}", pad, fn_names[*idx as usize]); }
        WInstr::CallIndirect(tid) => { let _ = writeln!(out, "{}call_indirect (type $t{})", pad, tid); }
        WInstr::Drop => { let _ = writeln!(out, "{}drop", pad); }
        WInstr::Select => { let _ = writeln!(out, "{}select", pad); }
        WInstr::LocalGet(i) => { let _ = writeln!(out, "{}local.get {}", pad, local_name(*i)); }
        WInstr::LocalSet(i) => { let _ = writeln!(out, "{}local.set {}", pad, local_name(*i)); }
        WInstr::LocalTee(i) => { let _ = writeln!(out, "{}local.tee {}", pad, local_name(*i)); }
        WInstr::GlobalGet(i) => { let _ = writeln!(out, "{}global.get ${}", pad, globals[*i as usize].name); }
        WInstr::GlobalSet(i) => { let _ = writeln!(out, "{}global.set ${}", pad, globals[*i as usize].name); }
        WInstr::I32Load(off) => { let _ = writeln!(out, "{}i32.load offset={}", pad, off); }
        WInstr::I64Load(off) => { let _ = writeln!(out, "{}i64.load offset={}", pad, off); }
        WInstr::F64Load(off) => { let _ = writeln!(out, "{}f64.load offset={}", pad, off); }
        WInstr::I32Load8U(off) => { let _ = writeln!(out, "{}i32.load8_u offset={}", pad, off); }
        WInstr::I32Store(off) => { let _ = writeln!(out, "{}i32.store offset={}", pad, off); }
        WInstr::I64Store(off) => { let _ = writeln!(out, "{}i64.store offset={}", pad, off); }
        WInstr::F64Store(off) => { let _ = writeln!(out, "{}f64.store offset={}", pad, off); }
        WInstr::I32Store8(off) => { let _ = writeln!(out, "{}i32.store8 offset={}", pad, off); }
        WInstr::MemorySize => { let _ = writeln!(out, "{}memory.size", pad); }
        WInstr::MemoryGrow => { let _ = writeln!(out, "{}memory.grow", pad); }
        WInstr::I32Const(v) => { let _ = writeln!(out, "{}i32.const {}", pad, v); }
        WInstr::I64Const(v) => { let _ = writeln!(out, "{}i64.const {}", pad, v); }
        WInstr::F64Const(v) => { let _ = writeln!(out, "{}f64.const {:?}", pad, v); }
        WInstr::I32Eqz => { let _ = writeln!(out, "{}i32.eqz", pad); }
        WInstr::I32Eq => { let _ = writeln!(out, "{}i32.eq", pad); }
        WInstr::I32Ne => { let _ = writeln!(out, "{}i32.ne", pad); }
        WInstr::I32LtS => { let _ = writeln!(out, "{}i32.lt_s", pad); }
        WInstr::I32LtU => { let _ = writeln!(out, "{}i32.lt_u", pad); }
        WInstr::I32GtS => { let _ = writeln!(out, "{}i32.gt_s", pad); }
        WInstr::I32GtU => { let _ = writeln!(out, "{}i32.gt_u", pad); }
        WInstr::I32LeS => { let _ = writeln!(out, "{}i32.le_s", pad); }
        WInstr::I32LeU => { let _ = writeln!(out, "{}i32.le_u", pad); }
        WInstr::I32GeS => { let _ = writeln!(out, "{}i32.ge_s", pad); }
        WInstr::I32GeU => { let _ = writeln!(out, "{}i32.ge_u", pad); }
        WInstr::I64Eqz => { let _ = writeln!(out, "{}i64.eqz", pad); }
        WInstr::I64Eq => { let _ = writeln!(out, "{}i64.eq", pad); }
        WInstr::I64Ne => { let _ = writeln!(out, "{}i64.ne", pad); }
        WInstr::I64LtS => { let _ = writeln!(out, "{}i64.lt_s", pad); }
        WInstr::I64LtU => { let _ = writeln!(out, "{}i64.lt_u", pad); }
        WInstr::I64GtS => { let _ = writeln!(out, "{}i64.gt_s", pad); }
        WInstr::I64GtU => { let _ = writeln!(out, "{}i64.gt_u", pad); }
        WInstr::I64LeS => { let _ = writeln!(out, "{}i64.le_s", pad); }
        WInstr::I64LeU => { let _ = writeln!(out, "{}i64.le_u", pad); }
        WInstr::I64GeS => { let _ = writeln!(out, "{}i64.ge_s", pad); }
        WInstr::I64GeU => { let _ = writeln!(out, "{}i64.ge_u", pad); }
        WInstr::F64Eq => { let _ = writeln!(out, "{}f64.eq", pad); }
        WInstr::F64Ne => { let _ = writeln!(out, "{}f64.ne", pad); }
        WInstr::F64Lt => { let _ = writeln!(out, "{}f64.lt", pad); }
        WInstr::F64Gt => { let _ = writeln!(out, "{}f64.gt", pad); }
        WInstr::F64Le => { let _ = writeln!(out, "{}f64.le", pad); }
        WInstr::F64Ge => { let _ = writeln!(out, "{}f64.ge", pad); }
        WInstr::I32Add => { let _ = writeln!(out, "{}i32.add", pad); }
        WInstr::I32Sub => { let _ = writeln!(out, "{}i32.sub", pad); }
        WInstr::I32Mul => { let _ = writeln!(out, "{}i32.mul", pad); }
        WInstr::I32DivS => { let _ = writeln!(out, "{}i32.div_s", pad); }
        WInstr::I32DivU => { let _ = writeln!(out, "{}i32.div_u", pad); }
        WInstr::I32RemS => { let _ = writeln!(out, "{}i32.rem_s", pad); }
        WInstr::I32RemU => { let _ = writeln!(out, "{}i32.rem_u", pad); }
        WInstr::I32And => { let _ = writeln!(out, "{}i32.and", pad); }
        WInstr::I32Or => { let _ = writeln!(out, "{}i32.or", pad); }
        WInstr::I32Xor => { let _ = writeln!(out, "{}i32.xor", pad); }
        WInstr::I32Shl => { let _ = writeln!(out, "{}i32.shl", pad); }
        WInstr::I32ShrS => { let _ = writeln!(out, "{}i32.shr_s", pad); }
        WInstr::I32ShrU => { let _ = writeln!(out, "{}i32.shr_u", pad); }
        WInstr::I64Add => { let _ = writeln!(out, "{}i64.add", pad); }
        WInstr::I64Sub => { let _ = writeln!(out, "{}i64.sub", pad); }
        WInstr::I64Mul => { let _ = writeln!(out, "{}i64.mul", pad); }
        WInstr::I64DivS => { let _ = writeln!(out, "{}i64.div_s", pad); }
        WInstr::I64RemS => { let _ = writeln!(out, "{}i64.rem_s", pad); }
        WInstr::I64And => { let _ = writeln!(out, "{}i64.and", pad); }
        WInstr::I64Or => { let _ = writeln!(out, "{}i64.or", pad); }
        WInstr::I64Xor => { let _ = writeln!(out, "{}i64.xor", pad); }
        WInstr::I64Shl => { let _ = writeln!(out, "{}i64.shl", pad); }
        WInstr::I64ShrS => { let _ = writeln!(out, "{}i64.shr_s", pad); }
        WInstr::I64ShrU => { let _ = writeln!(out, "{}i64.shr_u", pad); }
        WInstr::F64Abs => { let _ = writeln!(out, "{}f64.abs", pad); }
        WInstr::F64Neg => { let _ = writeln!(out, "{}f64.neg", pad); }
        WInstr::F64Ceil => { let _ = writeln!(out, "{}f64.ceil", pad); }
        WInstr::F64Floor => { let _ = writeln!(out, "{}f64.floor", pad); }
        WInstr::F64Trunc => { let _ = writeln!(out, "{}f64.trunc", pad); }
        WInstr::F64Nearest => { let _ = writeln!(out, "{}f64.nearest", pad); }
        WInstr::F64Sqrt => { let _ = writeln!(out, "{}f64.sqrt", pad); }
        WInstr::F64Add => { let _ = writeln!(out, "{}f64.add", pad); }
        WInstr::F64Sub => { let _ = writeln!(out, "{}f64.sub", pad); }
        WInstr::F64Mul => { let _ = writeln!(out, "{}f64.mul", pad); }
        WInstr::F64Div => { let _ = writeln!(out, "{}f64.div", pad); }
        WInstr::I32WrapI64 => { let _ = writeln!(out, "{}i32.wrap_i64", pad); }
        WInstr::I32TruncF64S => { let _ = writeln!(out, "{}i32.trunc_f64_s", pad); }
        WInstr::I64ExtendI32S => { let _ = writeln!(out, "{}i64.extend_i32_s", pad); }
        WInstr::I64ExtendI32U => { let _ = writeln!(out, "{}i64.extend_i32_u", pad); }
        WInstr::I64TruncF64S => { let _ = writeln!(out, "{}i64.trunc_f64_s", pad); }
        WInstr::F64ConvertI32S => { let _ = writeln!(out, "{}f64.convert_i32_s", pad); }
        WInstr::F64ConvertI64S => { let _ = writeln!(out, "{}f64.convert_i64_s", pad); }
        WInstr::I64ReinterpretF64 => { let _ = writeln!(out, "{}i64.reinterpret_f64", pad); }
        WInstr::F64ReinterpretI64 => { let _ = writeln!(out, "{}f64.reinterpret_i64", pad); }
    }
}

fn encode_fn_body(func: &WasmFunc) -> Vec<u8> {
    let mut code = Vec::new();
    // Run-length encode locals
    let mut runs: Vec<(u32, ValType)> = Vec::new();
    for &l in &func.locals {
        if let Some(last) = runs.last_mut()
            && last.1 == l {
                last.0 += 1;
                continue;
            }
        runs.push((1, l));
    }
    write_leb_u(&mut code, runs.len() as u64);
    for (cnt, vt) in runs {
        write_leb_u(&mut code, cnt as u64);
        code.push(vt.byte());
    }

    for ins in &func.body {
        encode_instr(&mut code, ins);
    }
    code.push(0x0B); // end func
    code
}

fn encode_instr(c: &mut Vec<u8>, ins: &WInstr) {
    match ins {
        WInstr::Unreachable => c.push(0x00),
        WInstr::Nop => c.push(0x01),
        WInstr::Block(bt) => { c.push(0x02); c.push(bt.byte()); }
        WInstr::Loop(bt) => { c.push(0x03); c.push(bt.byte()); }
        WInstr::If(bt) => { c.push(0x04); c.push(bt.byte()); }
        WInstr::Else => c.push(0x05),
        WInstr::End => c.push(0x0B),
        WInstr::Br(l) => { c.push(0x0C); write_leb_u(c, *l as u64); }
        WInstr::BrIf(l) => { c.push(0x0D); write_leb_u(c, *l as u64); }
        WInstr::Return => c.push(0x0F),
        WInstr::Call(idx) => { c.push(0x10); write_leb_u(c, *idx as u64); }
        WInstr::CallIndirect(tid) => { c.push(0x11); write_leb_u(c, *tid as u64); c.push(0x00); }
        WInstr::Drop => c.push(0x1A),
        WInstr::Select => c.push(0x1B),
        WInstr::LocalGet(i) => { c.push(0x20); write_leb_u(c, *i as u64); }
        WInstr::LocalSet(i) => { c.push(0x21); write_leb_u(c, *i as u64); }
        WInstr::LocalTee(i) => { c.push(0x22); write_leb_u(c, *i as u64); }
        WInstr::GlobalGet(i) => { c.push(0x23); write_leb_u(c, *i as u64); }
        WInstr::GlobalSet(i) => { c.push(0x24); write_leb_u(c, *i as u64); }
        WInstr::I32Load(off) => { c.push(0x28); c.push(0x00); write_leb_u(c, *off as u64); }
        WInstr::I64Load(off) => { c.push(0x29); c.push(0x00); write_leb_u(c, *off as u64); }
        WInstr::F64Load(off) => { c.push(0x2B); c.push(0x00); write_leb_u(c, *off as u64); }
        WInstr::I32Load8U(off) => { c.push(0x2D); c.push(0x00); write_leb_u(c, *off as u64); }
        WInstr::I32Store(off) => { c.push(0x36); c.push(0x00); write_leb_u(c, *off as u64); }
        WInstr::I64Store(off) => { c.push(0x37); c.push(0x00); write_leb_u(c, *off as u64); }
        WInstr::F64Store(off) => { c.push(0x39); c.push(0x00); write_leb_u(c, *off as u64); }
        WInstr::I32Store8(off) => { c.push(0x3A); c.push(0x00); write_leb_u(c, *off as u64); }
        WInstr::MemorySize => { c.push(0x3F); c.push(0x00); }
        WInstr::MemoryGrow => { c.push(0x40); c.push(0x00); }
        WInstr::I32Const(v) => { c.push(0x41); write_leb_s(c, *v as i64); }
        WInstr::I64Const(v) => { c.push(0x42); write_leb_s(c, *v); }
        WInstr::F64Const(v) => { c.push(0x44); c.extend_from_slice(&v.to_le_bytes()); }
        WInstr::I32Eqz => c.push(0x45),
        WInstr::I32Eq => c.push(0x46),
        WInstr::I32Ne => c.push(0x47),
        WInstr::I32LtS => c.push(0x48),
        WInstr::I32LtU => c.push(0x49),
        WInstr::I32GtS => c.push(0x4A),
        WInstr::I32GtU => c.push(0x4B),
        WInstr::I32LeS => c.push(0x4C),
        WInstr::I32LeU => c.push(0x4D),
        WInstr::I32GeS => c.push(0x4E),
        WInstr::I32GeU => c.push(0x4F),
        WInstr::I64Eqz => c.push(0x50),
        WInstr::I64Eq => c.push(0x51),
        WInstr::I64Ne => c.push(0x52),
        WInstr::I64LtS => c.push(0x53),
        WInstr::I64LtU => c.push(0x54),
        WInstr::I64GtS => c.push(0x55),
        WInstr::I64GtU => c.push(0x56),
        WInstr::I64LeS => c.push(0x57),
        WInstr::I64LeU => c.push(0x58),
        WInstr::I64GeS => c.push(0x59),
        WInstr::I64GeU => c.push(0x5A),
        WInstr::F64Eq => c.push(0x61),
        WInstr::F64Ne => c.push(0x62),
        WInstr::F64Lt => c.push(0x63),
        WInstr::F64Gt => c.push(0x64),
        WInstr::F64Le => c.push(0x65),
        WInstr::F64Ge => c.push(0x66),
        WInstr::I32Add => c.push(0x6A),
        WInstr::I32Sub => c.push(0x6B),
        WInstr::I32Mul => c.push(0x6C),
        WInstr::I32DivS => c.push(0x6D),
        WInstr::I32DivU => c.push(0x6E),
        WInstr::I32RemS => c.push(0x6F),
        WInstr::I32RemU => c.push(0x70),
        WInstr::I32And => c.push(0x71),
        WInstr::I32Or => c.push(0x72),
        WInstr::I32Xor => c.push(0x73),
        WInstr::I32Shl => c.push(0x74),
        WInstr::I32ShrS => c.push(0x75),
        WInstr::I32ShrU => c.push(0x76),
        WInstr::I64Add => c.push(0x7C),
        WInstr::I64Sub => c.push(0x7D),
        WInstr::I64Mul => c.push(0x7E),
        WInstr::I64DivS => c.push(0x7F),
        WInstr::I64RemS => c.push(0x81),
        WInstr::I64And => c.push(0x83),
        WInstr::I64Or => c.push(0x84),
        WInstr::I64Xor => c.push(0x85),
        WInstr::I64Shl => c.push(0x86),
        WInstr::I64ShrS => c.push(0x87),
        WInstr::I64ShrU => c.push(0x88),
        WInstr::F64Abs => c.push(0x99),
        WInstr::F64Neg => c.push(0x9A),
        WInstr::F64Ceil => c.push(0x9B),
        WInstr::F64Floor => c.push(0x9C),
        WInstr::F64Trunc => c.push(0x9D),
        WInstr::F64Nearest => c.push(0x9E),
        WInstr::F64Sqrt => c.push(0x9F),
        WInstr::F64Add => c.push(0xA0),
        WInstr::F64Sub => c.push(0xA1),
        WInstr::F64Mul => c.push(0xA2),
        WInstr::F64Div => c.push(0xA3),
        WInstr::I32WrapI64 => c.push(0xA7),
        WInstr::I32TruncF64S => c.push(0xAA),
        WInstr::I64ExtendI32S => c.push(0xAC),
        WInstr::I64ExtendI32U => c.push(0xAD),
        WInstr::I64TruncF64S => c.push(0xB0),
        WInstr::F64ConvertI32S => c.push(0xB7),
        WInstr::F64ConvertI64S => c.push(0xB9),
        WInstr::I64ReinterpretF64 => c.push(0xBD),
        WInstr::F64ReinterpretI64 => c.push(0xBF),
    }
}

fn write_section(out: &mut Vec<u8>, id: u8, payload: &[u8]) {
    out.push(id);
    write_leb_u(out, payload.len() as u64);
    out.extend_from_slice(payload);
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    write_leb_u(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn write_leb_u(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn write_leb_s(out: &mut Vec<u8>, mut val: i64) {
    loop {
        let byte = (val & 0x7F) as u8;
        val >>= 7;
        let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
        if done {
            out.push(byte);
            break;
        } else {
            out.push(byte | 0x80);
        }
    }
}
