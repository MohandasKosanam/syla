//! Opt-in per-phase compilation timing instrumentation.
//!
//! The pipeline always records a [`PhaseTimings`] value (two clock reads per
//! phase boundary cost tens of nanoseconds, well below measurement noise), but
//! reports it only when `SYLA_TIMINGS` is set to a value other than `0`. Keeping
//! measurement always on and reporting opt-in means a normal compile and an
//! instrumented compile run exactly the same code path, so reported numbers
//! describe the shipped compiler rather than a special build.
//!
//! Phase boundaries are the real pipeline stages:
//!
//! | Field | Boundary |
//! | --- | --- |
//! | `lex` | `tokenize_with_comments` |
//! | `parse` | `parse_with_comments` |
//! | `modules` | dependency resolution, local module loading, manifest edition check |
//! | `sema` | `analyze` (types, generics, capability requirements) |
//! | `safety` | `verify` (ownership, borrows, lifetimes) |
//! | `lower` | `lower` (typed AST → IR) |
//! | `optimize` | `optimize` (IR passes) |
//! | `total` | whole `compile_with_base` call, including source read by callers |

use std::fmt::Write as _;
use std::time::{Duration, Instant};

/// Wall-clock duration of each compiler phase for one compilation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PhaseTimings {
    pub lex: Duration,
    pub parse: Duration,
    pub modules: Duration,
    pub sema: Duration,
    pub safety: Duration,
    pub lower: Duration,
    pub optimize: Duration,
    pub total: Duration,
}

/// Ordered phase table used by every report, so the CLI, the benchmark harness
/// and the recorded baselines always use the same names in the same order.
pub type PhaseAccessor = (&'static str, fn(&PhaseTimings) -> Duration);

pub const PHASES: &[PhaseAccessor] = &[
    ("lex", |t| t.lex),
    ("parse", |t| t.parse),
    ("modules", |t| t.modules),
    ("sema", |t| t.sema),
    ("safety", |t| t.safety),
    ("lower", |t| t.lower),
    ("optimize", |t| t.optimize),
];

impl PhaseTimings {
    /// Sum of the measured phases. Lower than [`Self::total`] by the setup the
    /// phases do not cover (source-map construction, diagnostics, manifest
    /// discovery), which is reported separately as `overhead`.
    pub fn measured(&self) -> Duration {
        PHASES.iter().map(|(_, get)| get(self)).sum()
    }

    pub fn overhead(&self) -> Duration {
        self.total.saturating_sub(self.measured())
    }

    /// Adds another compilation's timings into this one (benchmark aggregates).
    pub fn accumulate(&mut self, other: &PhaseTimings) {
        self.lex += other.lex;
        self.parse += other.parse;
        self.modules += other.modules;
        self.sema += other.sema;
        self.safety += other.safety;
        self.lower += other.lower;
        self.optimize += other.optimize;
        self.total += other.total;
    }

    /// Stable, parseable single-line report:
    /// `label lex=0.312ms parse=0.204ms ... overhead=0.010ms total=0.900ms`.
    pub fn line(&self, label: &str) -> String {
        let mut out = String::new();
        let _ = write!(out, "{}", label);
        for (name, get) in PHASES {
            let _ = write!(out, " {}={:.3}ms", name, ms(get(self)));
        }
        let _ = write!(out, " overhead={:.3}ms", ms(self.overhead()));
        let _ = write!(out, " total={:.3}ms", ms(self.total));
        out
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// True when timing output was requested through `SYLA_TIMINGS`.
///
/// `SYLA_TIMINGS=1` enables it; the variables `SYLA_TIMINGS=0`, unset or empty
/// leave it disabled. Any other value (`verbose`, `yes`) also enables it, which
/// keeps shell usage forgiving without making `0` mean "on".
pub fn enabled() -> bool {
    match syla_diagnostics::env_with_legacy("SYLA_TIMINGS", "SYLE_TIMINGS") {
        Some(v) => {
            let v = v.trim();
            !v.is_empty() && v != "0"
        }
        None => false,
    }
}

/// Prints one timing line to stderr when instrumentation is enabled.
pub fn emit(label: &str, timings: &PhaseTimings) {
    if enabled() {
        eprintln!("[timings] {}", timings.line(label));
    }
}

/// A monotonic stopwatch that yields a [`Duration`] once.
#[derive(Debug)]
pub struct Timer(Instant);

impl Timer {
    pub fn start() -> Self {
        Timer(Instant::now())
    }

    pub fn stop(&self) -> Duration {
        self.0.elapsed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_excludes_overhead_and_total_is_the_whole() {
        let t = PhaseTimings {
            lex: Duration::from_millis(1),
            parse: Duration::from_millis(2),
            modules: Duration::from_millis(1),
            sema: Duration::from_millis(3),
            safety: Duration::from_millis(1),
            lower: Duration::from_millis(2),
            optimize: Duration::from_millis(1),
            total: Duration::from_millis(13),
        };
        assert_eq!(t.measured(), Duration::from_millis(11));
        assert_eq!(t.overhead(), Duration::from_millis(2));
    }

    #[test]
    fn line_has_every_phase_in_order() {
        let t = PhaseTimings {
            lex: Duration::from_micros(1500),
            parse: Duration::from_micros(2500),
            modules: Duration::ZERO,
            sema: Duration::from_micros(500),
            safety: Duration::from_micros(700),
            lower: Duration::from_micros(1100),
            optimize: Duration::from_micros(300),
            total: Duration::from_micros(7000),
        };
        let line = t.line("compile");
        assert!(line.starts_with("compile lex=1.500ms parse=2.500ms modules=0.000ms"));
        assert!(line.contains("optimize=0.300ms"));
        assert!(line.ends_with("total=7.000ms"));
    }

    #[test]
    fn accumulate_sums_every_field() {
        let one = PhaseTimings {
            lex: Duration::from_millis(1),
            parse: Duration::from_millis(1),
            modules: Duration::from_millis(1),
            sema: Duration::from_millis(1),
            safety: Duration::from_millis(1),
            lower: Duration::from_millis(1),
            optimize: Duration::from_millis(1),
            total: Duration::from_millis(7),
        };
        let mut sum = PhaseTimings::default();
        sum.accumulate(&one);
        sum.accumulate(&one);
        assert_eq!(sum.lex, Duration::from_millis(2));
        assert_eq!(sum.total, Duration::from_millis(14));
    }

    #[test]
    fn overhead_saturates_instead_of_underflowing() {
        let t = PhaseTimings {
            lex: Duration::from_millis(5),
            total: Duration::from_millis(1),
            ..PhaseTimings::default()
        };
        assert_eq!(t.overhead(), Duration::ZERO);
    }
}
