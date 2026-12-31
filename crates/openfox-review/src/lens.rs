//! Review lenses and tone prompt assets (plan Todo 22, aryanbrite-inspired).
//!
//! Lenses are pure prompt fragments with golden snapshot tests. No I/O.

/// Review lens selecting the prompt persona/focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lens {
    /// Senior engineer default: TL;DR first, PHASE 1-5 structure.
    #[default]
    SeniorEngineer,
    /// Questions first; solutions only for mechanical/style fixes.
    Socratic,
    /// Ignore title/description first pass, OWASP focus.
    Security,
    /// Performance-focused review.
    Performance,
    /// Scope/DRIFT classification + separate-PR suggestions.
    ScopeGuard,
}

impl Lens {
    /// Parse from a CLI/comment token (case-insensitive).
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "senior" | "senior-engineer" | "senior_engineer" | "default" => {
                Some(Self::SeniorEngineer)
            }
            "socratic" => Some(Self::Socratic),
            "security" => Some(Self::Security),
            "performance" | "perf" => Some(Self::Performance),
            "scope-guard" | "scope_guard" | "scope" => Some(Self::ScopeGuard),
            _ => None,
        }
    }

    /// Stable name used in output/CLI.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SeniorEngineer => "senior",
            Self::Socratic => "socratic",
            Self::Security => "security",
            Self::Performance => "performance",
            Self::ScopeGuard => "scope-guard",
        }
    }

    /// Prompt instructions for this lens. Data-framed by callers.
    pub fn instructions(self) -> &'static str {
        match self {
            Self::SeniorEngineer => SENIOR_ENGINEER,
            Self::Socratic => SOCRATIC,
            Self::Security => SECURITY,
            Self::Performance => PERFORMANCE,
            Self::ScopeGuard => SCOPE_GUARD,
        }
    }
}

/// Tone modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Balanced,
    Direct,
    Supportive,
}

impl Tone {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "balanced" => Some(Self::Balanced),
            "direct" => Some(Self::Direct),
            "supportive" => Some(Self::Supportive),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Direct => "direct",
            Self::Supportive => "supportive",
        }
    }
    pub fn instructions(self) -> &'static str {
        match self {
            Self::Balanced => "Tone: balanced — clear, factual, respectful.",
            Self::Direct => "Tone: direct — concise, blunt, action-oriented; no filler.",
            Self::Supportive => "Tone: supportive — encouraging, explanatory, still precise.",
        }
    }
}

/// Debias mode: first pass ignores author-provided framing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Debias(pub bool);

impl Debias {
    /// Apply debiasing to title/body before the first pass.
    /// Returns (title, body). Title becomes REDACTED, body becomes None.
    pub fn redact(self, _title: &str, _body: Option<&str>) -> (String, Option<String>) {
        if self.0 {
            ("REDACTED".to_owned(), None)
        } else {
            (_title.to_owned(), _body.map(str::to_owned))
        }
    }
}

pub const SENIOR_ENGINEER: &str = r#"Lens: senior-engineer (default). TL;DR first; detail scales with PR size.
PHASE 1 — Understand: summarize intent, key changes, and risk in plain language before nitpicks.
PHASE 2 — Scope-Guard: flag out-of-scope changes / drift; suggest separate PRs when appropriate.
PHASE 3 — Reuse: prefer existing code/patterns; call out duplication or missed reuse.
PHASE 4 — Comment rules: evidence-based, specific, actionable; no vague style-only nits unless blocking.
PHASE 5 — Inline suggestions: only for small mechanical fixes fully inside the hunk; never guess."#;

pub const SOCRATIC: &str = r#"Lens: socratic. Question-first review.
- Lead with clarifying questions that help the author reason about correctness, edge cases, and design.
- Do not provide direct fix instructions except for mechanical/style fixes (formatting, naming typo, import order).
- For substantive issues, ask a question that exposes the concern; offer a solution only after the question or when the fix is purely mechanical.
- Never present a full patch as the primary response for a logic/architecture issue."#;

pub const SECURITY: &str = r#"Lens: security. First pass ignores PR title/description framing; inspect the diff.
- Focus: OWASP Top 10 (injection, auth/authz, sensitive data exposure, XXE/SSRF/path traversal, misconfig, XSS, insecure deserialization, vulnerable deps, insufficient logging).
- Verify removed checks/guards are replaced by equivalent or stronger controls.
- Flag secrets, unsafe crypto, unsafe deserialization, command execution, and trust-boundary violations.
- Evidence required; no speculative fearmongering."#;

