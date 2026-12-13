//! Direct pure-Rust x86-64 machine code encoder and PE32+ / COFF / ELF64 emitter.
//!
//! Emits genuine x86-64 instructions from scratch (REX, ModR/M, SIB, RIP-relative
//! addressing, Win64 ABI) with zero external assemblers, linkers, `cc`, or `rustc`.
//!
//! Supported verified x64 subset:
//! - Values: `Integer` (i64), `Boolean` (0/1), `String` literals (`{ u64 len, bytes[] }`), `Unit`
//! - Arithmetic & logic: `+`, `-`, `*`, `/`, `%`, `**` (Integer), unary `-` and `!`,
//!   comparisons (`==`, `!=`, `<`, `<=`, `>`, `>=` on Integer/Boolean, `==`/`!=` on String),
//!   boolean `&&` / `||`
//! - Control flow: `Jump`, `Branch`, `Return`, loops (`while`, `for` range, `repeat`)
//! - Functions & recursion: direct named calls to IR functions (`CallTarget::Named`)
//! - Builtins in subset: `math::min`, `math::max`, `math::abs_int`, `len` (on String)
//! - Output & checks: `Yield` / `Print` (via `kernel32.dll` `GetStdHandle`/`WriteFile` on PE32+,
//!   `sys_write` on ELF64, or `syla_yield_*` symbols in COFF), `Assert`
//!
//! Any construct outside this verified subset fails explicitly with `Err(...)` naming
//! the unsupported instruction, type, or construct before emitting machine code.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use syla_ast::{BinaryOp, UnaryOp};
use syla_ir::{CallTarget, CastKind, IrConst, IrFunction, IrInstr, IrModule, Terminator};
use syla_types::Capability;

// -----------------------------------------------------------------------------
// x86-64 Registers & Low-level Assembler
// -----------------------------------------------------------------------------

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Reg64 {
    Rax = 0,
    Rcx = 1,
    Rdx = 2,
    Rbx = 3,
    Rsp = 4,
    Rbp = 5,
    Rsi = 6,
    Rdi = 7,
    R8 = 8,
    R9 = 9,
    R10 = 10,
    R11 = 11,
}

impl Reg64 {
    fn enc(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Copy)]
enum CondCode {
    E = 0x84,
    Ne = 0x85,
    L = 0x8C,
    Ge = 0x8D,
    Le = 0x8E,
    G = 0x8F,
}

