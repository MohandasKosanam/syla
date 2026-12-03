//! Adversarial compile-pass and compile-fail tests for Syle's lexer, parser,
//! semantic analyzer, capability checker, and ownership/borrow/lifetime verifier.

use syle_diagnostics::{DiagnosticBag, SourceMap};
use syle_ir::{IrModule, lower};
use syle_lexer::tokenize;
use syle_opt::{OptLevel, optimize};
use syle_parser::parse;
use syle_safety::verify;
use syle_sema::analyze;
use syle_stdlib::RuntimePolicy;
use syle_vm::execute;

fn compile_src(src: &str) -> Result<IrModule, (DiagnosticBag, SourceMap)> {
    let mut sm = SourceMap::new();
    let mut bag = DiagnosticBag::new();
    let fid = sm.add_file("adversarial.syla", src);
    let (toks, ldiags) = tokenize(fid, src);
    bag.extend(ldiags);
    let parsed = parse(&toks);
    bag.extend(parsed.diagnostics);
    if bag.has_errors() {
        return Err((bag, sm));
    }
    let checked = analyze(&parsed.program);
    bag.extend(checked.diagnostics.clone());
    if bag.has_errors() {
        return Err((bag, sm));
    }
    let safety = verify(&checked);
    bag.extend(safety.diagnostics);
    if bag.has_errors() {
        return Err((bag, sm));
    }
    let mut ir = lower(&checked);
    optimize(&mut ir, OptLevel::Standard);
    Ok(ir)
}

fn assert_pass_and_yields(src: &str, expected: &[&str]) {
    let ir = compile_src(src).unwrap_or_else(|(bag, sm)| {
        panic!("Expected compile-pass, got errors:\n{}", bag.render_all_human(&sm));
    });
    let out = execute(&ir, RuntimePolicy::default(), false)
        .expect("VM execution failed")
        .yielded;
    let exp: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(out, exp, "Unexpected yielded output for:\n{}", src);
}

fn assert_fail_code(src: &str, expected_code: &str) {
    let (bag, sm) = compile_src(src).err_or_panic(src);
    let codes: Vec<&str> = bag.items().iter().map(|d| d.code.as_str()).collect();
    assert!(
        codes.contains(&expected_code),
        "Expected diagnostic code `{}`, got {:?}\nHuman:\n{}\nSource:\n{}",
        expected_code,
        codes,
        bag.render_all_human(&sm),
        src
    );
}

trait CompileErrHelper {
    fn err_or_panic(self, src: &str) -> (DiagnosticBag, SourceMap);
}

impl CompileErrHelper for Result<IrModule, (DiagnosticBag, SourceMap)> {
    fn err_or_panic(self, src: &str) -> (DiagnosticBag, SourceMap) {
        match self {
            Err(e) => e,
            Ok(_) => panic!("Expected compile-fail, but program compiled cleanly:\n{}", src),
        }
    }
}

// ---------------------------------------------------------------------------
// 1. Chained dot-access vs statement-terminating periods
// ---------------------------------------------------------------------------