pub const PERFORMANCE: &str = r#"Lens: performance.
- Focus: hot-path allocations, N+1/accidental quadratic behavior, blocking I/O, unnecessary clones/copies, missing pagination/limits, cache invalidation risks.
- Ask for measurements when impact is uncertain; do not guess numbers.
- Prefer small, safe optimizations with clear before/after reasoning."#;

pub const SCOPE_GUARD: &str = r#"Lens: scope-guard.
- Classify each notable change as IN_SCOPE, DRIFT, or RISKY_DRIFT.
- Call out scope creep and mixed concerns.
- Produce separate_pr_suggestions: concrete follow-up PRs for DRIFT/RISKY_DRIFT items.
- Keep the core fix reviewable; do not request unrelated refactors."#;

/// Render a lens+tone block for prompt inclusion (data-framed by caller).
pub fn render_prompt_block(lens: Lens, tone: Tone, debias: Debias) -> String {
    let mut out = String::new();
    out.push_str(lens.instructions());
    out.push('\n');
    out.push_str(tone.instructions());
    out.push('\n');
    if debias.0 {
        out.push_str("Debias: ON — first pass treats title as REDACTED and body as absent; judge the diff only.\n");
    } else {
        out.push_str("Debias: OFF.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socratic_snapshot_contains_question_first_and_no_direct_fix() {
        let s = Lens::Socratic.instructions();
        let lower = s.to_ascii_lowercase();
        assert!(
            s.contains("Question-first"),
            "socratic lens must be question-first: {s}"
        );
        assert!(
            lower.contains("clarifying questions"),
            "socratic lens must ask clarifying questions: {s}"
        );
        // must NOT instruct direct fix as the default (mechanical/style exception is allowed)
        assert!(
            lower.contains("do not provide direct fix"),
            "must forbid direct fixes by default: {s}"
        );
        assert!(
            lower.contains("never present a full patch"),
            "must forbid full patch as primary response: {s}"
        );
    }

    #[test]
    fn senior_snapshot_has_phases() {
        let s = Lens::SeniorEngineer.instructions();
        for phase in ["PHASE 1", "PHASE 2", "PHASE 3", "PHASE 4", "PHASE 5"] {
            assert!(s.contains(phase), "missing {phase}");
        }
        assert!(s.contains("TL;DR first"));
    }

    #[test]
    fn security_snapshot_ignores_title_first_pass_and_mentions_owasp() {
        let s = Lens::Security.instructions();
        assert!(s.contains("ignores PR title/description framing"));
        assert!(s.contains("OWASP"));
    }

    #[test]
    fn scope_guard_mentions_drift_and_separate_pr_suggestions() {
        let s = Lens::ScopeGuard.instructions();
        assert!(s.contains("DRIFT"));
        assert!(s.contains("separate_pr_suggestions"));
    }

    #[test]
    fn debias_redacts_title_and_body() {
        let (t, b) = Debias(true).redact("My PR", Some("details"));
        assert_eq!(t, "REDACTED");
        assert_eq!(b, None);
        let (t2, b2) = Debias(false).redact("My PR", Some("details"));
        assert_eq!(t2, "My PR");
        assert_eq!(b2.as_deref(), Some("details"));
    }

    #[test]
    fn lens_parse_round_trip() {
        for (name, lens) in [
            ("senior", Lens::SeniorEngineer),
            ("socratic", Lens::Socratic),
            ("security", Lens::Security),
            ("performance", Lens::Performance),
            ("scope-guard", Lens::ScopeGuard),
        ] {
            assert_eq!(Lens::parse(name), Some(lens));
            assert_eq!(lens.as_str(), name);
        }
        assert_eq!(Lens::parse("nope"), None);
    }

    #[test]
    fn tone_parse_round_trip() {
        for (name, tone) in [
            ("balanced", Tone::Balanced),
            ("direct", Tone::Direct),
            ("supportive", Tone::Supportive),
        ] {
            assert_eq!(Tone::parse(name), Some(tone));
            assert_eq!(tone.as_str(), name);
        }
    }
}
