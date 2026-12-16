//! Adaptive skill matching for self-play CFR opponents.
//!
//! Tracks hero decision quality (against the CFR blueprint and local review) alongside
//! variance-clamped hand results so the bot smoothly stays near the player's level
//! without ever peeking at private cards or rigging deals.

use super::cfr::{cfr_action_alignment, CfrBlueprint, InfoSetKey, NUM_ACTIONS};
use super::facts::Observation;
use super::policy::Style;
use crate::game::actions::Action;
use serde::{Deserialize, Serialize};

/// Persisted adaptive skill estimate stored in `progress.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdaptiveState {
    /// Continuous skill target in `[0.0, 1.0]`. Default `0.35` (Level 4 · Steady).
    pub skill: f64,
    /// Number of hero decisions incorporated into the skill estimate.
    pub tracked_decisions: u64,
    /// Number of completed hands incorporated into the skill estimate.
    pub tracked_hands: u64,
    /// Exponentially smoothed decision quality in `[0.0, 1.0]`.
    pub decision_quality_ema: f64,
    /// Exponentially smoothed net BB/hand (clamped per hand to resist coolers).
    pub bb_per_hand_ema: f64,
}

impl Default for AdaptiveState {
    fn default() -> Self {
        Self {
            skill: 0.35,
            tracked_decisions: 0,
            tracked_hands: 0,
            decision_quality_ema: 0.50,
            bb_per_hand_ema: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelChange {
    pub from: u8,
    pub to: u8,
}

impl AdaptiveState {
    /// Discrete human-readable level from `1` (softest) to `10` (full self-play CFR).
    pub fn level(&self) -> u8 {
        ((self.skill.clamp(0.0, 1.0) * 9.0).round() as u8 + 1).clamp(1, 10)
    }

    pub fn tier_label(&self) -> &'static str {
        match self.level() {
            1..=2 => "Relaxed",
            3..=4 => "Steady",
            5..=6 => "Balanced",
            7..=8 => "Sharp",
            _ => "CFR Master",
        }
    }

    pub fn summary(&self) -> String {
        format!("Lv {}/10 ({})", self.level(), self.tier_label())
    }

    /// Updates the skill estimate from one accepted hero decision.
    /// Uses both CFR blueprint alignment and local coaching assessment so good play
    /// is rewarded even when runouts are unlucky.
    pub fn record_decision(
        &mut self,
        observation: &Observation,
        action: Action,
        local_assessment: &str,
        blueprint: &CfrBlueprint,
    ) -> Option<LevelChange> {
        let before = self.level();
        let cfr_score = cfr_action_alignment(blueprint, observation, action);
        let local_score = match local_assessment {
            "reasonable" => 0.85,
            "mixed" | "defensible" | "context-dependent" => 0.65,
            "reconsider" => 0.20,
            _ => 0.55,
        };
        let decision_score = (0.65 * cfr_score + 0.35 * local_score).clamp(0.0, 1.0);

        let alpha = if self.tracked_decisions < 12 {
            0.16
        } else {
            0.08
        };
        self.decision_quality_ema =
            ((1.0 - alpha) * self.decision_quality_ema + alpha * decision_score).clamp(0.0, 1.0);
        self.tracked_decisions = self.tracked_decisions.saturating_add(1);

        // Map decision quality (typically 0.22..=0.87) onto [0.0, 1.0] skill target.
        let target = ((self.decision_quality_ema - 0.22) / 0.65).clamp(0.0, 1.0);
        let max_step = if self.tracked_decisions <= 15 {
            0.024
        } else {
            0.015
        };
        let delta = ((target - self.skill) * 0.22).clamp(-max_step, max_step);
        self.skill = (self.skill + delta).clamp(0.0, 1.0);

        let after = self.level();
        (after != before).then_some(LevelChange {
            from: before,
            to: after,
        })
    }

    /// Updates the skill estimate from a completed hand's net chip profit.
    /// Clamps each hand's BB swing so a single cooler cannot destabilize the rating.
    pub fn record_hand_result(
        &mut self,
        hand_profit_chips: i64,
        big_blind_chips: u32,
    ) -> Option<LevelChange> {
        let before = self.level();
        let bb = (hand_profit_chips as f64) / f64::from(big_blind_chips.max(1));
        let bb_clamped = bb.clamp(-12.0, 12.0);

        let alpha = if self.tracked_hands < 10 { 0.18 } else { 0.10 };
        self.bb_per_hand_ema = (1.0 - alpha) * self.bb_per_hand_ema + alpha * bb_clamped;
        self.tracked_hands = self.tracked_hands.saturating_add(1);

        // Sustained winning nudges the bot tougher; sustained losing eases it down.
        let delta = ((bb_clamped / 12.0) * 0.020 + (self.bb_per_hand_ema / 12.0) * 0.012)
            .clamp(-0.028, 0.028);
        self.skill = (self.skill + delta).clamp(0.0, 1.0);

        let after = self.level();
        (after != before).then_some(LevelChange {
            from: before,
            to: after,
        })
    }
}

/// Shapes a full-strength CFR action distribution according to adaptive `skill` (`0.0..=1.0`)
/// and optional `style` personality tilt.
///
/// At `skill = 1.0` with `Style::Balanced`, this returns the pure CFR blueprint distribution.
/// Lower skill levels smoothly blend toward a coherent softer recreational strategy
/// (more passive calling, fewer bluffs/3-bets, lighter pressure) rather than random noise.
pub fn shape_cfr_strategy(
    cfr_probs: [f64; NUM_ACTIONS],
    key: InfoSetKey,
    skill: f64,
    style: Style,
) -> [f64; NUM_ACTIONS] {
    let clamped_skill = skill.clamp(0.0, 1.0);
    let cfr_weight = clamped_skill.powf(1.15);
    let soft = soft_recreational_prior(key);

    let mut out = [0.0; NUM_ACTIONS];
    for i in 0..NUM_ACTIONS {
        out[i] = soft[i] * (1.0 - cfr_weight) + cfr_probs[i] * cfr_weight;
    }

    // Apply subtle personality tilt when user explicitly requests Tight or Loose style.
    match style {
        Style::Balanced => {}
        Style::Tight => {
            if key.bucket <= 2 {
                out[0] *= 1.25; // Fold weak hands a bit more
                out[2] *= 0.72; // Fewer thin/air bluffs
                out[3] *= 0.72;
                out[4] *= 0.65;
            } else if key.bucket <= 4 && key.action_ctx >= 2 {
                out[0] *= 1.15;
            }
        }
        Style::Loose => {
            if key.bucket <= 3 {
                out[0] *= 0.78; // Call/defend wider
                out[1] *= 1.15;
                out[2] *= 1.25; // More bluffs and probes
                out[3] *= 1.18;
            }
        }
    }

    out
}

/// Coherent, realistic softer-player baseline for lower adaptive levels:
/// plays straightforwardly, calls too wide with weak pairs, bluffs rarely, and avoids thin raises.
fn soft_recreational_prior(key: InfoSetKey) -> [f64; NUM_ACTIONS] {
    // [Fold, CheckCall, BetSmall, BetBig, AllIn]
    let mut base = if key.action_ctx == 0 {
        // Unopened / checked to
        match key.bucket {
            7 => [0.0, 0.25, 0.45, 0.25, 0.05],
            6 => [0.0, 0.40, 0.45, 0.15, 0.0],
            5 => [0.0, 0.62, 0.32, 0.06, 0.0],
            4 => [0.0, 0.80, 0.18, 0.02, 0.0],
            2..=3 => [0.0, 0.90, 0.09, 0.01, 0.0],
            _ => [0.0, 0.96, 0.04, 0.0, 0.0],
        }
    } else if key.action_ctx >= 3 {
        // Facing a raise / 3-bet / all-in
        match key.bucket {
            7 => [0.0, 0.55, 0.15, 0.15, 0.15],
            6 => [0.08, 0.78, 0.08, 0.04, 0.02],
            5 => [0.22, 0.74, 0.04, 0.0, 0.0],
            4 => [0.42, 0.56, 0.02, 0.0, 0.0],
            3 => [0.62, 0.38, 0.0, 0.0, 0.0],
            _ => [0.85, 0.15, 0.0, 0.0, 0.0],
        }
    } else {
        // Facing a single bet (small or medium/big)
        let big_bet_extra_fold = if key.action_ctx == 2 { 0.12 } else { 0.0 };
        match key.bucket {
            7 => [0.0, 0.45, 0.30, 0.20, 0.05],
            6 => [0.02, 0.72, 0.18, 0.08, 0.0],
            5 => [0.08 + big_bet_extra_fold * 0.5, 0.82, 0.08, 0.02, 0.0],
            4 => [
                0.18 + big_bet_extra_fold,
                0.78 - big_bet_extra_fold,
                0.04,
                0.0,
                0.0,
            ],
            3 => [
                0.35 + big_bet_extra_fold,
                0.63 - big_bet_extra_fold,
                0.02,
                0.0,
                0.0,
            ],
            2 => [
                0.55 + big_bet_extra_fold,
                0.44 - big_bet_extra_fold,
                0.01,
                0.0,
                0.0,
            ],
            _ => [
                0.76 + big_bet_extra_fold,
                0.23 - big_bet_extra_fold,
                0.01,
                0.0,
                0.0,
            ],
        }
    };
    // Avoid cold deep-stack preflop shoves in the softer baseline; shift that weight into BetBig.
    if key.street == 0 && key.spr_tier >= 1 && key.action_ctx < 3 && base[4] > 0.0 {
        base[3] += base[4];
        base[4] = 0.0;
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_state_scales_up_on_sustained_wins_and_resists_single_cooler() {
        let mut state = AdaptiveState::default();
        assert_eq!(state.level(), 4);

        // One huge 100BB cooler must not drop the level by more than 1 step.
        let before_skill = state.skill;
        state.record_hand_result(-200, 2);
        assert!(
            before_skill - state.skill <= 0.03,
            "single cooler moved skill too far: {} -> {}",
            before_skill,
            state.skill
        );

        // Sustained winning hands smoothly step the bot up.
        let mut fresh = AdaptiveState::default();
        for _ in 0..20 {
            fresh.record_hand_result(16, 2); // +8 BB per hand
        }
        assert!(
            fresh.level() >= 7,
            "expected sustained wins to raise adaptive level, got Lv {}",
            fresh.level()
        );

        // Sustained losing hands smoothly ease the bot down.
        let mut struggling = AdaptiveState::default();
        for _ in 0..20 {
            struggling.record_hand_result(-16, 2); // -8 BB per hand
        }
        assert!(
            struggling.level() <= 2,
            "expected sustained losses to ease adaptive level, got Lv {}",
            struggling.level()
        );
    }

    #[test]
    fn skill_shaping_interpolates_from_soft_to_pure_cfr() {
        let key = InfoSetKey {
            street: 3,
            bucket: 0,
            in_position: true,
            spr_tier: 1,
            action_ctx: 0,
        };
        let cfr = [0.0, 0.65, 0.15, 0.15, 0.05];
        let low = shape_cfr_strategy(cfr, key, 0.0, Style::Balanced);
        let mid = shape_cfr_strategy(cfr, key, 0.5, Style::Balanced);
        let high = shape_cfr_strategy(cfr, key, 1.0, Style::Balanced);

        // High skill equals pure CFR blueprint.
        for i in 0..NUM_ACTIONS {
            assert!((high[i] - cfr[i]).abs() < 1e-9);
        }
        // River air bluffing frequency rises smoothly with skill level.
        let low_bluff = low[2] + low[3] + low[4];
        let mid_bluff = mid[2] + mid[3] + mid[4];
        let high_bluff = high[2] + high[3] + high[4];
        assert!(low_bluff < mid_bluff && mid_bluff < high_bluff);
    }
}
