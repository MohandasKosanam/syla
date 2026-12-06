//! Semantics-preserving IR optimizer for SYLA.

use std::collections::{HashMap, HashSet, VecDeque};
use syla_ast::{BinaryOp, UnaryOp};
use syla_ir::{BasicBlock, IrConst, IrFunction, IrInstr, IrModule, Reg, Terminator};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptLevel {
    None,
    Standard,
}

#[derive(Debug, Default, Clone)]
pub struct OptStats {
    pub folded_constants: usize,
    pub removed_dead_instrs: usize,
    pub simplified_branches: usize,
    pub removed_unreachable_blocks: usize,
}

/// Optimizes every function in an [`IrModule`] while preserving defined behavior.
pub fn optimize(module: &mut IrModule, level: OptLevel) -> OptStats {
    let mut stats = OptStats::default();
    if level == OptLevel::None {
        return stats;
    }
    for func in &mut module.functions {
        optimize_function(func, &mut stats);
    }
    stats
}

fn optimize_function(func: &mut IrFunction, stats: &mut OptStats) {
    // Run fixed-point iterations (bounded cleanly)
    for _ in 0..4 {
        let before = stats.folded_constants + stats.simplified_branches + stats.removed_dead_instrs;
        let def_counts = count_register_defs(func);
        fold_and_propagate(func, &def_counts, stats);
        simplify_constant_branches(func, stats);
        eliminate_unreachable_blocks(func, stats);
        eliminate_dead_pure_instrs(func, stats);
        let after = stats.folded_constants + stats.simplified_branches + stats.removed_dead_instrs;
        if before == after {
            break;
        }
    }
}

fn count_register_defs(func: &IrFunction) -> HashMap<Reg, usize> {
    let mut defs = HashMap::new();
    for (idx, _) in func.params.iter().enumerate() {
        *defs.entry(idx).or_insert(0) += 1;
    }
    for bb in &func.blocks {
        for instr in &bb.instrs {
            if let Some(d) = instr_dst(instr) {
                *defs.entry(d).or_insert(0) += 1;
            }
        }
    }
    defs
}

fn fold_and_propagate(func: &mut IrFunction, def_counts: &HashMap<Reg, usize>, stats: &mut OptStats) {
    // Global constants only for true single-definition SSA registers
    let mut ssa_consts: HashMap<Reg, IrConst> = HashMap::new();

    for bb in &mut func.blocks {
        for instr in &bb.instrs {
            if let IrInstr::LoadConst { dst, value } = instr
                && def_counts.get(dst).copied().unwrap_or(0) == 1 {
                    ssa_consts.insert(*dst, value.clone());
                }
        }
    }

    for bb in &mut func.blocks {
        let mut local_consts = ssa_consts.clone();
        for instr in &mut bb.instrs {
            match instr {
                IrInstr::LoadConst { dst, value } => {
                    local_consts.insert(*dst, value.clone());
                }
                IrInstr::Copy { dst, src } | IrInstr::Move { dst, src } => {
                    if let Some(c) = local_consts.get(src).cloned() {
                        let d = *dst;
                        *instr = IrInstr::LoadConst {
                            dst: d,
                            value: c.clone(),
                        };
                        local_consts.insert(d, c);
                        stats.folded_constants += 1;
                    } else if def_counts.get(dst).copied().unwrap_or(0) > 1 {
                        local_consts.remove(dst);
                    }
                }
                IrInstr::BinOp {
                    dst,
                    op,
                    left,
                    right,
                } => {
                    let lc = local_consts.get(left);
                    let rc = local_consts.get(right);
                    if let (Some(lval), Some(rval)) = (lc, rc)
                        && let Some(folded) = eval_const_binop(*op, lval, rval) {
                            let d = *dst;
                            *instr = IrInstr::LoadConst {
                                dst: d,
                                value: folded.clone(),
                            };
                            local_consts.insert(d, folded);
                            stats.folded_constants += 1;
                            continue;
                        }
                    // Algebraic identities (x + 0 -> x, x * 1 -> x, x * 0 -> 0)
                    let d = *dst;
                    let lreg = *left;
                    let rreg = *right;
                    match (*op, lc, rc) {
                        (BinaryOp::Add, _, Some(IrConst::Int(0)))
                        | (BinaryOp::Sub, _, Some(IrConst::Int(0)))
                        | (BinaryOp::Mul, _, Some(IrConst::Int(1)))
                        | (BinaryOp::Div, _, Some(IrConst::Int(1))) => {
                            *instr = IrInstr::Copy { dst: d, src: lreg };
                            stats.folded_constants += 1;
                        }
                        (BinaryOp::Add, Some(IrConst::Int(0)), _)
                        | (BinaryOp::Mul, Some(IrConst::Int(1)), _) => {
                            *instr = IrInstr::Copy { dst: d, src: rreg };
                            stats.folded_constants += 1;
                        }
                        (BinaryOp::Mul, _, Some(IrConst::Int(0)))
                        | (BinaryOp::Mul, Some(IrConst::Int(0)), _) => {
                            let zero = IrConst::Int(0);
                            *instr = IrInstr::LoadConst {
                                dst: d,
                                value: zero.clone(),
                            };
                            local_consts.insert(d, zero);
                            stats.folded_constants += 1;
                        }
                        _ => {
                            if def_counts.get(&d).copied().unwrap_or(0) > 1 {
                                local_consts.remove(&d);
                            }
                        }
                    }
                }
                IrInstr::UnaryOp { dst, op, src } => {
                    if let Some(c) = local_consts.get(src).cloned()
                        && let Some(folded) = eval_const_unary(*op, &c) {
                            let d = *dst;
                            *instr = IrInstr::LoadConst {
                                dst: d,
                                value: folded.clone(),
                            };
                            local_consts.insert(d, folded);
                            stats.folded_constants += 1;
                        }
                }
                other => {
                    if let Some(d) = instr_dst(other)
                        && def_counts.get(&d).copied().unwrap_or(0) > 1 {
                            local_consts.remove(&d);
                        }
                }
            }
        }
    }
}

