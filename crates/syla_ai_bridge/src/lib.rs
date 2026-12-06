//! Optional, strictly isolated AI-assistance interface for SYLA.
//!
//! Core SYLA compilation NEVER requires AI. Any candidate source produced by
//! an optional assistant must pass the full deterministic compiler pipeline.

use syla_diagnostics::{DiagnosticBag, SourceMap};
use syla_lexer::tokenize;
use syla_parser::parse;
use syla_safety::verify;
use syla_sema::analyze;

#[derive(Debug, Clone)]
pub struct TranslationResult {
    pub candidate_source: String,
    pub compiler_accepted: bool,
    pub diagnostics_summary: String,
}

/// Optional interface for translating informal prompts into candidate SYLA code.
pub trait NaturalTranslator {
    fn suggest_syla(&self, prompt: &str) -> Result<String, String>;
}

/// Deterministic offline rule-based translator requiring zero AI models or network.
pub struct OfflineRuleTranslator;

impl NaturalTranslator for OfflineRuleTranslator {
    fn suggest_syla(&self, prompt: &str) -> Result<String, String> {
        let lower = prompt.trim().to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("set ").or_else(|| lower.strip_prefix("let "))
            && let Some((var, expr)) = rest.split_once(" to ").or_else(|| rest.split_once(" be ")) {
                let v = var.trim();
                let e = expr.trim().trim_end_matches('.');
                return Ok(format!("Let {} be {}.", v, e));
            }
        if let Some(rest) = lower.strip_prefix("print ").or_else(|| lower.strip_prefix("show ")) {
            let e = rest.trim().trim_end_matches('.');
            return Ok(format!("Yield {}.", e));
        }
        if let Some(rest) = lower.strip_prefix("multiply ")
            && let Some((a, b)) = rest.split_once(" and ").or_else(|| rest.split_once(" by ")) {
                return Ok(format!(
                    "Calculate result as {} multiplied by {}.\nYield result.",
                    a.trim(),
                    b.trim().trim_end_matches('.')
                ));
            }
        if let Some(rest) = lower.strip_prefix("add ")
            && let Some((a, b)) = rest.split_once(" and ").or_else(|| rest.split_once(" to ")) {
                return Ok(format!(
                    "Calculate result as {} plus {}.\nYield result.",
                    a.trim(),
                    b.trim().trim_end_matches('.')
                ));
            }
        Err("Prompt could not be deterministically mapped to a SYLA template; write explicit SYLA syntax directly.".into())
    }
}

/// Runs an optional translator and gates its candidate code through the deterministic compiler.
pub fn suggest_and_verify(
    translator: &dyn NaturalTranslator,
    prompt: &str,
) -> Result<TranslationResult, String> {
    let candidate = translator.suggest_syla(prompt)?;
    let mut sm = SourceMap::new();
    let fid = sm.add_file("<ai-suggestion>", &candidate);
    let mut bag = DiagnosticBag::new();
    let (toks, ldiags) = tokenize(fid, &candidate);
    bag.extend(ldiags);
    let parsed = parse(&toks);
    bag.extend(parsed.diagnostics);
    if !bag.has_errors() {
        let checked = analyze(&parsed.program);
        bag.extend(checked.diagnostics.clone());
        if !bag.has_errors() {
            let safety = verify(&checked);
            bag.extend(safety.diagnostics);
        }
    }
    Ok(TranslationResult {
        candidate_source: candidate,
        compiler_accepted: !bag.has_errors(),
        diagnostics_summary: bag.render_all_human(&sm),
    })
}
