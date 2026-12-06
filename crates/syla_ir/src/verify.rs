//! Structural verification of Common IR before any backend consumes it.
//!
//! The IR is produced by one lowering pass and read by four independent backends
//! (deterministic VM, Rust-emitted native, ISO C99, WebAssembly). A malformed
//! module — a register outside the declared frame, a branch to a block that does
//! not exist, a duplicated block id — is not a user error: it is a compiler
//! defect that would otherwise surface as a panic, a silent miscompile or a trap
//! inside generated code, in one backend but not the others.
//!
//! These checks are therefore always run after lowering and optimization, and a
//! violation is reported as an internal compiler error (`E0900`) instead of being
//! left to the backends. They are linear in the number of instructions, so they do
//! not change compilation cost in any meaningful way.
//!
//! Scope, stated so the checks are not mistaken for more than they are: this
//! verifies *structure* — register bounds, frame size, block identity, terminator
//! targets, unique names. It does not re-check types (the type checker did that on
//! the AST) and it does not prove semantic equivalence of the optimizer.

use std::collections::HashSet;

use crate::{BasicBlock, BlockId, CallTarget, IrFunction, IrInstr, IrModule, Reg, Terminator};

/// One structural defect in a lowered module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub function: String,
    pub detail: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "fn `{}`: {}", self.function, self.detail)
    }
}

/// Verifies a whole module. Returns every violation found, not only the first:
/// a fix is easier with the complete list, and the list is short when the IR is
/// correct (empty).
pub fn verify(module: &IrModule) -> Result<(), Vec<Violation>> {
    let mut violations = Vec::new();

    if module.functions.is_empty() {
        violations.push(Violation {
            function: "<module>".to_string(),
            detail: "module contains no functions".to_string(),
        });
    }
    if module.main_fn >= module.functions.len() {
        violations.push(Violation {
            function: "<module>".to_string(),
            detail: format!(
                "main_fn index {} is out of range for {} functions",
                module.main_fn,
                module.functions.len()
            ),
        });
    }

    let mut seen_names: HashSet<&str> = HashSet::new();
    for function in &module.functions {
        if !seen_names.insert(function.name.as_str()) {
            violations.push(Violation {
                function: function.name.clone(),
                detail: "duplicate function name in module".to_string(),
            });
        }
        verify_function(function, &mut violations);
    }

    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations)
    }
}

fn verify_function(function: &IrFunction, violations: &mut Vec<Violation>) {
    let mut fail = |detail: String| {
        violations.push(Violation {
            function: function.name.clone(),
            detail,
        })
    };

    if function.name.is_empty() {
        fail("empty function name".to_string());
    }
    if function.blocks.is_empty() {
        fail("function has no basic blocks".to_string());
        return;
    }
    // The frame must at least hold the declared parameters and captures; lowering
    // assigns those registers first.
    let needed = function.params.len() + function.num_captures;
    if function.num_regs < needed {
        fail(format!(
            "frame declares {} registers but {} parameters + {} captures need at least {}",
            function.num_regs,
            function.params.len(),
            function.num_captures,
            needed
        ));
    }

    let mut block_ids: HashSet<BlockId> = HashSet::new();
    for block in &function.blocks {
        if !block_ids.insert(block.id) {
            fail(format!("duplicate basic block id bb{}", block.id));
        }
    }

    for block in &function.blocks {
        verify_block(function, block, &block_ids, violations);
    }
}

fn verify_block(
    function: &IrFunction,
    block: &BasicBlock,
    block_ids: &HashSet<BlockId>,
    violations: &mut Vec<Violation>,
) {
    let mut regs: Vec<Reg> = Vec::new();
    for instr in &block.instrs {
        collect_instr_regs(instr, &mut regs);
    }
    match &block.terminator {
        Terminator::Jump(target) => {
            check_target(function, block, *target, block_ids, violations);
        }
        Terminator::Branch {
            cond,
            then_bb,
            else_bb,
        } => {
            regs.push(*cond);
            check_target(function, block, *then_bb, block_ids, violations);
            check_target(function, block, *else_bb, block_ids, violations);
            if then_bb == else_bb {
                violations.push(Violation {
                    function: function.name.clone(),
                    detail: format!(
                        "bb{}: branch has identical then/else target bb{} (degenerate terminator)",
                        block.id, then_bb
                    ),
                });
            }
        }
        Terminator::Return(reg) => {
            if let Some(reg) = reg {
                regs.push(*reg);
            }
        }
    }

    for reg in regs {
        if reg >= function.num_regs {
            violations.push(Violation {
                function: function.name.clone(),
                detail: format!(
                    "bb{}: register r{} is outside the declared frame of {} registers",
                    block.id, reg, function.num_regs
                ),
            });
        }
    }

    for instr in &block.instrs {
        check_instr_names(function, block, instr, violations);
    }
}

