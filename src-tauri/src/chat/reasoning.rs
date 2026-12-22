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

/// `reasoning_budget_tokens` for a mode that reasons: R − A with
/// R = n_ctx − prompt and A = min(2048, ⌊R/2⌋), so the answer always gets
/// room. `prompt` unknown counts as 0: the limit is looser but never absent.
/// `None` for «Быстрый».
pub fn budget(mode: ReasoningMode, n_ctx: i64, prompt: Option<i64>) -> Option<i64> {
    if !mode.reasons() {
        return None;
    }
    let room = (n_ctx - prompt.unwrap_or(0)).max(0);
    let reserve = ANSWER_RESERVE.min(room / 2);
    Some(room - reserve)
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
        assert_eq!(
            budget(ReasoningMode::Deep, 16_384, Some(4_000)),
            Some(10_336)
        );
        // Little room: half of it is kept.
        assert_eq!(budget(ReasoningMode::Normal, 8_192, Some(7_192)), Some(500));
        // Full context: zero, never unlimited.
        assert_eq!(budget(ReasoningMode::Deep, 8_192, Some(9_000)), Some(0));
        // Unknown prompt: bounded by the context alone.
        assert_eq!(budget(ReasoningMode::Deep, 8_192, None), Some(6_144));
        assert_eq!(budget(ReasoningMode::Fast, 8_192, Some(10)), None);
    }
}
