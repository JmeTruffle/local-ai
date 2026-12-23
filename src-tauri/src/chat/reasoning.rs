//! Reasoning modes (docs/STAGE4_PLAN.md, section 6; owner decision
//! 2026-12-22): «Быстрый» = `none`, «Обычный» = `medium` (default),
//! «Глубокий» = `xhigh`. The Bonsai template accepts only `xhigh`, `medium`,
//! `low` and `none`; any other value is HTTP 500, so values come only from
//! this enum.

use serde::{Deserialize, Serialize};

/// Target room left for the answer after the reasoning (Р6).
pub const ANSWER_RESERVE: i64 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningMode {
    Fast,
    Normal,
    Deep,
}

impl ReasoningMode {
    pub const ALL: [Self; 3] = [Self::Fast, Self::Normal, Self::Deep];
    pub const DEFAULT: Self = Self::Normal;

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Normal => "normal",
            Self::Deep => "deep",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == value)
    }

    /// The server's `reasoning_effort` value.
    pub fn effort(self) -> &'static str {
        match self {
            Self::Fast => "none",
            Self::Normal => "medium",
            Self::Deep => "xhigh",
        }
    }

    pub fn reasons(self) -> bool {
        self != Self::Fast
    }
}

/// Without a working budget, a mode that reasons may fill this much of the
/// context before the answer; less room than `ANSWER_RESERVE` + this needs
/// the user's explicit consent (Р6). No measurements of typical reasoning
/// length yet, so the plan's provisional 6144 applies.
pub const UNLIMITED_REASONING_ALLOWANCE: i64 = 6144;

/// Builds whose `reasoning_budget_tokens` was checked by generating
/// (docs/STAGE4_RESEARCH.md: b12368, PrismML `cefef7c9d`, a 64-token budget
/// held exactly). The field cannot be checked without generating, and
/// llama-server silently ignores it when the template has no end-of-thinking
/// tag, so any other build counts as unverified.
const BUDGET_VERIFIED_COMMITS: &[&str] = &["cefef7c9d"];

pub fn budget_verified(build_commit: Option<&str>) -> bool {
    build_commit.is_some_and(|commit| {
        BUDGET_VERIFIED_COMMITS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(commit))
    })
}

/// `reasoning_budget_tokens` for an exact prompt size: R − A with
/// R = n_ctx − prompt and A = min(2048, ⌊R/2⌋), so the answer always gets
/// room. The server reads −1 (and any negative value) as unlimited and 0 as
/// "end the reasoning at once", so the result is clamped to 0..=i32::MAX:
/// a full context gives 0, never "unlimited".
pub fn budget(n_ctx: i64, prompt: i64) -> i64 {
    let room = n_ctx.saturating_sub(prompt).max(0);
    let reserve = ANSWER_RESERVE.min(room / 2);
    (room - reserve).min(i64::from(i32::MAX))
}

/// Without a working budget: whether the room left may be eaten by the
/// reasoning before the answer, so sending needs consent. Unknown sizes
/// count as too little room.
pub fn unlimited_needs_consent(n_ctx: Option<i64>, prompt: Option<i64>) -> bool {
    match (n_ctx, prompt) {
        (Some(n_ctx), Some(prompt)) => {
            n_ctx - prompt < ANSWER_RESERVE + UNLIMITED_REASONING_ALLOWANCE
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_map_to_template_values() {
        let efforts: Vec<_> = ReasoningMode::ALL.iter().map(|m| m.effort()).collect();
        assert_eq!(efforts, ["none", "medium", "xhigh"]);
        assert_eq!(ReasoningMode::parse("deep"), Some(ReasoningMode::Deep));
        assert_eq!(ReasoningMode::parse("xhigh"), None);
        assert_eq!(ReasoningMode::DEFAULT, ReasoningMode::Normal);
    }

    #[test]
    fn budget_leaves_room_for_the_answer() {
        // 16K, 4 000-token prompt: 12 384 left, 2 048 kept for the answer.
        assert_eq!(budget(16_384, 4_000), 10_336);
        // Little room: half of it is kept.
        assert_eq!(budget(8_192, 7_192), 500);
    }

    #[test]
    fn budget_edges_never_mean_unlimited() {
        // Full or overfull context: 0 ("end now"), never −1 ("unlimited").
        assert_eq!(budget(8_192, 8_192), 0);
        assert_eq!(budget(8_192, 9_000), 0);
        assert_eq!(budget(8_192, i64::MAX), 0);
        // One or two tokens of room: the reserve rounds down.
        assert_eq!(budget(8_192, 8_191), 1);
        assert_eq!(budget(8_192, 8_190), 1);
        assert_eq!(budget(8_192, 8_189), 2);
        // Exactly twice the reserve: half each.
        assert_eq!(budget(4_096, 0), 2_048);
        // Fits the server's int.
        assert_eq!(budget(i64::MAX, 0), i64::from(i32::MAX));
        for prompt in [-1, 0, 1, 100, 4_095, 4_096, 4_097, 10_000] {
            assert!(budget(4_096, prompt) >= 0, "prompt {prompt}");
        }
    }

    #[test]
    fn only_the_checked_build_has_a_trusted_budget() {
        assert!(budget_verified(Some("cefef7c9d")));
        assert!(budget_verified(Some("CEFEF7C9D")));
        assert!(!budget_verified(Some("cefef7c")));
        assert!(!budget_verified(Some("0123456789")));
        assert!(!budget_verified(None));
    }

    #[test]
    fn unlimited_reasoning_needs_consent_when_room_is_short_or_unknown() {
        assert!(!unlimited_needs_consent(Some(16_384), Some(8_192)));
        assert!(unlimited_needs_consent(Some(16_384), Some(8_193)));
        assert!(unlimited_needs_consent(Some(16_384), None));
        assert!(unlimited_needs_consent(None, Some(10)));
        assert!(unlimited_needs_consent(None, None));
    }
}