fn simplify_constant_branches(func: &mut IrFunction, stats: &mut OptStats) {
    let mut ssa_bools = HashMap::new();
    let def_counts = count_register_defs(func);
    for bb in &func.blocks {
        for instr in &bb.instrs {
            if let IrInstr::LoadConst {
                dst,
                value: IrConst::Bool(b),
            } = instr
                && def_counts.get(dst).copied().unwrap_or(0) == 1 {
                    ssa_bools.insert(*dst, *b);
                }
        }
    }

    for bb in &mut func.blocks {
        if let Terminator::Branch {
            cond,
            then_bb,
            else_bb,
        } = bb.terminator
            && let Some(&b) = ssa_bools.get(&cond) {
                bb.terminator = Terminator::Jump(if b { then_bb } else { else_bb });
                stats.simplified_branches += 1;
            }
    }
}

fn eliminate_unreachable_blocks(func: &mut IrFunction, stats: &mut OptStats) {
    if func.blocks.is_empty() {
        return;
    }
    let mut reachable = HashSet::new();
    let mut queue = VecDeque::new();
    reachable.insert(0usize);
    queue.push_back(0usize);

    while let Some(id) = queue.pop_front() {
        if let Some(bb) = func.blocks.iter().find(|b| b.id == id) {
            match bb.terminator {
                Terminator::Jump(t) => {
                    if reachable.insert(t) {
                        queue.push_back(t);
                    }
                }
                Terminator::Branch {
                    then_bb, else_bb, ..
                } => {
                    if reachable.insert(then_bb) {
                        queue.push_back(then_bb);
                    }
                    if reachable.insert(else_bb) {
                        queue.push_back(else_bb);
                    }
                }
                Terminator::Return(_) => {}
            }
        }
    }

    let before = func.blocks.len();
    let kept: Vec<BasicBlock> = func
        .blocks
        .iter()
        .filter(|b| reachable.contains(&b.id))
        .cloned()
        .collect();
    if kept.len() < before {
        stats.removed_unreachable_blocks += before - kept.len();
        func.blocks = kept;
    }
}