fn check_target(
    function: &IrFunction,
    block: &BasicBlock,
    target: BlockId,
    block_ids: &HashSet<BlockId>,
    violations: &mut Vec<Violation>,
) {
    if !block_ids.contains(&target) {
        violations.push(Violation {
            function: function.name.clone(),
            detail: format!(
                "bb{}: terminator targets bb{}, which is not a block of this function",
                block.id, target
            ),
        });
    }
}

fn check_instr_names(
    function: &IrFunction,
    block: &BasicBlock,
    instr: &IrInstr,
    violations: &mut Vec<Violation>,
) {
    let mut fail = |what: &str, name: &str| {
        if name.is_empty() {
            violations.push(Violation {
                function: function.name.clone(),
                detail: format!("bb{}: {} has an empty name", block.id, what),
            });
        }
    };
    match instr {
        IrInstr::Call {
            callee: CallTarget::Named(name),
            ..
        } => fail("call target", name),
        IrInstr::Call { .. } => {}
        IrInstr::CallMethod { method, .. } => fail("method name", method),
        IrInstr::MakeRecord { name, .. } => fail("record type", name),
        IrInstr::MakeVariant { choice, variant, .. } => {
            fail("choice type", choice);
            fail("variant", variant);
        }
        IrInstr::MakeClosure { fn_name, .. } => fail("closure function", fn_name),
        IrInstr::Spawn { fn_name, .. } => fail("spawn function", fn_name),
        IrInstr::GetField { field, .. } | IrInstr::SetField { field, .. } => {
            fail("field", field)
        }
        _ => {}
    }
}