impl CondCode {
    fn setcc_opcode(self) -> u8 {
        (self as u8) + 0x10
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FixupKind {
    Rel32Code(usize),   // target label id in code
    RipData(usize),     // target offset in .rdata
    RipIat(usize),      // target IAT slot index (0=GetStdHandle, 1=WriteFile, 2=ExitProcess)
    CoffRel32(usize),   // external symbol index for COFF .obj relocations
}

struct Fixup {
    patch_offset: usize,
    next_ip: usize,
    kind: FixupKind,
}

#[derive(Default)]
struct Asm {
    code: Vec<u8>,
    labels: Vec<Option<usize>>,
    fixups: Vec<Fixup>,
}

impl Asm {
    fn new_label(&mut self) -> usize {
        let id = self.labels.len();
        self.labels.push(None);
        id
    }

    fn bind_label(&mut self, id: usize) {
        self.labels[id] = Some(self.code.len());
    }

    fn pos(&self) -> usize {
        self.code.len()
    }

    fn push(&mut self, b: u8) {
        self.code.push(b);
    }

    fn push_slice(&mut self, s: &[u8]) {
        self.code.extend_from_slice(s);
    }

    fn rex_w(&mut self, reg: Reg64, rm: Reg64) {
        let r = (reg.enc() >> 3) & 1;
        let b = (rm.enc() >> 3) & 1;
        self.push(0x48 | (r << 2) | b);
    }

    fn push_r64(&mut self, r: Reg64) {
        if r.enc() >= 8 {
            self.push(0x41);
        }
        self.push(0x50 + (r.enc() & 7));
    }

    fn pop_r64(&mut self, r: Reg64) {
        if r.enc() >= 8 {
            self.push(0x41);
        }
        self.push(0x58 + (r.enc() & 7));
    }

    fn mov_rr(&mut self, dst: Reg64, src: Reg64) {
        self.rex_w(src, dst);
        self.push(0x89);
        self.push(0xC0 | ((src.enc() & 7) << 3) | (dst.enc() & 7));
    }

    fn mov_ri64(&mut self, dst: Reg64, imm: i64) {
        if imm == 0 {
            self.xor_rr(dst, dst);
            return;
        }
        if imm >= 0 && imm <= i32::MAX as i64 {
            if dst.enc() >= 8 {
                self.push(0x41);
            }
            self.push(0xB8 + (dst.enc() & 7));
            self.push_slice(&(imm as i32).to_le_bytes());
        } else if imm >= i32::MIN as i64 && imm < 0 {
            self.rex_w(Reg64::Rax, dst);
            self.push(0xC7);
            self.push(0xC0 | (dst.enc() & 7));
            self.push_slice(&(imm as i32).to_le_bytes());
        } else {
            self.rex_w(Reg64::Rax, dst);
            self.push(0xB8 + (dst.enc() & 7));
            self.push_slice(&imm.to_le_bytes());
        }
    }

    fn mov_r_rbp(&mut self, dst: Reg64, disp: i32) {
        self.rex_w(dst, Reg64::Rbp);
        self.push(0x8B);
        if (-128..=127).contains(&disp) {
            self.push(0x45 | ((dst.enc() & 7) << 3));
            self.push(disp as i8 as u8);
        } else {
            self.push(0x85 | ((dst.enc() & 7) << 3));
            self.push_slice(&disp.to_le_bytes());
        }
    }

    fn mov_rbp_r(&mut self, disp: i32, src: Reg64) {
        self.rex_w(src, Reg64::Rbp);
        self.push(0x89);
        if (-128..=127).contains(&disp) {
            self.push(0x45 | ((src.enc() & 7) << 3));
            self.push(disp as i8 as u8);
        } else {
            self.push(0x85 | ((src.enc() & 7) << 3));
            self.push_slice(&disp.to_le_bytes());
        }
    }

    fn mov_rsp_r(&mut self, disp: i32, src: Reg64) {
        self.rex_w(src, Reg64::Rsp);
        self.push(0x89);
        if (0..=127).contains(&disp) {
            self.push(0x44 | ((src.enc() & 7) << 3));
            self.push(0x24);
            self.push(disp as u8);
        } else {
            self.push(0x84 | ((src.enc() & 7) << 3));
            self.push(0x24);
            self.push_slice(&disp.to_le_bytes());
        }
    }

    fn mov_rsp_imm32(&mut self, disp: i32, imm: i32) {
        self.push(0x48);
        self.push(0xC7);
        if (0..=127).contains(&disp) {
            self.push(0x44);
            self.push(0x24);
            self.push(disp as u8);
        } else {
            self.push(0x84);
            self.push(0x24);
            self.push_slice(&disp.to_le_bytes());
        }
        self.push_slice(&imm.to_le_bytes());
    }

    fn mov_r_mem(&mut self, dst: Reg64, base: Reg64, disp: i32) {
        debug_assert!(base != Reg64::Rsp && base != Reg64::Rbp);
        self.rex_w(dst, base);
        self.push(0x8B);
        if disp == 0 {
            self.push(((dst.enc() & 7) << 3) | (base.enc() & 7));
        } else if (-128..=127).contains(&disp) {
            self.push(0x40 | ((dst.enc() & 7) << 3) | (base.enc() & 7));
            self.push(disp as i8 as u8);
        } else {
            self.push(0x80 | ((dst.enc() & 7) << 3) | (base.enc() & 7));
            self.push_slice(&disp.to_le_bytes());
        }
    }

    fn movzx_byte_mem(&mut self, dst: Reg64, base: Reg64, disp: i32) {
        debug_assert!(base != Reg64::Rsp && base != Reg64::Rbp);
        let r = (dst.enc() >> 3) & 1;
        let b = (base.enc() >> 3) & 1;
        if r != 0 || b != 0 {
            self.push(0x40 | (r << 2) | b);
        }
        self.push(0x0F);
        self.push(0xB6);
        if disp == 0 {
            self.push(((dst.enc() & 7) << 3) | (base.enc() & 7));
        } else if (-128..=127).contains(&disp) {
            self.push(0x40 | ((dst.enc() & 7) << 3) | (base.enc() & 7));
            self.push(disp as i8 as u8);
        } else {
            self.push(0x80 | ((dst.enc() & 7) << 3) | (base.enc() & 7));
            self.push_slice(&disp.to_le_bytes());
        }
    }

    fn mov_mem_byte_r8(&mut self, base: Reg64, src_low8: Reg64) {
        debug_assert!(base != Reg64::Rsp && base != Reg64::Rbp);
        let r = (src_low8.enc() >> 3) & 1;
        let b = (base.enc() >> 3) & 1;
        if r != 0 || b != 0 || src_low8.enc() >= 4 {
            self.push(0x40 | (r << 2) | b);
        }
        self.push(0x88);
        self.push(((src_low8.enc() & 7) << 3) | (base.enc() & 7));
    }

    fn mov_mem_byte_imm(&mut self, base: Reg64, imm: u8) {
        debug_assert!(base != Reg64::Rsp && base != Reg64::Rbp);
        if base.enc() >= 8 {
            self.push(0x41);
        }
        self.push(0xC6);
        self.push(base.enc() & 7);
        self.push(imm);
    }

    fn lea_r_rbp(&mut self, dst: Reg64, disp: i32) {
        self.rex_w(dst, Reg64::Rbp);
        self.push(0x8D);
        if (-128..=127).contains(&disp) {
            self.push(0x45 | ((dst.enc() & 7) << 3));
            self.push(disp as i8 as u8);
        } else {
            self.push(0x85 | ((dst.enc() & 7) << 3));
            self.push_slice(&disp.to_le_bytes());
        }
    }

    fn lea_r_mem(&mut self, dst: Reg64, base: Reg64, disp: i32) {
        debug_assert!(base != Reg64::Rsp && base != Reg64::Rbp);
        self.rex_w(dst, base);
        self.push(0x8D);
        if (-128..=127).contains(&disp) {
            self.push(0x40 | ((dst.enc() & 7) << 3) | (base.enc() & 7));
            self.push(disp as i8 as u8);
        } else {
            self.push(0x80 | ((dst.enc() & 7) << 3) | (base.enc() & 7));
            self.push_slice(&disp.to_le_bytes());
        }
    }

    fn lea_rip_data(&mut self, dst: Reg64, data_off: usize) {
        self.rex_w(dst, Reg64::Rbp); // R bit from dst, B=0
        self.push(0x8D);
        self.push(0x05 | ((dst.enc() & 7) << 3));
        let patch_offset = self.pos();
        self.push_slice(&[0, 0, 0, 0]);
        let next_ip = self.pos();
        self.fixups.push(Fixup {
            patch_offset,
            next_ip,
            kind: FixupKind::RipData(data_off),
        });
    }

    fn call_iat(&mut self, slot: usize) {
        self.push(0xFF);
        self.push(0x15);
        let patch_offset = self.pos();
        self.push_slice(&[0, 0, 0, 0]);
        let next_ip = self.pos();
        self.fixups.push(Fixup {
            patch_offset,
            next_ip,
            kind: FixupKind::RipIat(slot),
        });
    }

    fn call_coff_ext(&mut self, sym_idx: usize) {
        self.push(0xE8);
        let patch_offset = self.pos();
        self.push_slice(&[0, 0, 0, 0]);
        let next_ip = self.pos();
        self.fixups.push(Fixup {
            patch_offset,
            next_ip,
            kind: FixupKind::CoffRel32(sym_idx),
        });
    }

    fn call_label(&mut self, label: usize) {
        self.push(0xE8);
        let patch_offset = self.pos();
        self.push_slice(&[0, 0, 0, 0]);
        let next_ip = self.pos();
        self.fixups.push(Fixup {
            patch_offset,
            next_ip,
            kind: FixupKind::Rel32Code(label),
        });
    }

    fn jmp_label(&mut self, label: usize) {
        self.push(0xE9);
        let patch_offset = self.pos();
        self.push_slice(&[0, 0, 0, 0]);
        let next_ip = self.pos();
        self.fixups.push(Fixup {
            patch_offset,
            next_ip,
            kind: FixupKind::Rel32Code(label),
        });
    }

    fn jcc_label(&mut self, cc: CondCode, label: usize) {
        self.push(0x0F);
        self.push(cc as u8);
        let patch_offset = self.pos();
        self.push_slice(&[0, 0, 0, 0]);
        let next_ip = self.pos();
        self.fixups.push(Fixup {
            patch_offset,
            next_ip,
            kind: FixupKind::Rel32Code(label),
        });
    }

    fn add_rr(&mut self, dst: Reg64, src: Reg64) {
        self.rex_w(src, dst);
        self.push(0x01);
        self.push(0xC0 | ((src.enc() & 7) << 3) | (dst.enc() & 7));
    }

    fn sub_rr(&mut self, dst: Reg64, src: Reg64) {
        self.rex_w(src, dst);
        self.push(0x29);
        self.push(0xC0 | ((src.enc() & 7) << 3) | (dst.enc() & 7));
    }

    fn and_rr(&mut self, dst: Reg64, src: Reg64) {
        self.rex_w(src, dst);
        self.push(0x21);
        self.push(0xC0 | ((src.enc() & 7) << 3) | (dst.enc() & 7));
    }

    fn or_rr(&mut self, dst: Reg64, src: Reg64) {
        self.rex_w(src, dst);
        self.push(0x09);
        self.push(0xC0 | ((src.enc() & 7) << 3) | (dst.enc() & 7));
    }

    fn xor_rr(&mut self, dst: Reg64, src: Reg64) {
        self.rex_w(src, dst);
        self.push(0x31);
        self.push(0xC0 | ((src.enc() & 7) << 3) | (dst.enc() & 7));
    }

    fn cmp_rr(&mut self, left: Reg64, right: Reg64) {
        self.rex_w(right, left);
        self.push(0x39);
        self.push(0xC0 | ((right.enc() & 7) << 3) | (left.enc() & 7));
    }

    fn test_rr(&mut self, a: Reg64, b: Reg64) {
        self.rex_w(b, a);
        self.push(0x85);
        self.push(0xC0 | ((b.enc() & 7) << 3) | (a.enc() & 7));
    }

    fn imul_rr(&mut self, dst: Reg64, src: Reg64) {
        self.rex_w(dst, src);
        self.push(0x0F);
        self.push(0xAF);
        self.push(0xC0 | ((dst.enc() & 7) << 3) | (src.enc() & 7));
    }

    fn neg_r(&mut self, r: Reg64) {
        self.rex_w(Reg64::Rax, r);
        self.push(0xF7);
        self.push(0xD8 | (r.enc() & 7));
    }

    fn cqo(&mut self) {
        self.push(0x48);
        self.push(0x99);
    }

    fn idiv_r(&mut self, r: Reg64) {
        self.rex_w(Reg64::Rax, r);
        self.push(0xF7);
        self.push(0xF8 | (r.enc() & 7));
    }

    fn div_r(&mut self, r: Reg64) {
        self.rex_w(Reg64::Rax, r);
        self.push(0xF7);
        self.push(0xF0 | (r.enc() & 7));
    }

    fn add_ri32(&mut self, dst: Reg64, imm: i32) {
        self.rex_w(Reg64::Rax, dst);
        if (-128..=127).contains(&imm) {
            self.push(0x83);
            self.push(0xC0 | (dst.enc() & 7));
            self.push(imm as i8 as u8);
        } else {
            self.push(0x81);
            self.push(0xC0 | (dst.enc() & 7));
            self.push_slice(&imm.to_le_bytes());
        }
    }

    fn sub_ri32(&mut self, dst: Reg64, imm: i32) {
        self.rex_w(Reg64::Rax, dst);
        if (-128..=127).contains(&imm) {
            self.push(0x83);
            self.push(0xE8 | (dst.enc() & 7));
            self.push(imm as i8 as u8);
        } else {
            self.push(0x81);
            self.push(0xE8 | (dst.enc() & 7));
            self.push_slice(&imm.to_le_bytes());
        }
    }

    fn cmp_ri32(&mut self, dst: Reg64, imm: i32) {
        self.rex_w(Reg64::Rax, dst);
        if (-128..=127).contains(&imm) {
            self.push(0x83);
            self.push(0xF8 | (dst.enc() & 7));
            self.push(imm as i8 as u8);
        } else {
            self.push(0x81);
            self.push(0xF8 | (dst.enc() & 7));
            self.push_slice(&imm.to_le_bytes());
        }
    }

    fn xor_ri8(&mut self, dst: Reg64, imm: u8) {
        self.rex_w(Reg64::Rax, dst);
        self.push(0x83);
        self.push(0xF0 | (dst.enc() & 7));
        self.push(imm);
    }

    fn inc_r(&mut self, r: Reg64) {
        self.rex_w(Reg64::Rax, r);
        self.push(0xFF);
        self.push(0xC0 | (r.enc() & 7));
    }

    fn dec_r(&mut self, r: Reg64) {
        self.rex_w(Reg64::Rax, r);
        self.push(0xFF);
        self.push(0xC8 | (r.enc() & 7));
    }

    fn shr_ri8(&mut self, r: Reg64, shift: u8) {
        self.rex_w(Reg64::Rax, r);
        self.push(0xC1);
        self.push(0xE8 | (r.enc() & 7));
        self.push(shift);
    }

    fn add_rdx_imm8(&mut self, imm: u8) {
        // add dl, imm8
        self.push(0x80);
        self.push(0xC2);
        self.push(imm);
    }

    fn setcc_rax(&mut self, cc: CondCode) {
        self.push(0x0F);
        self.push(cc.setcc_opcode());
        self.push(0xC0); // al
        // movzx eax, al
        self.push(0x0F);
        self.push(0xB6);
        self.push(0xC0);
    }

    fn ret(&mut self) {
        self.push(0xC3);
    }

    fn syscall(&mut self) {
        self.push(0x0F);
        self.push(0x05);
    }
}

// -----------------------------------------------------------------------------
// Static Subset Type Inference & Verification
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValTy {
    Uninit,
    Int,
    Bool,
    Str,
    Unit,
    DeadFloat,
    DeadVariant,
}

impl ValTy {
    fn join(self, other: Self) -> Result<Self, String> {
        if self == Self::Uninit {
            return Ok(other);
        }
        if other == Self::Uninit || self == other {
            return Ok(self);
        }
        Err(format!(
            "conflicting register types {:?} vs {:?} in x64 backend",
            self, other
        ))
    }

    fn require_live(self, ctx: &str) -> Result<Self, String> {
        match self {
            ValTy::DeadFloat => Err(format!(
                "unsupported construct in x64 backend: `Float` used at {}",
                ctx
            )),
            ValTy::DeadVariant => Err(format!(
                "unsupported construct in x64 backend: `Choice`/`Option`/`Result` used at {}",
                ctx
            )),
            ValTy::Uninit => Err(format!(
                "uninitialized register read in x64 backend at {}",
                ctx
            )),
            other => Ok(other),
        }
    }
}

struct VerifiedModule {
    fn_reg_tys: Vec<Vec<ValTy>>,
    #[allow(dead_code)]
    fn_ret_tys: Vec<ValTy>,
    fn_indices: HashMap<String, usize>,
    extern_set: HashSet<String>,
    reachable: Vec<bool>,
}

fn reachable_block_ids(func: &IrFunction) -> HashSet<usize> {
    let mut visited = HashSet::new();
    let Some(entry_id) = func.blocks.first().map(|b| b.id) else {
        return visited;
    };
    let by_id: HashMap<usize, &syla_ir::BasicBlock> =
        func.blocks.iter().map(|b| (b.id, b)).collect();
    let mut stack = vec![entry_id];
    visited.insert(entry_id);
    while let Some(id) = stack.pop() {
        if let Some(bb) = by_id.get(&id) {
            match &bb.terminator {
                Terminator::Jump(next) => {
                    if visited.insert(*next) {
                        stack.push(*next);
                    }
                }
                Terminator::Branch {
                    then_bb, else_bb, ..
                } => {
                    if visited.insert(*then_bb) {
                        stack.push(*then_bb);
                    }
                    if visited.insert(*else_bb) {
                        stack.push(*else_bb);
                    }
                }
                Terminator::Return(_) => {}
            }
        }
    }
    visited
}

#[allow(unreachable_patterns)]
fn verify_and_type_module(module: &IrModule) -> Result<VerifiedModule, String> {
    if module.functions.is_empty() {
        return Err("x64 backend cannot compile empty IR module".to_string());
    }
    if module.main_fn >= module.functions.len() {
        return Err("x64 backend invalid main_fn index".to_string());
    }
    let extern_set: HashSet<String> = module
        .extern_fns
        .iter()
        .cloned()
        .chain(module.extern_sigs.iter().map(|s| s.name.clone()))
        .collect();

    for cap in &module.capabilities {
        if !matches!(cap, Capability::Console) {
            return Err(format!(
                "unsupported capability `{}` in x64 backend (only Console output is supported)",
                cap.canonical_name()
            ));
        }
    }

    let fn_indices: HashMap<String, usize> = module
        .functions
        .iter()
        .enumerate()
        .map(|(i, f)| (f.name.clone(), i))
        .collect();

    let mut fn_reg_tys: Vec<Vec<ValTy>> = module
        .functions
        .iter()
        .map(|f| vec![ValTy::Uninit; f.num_regs.max(f.params.len() + f.num_captures)])
        .collect();
    let mut fn_ret_tys: Vec<ValTy> = vec![ValTy::Uninit; module.functions.len()];

    // Seed known export signatures if present.
    for exp in &module.exports {
        if let Some(&fi) = fn_indices.get(&exp.name) {
            for (pi, pty) in exp.params.iter().enumerate() {
                let vt = match pty.as_str() {
                    "Integer" => ValTy::Int,
                    "Boolean" => ValTy::Bool,
                    "Float" => {
                        return Err(format!(
                            "unsupported Float parameter `{}` on function `{}` in x64 backend",
                            pty, exp.name
                        ))
                    }
                    other => {
                        return Err(format!(
                            "unsupported parameter type `{}` on function `{}` in x64 backend",
                            other, exp.name
                        ))
                    }
                };
                if pi < fn_reg_tys[fi].len() {
                    fn_reg_tys[fi][pi] = fn_reg_tys[fi][pi].join(vt)?;
                }
            }
        }
    }

    // Determine which functions are reachable from `main_fn`.
    let mut reachable = vec![false; module.functions.len()];
    let mut work = vec![module.main_fn];
    reachable[module.main_fn] = true;
    while let Some(fi) = work.pop() {
        let f = &module.functions[fi];
        if f.num_captures > 0 {
            return Err(format!(
                "unsupported closures/captures in function `{}` in x64 backend",
                f.name
            ));
        }
        for bb in &f.blocks {
            for instr in &bb.instrs {
                if let IrInstr::Call {
                    callee: CallTarget::Named(name),
                    ..
                } = instr
                    && let Some(&callee_idx) = fn_indices.get(name)
                    && !reachable[callee_idx]
                {
                    reachable[callee_idx] = true;
                    work.push(callee_idx);
                }
            }
        }
    }

    // Fixed-point propagation across all reachable functions.
    for _pass in 0..32 {
        let mut changed = false;
        for (fi, func) in module.functions.iter().enumerate() {
            if !reachable[fi] {
                continue;
            }
            let mut reg_tys = fn_reg_tys[fi].clone();
            let mut ret_ty = fn_ret_tys[fi];

            let live_bbs = reachable_block_ids(func);
            for bb in &func.blocks {
                if !live_bbs.contains(&bb.id) {
                    continue;
                }
                for instr in &bb.instrs {
                    #[allow(unreachable_patterns)]
                    match instr {
                        IrInstr::LoadConst { dst, value } => {
                            let ty = match value {
                                IrConst::Int(_) => ValTy::Int,
                                IrConst::Bool(_) => ValTy::Bool,
                                IrConst::String(_) => ValTy::Str,
                                IrConst::Nothing => ValTy::Unit,
                                IrConst::Float(_) => ValTy::DeadFloat,
                                IrConst::Char(_) => {
                                    return Err(
                                        "unsupported construct in x64 backend: Character literal"
                                            .to_string(),
                                    )
                                }
                            };
                            reg_tys[*dst] = reg_tys[*dst].join(ty)?;
                        }
                        IrInstr::Copy { dst, src }
                        | IrInstr::Move { dst, src }
                        | IrInstr::Borrow { dst, src, .. }
                        | IrInstr::Clone { dst, src } => {
                            if reg_tys[*src] != ValTy::Uninit {
                                let t = reg_tys[*src].require_live("Copy/Move/Borrow/Clone")?;
                                reg_tys[*dst] = reg_tys[*dst].join(t)?;
                            }
                        }
                        IrInstr::BinOp {
                            dst,
                            op,
                            left,
                            right,
                        } => {
                            let lt = reg_tys[*left];
                            let rt = reg_tys[*right];
                            if lt == ValTy::DeadFloat || rt == ValTy::DeadFloat {
                                return Err(
                                    "unsupported construct in x64 backend: Float binary operation"
                                        .to_string(),
                                );
                            }
                            if lt != ValTy::Uninit && rt != ValTy::Uninit {
                                let l = lt.require_live("BinOp left")?;
                                let r = rt.require_live("BinOp right")?;
                                let res = infer_binop_ty(*op, l, r)?;
                                reg_tys[*dst] = reg_tys[*dst].join(res)?;
                            } else {
                                // Even if operands aren't resolved yet, infer comparison / logic outputs.
                                let approx = match op {
                                    BinaryOp::Eq
                                    | BinaryOp::NotEq
                                    | BinaryOp::Lt
                                    | BinaryOp::LtEq
                                    | BinaryOp::Gt
                                    | BinaryOp::GtEq
                                    | BinaryOp::And
                                    | BinaryOp::Or => ValTy::Bool,
                                    BinaryOp::Sub
                                    | BinaryOp::Mul
                                    | BinaryOp::Div
                                    | BinaryOp::Mod
                                    | BinaryOp::Pow => ValTy::Int,
                                    BinaryOp::Add => ValTy::Uninit,
                                };
                                if approx != ValTy::Uninit {
                                    reg_tys[*dst] = reg_tys[*dst].join(approx)?;
                                }
                            }
                        }
                        IrInstr::UnaryOp { dst, op, src } => {
                            if reg_tys[*src] != ValTy::Uninit {
                                let t = reg_tys[*src].require_live("UnaryOp")?;
                                match (op, t) {
                                    (UnaryOp::Neg, ValTy::Int) => {
                                        reg_tys[*dst] = reg_tys[*dst].join(ValTy::Int)?;
                                    }
                                    (UnaryOp::Not, ValTy::Bool) => {
                                        reg_tys[*dst] = reg_tys[*dst].join(ValTy::Bool)?;
                                    }
                                    _ => {
                                        return Err(format!(
                                            "unsupported UnaryOp {:?} on {:?} in x64 backend",
                                            op, t
                                        ))
                                    }
                                }
                            }
                        }
                        IrInstr::Cast { dst, src, target } => {
                            if reg_tys[*src] != ValTy::Uninit {
                                let t = reg_tys[*src].require_live("Cast")?;
                                let out = match (t, target) {
                                    (ValTy::Int, CastKind::Int)
                                    | (ValTy::Bool, CastKind::Int) => ValTy::Int,
                                    (ValTy::Bool, CastKind::Bool)
                                    | (ValTy::Int, CastKind::Bool) => ValTy::Bool,
                                    _ => {
                                        return Err(format!(
                                            "unsupported Cast {:?} -> {:?} in x64 backend",
                                            t, target
                                        ))
                                    }
                                };
                                reg_tys[*dst] = reg_tys[*dst].join(out)?;
                            }
                        }
                        IrInstr::MakeVariant {
                            dst,
                            choice,
                            variant,
                            payload,
                        } => {
                            if choice == "Option" && variant == "None" && payload.is_empty() {
                                // IR prelude always emits Option::None even if unused.
                                reg_tys[*dst] = reg_tys[*dst].join(ValTy::DeadVariant)?;
                            } else {
                                return Err(format!(
                                    "unsupported Choice variant `{}::{}` in x64 backend",
                                    choice, variant
                                ));
                            }
                        }
                        IrInstr::Call { dst, callee, args } => match callee {
                            CallTarget::Named(name) => {
                                if extern_set.contains(name) {
                                    return Err(format!(
                                        "unsupported extern FFI call `{}` in x64 backend",
                                        name
                                    ));
                                }
                                if let Some(&callee_idx) = fn_indices.get(name) {
                                    let callee_fn = &module.functions[callee_idx];
                                    if args.len() != callee_fn.params.len() {
                                        return Err(format!(
                                            "x64 call arity mismatch for `{}`: got {}, expected {}",
                                            name,
                                            args.len(),
                                            callee_fn.params.len()
                                        ));
                                    }
                                    for (pi, &arg_r) in args.iter().enumerate() {
                                        if reg_tys[arg_r] != ValTy::Uninit {
                                            let at = reg_tys[arg_r].require_live("call arg")?;
                                            let joined = fn_reg_tys[callee_idx][pi].join(at)?;
                                            if joined != fn_reg_tys[callee_idx][pi] {
                                                fn_reg_tys[callee_idx][pi] = joined;
                                                changed = true;
                                            }
                                        }
                                    }
                                    if fn_ret_tys[callee_idx] != ValTy::Uninit {
                                        reg_tys[*dst] =
                                            reg_tys[*dst].join(fn_ret_tys[callee_idx])?;
                                    }
                                } else {
                                    let out_ty = match name.as_str() {
                                        "math::min" | "math::max" => {
                                            if args.len() != 2 {
                                                return Err(format!(
                                                    "`{}` expected 2 arguments in x64 backend",
                                                    name
                                                ));
                                            }
                                            for &a in args {
                                                if reg_tys[a] != ValTy::Uninit {
                                                    let t = reg_tys[a].require_live(name)?;
                                                    if t != ValTy::Int {
                                                        return Err(format!(
                                                            "`{}` expects Integer in x64 backend",
                                                            name
                                                        ));
                                                    }
                                                }
                                            }
                                            ValTy::Int
                                        }
                                        "math::abs_int" => {
                                            if args.len() != 1 {
                                                return Err(
                                                    "`math::abs_int` expected 1 argument".into()
                                                );
                                            }
                                            if reg_tys[args[0]] != ValTy::Uninit
                                                && reg_tys[args[0]].require_live(name)? != ValTy::Int
                                            {
                                                return Err(
                                                    "`math::abs_int` expects Integer in x64 backend"
                                                        .into(),
                                                );
                                            }
                                            ValTy::Int
                                        }
                                        "len" | "text::len" => {
                                            if args.len() != 1 {
                                                return Err("`len` expected 1 argument".into());
                                            }
                                            if reg_tys[args[0]] != ValTy::Uninit
                                                && reg_tys[args[0]].require_live(name)? != ValTy::Str
                                            {
                                                return Err(
                                                    "`len` on non-String is unsupported in x64 backend"
                                                        .into(),
                                                );
                                            }
                                            ValTy::Int
                                        }
                                        _ => {
                                            return Err(format!(
                                                "unsupported builtin `{}` in x64 backend",
                                                name
                                            ))
                                        }
                                    };
                                    reg_tys[*dst] = reg_tys[*dst].join(out_ty)?;
                                }
                            }
                            CallTarget::Dynamic(_) => {
                                return Err(
                                    "unsupported dynamic closure call in x64 backend".to_string()
                                )
                            }
                        },
                        IrInstr::Yield { src } => {
                            if reg_tys[*src] != ValTy::Uninit {
                                let _ = reg_tys[*src].require_live("Yield")?;
                            }
                        }
                        IrInstr::Assert { cond, .. } => {
                            if reg_tys[*cond] != ValTy::Uninit
                                && reg_tys[*cond].require_live("Assert")? != ValTy::Bool
                            {
                                return Err("Assert condition must be Boolean in x64 backend".into());
                            }
                        }
                        IrInstr::Drop { .. } | IrInstr::Nop => {}
                        IrInstr::MakeList { .. } => {
                            return Err("unsupported construct in x64 backend: MakeList".to_string())
                        }
                        IrInstr::MakeMap { .. } => {
                            return Err("unsupported construct in x64 backend: MakeMap".to_string())
                        }
                        IrInstr::MakeTuple { .. } => {
                            return Err(
                                "unsupported construct in x64 backend: MakeTuple".to_string()
                            )
                        }
                        IrInstr::MakeRecord { name, .. } => {
                            return Err(format!(
                                "unsupported construct in x64 backend: Record `{}`",
                                name
                            ))
                        }
                        IrInstr::MakeClosure { fn_name, .. } => {
                            return Err(format!(
                                "unsupported construct in x64 backend: Closure `{}`",
                                fn_name
                            ))
                        }
                        IrInstr::GetField { field, .. } | IrInstr::SetField { field, .. } => {
                            return Err(format!(
                                "unsupported construct in x64 backend: field access `{}`",
                                field
                            ))
                        }
                        IrInstr::GetIndex { .. } | IrInstr::SetIndex { .. } => {
                            return Err("unsupported construct in x64 backend: indexing".to_string())
                        }
                        IrInstr::IsVariant { variant, .. } => {
                            return Err(format!(
                                "unsupported construct in x64 backend: variant match `{}`",
                                variant
                            ))
                        }
                        IrInstr::UnwrapVariantField { .. } | IrInstr::UnwrapOrReturn { .. } => {
                            return Err(
                                "unsupported construct in x64 backend: Choice/Option/Result unwrap"
                                    .to_string(),
                            )
                        }
                        IrInstr::CallMethod { method, .. } => {
                            return Err(format!(
                                "unsupported construct in x64 backend: method call `.{}()`",
                                method
                            ))
                        }
                        IrInstr::Spawn { .. } | IrInstr::Await { .. } => {
                            return Err(
                                "unsupported construct in x64 backend: concurrency Spawn/Await"
                                    .to_string(),
                            )
                        }
                        other => {
                            return Err(format!(
                                "unsupported IR instruction in x64 backend: {:?}",
                                other
                            ))
                        }
                    }
                }

                #[allow(unreachable_patterns)]
                match &bb.terminator {
                    Terminator::Jump(_) => {}
                    Terminator::Branch { cond, .. } => {
                        if reg_tys[*cond] != ValTy::Uninit
                            && reg_tys[*cond].require_live("Branch")? != ValTy::Bool
                        {
                            return Err("Branch condition must be Boolean in x64 backend".into());
                        }
                    }
                    Terminator::Return(Some(r)) => {
                        if reg_tys[*r] != ValTy::Uninit {
                            let t = reg_tys[*r].require_live("Return")?;
                            ret_ty = ret_ty.join(t)?;
                        }
                    }
                    Terminator::Return(None) => {
                        ret_ty = ret_ty.join(ValTy::Unit)?;
                    }
                    other => {
                        return Err(format!(
                            "unsupported IR terminator in x64 backend: {:?}",
                            other
                        ))
                    }
                }
            }

            if reg_tys != fn_reg_tys[fi] {
                fn_reg_tys[fi] = reg_tys;
                changed = true;
            }
            if ret_ty != fn_ret_tys[fi] {
                fn_ret_tys[fi] = ret_ty;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // Final verification: every read register in reachable functions must be a concrete supported type.
    for (fi, func) in module.functions.iter().enumerate() {
        if !reachable[fi] {
            continue;
        }
        let tys = &fn_reg_tys[fi];
        for (pi, _) in func.params.iter().enumerate() {
            let _ = tys[pi].require_live(&format!("fn `{}` param #{}", func.name, pi))?;
        }
        let live_bbs = reachable_block_ids(func);
        for bb in &func.blocks {
            if !live_bbs.contains(&bb.id) {
                continue;
            }
            for instr in &bb.instrs {
                match instr {
                    IrInstr::Copy { src, .. }
                    | IrInstr::Move { src, .. }
                    | IrInstr::Borrow { src, .. }
                    | IrInstr::Clone { src, .. }
                    | IrInstr::UnaryOp { src, .. }
                    | IrInstr::Cast { src, .. } => {
                        let _ = tys[*src].require_live(&func.name)?;
                    }
                    IrInstr::BinOp {
                        op, left, right, ..
                    } => {
                        let l = tys[*left].require_live(&func.name)?;
                        let r = tys[*right].require_live(&func.name)?;
                        let _ = infer_binop_ty(*op, l, r)?;
                    }
                    IrInstr::Call { callee, args, .. } => {
                        for &a in args {
                            let _ = tys[a].require_live(&func.name)?;
                        }
                        if let CallTarget::Named(name) = callee
                            && let Some(&cidx) = fn_indices.get(name)
                        {
                            let _ = fn_ret_tys[cidx].require_live(name)?;
                        }
                    }
                    IrInstr::Yield { src } => {
                        let _ = tys[*src].require_live(&format!("Yield in `{}`", func.name))?;
                    }
                    IrInstr::Assert { cond, .. }
                        if tys[*cond].require_live("Assert")? != ValTy::Bool =>
                    {
                        return Err("Assert requires Boolean in x64 backend".into());
                    }
                    _ => {}
                }
            }
            match &bb.terminator {
                Terminator::Branch { cond, .. } => {
                    if tys[*cond].require_live("Branch")? != ValTy::Bool {
                        return Err("Branch requires Boolean in x64 backend".into());
                    }
                }
                Terminator::Return(Some(r)) => {
                    let _ = tys[*r].require_live("Return")?;
                }
                _ => {}
            }
        }
    }

    Ok(VerifiedModule {
        fn_reg_tys,
        fn_ret_tys,
        fn_indices,
        extern_set,
        reachable,
    })
}

fn infer_binop_ty(op: BinaryOp, l: ValTy, r: ValTy) -> Result<ValTy, String> {
    match (l, r) {
        (ValTy::Int, ValTy::Int) => match op {
            BinaryOp::Add
            | BinaryOp::Sub
            | BinaryOp::Mul
            | BinaryOp::Div
            | BinaryOp::Mod
            | BinaryOp::Pow => Ok(ValTy::Int),
            BinaryOp::Eq
            | BinaryOp::NotEq
            | BinaryOp::Lt
            | BinaryOp::LtEq
            | BinaryOp::Gt
            | BinaryOp::GtEq => Ok(ValTy::Bool),
            _ => Err(format!("unsupported Integer BinOp {:?} in x64 backend", op)),
        },
        (ValTy::Bool, ValTy::Bool) => match op {
            BinaryOp::Eq | BinaryOp::NotEq | BinaryOp::And | BinaryOp::Or => Ok(ValTy::Bool),
            _ => Err(format!("unsupported Boolean BinOp {:?} in x64 backend", op)),
        },
        (ValTy::Str, ValTy::Str) => match op {
            BinaryOp::Eq | BinaryOp::NotEq => Ok(ValTy::Bool),
            BinaryOp::Add => Err(
                "unsupported construct in x64 backend: dynamic String concatenation (`+`)"
                    .to_string(),
            ),
            _ => Err(format!("unsupported String BinOp {:?} in x64 backend", op)),
        },
        _ => Err(format!(
            "unsupported operand types {:?} {:?} {:?} in x64 backend",
            l, op, r
        )),
    }
}

// -----------------------------------------------------------------------------
// Read-Only Data Pool (.rdata)
// -----------------------------------------------------------------------------

#[derive(Default)]
struct RdataPool {
    bytes: Vec<u8>,
    str_offsets: HashMap<String, usize>,
    raw_offsets: HashMap<Vec<u8>, usize>,
}

impl RdataPool {
    /// Interns a SYLA string object: `[u64 byte_len][utf8 bytes...][u8 0]`, 8-byte aligned.
    fn intern_syla_str(&mut self, s: &str) -> usize {
        if let Some(&off) = self.str_offsets.get(s) {
            return off;
        }
        while !self.bytes.len().is_multiple_of(8) {
            self.bytes.push(0);
        }
        let off = self.bytes.len();
        self.bytes.extend_from_slice(&(s.len() as u64).to_le_bytes());
        self.bytes.extend_from_slice(s.as_bytes());
        self.bytes.push(0);
        self.str_offsets.insert(s.to_string(), off);
        off
    }

    fn intern_raw(&mut self, data: &[u8]) -> usize {
        if let Some(&off) = self.raw_offsets.get(data) {
            return off;
        }
        let off = self.bytes.len();
        self.bytes.extend_from_slice(data);
        self.raw_offsets.insert(data.to_vec(), off);
        off
    }
}

// -----------------------------------------------------------------------------
// IR -> x86-64 Code Emission
// -----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetOsKind {
    WinPe,
    LinuxElf,
    CoffObj,
}

const IAT_GET_STD_HANDLE: usize = 0;
const IAT_WRITE_FILE: usize = 1;
const IAT_EXIT_PROCESS: usize = 2;

const COFF_SYM_YIELD_I64: usize = 0;
const COFF_SYM_YIELD_BOOL: usize = 1;
const COFF_SYM_YIELD_STR: usize = 2;
const COFF_SYM_TRAP: usize = 3;

struct RtLabels {
    yield_i64: usize,
    yield_bool: usize,
    yield_str: usize,
    str_eq: usize,
    div_i64: usize,
    mod_i64: usize,
    pow_i64: usize,
    fail: usize,
    write_bytes: usize,
}

fn emit_x64_program(
    module: &IrModule,
    verified: &VerifiedModule,
    os: TargetOsKind,
) -> Result<(Asm, RdataPool), String> {
    let mut a = Asm::new_default();
    let mut rdata = RdataPool::default();

    let nl_off = rdata.intern_raw(b"\n");
    let true_nl_off = rdata.intern_raw(b"true\n");
    let false_nl_off = rdata.intern_raw(b"false\n");
    let nothing_str_off = rdata.intern_syla_str("nothing");
    let err_div0_off = rdata.intern_raw(b"Runtime error: division by zero\n");
    let err_mod0_off = rdata.intern_raw(b"Runtime error: modulo by zero\n");
    let err_ovf_off = rdata.intern_raw(b"Runtime error: signed integer division overflow\n");
    let err_neg_pow_off = rdata.intern_raw(b"Runtime error: negative exponent\n");
    let err_assert_off = rdata.intern_raw(b"Assertion failure: Assertion failed\n");

    let rt = RtLabels {
        yield_i64: a.new_label(),
        yield_bool: a.new_label(),
        yield_str: a.new_label(),
        str_eq: a.new_label(),
        div_i64: a.new_label(),
        mod_i64: a.new_label(),
        pow_i64: a.new_label(),
        fail: a.new_label(),
        write_bytes: a.new_label(),
    };

    let fn_labels: Vec<usize> = (0..module.functions.len())
        .map(|_| a.new_label())
        .collect();
    let entry_label = a.new_label();

    // Entry point `_start` sits at offset 0 of `.text` so PE/ELF entry RVA is clean.
    a.bind_label(entry_label);
    match os {
        TargetOsKind::WinPe => {
            a.push_r64(Reg64::Rbp);
            a.mov_rr(Reg64::Rbp, Reg64::Rsp);
            a.sub_ri32(Reg64::Rsp, 32);
            a.call_label(fn_labels[module.main_fn]);
            a.xor_rr(Reg64::Rcx, Reg64::Rcx);
            a.call_iat(IAT_EXIT_PROCESS);
        }
        TargetOsKind::LinuxElf => {
            a.push_r64(Reg64::Rbp);
            a.mov_rr(Reg64::Rbp, Reg64::Rsp);
            a.sub_ri32(Reg64::Rsp, 32);
            a.call_label(fn_labels[module.main_fn]);
            a.mov_ri64(Reg64::Rax, 60); // sys_exit
            a.xor_rr(Reg64::Rdi, Reg64::Rdi);
            a.syscall();
        }
        TargetOsKind::CoffObj => {
            a.push_r64(Reg64::Rbp);
            a.mov_rr(Reg64::Rbp, Reg64::Rsp);
            a.sub_ri32(Reg64::Rsp, 32);
            a.call_label(fn_labels[module.main_fn]);
            a.xor_rr(Reg64::Rax, Reg64::Rax);
            a.mov_rr(Reg64::Rsp, Reg64::Rbp);
            a.pop_r64(Reg64::Rbp);
            a.ret();
        }
    }

    // Emit user functions
    for (fi, func) in module.functions.iter().enumerate() {
        if !verified.reachable[fi] {
            continue;
        }
        a.bind_label(fn_labels[fi]);
        emit_ir_function(
            &mut a,
            &mut rdata,
            func,
            &verified.fn_reg_tys[fi],
            &verified.fn_indices,
            &fn_labels,
            &verified.extern_set,
            &rt,
            os,
            nothing_str_off,
            err_assert_off,
        )?;
    }

    // Emit runtime helpers
    emit_runtime_helpers(
        &mut a,
        &rt,
        os,
        nl_off,
        true_nl_off,
        false_nl_off,
        err_div0_off,
        err_mod0_off,
        err_ovf_off,
        err_neg_pow_off,
    );

    Ok((a, rdata))
}

impl Asm {
    fn new_default() -> Self {
        Self::default()
    }
}

#[allow(clippy::too_many_arguments, unreachable_patterns)]
fn emit_ir_function(
    a: &mut Asm,
    rdata: &mut RdataPool,
    func: &IrFunction,
    reg_tys: &[ValTy],
    fn_indices: &HashMap<String, usize>,
    fn_labels: &[usize],
    extern_set: &HashSet<String>,
    rt: &RtLabels,
    os: TargetOsKind,
    nothing_str_off: usize,
    err_assert_off: usize,
) -> Result<(), String> {
    let max_call_args = func
        .blocks
        .iter()
        .flat_map(|b| b.instrs.iter())
        .filter_map(|ins| match ins {
            IrInstr::Call { args, .. } => Some(args.len()),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let extra_stack_args = max_call_args.saturating_sub(4);
    let num_regs = reg_tys.len().max(1);
    let raw_frame = (num_regs * 8) + 32 + (extra_stack_args * 8) + 16;
    let frame_size = (raw_frame + 15) & !15;

    let reg_disp = |r: usize| -> i32 { -(((r + 1) * 8) as i32) };

    // Prologue
    a.push_r64(Reg64::Rbp);
    a.mov_rr(Reg64::Rbp, Reg64::Rsp);
    a.sub_ri32(Reg64::Rsp, frame_size as i32);

    // Save incoming Win64 parameters into register slots 0..params.len()
    for pi in 0..func.params.len() {
        let d = reg_disp(pi);
        match pi {
            0 => a.mov_rbp_r(d, Reg64::Rcx),
            1 => a.mov_rbp_r(d, Reg64::Rdx),
            2 => a.mov_rbp_r(d, Reg64::R8),
            3 => a.mov_rbp_r(d, Reg64::R9),
            k => {
                let caller_disp = 48 + ((k - 4) * 8) as i32;
                a.mov_r_rbp(Reg64::Rax, caller_disp);
                a.mov_rbp_r(d, Reg64::Rax);
            }
        }
    }

    let live_bbs = reachable_block_ids(func);
    let bb_labels: HashMap<usize, usize> = func
        .blocks
        .iter()
        .filter(|bb| live_bbs.contains(&bb.id))
        .map(|bb| (bb.id, a.new_label()))
        .collect();

    for bb in &func.blocks {
        if !live_bbs.contains(&bb.id) {
            continue;
        }
        a.bind_label(bb_labels[&bb.id]);
        for instr in &bb.instrs {
            match instr {
                IrInstr::LoadConst { dst, value } => {
                    let d = reg_disp(*dst);
                    match value {
                        IrConst::Int(v) => {
                            a.mov_ri64(Reg64::Rax, *v);
                            a.mov_rbp_r(d, Reg64::Rax);
                        }
                        IrConst::Bool(b) => {
                            a.mov_ri64(Reg64::Rax, if *b { 1 } else { 0 });
                            a.mov_rbp_r(d, Reg64::Rax);
                        }
                        IrConst::String(s) => {
                            let off = rdata.intern_syla_str(s);
                            a.lea_rip_data(Reg64::Rax, off);
                            a.mov_rbp_r(d, Reg64::Rax);
                        }
                        IrConst::Nothing => {
                            a.xor_rr(Reg64::Rax, Reg64::Rax);
                            a.mov_rbp_r(d, Reg64::Rax);
                        }
                        IrConst::Float(_) => {
                            // Dead prelude constant (verified unused by `verify_and_type_module`).
                        }
                        IrConst::Char(_) => {
                            return Err("Character literal unsupported in x64 backend".into())
                        }
                    }
                }
                IrInstr::Copy { dst, src }
                | IrInstr::Move { dst, src }
                | IrInstr::Borrow { dst, src, .. }
                | IrInstr::Clone { dst, src } => {
                    a.mov_r_rbp(Reg64::Rax, reg_disp(*src));
                    a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                }
                IrInstr::BinOp {
                    dst,
                    op,
                    left,
                    right,
                } => {
                    let lt = reg_tys[*left];
                    a.mov_r_rbp(Reg64::Rax, reg_disp(*left));
                    a.mov_r_rbp(Reg64::Rcx, reg_disp(*right));
                    if lt == ValTy::Str {
                        a.mov_rr(Reg64::Rdx, Reg64::Rcx);
                        a.mov_rr(Reg64::Rcx, Reg64::Rax);
                        a.call_label(rt.str_eq);
                        if *op == BinaryOp::NotEq {
                            a.xor_ri8(Reg64::Rax, 1);
                        }
                        a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                        continue;
                    }
                    match op {
                        BinaryOp::Add => a.add_rr(Reg64::Rax, Reg64::Rcx),
                        BinaryOp::Sub => a.sub_rr(Reg64::Rax, Reg64::Rcx),
                        BinaryOp::Mul => a.imul_rr(Reg64::Rax, Reg64::Rcx),
                        BinaryOp::Div => {
                            a.mov_rr(Reg64::Rdx, Reg64::Rcx);
                            a.mov_rr(Reg64::Rcx, Reg64::Rax);
                            a.call_label(rt.div_i64);
                        }
                        BinaryOp::Mod => {
                            a.mov_rr(Reg64::Rdx, Reg64::Rcx);
                            a.mov_rr(Reg64::Rcx, Reg64::Rax);
                            a.call_label(rt.mod_i64);
                        }
                        BinaryOp::Pow => {
                            a.mov_rr(Reg64::Rdx, Reg64::Rcx);
                            a.mov_rr(Reg64::Rcx, Reg64::Rax);
                            a.call_label(rt.pow_i64);
                        }
                        BinaryOp::And => a.and_rr(Reg64::Rax, Reg64::Rcx),
                        BinaryOp::Or => a.or_rr(Reg64::Rax, Reg64::Rcx),
                        BinaryOp::Eq => {
                            a.cmp_rr(Reg64::Rax, Reg64::Rcx);
                            a.setcc_rax(CondCode::E);
                        }
                        BinaryOp::NotEq => {
                            a.cmp_rr(Reg64::Rax, Reg64::Rcx);
                            a.setcc_rax(CondCode::Ne);
                        }
                        BinaryOp::Lt => {
                            a.cmp_rr(Reg64::Rax, Reg64::Rcx);
                            a.setcc_rax(CondCode::L);
                        }
                        BinaryOp::LtEq => {
                            a.cmp_rr(Reg64::Rax, Reg64::Rcx);
                            a.setcc_rax(CondCode::Le);
                        }
                        BinaryOp::Gt => {
                            a.cmp_rr(Reg64::Rax, Reg64::Rcx);
                            a.setcc_rax(CondCode::G);
                        }
                        BinaryOp::GtEq => {
                            a.cmp_rr(Reg64::Rax, Reg64::Rcx);
                            a.setcc_rax(CondCode::Ge);
                        }
                    }
                    a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                }
                IrInstr::UnaryOp { dst, op, src } => {
                    a.mov_r_rbp(Reg64::Rax, reg_disp(*src));
                    match op {
                        UnaryOp::Neg => a.neg_r(Reg64::Rax),
                        UnaryOp::Not => a.xor_ri8(Reg64::Rax, 1),
                    }
                    a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                }
                IrInstr::Cast { dst, src, target } => {
                    a.mov_r_rbp(Reg64::Rax, reg_disp(*src));
                    match target {
                        CastKind::Int => {}
                        CastKind::Bool => {
                            a.test_rr(Reg64::Rax, Reg64::Rax);
                            a.setcc_rax(CondCode::Ne);
                        }
                        other => {
                            return Err(format!("unsupported Cast {:?} in x64 backend", other))
                        }
                    }
                    a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                }
                IrInstr::Call { dst, callee, args } => {
                    let CallTarget::Named(name) = callee else {
                        return Err("unsupported dynamic call in x64 backend".into());
                    };
                    if extern_set.contains(name) {
                        return Err(format!("unsupported FFI call `{}` in x64 backend", name));
                    }
                    if let Some(&cidx) = fn_indices.get(name) {
                        // Load stack args >= 4 first (using Rax as scratch)
                        for (ai, &ar) in args.iter().enumerate().skip(4) {
                            a.mov_r_rbp(Reg64::Rax, reg_disp(ar));
                            a.mov_rsp_r((32 + (ai - 4) * 8) as i32, Reg64::Rax);
                        }
                        for (ai, &ar) in args.iter().enumerate().take(4) {
                            let target_reg = match ai {
                                0 => Reg64::Rcx,
                                1 => Reg64::Rdx,
                                2 => Reg64::R8,
                                _ => Reg64::R9,
                            };
                            a.mov_r_rbp(target_reg, reg_disp(ar));
                        }
                        a.call_label(fn_labels[cidx]);
                        a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                    } else {
                        match name.as_str() {
                            "math::min" => {
                                a.mov_r_rbp(Reg64::Rax, reg_disp(args[0]));
                                a.mov_r_rbp(Reg64::Rcx, reg_disp(args[1]));
                                a.cmp_rr(Reg64::Rax, Reg64::Rcx);
                                let skip = a.new_label();
                                a.jcc_label(CondCode::Le, skip);
                                a.mov_rr(Reg64::Rax, Reg64::Rcx);
                                a.bind_label(skip);
                                a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                            }
                            "math::max" => {
                                a.mov_r_rbp(Reg64::Rax, reg_disp(args[0]));
                                a.mov_r_rbp(Reg64::Rcx, reg_disp(args[1]));
                                a.cmp_rr(Reg64::Rax, Reg64::Rcx);
                                let skip = a.new_label();
                                a.jcc_label(CondCode::Ge, skip);
                                a.mov_rr(Reg64::Rax, Reg64::Rcx);
                                a.bind_label(skip);
                                a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                            }
                            "math::abs_int" => {
                                a.mov_r_rbp(Reg64::Rax, reg_disp(args[0]));
                                a.cmp_ri32(Reg64::Rax, 0);
                                let skip = a.new_label();
                                a.jcc_label(CondCode::Ge, skip);
                                a.neg_r(Reg64::Rax);
                                a.bind_label(skip);
                                a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                            }
                            "len" | "text::len" => {
                                a.mov_r_rbp(Reg64::Rcx, reg_disp(args[0]));
                                a.mov_r_mem(Reg64::Rax, Reg64::Rcx, 0);
                                a.mov_rbp_r(reg_disp(*dst), Reg64::Rax);
                            }
                            other => {
                                return Err(format!(
                                    "unsupported builtin `{}` in x64 backend",
                                    other
                                ))
                            }
                        }
                    }
                }
                IrInstr::Yield { src } => {
                    let ty = reg_tys[*src];
                    match ty {
                        ValTy::Int => {
                            a.mov_r_rbp(Reg64::Rcx, reg_disp(*src));
                            if os == TargetOsKind::CoffObj {
                                a.call_coff_ext(COFF_SYM_YIELD_I64);
                            } else {
                                a.call_label(rt.yield_i64);
                            }
                        }
                        ValTy::Bool => {
                            a.mov_r_rbp(Reg64::Rcx, reg_disp(*src));
                            if os == TargetOsKind::CoffObj {
                                a.call_coff_ext(COFF_SYM_YIELD_BOOL);
                            } else {
                                a.call_label(rt.yield_bool);
                            }
                        }
                        ValTy::Str => {
                            a.mov_r_rbp(Reg64::Rcx, reg_disp(*src));
                            if os == TargetOsKind::CoffObj {
                                a.call_coff_ext(COFF_SYM_YIELD_STR);
                            } else {
                                a.call_label(rt.yield_str);
                            }
                        }
                        ValTy::Unit => {
                            a.lea_rip_data(Reg64::Rcx, nothing_str_off);
                            if os == TargetOsKind::CoffObj {
                                a.call_coff_ext(COFF_SYM_YIELD_STR);
                            } else {
                                a.call_label(rt.yield_str);
                            }
                        }
                        other => {
                            return Err(format!("unsupported Yield type {:?} in x64 backend", other))
                        }
                    }
                }
                IrInstr::Assert { cond, message } => {
                    let msg_off = if let Some(m) = message {
                        let full = format!("Assertion failure: {}\n", m);
                        (rdata.intern_raw(full.as_bytes()), full.len())
                    } else {
                        (err_assert_off, 36)
                    };
                    a.mov_r_rbp(Reg64::Rax, reg_disp(*cond));
                    a.test_rr(Reg64::Rax, Reg64::Rax);
                    let ok_lbl = a.new_label();
                    a.jcc_label(CondCode::Ne, ok_lbl);
                    a.lea_rip_data(Reg64::Rcx, msg_off.0);
                    a.mov_ri64(Reg64::Rdx, msg_off.1 as i64);
                    if os == TargetOsKind::CoffObj {
                        a.call_coff_ext(COFF_SYM_TRAP);
                    } else {
                        a.call_label(rt.fail);
                    }
                    a.bind_label(ok_lbl);
                }
                IrInstr::Drop { .. } | IrInstr::Nop | IrInstr::MakeVariant { .. } => {}
                other => {
                    return Err(format!(
                        "unsupported IR instruction in x64 backend: {:?}",
                        other
                    ))
                }
            }
        }

        match &bb.terminator {
            Terminator::Jump(next) => {
                a.jmp_label(bb_labels[next]);
            }
            Terminator::Branch {
                cond,
                then_bb,
                else_bb,
            } => {
                a.mov_r_rbp(Reg64::Rax, reg_disp(*cond));
                a.test_rr(Reg64::Rax, Reg64::Rax);
                a.jcc_label(CondCode::Ne, bb_labels[then_bb]);
                a.jmp_label(bb_labels[else_bb]);
            }
            Terminator::Return(opt) => {
                if let Some(r) = opt {
                    a.mov_r_rbp(Reg64::Rax, reg_disp(*r));
                } else {
                    a.xor_rr(Reg64::Rax, Reg64::Rax);
                }
                a.mov_rr(Reg64::Rsp, Reg64::Rbp);
                a.pop_r64(Reg64::Rbp);
                a.ret();
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_runtime_helpers(
    a: &mut Asm,
    rt: &RtLabels,
    os: TargetOsKind,
    nl_off: usize,
    true_nl_off: usize,
    false_nl_off: usize,
    err_div0_off: usize,
    err_mod0_off: usize,
    err_ovf_off: usize,
    err_neg_pow_off: usize,
) {
    // 1. __syla_rt_write_bytes(rcx = ptr, rdx = len)
    a.bind_label(rt.write_bytes);
    match os {
        TargetOsKind::WinPe => {
            a.push_r64(Reg64::Rbp);
            a.mov_rr(Reg64::Rbp, Reg64::Rsp);
            a.sub_ri32(Reg64::Rsp, 64);
            let done = a.new_label();
            a.test_rr(Reg64::Rdx, Reg64::Rdx);
            a.jcc_label(CondCode::E, done);
            a.mov_rbp_r(-8, Reg64::Rcx);
            a.mov_rbp_r(-16, Reg64::Rdx);
            a.mov_ri64(Reg64::Rcx, -11); // STD_OUTPUT_HANDLE
            a.call_iat(IAT_GET_STD_HANDLE);
            a.mov_rr(Reg64::Rcx, Reg64::Rax);
            a.mov_r_rbp(Reg64::Rdx, -8);
            a.mov_r_rbp(Reg64::R8, -16);
            a.lea_r_rbp(Reg64::R9, -24);
            a.mov_rsp_imm32(32, 0); // lpOverlapped = NULL
            a.call_iat(IAT_WRITE_FILE);
            a.bind_label(done);
            a.mov_rr(Reg64::Rsp, Reg64::Rbp);
            a.pop_r64(Reg64::Rbp);
            a.ret();
        }
        TargetOsKind::LinuxElf => {
            // sys_write(rdi=1, rsi=ptr, rdx=len)
            a.mov_rr(Reg64::Rsi, Reg64::Rcx);
            a.mov_ri64(Reg64::Rdi, 1);
            a.mov_ri64(Reg64::Rax, 1);
            a.syscall();
            a.ret();
        }
        TargetOsKind::CoffObj => {
            a.ret();
        }
    }

    // 2. __syla_rt_fail(rcx = ptr, rdx = len)
    a.bind_label(rt.fail);
    match os {
        TargetOsKind::WinPe => {
            a.push_r64(Reg64::Rbp);
            a.mov_rr(Reg64::Rbp, Reg64::Rsp);
            a.sub_ri32(Reg64::Rsp, 64);
            a.mov_rbp_r(-8, Reg64::Rcx);
            a.mov_rbp_r(-16, Reg64::Rdx);
            a.mov_ri64(Reg64::Rcx, -12); // STD_ERROR_HANDLE
            a.call_iat(IAT_GET_STD_HANDLE);
            a.mov_rr(Reg64::Rcx, Reg64::Rax);
            a.mov_r_rbp(Reg64::Rdx, -8);
            a.mov_r_rbp(Reg64::R8, -16);
            a.lea_r_rbp(Reg64::R9, -24);
            a.mov_rsp_imm32(32, 0);
            a.call_iat(IAT_WRITE_FILE);
            a.mov_ri64(Reg64::Rcx, 1);
            a.call_iat(IAT_EXIT_PROCESS);
        }
        TargetOsKind::LinuxElf => {
            a.mov_rr(Reg64::Rsi, Reg64::Rcx);
            a.mov_ri64(Reg64::Rdi, 2); // stderr
            a.mov_ri64(Reg64::Rax, 1);
            a.syscall();
            a.mov_ri64(Reg64::Rdi, 1);
            a.mov_ri64(Reg64::Rax, 60);
            a.syscall();
        }
        TargetOsKind::CoffObj => {
            a.call_coff_ext(COFF_SYM_TRAP);
            a.ret();
        }
    }

    // 3. __syla_rt_yield_str(rcx = syla_str_ptr)
    a.bind_label(rt.yield_str);
    a.push_r64(Reg64::Rbp);
    a.mov_rr(Reg64::Rbp, Reg64::Rsp);
    a.sub_ri32(Reg64::Rsp, 48);
    a.mov_r_mem(Reg64::Rdx, Reg64::Rcx, 0);
    a.lea_r_mem(Reg64::Rcx, Reg64::Rcx, 8);
    a.call_label(rt.write_bytes);
    a.lea_rip_data(Reg64::Rcx, nl_off);
    a.mov_ri64(Reg64::Rdx, 1);
    a.call_label(rt.write_bytes);
    a.mov_rr(Reg64::Rsp, Reg64::Rbp);
    a.pop_r64(Reg64::Rbp);
    a.ret();

    // 4. __syla_rt_yield_bool(rcx = b)
    a.bind_label(rt.yield_bool);
    a.push_r64(Reg64::Rbp);
    a.mov_rr(Reg64::Rbp, Reg64::Rsp);
    a.sub_ri32(Reg64::Rsp, 32);
    let is_false = a.new_label();
    let write_done = a.new_label();
    a.test_rr(Reg64::Rcx, Reg64::Rcx);
    a.jcc_label(CondCode::E, is_false);
    a.lea_rip_data(Reg64::Rcx, true_nl_off);
    a.mov_ri64(Reg64::Rdx, 5);
    a.jmp_label(write_done);
    a.bind_label(is_false);
    a.lea_rip_data(Reg64::Rcx, false_nl_off);
    a.mov_ri64(Reg64::Rdx, 6);
    a.bind_label(write_done);
    a.call_label(rt.write_bytes);
    a.mov_rr(Reg64::Rsp, Reg64::Rbp);
    a.pop_r64(Reg64::Rbp);
    a.ret();

    // 5. __syla_rt_yield_i64(rcx = val)
    // Stack buffer [rbp-40 .. rbp-8], end pointer in r9.
    a.bind_label(rt.yield_i64);
    a.push_r64(Reg64::Rbp);
    a.mov_rr(Reg64::Rbp, Reg64::Rsp);
    a.sub_ri32(Reg64::Rsp, 80);
    a.lea_r_rbp(Reg64::R9, -8); // end ptr
    a.mov_mem_byte_imm(Reg64::R9, b'\n');
    a.mov_rr(Reg64::R10, Reg64::R9); // save end_ptr + 0 ('\n' is at r10)
    a.xor_rr(Reg64::R11, Reg64::R11); // neg flag = 0
    a.mov_rr(Reg64::Rax, Reg64::Rcx);
    a.test_rr(Reg64::Rax, Reg64::Rax);
    let non_neg = a.new_label();
    a.jcc_label(CondCode::Ge, non_neg);
    a.mov_ri64(Reg64::R11, 1);
    a.neg_r(Reg64::Rax); // unsigned 2's complement (handles i64::MIN!)
    a.bind_label(non_neg);
    a.mov_ri64(Reg64::R8, 10);
    let digit_loop = a.new_label();
    a.bind_label(digit_loop);
    a.xor_rr(Reg64::Rdx, Reg64::Rdx);
    a.div_r(Reg64::R8); // rax = q, rdx = rem (0..9)
    a.add_rdx_imm8(b'0');
    a.dec_r(Reg64::R9);
    a.mov_mem_byte_r8(Reg64::R9, Reg64::Rdx);
    a.test_rr(Reg64::Rax, Reg64::Rax);
    a.jcc_label(CondCode::Ne, digit_loop);
    let no_sign = a.new_label();
    a.test_rr(Reg64::R11, Reg64::R11);
    a.jcc_label(CondCode::E, no_sign);
    a.dec_r(Reg64::R9);
    a.mov_mem_byte_imm(Reg64::R9, b'-');
    a.bind_label(no_sign);
    a.mov_rr(Reg64::Rcx, Reg64::R9);
    a.mov_rr(Reg64::Rdx, Reg64::R10);
    a.sub_rr(Reg64::Rdx, Reg64::R9);
    a.add_ri32(Reg64::Rdx, 1); // include trailing '\n'
    a.call_label(rt.write_bytes);
    a.mov_rr(Reg64::Rsp, Reg64::Rbp);
    a.pop_r64(Reg64::Rbp);
    a.ret();

    // 6. __syla_rt_str_eq(rcx = p1, rdx = p2) -> rax
    a.bind_label(rt.str_eq);
    let ret_one = a.new_label();
    let ret_zero = a.new_label();
    let eq_loop = a.new_label();
    a.cmp_rr(Reg64::Rcx, Reg64::Rdx);
    a.jcc_label(CondCode::E, ret_one);
    a.mov_r_mem(Reg64::R8, Reg64::Rcx, 0);
    a.mov_r_mem(Reg64::R9, Reg64::Rdx, 0);
    a.cmp_rr(Reg64::R8, Reg64::R9);
    a.jcc_label(CondCode::Ne, ret_zero);
    a.add_ri32(Reg64::Rcx, 8);
    a.add_ri32(Reg64::Rdx, 8);
    a.bind_label(eq_loop);
    a.test_rr(Reg64::R8, Reg64::R8);
    a.jcc_label(CondCode::E, ret_one);
    a.movzx_byte_mem(Reg64::Rax, Reg64::Rcx, 0);
    a.movzx_byte_mem(Reg64::R9, Reg64::Rdx, 0);
    a.cmp_rr(Reg64::Rax, Reg64::R9);
    a.jcc_label(CondCode::Ne, ret_zero);
    a.inc_r(Reg64::Rcx);
    a.inc_r(Reg64::Rdx);
    a.dec_r(Reg64::R8);
    a.jmp_label(eq_loop);
    a.bind_label(ret_one);
    a.mov_ri64(Reg64::Rax, 1);
    a.ret();
    a.bind_label(ret_zero);
    a.xor_rr(Reg64::Rax, Reg64::Rax);
    a.ret();

    // 7. __syla_rt_div_i64(rcx = a, rdx = b) -> rax
    a.bind_label(rt.div_i64);
    let div_nonzero = a.new_label();
    let div_ok = a.new_label();
    a.test_rr(Reg64::Rdx, Reg64::Rdx);
    a.jcc_label(CondCode::Ne, div_nonzero);
    a.lea_rip_data(Reg64::Rcx, err_div0_off);
    a.mov_ri64(Reg64::Rdx, 32);
    a.call_label(rt.fail);
    a.bind_label(div_nonzero);
    a.mov_ri64(Reg64::R8, i64::MIN);
    a.cmp_rr(Reg64::Rcx, Reg64::R8);
    a.jcc_label(CondCode::Ne, div_ok);
    a.cmp_ri32(Reg64::Rdx, -1);
    a.jcc_label(CondCode::Ne, div_ok);
    a.lea_rip_data(Reg64::Rcx, err_ovf_off);
    a.mov_ri64(Reg64::Rdx, 48);
    a.call_label(rt.fail);
    a.bind_label(div_ok);
    a.mov_rr(Reg64::Rax, Reg64::Rcx);
    a.mov_rr(Reg64::R8, Reg64::Rdx);
    a.cqo();
    a.idiv_r(Reg64::R8);
    a.ret();

    // 8. __syla_rt_mod_i64(rcx = a, rdx = b) -> rax
    a.bind_label(rt.mod_i64);
    let mod_nonzero = a.new_label();
    let mod_ok = a.new_label();
    a.test_rr(Reg64::Rdx, Reg64::Rdx);
    a.jcc_label(CondCode::Ne, mod_nonzero);
    a.lea_rip_data(Reg64::Rcx, err_mod0_off);
    a.mov_ri64(Reg64::Rdx, 30);
    a.call_label(rt.fail);
    a.bind_label(mod_nonzero);
    a.mov_ri64(Reg64::R8, i64::MIN);
    a.cmp_rr(Reg64::Rcx, Reg64::R8);
    a.jcc_label(CondCode::Ne, mod_ok);
    a.cmp_ri32(Reg64::Rdx, -1);
    a.jcc_label(CondCode::Ne, mod_ok);
    a.xor_rr(Reg64::Rax, Reg64::Rax);
    a.ret();
    a.bind_label(mod_ok);
    a.mov_rr(Reg64::Rax, Reg64::Rcx);
    a.mov_rr(Reg64::R8, Reg64::Rdx);
    a.cqo();
    a.idiv_r(Reg64::R8);
    a.mov_rr(Reg64::Rax, Reg64::Rdx);
    a.ret();

    // 9. __syla_rt_pow_i64(rcx = base, rdx = exp) -> rax
    a.bind_label(rt.pow_i64);
    let exp_nonneg = a.new_label();
    let pow_loop = a.new_label();
    let pow_skip_mul = a.new_label();
    let pow_done = a.new_label();
    a.cmp_ri32(Reg64::Rdx, 0);
    a.jcc_label(CondCode::Ge, exp_nonneg);
    a.lea_rip_data(Reg64::Rcx, err_neg_pow_off);
    a.mov_ri64(Reg64::Rdx, 33);
    a.call_label(rt.fail);
    a.bind_label(exp_nonneg);
    a.mov_ri64(Reg64::Rax, 1); // acc = 1
    a.bind_label(pow_loop);
    a.test_rr(Reg64::Rdx, Reg64::Rdx);
    a.jcc_label(CondCode::E, pow_done);
    a.mov_rr(Reg64::R8, Reg64::Rdx);
    a.mov_ri64(Reg64::R9, 1);
    a.and_rr(Reg64::R8, Reg64::R9);
    a.jcc_label(CondCode::E, pow_skip_mul);
    a.imul_rr(Reg64::Rax, Reg64::Rcx);
    a.bind_label(pow_skip_mul);
    a.shr_ri8(Reg64::Rdx, 1);
    a.test_rr(Reg64::Rdx, Reg64::Rdx);
    a.jcc_label(CondCode::E, pow_done);
    a.imul_rr(Reg64::Rcx, Reg64::Rcx);
    a.jmp_label(pow_loop);
    a.bind_label(pow_done);
    a.ret();
}

// -----------------------------------------------------------------------------
// Windows PE32+ (.exe) Builder
// -----------------------------------------------------------------------------

fn align_up(v: usize, align: usize) -> usize {
    (v + align - 1) & !(align - 1)
}

fn build_idata_section(idata_rva: u32) -> (Vec<u8>, [u32; 3]) {
    // Layout of `.idata`:
    //   0x00..0x28 : Import Directory Table (2 entries * 20 bytes)
    //   0x28..0x48 : Import Lookup Table (ILT: 4 * 8 bytes)
    //   0x48..0x68 : Import Address Table (IAT: 4 * 8 bytes)
    //   0x68..     : DLL name "KERNEL32.dll\0" + Hint/Name entries (2-byte aligned)
    let idt_size = 40usize;
    let ilt_off = idt_size;
    let ilt_size = 32usize; // 3 imports + null terminator
    let iat_off = ilt_off + ilt_size;
    let iat_size = 32usize;

    let mut sec = vec![0u8; iat_off + iat_size];
    let dll_name_off = sec.len();
    sec.extend_from_slice(b"KERNEL32.dll\0");

    let mut hn_rvas = [0u64; 3];
    for (idx, sym) in ["GetStdHandle", "WriteFile", "ExitProcess"].iter().enumerate() {
        if !sec.len().is_multiple_of(2) {
            sec.push(0);
        }
        let off = sec.len();
        hn_rvas[idx] = (idata_rva as usize + off) as u64;
        sec.extend_from_slice(&0u16.to_le_bytes()); // hint = 0
        sec.extend_from_slice(sym.as_bytes());
        sec.push(0);
    }

    // Fill ILT & IAT
    for (idx, &rva) in hn_rvas.iter().enumerate() {
        let bytes = rva.to_le_bytes();
        sec[ilt_off + idx * 8..ilt_off + (idx + 1) * 8].copy_from_slice(&bytes);
        sec[iat_off + idx * 8..iat_off + (idx + 1) * 8].copy_from_slice(&bytes);
    }

    // Fill Import Directory Table entry 0
    sec[0..4].copy_from_slice(&(idata_rva + ilt_off as u32).to_le_bytes()); // OriginalFirstThunk
    sec[12..16].copy_from_slice(&(idata_rva + dll_name_off as u32).to_le_bytes()); // Name
    sec[16..20].copy_from_slice(&(idata_rva + iat_off as u32).to_le_bytes()); // FirstThunk

    let iat_slots = [
        idata_rva + iat_off as u32,
        idata_rva + iat_off as u32 + 8,
        idata_rva + iat_off as u32 + 16,
    ];
    (sec, iat_slots)
}

/// Emits a standalone Windows PE32+ x86-64 `.exe` directly from verified IR.
pub fn emit_pe32plus(module: &IrModule) -> Result<Vec<u8>, String> {
    let verified = verify_and_type_module(module)?;
    let (mut asm, mut rdata) = emit_x64_program(module, &verified, TargetOsKind::WinPe)?;
    if rdata.bytes.is_empty() {
        rdata.bytes.push(0);
    }

    const FILE_ALIGN: usize = 0x200;
    const SECT_ALIGN: usize = 0x1000;
    const IMAGE_BASE: u64 = 0x0000_0001_4000_0000;
    const HEADERS_RAW_SIZE: usize = 0x400; // DOS + PE + 3 sections comfortably fits in 1024 bytes

    let text_rva = SECT_ALIGN; // 0x1000
    let text_raw_size = align_up(asm.code.len().max(1), FILE_ALIGN);
    let text_virt_size = asm.code.len().max(1);

    let rdata_rva = text_rva + align_up(text_virt_size, SECT_ALIGN);
    let rdata_raw_size = align_up(rdata.bytes.len(), FILE_ALIGN);
    let rdata_virt_size = rdata.bytes.len();

    let idata_rva = rdata_rva + align_up(rdata_virt_size, SECT_ALIGN);
    let (idata_bytes, iat_rvas) = build_idata_section(idata_rva as u32);
    let idata_raw_size = align_up(idata_bytes.len(), FILE_ALIGN);
    let idata_virt_size = idata_bytes.len();

    let size_of_image = idata_rva + align_up(idata_virt_size, SECT_ALIGN);

    // Patch all fixups in `.text`
    for fixup in &asm.fixups {
        let next_rva = (text_rva + fixup.next_ip) as i64;
        let target_rva = match fixup.kind {
            FixupKind::Rel32Code(lbl) => {
                let off = asm.labels[lbl].ok_or("unbound x64 label")?;
                (text_rva + off) as i64
            }
            FixupKind::RipData(off) => (rdata_rva + off) as i64,
            FixupKind::RipIat(slot) => iat_rvas[slot] as i64,
            FixupKind::CoffRel32(_) => return Err("unexpected COFF fixup in PE32+ output".into()),
        };
        let disp = target_rva - next_rva;
        let disp32 = i32::try_from(disp).map_err(|_| "x64 branch/rip displacement out of i32 range")?;
        asm.code[fixup.patch_offset..fixup.patch_offset + 4].copy_from_slice(&disp32.to_le_bytes());
    }

    let mut pe = vec![0u8; HEADERS_RAW_SIZE];

    // DOS Header (64 bytes)
    pe[0..2].copy_from_slice(b"MZ");
    pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes()); // e_lfanew = 0x80

    // PE Signature at 0x80
    let mut p = 0x80usize;
    pe[p..p + 4].copy_from_slice(b"PE\0\0");
    p += 4;

    // COFF File Header (20 bytes)
    pe[p..p + 2].copy_from_slice(&0x8664u16.to_le_bytes()); // Machine: AMD64
    pe[p + 2..p + 4].copy_from_slice(&3u16.to_le_bytes()); // NumberOfSections = 3
    pe[p + 16..p + 18].copy_from_slice(&0x00F0u16.to_le_bytes()); // SizeOfOptionalHeader = 240
    pe[p + 18..p + 20].copy_from_slice(&0x0022u16.to_le_bytes()); // EXECUTABLE_IMAGE | LARGE_ADDRESS_AWARE
    p += 20;

    // PE32+ Optional Header (240 bytes)
    let opt = p;
    pe[opt..opt + 2].copy_from_slice(&0x020Bu16.to_le_bytes()); // PE32+ Magic
    pe[opt + 2] = 1; // MajorLinkerVersion
    pe[opt + 4..opt + 8].copy_from_slice(&(text_raw_size as u32).to_le_bytes()); // SizeOfCode
    pe[opt + 8..opt + 12]
        .copy_from_slice(&((rdata_raw_size + idata_raw_size) as u32).to_le_bytes());
    pe[opt + 16..opt + 20].copy_from_slice(&(text_rva as u32).to_le_bytes()); // AddressOfEntryPoint
    pe[opt + 20..opt + 24].copy_from_slice(&(text_rva as u32).to_le_bytes()); // BaseOfCode
    pe[opt + 24..opt + 32].copy_from_slice(&IMAGE_BASE.to_le_bytes()); // ImageBase
    pe[opt + 32..opt + 36].copy_from_slice(&(SECT_ALIGN as u32).to_le_bytes());
    pe[opt + 36..opt + 40].copy_from_slice(&(FILE_ALIGN as u32).to_le_bytes());
    pe[opt + 40..opt + 42].copy_from_slice(&6u16.to_le_bytes()); // MajorOSVersion
    pe[opt + 48..opt + 50].copy_from_slice(&6u16.to_le_bytes()); // MajorSubsystemVersion
    pe[opt + 56..opt + 60].copy_from_slice(&(size_of_image as u32).to_le_bytes());
    pe[opt + 60..opt + 64].copy_from_slice(&(HEADERS_RAW_SIZE as u32).to_le_bytes());
    pe[opt + 68..opt + 70].copy_from_slice(&3u16.to_le_bytes()); // IMAGE_SUBSYSTEM_WINDOWS_CUI
    pe[opt + 70..opt + 72].copy_from_slice(&0x8100u16.to_le_bytes()); // NX_COMPAT | TERMINAL_SERVER_AWARE
    pe[opt + 72..opt + 80].copy_from_slice(&(1024u64 * 1024).to_le_bytes()); // SizeOfStackReserve
    pe[opt + 80..opt + 88].copy_from_slice(&(64u64 * 1024).to_le_bytes()); // SizeOfStackCommit
    pe[opt + 88..opt + 96].copy_from_slice(&(1024u64 * 1024).to_le_bytes()); // SizeOfHeapReserve
    pe[opt + 96..opt + 104].copy_from_slice(&(4096u64).to_le_bytes()); // SizeOfHeapCommit
    pe[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes()); // NumberOfRvaAndSizes

    // Data Directories (at opt + 112)
    let dd = opt + 112;
    // Entry 1: Import Table
    pe[dd + 8..dd + 12].copy_from_slice(&(idata_rva as u32).to_le_bytes());
    pe[dd + 12..dd + 16].copy_from_slice(&40u32.to_le_bytes()); // IDT size (or idata_virt_size)
    // Entry 12: IAT
    pe[dd + 12 * 8..dd + 12 * 8 + 4].copy_from_slice(&iat_rvas[0].to_le_bytes());
    pe[dd + 12 * 8 + 4..dd + 12 * 8 + 8].copy_from_slice(&32u32.to_le_bytes());

    p = opt + 240;

    let text_file_off = HEADERS_RAW_SIZE;
    let rdata_file_off = text_file_off + text_raw_size;
    let idata_file_off = rdata_file_off + rdata_raw_size;

    write_pe_section_hdr(
        &mut pe[p..p + 40],
        b".text\0\0\0",
        text_virt_size as u32,
        text_rva as u32,
        text_raw_size as u32,
        text_file_off as u32,
        0x6000_0020, // CODE | EXECUTE | READ
    );
    p += 40;
    write_pe_section_hdr(
        &mut pe[p..p + 40],
        b".rdata\0\0",
        rdata_virt_size as u32,
        rdata_rva as u32,
        rdata_raw_size as u32,
        rdata_file_off as u32,
        0x4000_0040, // INITIALIZED_DATA | READ
    );
    p += 40;
    write_pe_section_hdr(
        &mut pe[p..p + 40],
        b".idata\0\0",
        idata_virt_size as u32,
        idata_rva as u32,
        idata_raw_size as u32,
        idata_file_off as u32,
        0xC000_0040, // INITIALIZED_DATA | READ | WRITE
    );

    // Append padded sections
    pe.extend_from_slice(&asm.code);
    pe.resize(text_file_off + text_raw_size, 0xCC);
    pe.extend_from_slice(&rdata.bytes);
    pe.resize(rdata_file_off + rdata_raw_size, 0);
    pe.extend_from_slice(&idata_bytes);
    pe.resize(idata_file_off + idata_raw_size, 0);

    Ok(pe)
}

fn write_pe_section_hdr(
    buf: &mut [u8],
    name: &[u8; 8],
    virt_size: u32,
    virt_addr: u32,
    raw_size: u32,
    raw_ptr: u32,
    chars: u32,
) {
    buf[0..8].copy_from_slice(name);
    buf[8..12].copy_from_slice(&virt_size.to_le_bytes());
    buf[12..16].copy_from_slice(&virt_addr.to_le_bytes());
    buf[16..20].copy_from_slice(&raw_size.to_le_bytes());
    buf[20..24].copy_from_slice(&raw_ptr.to_le_bytes());
    buf[36..40].copy_from_slice(&chars.to_le_bytes());
}

/// Compiles a SYLA [`IrModule`] directly into a Windows PE32+ executable on disk.
pub fn compile_x64_pe(module: &IrModule, output_path: &Path) -> Result<(), String> {
    let pe_bytes = emit_pe32plus(module)?;
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating output directory: {}", e))?;
    }
    std::fs::write(output_path, &pe_bytes)
        .map_err(|e| format!("Failed writing `{}`: {}", output_path.display(), e))
}

// -----------------------------------------------------------------------------
// COFF x64 Object (.obj) & Linux ELF64 Framing
// -----------------------------------------------------------------------------

/// Emits a relocatable x86-64 COFF `.obj` module containing `.text` and `.rdata`
/// sections, symbol table, and `IMAGE_REL_AMD64_REL32` relocations.
pub fn emit_coff_x64_object(module: &IrModule) -> Result<Vec<u8>, String> {
    let verified = verify_and_type_module(module)?;
    let (mut asm, mut rdata) = emit_x64_program(module, &verified, TargetOsKind::CoffObj)?;
    if rdata.bytes.is_empty() {
        rdata.bytes.push(0);
    }

    let mut relocs: Vec<(u32, u32, u16)> = Vec::new(); // (vaddr, sym_idx, type)
    // Symbols:
    //  0: syla_yield_i64 (external)
    //  1: syla_yield_bool (external)
    //  2: syla_yield_str (external)
    //  3: syla_trap (external)
    //  4: .rdata (section 2)
    //  5: syla_main (section 1, external)
    for fixup in &asm.fixups {
        match fixup.kind {
            FixupKind::Rel32Code(lbl) => {
                let target = asm.labels[lbl].ok_or("unbound x64 label")?;
                let disp = (target as i64) - (fixup.next_ip as i64);
                let disp32 = i32::try_from(disp).map_err(|_| "rel32 overflow")?;
                asm.code[fixup.patch_offset..fixup.patch_offset + 4]
                    .copy_from_slice(&disp32.to_le_bytes());
            }
            FixupKind::RipData(off) => {
                asm.code[fixup.patch_offset..fixup.patch_offset + 4]
                    .copy_from_slice(&(off as i32).to_le_bytes());
                relocs.push((fixup.patch_offset as u32, 4, 0x0004)); // IMAGE_REL_AMD64_REL32
            }
            FixupKind::CoffRel32(sym) => {
                relocs.push((fixup.patch_offset as u32, sym as u32, 0x0004));
            }
            FixupKind::RipIat(_) => return Err("unexpected IAT fixup in COFF object".into()),
        }
    }

    let hdr_size = 20usize;
    let sec_hdrs_size = 80usize; // 2 sections
    let text_off = hdr_size + sec_hdrs_size;
    let rdata_off = text_off + asm.code.len();
    let reloc_off = rdata_off + rdata.bytes.len();
    let sym_off = reloc_off + relocs.len() * 10;

    let mut str_tab: Vec<u8> = vec![0, 0, 0, 0]; // first 4 bytes = size
    let mut add_str = |s: &str| -> u32 {
        let off = str_tab.len() as u32;
        str_tab.extend_from_slice(s.as_bytes());
        str_tab.push(0);
        off
    };

    let mut syms: Vec<[u8; 18]> = Vec::new();
    for ext in ["syla_yield_i64", "syla_yield_bool", "syla_yield_str", "syla_trap"] {
        let mut rec = [0u8; 18];
        let off = add_str(ext);
        rec[4..8].copy_from_slice(&off.to_le_bytes());
        rec[16] = 2; // IMAGE_SYM_CLASS_EXTERNAL
        syms.push(rec);
    }
    // .rdata symbol
    {
        let mut rec = [0u8; 18];
        rec[0..6].copy_from_slice(b".rdata");
        rec[12..14].copy_from_slice(&2i16.to_le_bytes());
        rec[16] = 3; // IMAGE_SYM_CLASS_STATIC
        syms.push(rec);
    }
    // syla_main symbol at .text offset 0
    {
        let mut rec = [0u8; 18];
        let off = add_str("syla_main");
        rec[4..8].copy_from_slice(&off.to_le_bytes());
        rec[12..14].copy_from_slice(&1i16.to_le_bytes());
        rec[14..16].copy_from_slice(&0x20u16.to_le_bytes()); // function
        rec[16] = 2; // IMAGE_SYM_CLASS_EXTERNAL
        syms.push(rec);
    }

    let str_len = str_tab.len() as u32;
    str_tab[0..4].copy_from_slice(&str_len.to_le_bytes());

    let mut obj = vec![0u8; text_off];
    obj[0..2].copy_from_slice(&0x8664u16.to_le_bytes()); // AMD64
    obj[2..4].copy_from_slice(&2u16.to_le_bytes()); // 2 sections
    obj[8..12].copy_from_slice(&(sym_off as u32).to_le_bytes());
    obj[12..16].copy_from_slice(&(syms.len() as u32).to_le_bytes());

    // Section 1: .text
    let s1 = &mut obj[20..60];
    s1[0..8].copy_from_slice(b".text\0\0\0");
    s1[16..20].copy_from_slice(&(asm.code.len() as u32).to_le_bytes());
    s1[20..24].copy_from_slice(&(text_off as u32).to_le_bytes());
    s1[24..28].copy_from_slice(&(reloc_off as u32).to_le_bytes());
    s1[32..34].copy_from_slice(&(relocs.len() as u16).to_le_bytes());
    s1[36..40].copy_from_slice(&0x6050_0020u32.to_le_bytes());

    // Section 2: .rdata
    let s2 = &mut obj[60..100];
    s2[0..8].copy_from_slice(b".rdata\0\0");
    s2[16..20].copy_from_slice(&(rdata.bytes.len() as u32).to_le_bytes());
    s2[20..24].copy_from_slice(&(rdata_off as u32).to_le_bytes());
    s2[36..40].copy_from_slice(&0x4040_0040u32.to_le_bytes());

    obj.extend_from_slice(&asm.code);
    obj.extend_from_slice(&rdata.bytes);
    for (vaddr, sym_idx, rtype) in relocs {
        obj.extend_from_slice(&vaddr.to_le_bytes());
        obj.extend_from_slice(&sym_idx.to_le_bytes());
        obj.extend_from_slice(&rtype.to_le_bytes());
    }
    for s in syms {
        obj.extend_from_slice(&s);
    }
    obj.extend_from_slice(&str_tab);
    Ok(obj)
}

/// Emits a static Linux x86-64 ELF64 executable using `syscall` (`sys_write` / `sys_exit`).
pub fn emit_elf64_x86_64(module: &IrModule) -> Result<Vec<u8>, String> {
    let verified = verify_and_type_module(module)?;
    let (mut asm, mut rdata) = emit_x64_program(module, &verified, TargetOsKind::LinuxElf)?;
    if rdata.bytes.is_empty() {
        rdata.bytes.push(0);
    }

    const BASE_VADDR: u64 = 0x40_0000;
    const HDR_SIZE: usize = 64 + 56; // Elf64_Ehdr + 1 PT_LOAD Phdr
    let text_off = align_up(HDR_SIZE, 16);
    let rdata_off = align_up(text_off + asm.code.len(), 16);
    let total_size = rdata_off + rdata.bytes.len();

    for fixup in &asm.fixups {
        let next_va = (text_off + fixup.next_ip) as i64;
        let target_va = match fixup.kind {
            FixupKind::Rel32Code(lbl) => {
                let off = asm.labels[lbl].ok_or("unbound x64 label")?;
                (text_off + off) as i64
            }
            FixupKind::RipData(off) => (rdata_off + off) as i64,
            FixupKind::RipIat(_) | FixupKind::CoffRel32(_) => {
                return Err("unexpected PE/COFF fixup in ELF64 output".into())
            }
        };
        let disp = target_va - next_va;
        let disp32 = i32::try_from(disp).map_err(|_| "ELF64 rel32 displacement overflow")?;
        asm.code[fixup.patch_offset..fixup.patch_offset + 4].copy_from_slice(&disp32.to_le_bytes());
    }

    let mut elf = vec![0u8; total_size];
    // Elf64_Ehdr
    elf[0..4].copy_from_slice(b"\x7FELF");
    elf[4] = 2; // ELFCLASS64
    elf[5] = 1; // ELFDATA2LSB
    elf[6] = 1; // EV_CURRENT
    elf[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    elf[18..20].copy_from_slice(&0x3Eu16.to_le_bytes()); // EM_X86_64
    elf[20..24].copy_from_slice(&1u32.to_le_bytes()); // EV_CURRENT
    elf[24..32].copy_from_slice(&(BASE_VADDR + text_off as u64).to_le_bytes()); // e_entry
    elf[32..40].copy_from_slice(&64u64.to_le_bytes()); // e_phoff
    elf[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
    elf[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    elf[56..58].copy_from_slice(&1u16.to_le_bytes()); // e_phnum

    // Elf64_Phdr (PT_LOAD)
    let ph = 64usize;
    elf[ph..ph + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    elf[ph + 4..ph + 8].copy_from_slice(&5u32.to_le_bytes()); // PF_R | PF_X
    elf[ph + 8..ph + 16].copy_from_slice(&0u64.to_le_bytes()); // p_offset
    elf[ph + 16..ph + 24].copy_from_slice(&BASE_VADDR.to_le_bytes()); // p_vaddr
    elf[ph + 24..ph + 32].copy_from_slice(&BASE_VADDR.to_le_bytes()); // p_paddr
    elf[ph + 32..ph + 40].copy_from_slice(&(total_size as u64).to_le_bytes()); // p_filesz
    elf[ph + 40..ph + 48].copy_from_slice(&(total_size as u64).to_le_bytes()); // p_memsz
    elf[ph + 48..ph + 56].copy_from_slice(&0x1000u64.to_le_bytes()); // p_align

    elf[text_off..text_off + asm.code.len()].copy_from_slice(&asm.code);
    elf[rdata_off..rdata_off + rdata.bytes.len()].copy_from_slice(&rdata.bytes);
    Ok(elf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use syla_ir::BasicBlock;

    fn make_simple_ir() -> IrModule {
        let add = IrFunction {
            name: "add".into(),
            params: vec!["a".into(), "b".into()],
            num_captures: 0,
            num_regs: 3,
            blocks: vec![BasicBlock {
                id: 0,
                instrs: vec![IrInstr::BinOp {
                    dst: 2,
                    op: BinaryOp::Add,
                    left: 0,
                    right: 1,
                }],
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
                        value: IrConst::Int(20),
                    },
                    IrInstr::LoadConst {
                        dst: 1,
                        value: IrConst::Int(22),
                    },
                    IrInstr::Call {
                        dst: 2,
                        callee: CallTarget::Named("add".into()),
                        args: vec![0, 1],
                    },
                    IrInstr::Yield { src: 2 },
                    IrInstr::LoadConst {
                        dst: 3,
                        value: IrConst::String("hello x64".into()),
                    },
                    IrInstr::Yield { src: 3 },
                ],
                terminator: Terminator::Return(None),
            }],
        };
        IrModule {
            functions: vec![add, main],
            main_fn: 1,
            capabilities: HashSet::new(),
            extern_fns: Vec::new(),
            extern_sigs: Vec::new(),
            tests: Vec::new(),
            exports: Vec::new(),
        }
    }

    #[test]
    fn emits_valid_pe_coff_and_elf_headers() {
        let ir = make_simple_ir();
        let pe = emit_pe32plus(&ir).unwrap();
        assert_eq!(&pe[0..2], b"MZ");
        assert_eq!(&pe[0x80..0x84], b"PE\0\0");
        assert_eq!(u16::from_le_bytes([pe[0x84], pe[0x85]]), 0x8664);
        assert!(pe.windows(12).any(|w| w == b"KERNEL32.dll"));
        assert!(pe.windows(12).any(|w| w == b"GetStdHandle"));
        assert!(pe.windows(9).any(|w| w == b"WriteFile"));
        assert!(pe.windows(11).any(|w| w == b"ExitProcess"));

        let coff = emit_coff_x64_object(&ir).unwrap();
        assert_eq!(u16::from_le_bytes([coff[0], coff[1]]), 0x8664);

        let elf = emit_elf64_x86_64(&ir).unwrap();
        assert_eq!(&elf[0..4], b"\x7FELF");
        assert_eq!(u16::from_le_bytes([elf[18], elf[19]]), 0x003E);
    }

    #[test]
    fn rejects_unsupported_constructs_explicitly() {
        let ir = IrModule {
            functions: vec![IrFunction {
                name: "__main".into(),
                params: vec![],
                num_captures: 0,
                num_regs: 1,
                blocks: vec![BasicBlock {
                    id: 0,
                    instrs: vec![IrInstr::MakeList {
                        dst: 0,
                        items: vec![],
                    }],
                    terminator: Terminator::Return(None),
                }],
            }],
            main_fn: 0,
            capabilities: HashSet::new(),
            extern_fns: Vec::new(),
            extern_sigs: Vec::new(),
            tests: Vec::new(),
            exports: Vec::new(),
        };
        let err = emit_pe32plus(&ir).unwrap_err();
        assert!(err.contains("MakeList"), "got: {err}");
    }

    #[test]
    fn rejects_spawn_and_await_explicitly() {
        for instr in [
            IrInstr::Spawn {
                dst: 0,
                fn_name: "task".into(),
                captures: vec![],
            },
            IrInstr::Await { dst: 0, task: 0 },
        ] {
            let ir = IrModule {
                functions: vec![IrFunction {
                    name: "__main".into(),
                    params: vec![],
                    num_captures: 0,
                    num_regs: 1,
                    blocks: vec![BasicBlock {
                        id: 0,
                        instrs: vec![instr],
                        terminator: Terminator::Return(None),
                    }],
                }],
                main_fn: 0,
                capabilities: HashSet::new(),
                extern_fns: Vec::new(),
                extern_sigs: Vec::new(),
                tests: Vec::new(),
                exports: Vec::new(),
            };
            let err = emit_pe32plus(&ir).unwrap_err();
            assert!(
                err.contains("Spawn/Await"),
                "x64 backend must reject async IR explicitly, got: {err}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn executes_emitted_pe32plus_on_windows() {
        let ir = make_simple_ir();
        let dir = std::env::temp_dir().join(format!("syla_x64_unit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("unit_x64.exe");
        compile_x64_pe(&ir, &exe).unwrap();
        let out = std::process::Command::new(&exe).output().unwrap();
        assert!(
            out.status.success(),
            "x64 PE32+ failed: status={:?}, stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        assert_eq!(stdout, "42\nhello x64\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