fn eliminate_dead_pure_instrs(func: &mut IrFunction, stats: &mut OptStats) {
    let mut used = HashSet::new();
    for bb in &func.blocks {
        for instr in &bb.instrs {
            collect_instr_uses(instr, &mut used);
        }
        match bb.terminator {
            Terminator::Branch { cond, .. } => {
                used.insert(cond);
            }
            Terminator::Return(Some(r)) => {
                used.insert(r);
            }
            _ => {}
        }
    }

    for bb in &mut func.blocks {
        let before = bb.instrs.len();
        bb.instrs.retain(|instr| match instr {
            IrInstr::LoadConst { dst, .. }
            | IrInstr::Copy { dst, .. }
            | IrInstr::UnaryOp { dst, .. } => used.contains(dst),
            IrInstr::BinOp {
                dst,
                op: BinaryOp::Div | BinaryOp::Mod | BinaryOp::Pow,
                ..
            } => {
                let _ = dst;
                true // Preserve potential div-by-zero / overflow / neg-exp checks!
            }
            IrInstr::BinOp { dst, .. } => used.contains(dst),
            IrInstr::Nop => false,
            _ => true,
        });
        stats.removed_dead_instrs += before - bb.instrs.len();
    }
}

fn instr_dst(instr: &IrInstr) -> Option<Reg> {
    match instr {
        IrInstr::LoadConst { dst, .. }
        | IrInstr::Copy { dst, .. }
        | IrInstr::Move { dst, .. }
        | IrInstr::Borrow { dst, .. }
        | IrInstr::Clone { dst, .. }
        | IrInstr::BinOp { dst, .. }
        | IrInstr::UnaryOp { dst, .. }
        | IrInstr::Cast { dst, .. }
        | IrInstr::MakeList { dst, .. }
        | IrInstr::MakeMap { dst, .. }
        | IrInstr::MakeTuple { dst, .. }
        | IrInstr::MakeRecord { dst, .. }
        | IrInstr::MakeVariant { dst, .. }
        | IrInstr::MakeClosure { dst, .. }
        | IrInstr::GetField { dst, .. }
        | IrInstr::GetIndex { dst, .. }
        | IrInstr::IsVariant { dst, .. }
        | IrInstr::UnwrapVariantField { dst, .. }
        | IrInstr::UnwrapOrReturn { dst, .. }
        | IrInstr::Call { dst, .. }
        | IrInstr::CallMethod { dst, .. }
        | IrInstr::Spawn { dst, .. }
        | IrInstr::Await { dst, .. } => Some(*dst),
        _ => None,
    }
}

fn collect_instr_uses(instr: &IrInstr, used: &mut HashSet<Reg>) {
    match instr {
        IrInstr::Copy { src, .. }
        | IrInstr::Move { src, .. }
        | IrInstr::Borrow { src, .. }
        | IrInstr::Clone { src, .. }
        | IrInstr::UnaryOp { src, .. }
        | IrInstr::Cast { src, .. }
        | IrInstr::IsVariant { src, .. }
        | IrInstr::UnwrapVariantField { src, .. }
        | IrInstr::UnwrapOrReturn { src, .. }
        | IrInstr::Yield { src }
        | IrInstr::Drop { reg: src } => {
            used.insert(*src);
        }
        IrInstr::BinOp { left, right, .. } => {
            used.insert(*left);
            used.insert(*right);
        }
        IrInstr::MakeList { items, .. } | IrInstr::MakeTuple { items, .. } => {
            used.extend(items);
        }
        IrInstr::MakeMap { pairs, .. } => {
            for (k, v) in pairs {
                used.insert(*k);
                used.insert(*v);
            }
        }
        IrInstr::MakeRecord { fields, .. } => {
            for (_, v) in fields {
                used.insert(*v);
            }
        }
        IrInstr::MakeVariant { payload, .. } => {
            used.extend(payload);
        }
        IrInstr::MakeClosure { captures, .. } | IrInstr::Spawn { captures, .. } => {
            used.extend(captures);
        }
        IrInstr::GetField { obj, .. } => {
            used.insert(*obj);
        }
        IrInstr::SetField { obj, value, .. } => {
            used.insert(*obj);
            used.insert(*value);
        }
        IrInstr::GetIndex { obj, index, .. } => {
            used.insert(*obj);
            used.insert(*index);
        }
        IrInstr::SetIndex { obj, index, value } => {
            used.insert(*obj);
            used.insert(*index);
            used.insert(*value);
        }
        IrInstr::Call { callee, args, .. } => {
            if let syla_ir::CallTarget::Dynamic(r) = callee {
                used.insert(*r);
            }
            used.extend(args);
        }
        IrInstr::CallMethod { receiver, args, .. } => {
            used.insert(*receiver);
            used.extend(args);
        }
        IrInstr::Await { task, .. } => {
            used.insert(*task);
        }
        IrInstr::Assert { cond, .. } => {
            used.insert(*cond);
        }
        IrInstr::LoadConst { .. } | IrInstr::Nop => {}
    }
}