fn collect_instr_regs(instr: &IrInstr, regs: &mut Vec<Reg>) {
    match instr {
        IrInstr::LoadConst { dst, .. } => regs.push(*dst),
        IrInstr::UnaryOp { dst, src, .. } | IrInstr::Cast { dst, src, .. } => {
            regs.push(*dst);
            regs.push(*src);
        }
        IrInstr::IsVariant { dst, src, .. }
        | IrInstr::UnwrapVariantField { dst, src, .. }
        | IrInstr::UnwrapOrReturn { dst, src, .. } => {
            regs.push(*dst);
            regs.push(*src);
        }
        IrInstr::Await { dst, task } => {
            regs.push(*dst);
            regs.push(*task);
        }
        IrInstr::Copy { dst, src }
        | IrInstr::Move { dst, src }
        | IrInstr::Clone { dst, src }
        | IrInstr::Borrow { dst, src, .. } => {
            regs.push(*dst);
            regs.push(*src);
        }
        IrInstr::BinOp {
            dst, left, right, ..
        } => {
            regs.push(*dst);
            regs.push(*left);
            regs.push(*right);
        }
        IrInstr::MakeList { dst, items } => {
            regs.push(*dst);
            regs.extend(items.iter().copied());
        }
        IrInstr::MakeMap { dst, pairs } => {
            regs.push(*dst);
            for (k, v) in pairs {
                regs.push(*k);
                regs.push(*v);
            }
        }
        IrInstr::MakeTuple { dst, items } | IrInstr::MakeVariant { dst, payload: items, .. } => {
            regs.push(*dst);
            regs.extend(items.iter().copied());
        }
        IrInstr::MakeRecord { dst, fields, .. } => {
            regs.push(*dst);
            regs.extend(fields.iter().map(|(_, r)| *r));
        }
        IrInstr::MakeClosure {
            dst, captures, ..
        }
        | IrInstr::Spawn {
            dst, captures, ..
        } => {
            regs.push(*dst);
            regs.extend(captures.iter().copied());
        }
        IrInstr::GetField { dst, obj, .. } => {
            regs.push(*dst);
            regs.push(*obj);
        }
        IrInstr::SetField { obj, value, .. } => {
            regs.push(*obj);
            regs.push(*value);
        }
        IrInstr::GetIndex { dst, obj, index } => {
            regs.push(*dst);
            regs.push(*obj);
            regs.push(*index);
        }
        IrInstr::SetIndex { obj, index, value } => {
            regs.push(*obj);
            regs.push(*index);
            regs.push(*value);
        }
        IrInstr::Call { dst, callee, args } => {
            regs.push(*dst);
            if let CallTarget::Dynamic(reg) = callee {
                regs.push(*reg);
            }
            regs.extend(args.iter().copied());
        }
        IrInstr::CallMethod {
            dst,
            receiver,
            args,
            ..
        } => {
            regs.push(*dst);
            regs.push(*receiver);
            regs.extend(args.iter().copied());
        }
        IrInstr::Yield { src } | IrInstr::Drop { reg: src } | IrInstr::Assert { cond: src, .. } => {
            regs.push(*src)
        }
        IrInstr::Nop => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CallTarget, IrConst, IrInstr, IrModule};

    fn block(id: BlockId, instrs: Vec<IrInstr>, terminator: Terminator) -> BasicBlock {
        BasicBlock {
            id,
            instrs,
            terminator,
        }
    }

    fn function(name: &str, num_regs: usize, blocks: Vec<BasicBlock>) -> IrFunction {
        IrFunction {
            name: name.to_string(),
            params: Vec::new(),
            num_captures: 0,
            num_regs,
            blocks,
        }
    }

    fn module(functions: Vec<IrFunction>) -> IrModule {
        IrModule {
            functions,
            main_fn: 0,
            capabilities: HashSet::new(),
            extern_fns: Vec::new(),
            extern_sigs: Vec::new(),
            tests: Vec::new(),
            exports: Vec::new(),
        }
    }

    fn well_formed() -> IrModule {
        module(vec![function(
            "main",
            3,
            vec![block(
                0,
                vec![
                    IrInstr::LoadConst {
                        dst: 0,
                        value: IrConst::Int(2),
                    },
                    IrInstr::LoadConst {
                        dst: 1,
                        value: IrConst::Int(3),
                    },
                    IrInstr::BinOp {
                        dst: 2,
                        op: crate::BinaryOp::Add,
                        left: 0,
                        right: 1,
                    },
                ],
                Terminator::Return(Some(2)),
            )],
        )])
    }

    #[test]
    fn accepts_a_well_formed_module() {
        assert_eq!(verify(&well_formed()), Ok(()));
    }

    #[test]
    fn rejects_register_outside_frame() {
        let mut m = well_formed();
        m.functions[0].num_regs = 2;
        let errs = verify(&m).expect_err("register 2 must be out of frame");
        // Both the arithmetic destination and the return value use r2.
        assert_eq!(errs.len(), 2, "two uses of r2 expected, got {:?}", errs);
        assert!(
            errs.iter().all(|e| e.detail.contains("r2")),
            "every violation must name the register: {:?}",
            errs
        );
    }

    #[test]
    fn rejects_branch_to_missing_block() {
        let mut m = well_formed();
        m.functions[0].blocks[0].terminator = Terminator::Jump(7);
        let errs = verify(&m).expect_err("branch target bb7 does not exist");
        assert!(errs[0].detail.contains("bb7"), "{}", errs[0]);
    }

    #[test]
    fn rejects_degenerate_branch() {
        let mut m = well_formed();
        m.functions[0].blocks[0].terminator = Terminator::Branch {
            cond: 0,
            then_bb: 0,
            else_bb: 0,
        };
        let errs = verify(&m).expect_err("identical branch targets are a lowering defect");
        assert!(
            errs[0].detail.contains("identical"),
            "expected a degenerate-terminator violation, got {}",
            errs[0]
        );
    }

    #[test]
    fn rejects_duplicate_block_ids() {
        let mut m = well_formed();
        let dup = m.functions[0].blocks[0].clone();
        m.functions[0].blocks.push(dup);
        let errs = verify(&m).expect_err("duplicate bb0 must be rejected");
        assert!(
            errs.iter().any(|e| e.detail.contains("duplicate basic block")),
            "got {:?}",
            errs
        );
    }

    #[test]
    fn rejects_frame_smaller_than_parameters() {
        let mut m = well_formed();
        m.functions[0].params = vec!["a".into(), "b".into()];
        m.functions[0].num_regs = 1;
        let errs = verify(&m).expect_err("frame cannot be smaller than the parameter list");
        assert!(
            errs.iter().any(|e| e.detail.contains("parameters")),
            "got {:?}",
            errs
        );
    }

    #[test]
    fn rejects_empty_function_and_blockless_function() {
        let empty = module(Vec::new());
        assert!(verify(&empty).is_err(), "an empty module is a defect");

        let mut m = well_formed();
        m.functions[0].blocks.clear();
        let errs = verify(&m).expect_err("a function with no blocks is a defect");
        assert!(
            errs.iter().any(|e| e.detail.contains("no basic blocks")),
            "got {:?}",
            errs
        );
    }

    #[test]
    fn rejects_duplicate_function_names_and_bad_main_index() {
        let mut m = well_formed();
        let clone = m.functions[0].clone();
        m.functions.push(clone);
        m.main_fn = 9;
        let errs = verify(&m).expect_err("duplicate names and an out-of-range main must fail");
        assert!(errs.iter().any(|e| e.detail.contains("duplicate function name")));
        assert!(errs.iter().any(|e| e.detail.contains("main_fn")));
    }

    #[test]
    fn rejects_empty_names_in_instructions() {
        let mut m = well_formed();
        m.functions[0].blocks[0].instrs.push(IrInstr::Call {
            dst: 0,
            callee: CallTarget::Named(String::new()),
            args: Vec::new(),
        });
        let errs = verify(&m).expect_err("an unnamed call target is a lowering defect");
        assert!(
            errs.iter().any(|e| e.detail.contains("call target")),
            "got {:?}",
            errs
        );
    }
}