#[test]
fn adv_01_pass_chained_record_field_access_before_statement_period() {
    let src = "\
Define record Profile with name: String, age: Integer End.
Define record User with profile: Profile End.
Let u be User { profile: Profile { name: \"Ada\", age: 30 } }.
Yield u.profile.name.
Yield u.profile.age.";
    assert_pass_and_yields(src, &["Ada", "30"]);
}

#[test]
fn adv_02_pass_chained_record_field_mutation_english_and_conventional() {
    let src = "\
Define record Profile with name: String, age: Integer End.
Define record User with profile: Profile End.
Let mutable u be User { profile: Profile { name: \"Ada\", age: 30 } }.
u.profile.name = \"Grace\".
Set u.profile.age to 42.
Yield u.profile.name.
Yield u.profile.age.";
    assert_pass_and_yields(src, &["Grace", "42"]);
}

#[test]
fn adv_03_pass_chained_tuple_index_dots_and_statement_period() {
    let src = "\
Let pair be ((10, 20), (30, 40)).
Yield pair.0.1.
Yield pair.1.0.";
    assert_pass_and_yields(src, &["20", "30"]);
}

#[test]
fn adv_04_pass_chained_call_field_index_and_method_before_period() {
    let src = "\
Define record Profile with tags: List<String> End.
Define record User with profile: Profile End.
fn make_user() -> User {
    return User { profile: Profile { tags: [\"syle\", \"rust\"] } }.
}
Yield make_user().profile.tags[0].upper().";
    assert_pass_and_yields(src, &["SYLE"]);
}

#[test]
fn adv_05_pass_float_literal_adjacent_to_statement_period() {
    let src = "\
price = 99.50.
rate = 2.0.
Yield price * rate.";
    assert_pass_and_yields(src, &["199.0"]);
}

#[test]
fn adv_06_fail_malformed_multi_dot_float_e0010() {
    assert_fail_code("x = 12.5.0.", "E0010");
}

#[test]
fn adv_07_fail_missing_statement_period_after_chained_access_e0101() {
    let src = "\
Define record Profile with name: String End.
Define record User with profile: Profile End.
Let u be User { profile: Profile { name: \"Ada\" } }.
Yield u.profile.name
Let next_val be 5.";
    assert_fail_code(src, "E0101");
}

#[test]
fn adv_08_fail_unknown_chained_record_field_e0211() {
    let src = "\
Define record Profile with name: String End.
Define record User with profile: Profile End.
Let u be User { profile: Profile { name: \"Ada\" } }.
Yield u.profile.nonexistent.";
    assert_fail_code(src, "E0211");
}

// ---------------------------------------------------------------------------
// 2. Negative and float literals in Controlled English phrases
// ---------------------------------------------------------------------------

#[test]
fn adv_09_pass_negative_float_english_let_and_calculate() {
    let src = "\
Let temp be -12.5.
Let delta be -5.0 plus -3.5.
Calculate prod as -4.0 multiplied by -2.5.
Yield temp.
Yield delta.
Yield prod.";
    assert_pass_and_yields(src, &["-12.5", "-8.5", "10.0"]);
}

#[test]
fn adv_10_pass_negative_scientific_hex_and_binary_english() {
    let src = "\
Let sci be -1.5e2.
Let neg_hex be -0x10.
Let neg_bin be -0b101.
Yield sci.
Yield neg_hex.
Yield neg_bin.";
    assert_pass_and_yields(src, &["-150.0", "-16", "-5"]);
}

#[test]
fn adv_11_fail_invalid_float_exponent_e0009() {
    assert_fail_code("Let bad be 1.5e.", "E0009");
}

#[test]
fn adv_12_fail_integer_literal_overflow_e0008() {
    assert_fail_code("Let huge be 99999999999999999999999.", "E0008");
}

// ---------------------------------------------------------------------------
// 3. Ambiguous mixed syntax & deterministic rejection (E0105 / E0107)
// ---------------------------------------------------------------------------

#[test]
fn adv_13_fail_free_form_english_sentences_e0105() {
    for bad in [
        "Make the application better.",
        "Add 5 and 3.",
        "Let x be the sum of 1 and 2.",
        "Yield the total.",
        "Summarize the final score somehow.",
    ] {
        assert_fail_code(bad, "E0105");
    }
}

#[test]
fn adv_14_fail_chained_symbolic_and_english_comparisons_e0107() {
    assert_fail_code("a = 1.\nb = 2.\nc = 3.\nLet ok be a < b < c.", "E0107");
    assert_fail_code(
        "a = 1.\nb = 2.\nc = 3.\nAssert a is less than b is less than c.",
        "E0107",
    );
}

#[test]
fn adv_15_fail_chained_range_expression_e0107() {
    assert_fail_code("Let r be 1..5..10.", "E0107");
}

#[test]
fn adv_16_fail_dangling_operator_in_english_expression() {
    assert_fail_code("Let x be 5 plus.", "E0108");
    assert_fail_code("Let x be (1 + 2.", "E0104");
}

#[test]
fn adv_17_pass_nested_hybrid_parenthesized_expressions() {
    let src = "\
Let a be 1.
Let b be 2.
Let c be 3.
Let res be if (a < b and b < c) then (10.0 plus -2.5) else (20.0 * 2.0).
Yield res.
Let mutable count be 0.
Repeat (2 times 3) times:
    Set count to count + 1.
End.
Yield count.";
    assert_pass_and_yields(src, &["7.5", "6"]);
}

// ---------------------------------------------------------------------------
// 4. Branch borrow conflicts & NLL across if/else and match
// ---------------------------------------------------------------------------

#[test]
fn adv_18_pass_nll_branch_borrow_dead_before_else_and_after_if() {
    let src = "\
Let flag be true.
Let mutable items be [1, 2].
r = Borrow items.
If flag then:
    Yield len(r).
Else:
    items.push(3).
End.
items.push(4).
Yield items.";
    assert_pass_and_yields(src, &["2", "[1, 2, 4]"]);
}

#[test]
fn adv_19_fail_branch_borrow_conflict_when_borrow_live_after_if_e0302() {
    let src = "\
Let flag be true.
Let mutable items be [1, 2].
r = Borrow items.
If flag then:
    Yield 1.
Else:
    items.push(3).
End.
Yield r.";
    assert_fail_code(src, "E0302");
}

#[test]
fn adv_20_pass_nll_match_arm_borrow_released_before_mutation() {
    let src = "\
Let mutable items be [1, 2].
r = Borrow items.
Match 1:
    case 1 => Yield len(r)
    case _ => Yield 0
End.
items.push(3).
Yield items.";
    assert_pass_and_yields(src, &["2", "[1, 2, 3]"]);
}

#[test]
fn adv_21_fail_match_arm_borrow_conflict_before_match_e0302() {
    let src = "\
Let mutable items be [1, 2].
r = Borrow items.
items.push(3).
Match 1:
    case 1 => Yield r
    case _ => Yield [0]
End.";
    assert_fail_code(src, "E0302");
}

#[test]
fn adv_22_fail_conditional_move_in_branch_used_after_if_e0301() {
    let src = "\
Let cond be false.
xs = [1, 2, 3].
If cond then:
    moved = xs.
    Yield len(moved).
End.
Yield xs.";
    assert_fail_code(src, "E0301");
}

// ---------------------------------------------------------------------------
// 5. Partial Record field moves
// ---------------------------------------------------------------------------

#[test]
fn adv_23_pass_partial_record_field_move_allows_copy_sibling() {
    let src = "\
Define record Account with owner: String, balance: Integer End.
Let acct be Account { owner: \"Ada\", balance: 250 }.
let moved_owner = acct.owner.
let bal = acct.balance.
Yield moved_owner.
Yield bal.";
    assert_pass_and_yields(src, &["Ada", "250"]);
}

#[test]
fn adv_24_pass_partial_record_move_two_distinct_non_copy_fields() {
    let src = "\
Define record PairBox with left: String, right: List<Integer>, tag: Integer End.
let b = PairBox { left: \"L\", right: [1, 2], tag: 9 }.
let l = b.left.
let r = b.right.
let t = b.tag.
Yield l.
Yield len(r).
Yield t.";
    assert_pass_and_yields(src, &["L", "2", "9"]);
}

#[test]
fn adv_25_fail_reuse_moved_record_field_e0301() {
    let src = "\
Define record User with name: String, age: Integer End.
u = User { name: \"Ada\", age: 30 }.
n1 = u.name.
n2 = u.name.";
    assert_fail_code(src, "E0301");
}

#[test]
fn adv_26_fail_use_whole_record_after_partial_field_move_e0301() {
    let src = "\
Define record User with name: String, age: Integer End.
u = User { name: \"Ada\", age: 30 }.
n1 = u.name.
Yield u.";
    assert_fail_code(src, "E0301");
}

#[test]
fn adv_27_fail_conditional_partial_record_move_blocks_whole_record_e0301() {
    let src = "\
Define record User with name: String, age: Integer End.
Let cond be true.
u = User { name: \"Ada\", age: 30 }.
If cond then:
    n = u.name.
    Yield n.
End.
Yield u.";
    assert_fail_code(src, "E0301");
}

// ---------------------------------------------------------------------------
// 6. Closure and spawn capture moves / borrows
// ---------------------------------------------------------------------------

#[test]
fn adv_28_fail_closure_capture_move_invalidates_outer_use_e0301() {
    let src = "\
items = [1, 2, 3].
f = || items.
Yield items.";
    assert_fail_code(src, "E0301");
}

#[test]
fn adv_29_fail_closure_borrow_blocks_outer_mutation_while_live_e0302() {
    let src = "\
Let mutable items be [1, 2].
f = || len(items).
items.push(3).
Yield f().";
    assert_fail_code(src, "E0302");
}

#[test]
fn adv_30_pass_closure_nll_allows_mutation_after_last_call() {
    let src = "\
Let mutable items be [1, 2].
f = || len(items).
Yield f().
items.push(3).
Yield items.";
    assert_pass_and_yields(src, &["2", "[1, 2, 3]"]);
}

#[test]
fn adv_31_fail_spawn_capture_move_invalidates_outer_use_e0301() {
    let src = "\
items = [1, 2, 3].
t = spawn {
    return len(items).
}.
Yield items.";
    assert_fail_code(src, "E0301");
}

#[test]
fn adv_32_fail_spawn_inside_loop_move_outer_var_e0305() {
    let src = "\
items = [1, 2, 3].
Repeat 2 times:
    t = spawn {
        return len(items).
    }.
End.";
    assert_fail_code(src, "E0305");
}

#[test]
fn adv_33_fail_spawn_capture_borrowed_reference_e0306() {
    let src = "\
items = [1, 2, 3].
r = Borrow items.
t = spawn {
    Yield r.
    return 0.
}.";
    assert_fail_code(src, "E0306");
}

#[test]
fn adv_34_pass_spawn_cloning_and_channel_sharing() {
    let src = "\
items = [10, 20, 30].
ch = Channel::new().
cloned = Clone items.
t = spawn {
    ch.send(len(cloned)).
    return 1.
}.
Yield ch.recv().
Yield await t.
Yield len(items).";
    assert_pass_and_yields(src, &["3", "1", "3"]);
}

// ---------------------------------------------------------------------------
// 7. Semantic, capability, and extension collision edges
// ---------------------------------------------------------------------------

#[test]
fn adv_35_fail_immutability_type_try_and_await_errors() {
    assert_fail_code("x = 10.\nx = 20.", "E0205");
    assert_fail_code("x = 10 + \"hi\".", "E0202");
    assert_fail_code("fn f() -> Integer { x = 5?.\n return x. }", "E0219");
    assert_fail_code("x = await 42.", "E0220");
}

#[test]
fn adv_36_fail_capability_and_extension_errors() {
    assert_fail_code("x = fs::exists(\"Cargo.toml\").", "E0401");
    assert_fail_code("Require capability Telepathy.", "E0402");
    assert_fail_code("Use extension \"quantum\" version \"1.0\".", "E0151");
    assert_fail_code("Extend grammar rule \"yield <x>\" => x.", "E0152");
}

#[test]
fn adv_37_fail_ambiguity_corpus_and_deferred_ask() {
    // Free-form ungrammatical English corpus must deterministically emit E0105
    for phrase in [
        "Make the application better.",
        "Summarize everything automatically.",
        "Sort this list nicely.",
        "Open that file quickly.",
        "Send the result somewhere.",
        "Check whether it works.",
        "display \"hello\".",
    ] {
        assert_fail_code(phrase, "E0105");
    }
    assert_fail_code("Compute everything automatically.", "E0104");

    // Chained comparison/range and >64 nesting depth must emit E0107
    assert_fail_code("Let ok be 1 < 2 < 3.", "E0107");
    assert_fail_code("Assert 10 is greater than 5 is greater than 1.", "E0107");
    assert_fail_code("Let r be 1..5..10.", "E0107");
    let deep = format!("Let d be {}{}.", "(".repeat(70), "1".to_string() + &")".repeat(70));
    assert_fail_code(&deep, "E0107");

    // Decision F-04: `Ask` is explicitly deferred (E0110) and `Let` never secretly reads stdin
    assert_fail_code("Ask \"Enter a number:\".", "E0110");
    assert_fail_code("Let number be an integer.", "E0104");
    assert_fail_code("if 1 == 1\nYield \"yes\".", "E0104");

    // Normal `Let` with explicit English type retains ordinary pure declaration semantics
    assert_pass_and_yields("Let number be an integer with value 42.\nYield number.", &["42"]);
}