fn eval_const_unary(op: UnaryOp, val: &IrConst) -> Option<IrConst> {
    match (op, val) {
        (UnaryOp::Neg, IrConst::Int(i)) => Some(IrConst::Int(i.wrapping_neg())),
        (UnaryOp::Neg, IrConst::Float(f)) => Some(IrConst::Float(-f)),
        (UnaryOp::Not, IrConst::Bool(b)) => Some(IrConst::Bool(!b)),
        _ => None,
    }
}

fn eval_const_binop(op: BinaryOp, l: &IrConst, r: &IrConst) -> Option<IrConst> {
    match (l, r) {
        (IrConst::Int(a), IrConst::Int(b)) => match op {
            BinaryOp::Add => Some(IrConst::Int(a.wrapping_add(*b))),
            BinaryOp::Sub => Some(IrConst::Int(a.wrapping_sub(*b))),
            BinaryOp::Mul => Some(IrConst::Int(a.wrapping_mul(*b))),
            BinaryOp::Div if *b != 0 && !(*a == i64::MIN && *b == -1) => Some(IrConst::Int(a.wrapping_div(*b))),
            BinaryOp::Mod if *b != 0 => Some(IrConst::Int(a.wrapping_rem(*b))),
            BinaryOp::Pow if *b >= 0 => {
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
                Some(IrConst::Int(acc))
            }
            BinaryOp::Eq => Some(IrConst::Bool(a == b)),
            BinaryOp::NotEq => Some(IrConst::Bool(a != b)),
            BinaryOp::Lt => Some(IrConst::Bool(a < b)),
            BinaryOp::LtEq => Some(IrConst::Bool(a <= b)),
            BinaryOp::Gt => Some(IrConst::Bool(a > b)),
            BinaryOp::GtEq => Some(IrConst::Bool(a >= b)),
            _ => None,
        },
        (IrConst::Float(a), IrConst::Float(b)) => match op {
            BinaryOp::Add => Some(IrConst::Float(a + b)),
            BinaryOp::Sub => Some(IrConst::Float(a - b)),
            BinaryOp::Mul => Some(IrConst::Float(a * b)),
            BinaryOp::Div if *b != 0.0 => Some(IrConst::Float(a / b)),
            BinaryOp::Pow => Some(IrConst::Float(a.powf(*b))),
            BinaryOp::Eq => Some(IrConst::Bool(a == b)),
            BinaryOp::NotEq => Some(IrConst::Bool(a != b)),
            BinaryOp::Lt => Some(IrConst::Bool(a < b)),
            BinaryOp::LtEq => Some(IrConst::Bool(a <= b)),
            BinaryOp::Gt => Some(IrConst::Bool(a > b)),
            BinaryOp::GtEq => Some(IrConst::Bool(a >= b)),
            _ => None,
        },
        (IrConst::Bool(a), IrConst::Bool(b)) => match op {
            BinaryOp::Eq => Some(IrConst::Bool(a == b)),
            BinaryOp::NotEq => Some(IrConst::Bool(a != b)),
            BinaryOp::And => Some(IrConst::Bool(*a && *b)),
            BinaryOp::Or => Some(IrConst::Bool(*a || *b)),
            _ => None,
        },
        (IrConst::String(a), IrConst::String(b)) => match op {
            BinaryOp::Add => Some(IrConst::String(format!("{}{}", a, b))),
            BinaryOp::Eq => Some(IrConst::Bool(a == b)),
            BinaryOp::NotEq => Some(IrConst::Bool(a != b)),
            _ => None,
        },
        _ => None,
    }
}
