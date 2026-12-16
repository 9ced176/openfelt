//! Self-play Counterfactual Regret Minimization (MCCFR+) for abstracted Texas Hold'em.
//!
//! Uses only the acting player's own hole cards and public table state.
//! Never inspects hidden opponent cards or future deck order.

use super::coaching::{table_position, TablePosition};
use super::facts::Observation;
use crate::game::{
    actions::Action,
    deck::{Card, Suit},
    multiway::MultiwayPhase,
    table::HandParticipation,
};
use rand::{rngs::StdRng, Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

pub const NUM_STREETS: usize = 4;
pub const NUM_BUCKETS: usize = 8;
pub const NUM_POSITIONS: usize = 2;
pub const NUM_SPR_TIERS: usize = 3;
pub const NUM_ACTION_CTX: usize = 5;
pub const NUM_INFOSETS: usize =
    NUM_STREETS * NUM_BUCKETS * NUM_POSITIONS * NUM_SPR_TIERS * NUM_ACTION_CTX;
pub const NUM_ACTIONS: usize = 5;

/// Probability scale for compact serialized blueprint rows (10_000 = 100.00%).
const PROB_SCALE: u16 = 10_000;

/// Embedded deterministic self-play CFR+ blueprint trained across 25BB, 60BB, and 100BB stacks.
const EMBEDDED_BLUEPRINT_JSON: &str = include_str!("cfr_blueprint.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum AbstractAction {
    Fold = 0,
    CheckCall = 1,
    BetSmall = 2,
    BetBig = 3,
    AllIn = 4,
}

impl AbstractAction {
    pub const ALL: [Self; NUM_ACTIONS] = [
        Self::Fold,
        Self::CheckCall,
        Self::BetSmall,
        Self::BetBig,
        Self::AllIn,
    ];

    #[inline]
    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InfoSetKey {
    pub street: u8,
    pub bucket: u8,
    pub in_position: bool,
    pub spr_tier: u8,
    pub action_ctx: u8,
}

impl InfoSetKey {
    #[inline]
    pub fn to_index(self) -> usize {
        let street = (self.street as usize).min(NUM_STREETS - 1);
        let bucket = (self.bucket as usize).min(NUM_BUCKETS - 1);
        let pos = usize::from(self.in_position);
        let spr = (self.spr_tier as usize).min(NUM_SPR_TIERS - 1);
        let ctx = (self.action_ctx as usize).min(NUM_ACTION_CTX - 1);
        ((((street * NUM_BUCKETS + bucket) * NUM_POSITIONS + pos) * NUM_SPR_TIERS + spr)
            * NUM_ACTION_CTX)
            + ctx
    }
}

/// Compact trained CFR blueprint storing normalized action probabilities per infoset.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfrBlueprint {
    pub version: u32,
    pub iterations: u64,
    pub seed: u64,
    /// Flat array of length `NUM_INFOSETS`; each row stores 5 basis-point probabilities
    /// (`[Fold, CheckCall, BetSmall, BetBig, AllIn]`) summing to 10_000 when visited, or all 0 if unvisited.
    pub strategies: Vec<[u16; NUM_ACTIONS]>,
}

impl CfrBlueprint {
    /// Returns the shared embedded blueprint loaded once per process.
    pub fn embedded() -> &'static Self {
        static CACHE: OnceLock<CfrBlueprint> = OnceLock::new();
        CACHE.get_or_init(|| {
            serde_json::from_str(EMBEDDED_BLUEPRINT_JSON)
                .expect("embedded CFR blueprint JSON must be valid")
        })
    }

    /// Looks up the average CFR strategy for `key`, falling back to nearby visited SPR tiers
    /// or action contexts if an uncommon corner state was never visited during training.
    pub fn strategy(&self, key: InfoSetKey) -> [f64; NUM_ACTIONS] {
        if let Some(probs) = self.raw_row(key) {
            return probs;
        }
        // Try neighboring SPR tiers for the exact same street/bucket/position/context.
        for spr in [1u8, 2, 0] {
            if spr != key.spr_tier {
                let alt = InfoSetKey {
                    spr_tier: spr,
                    ..key
                };
                if let Some(probs) = self.raw_row(alt) {
                    return probs;
                }
            }
        }
        // Try matching street/bucket/position with closest action context.
        let fallback_ctxs: &[u8] = match key.action_ctx {
            4 => &[2, 3, 1, 0],
            3 => &[2, 4, 1, 0],
            2 => &[1, 3, 4, 0],
            1 => &[2, 3, 0, 4],
            _ => &[1, 2, 3, 4],
        };
        for &ctx in fallback_ctxs {
            for spr in [key.spr_tier, 1, 2, 0] {
                let alt = InfoSetKey {
                    spr_tier: spr,
                    action_ctx: ctx,
                    ..key
                };
                if let Some(probs) = self.raw_row(alt) {
                    return probs;
                }
            }
        }
        // Try opposite position if still unseen.
        let flipped = InfoSetKey {
            in_position: !key.in_position,
            ..key
        };
        if let Some(probs) = self.raw_row(flipped) {
            return probs;
        }
        // Safe conservative fallback (never happens for visited trained blueprints).
        fallback_strategy(key)
    }

    fn raw_row(&self, key: InfoSetKey) -> Option<[f64; NUM_ACTIONS]> {
        let row = self.strategies.get(key.to_index())?;
        let sum: u32 = row.iter().map(|&v| u32::from(v)).sum();
        if sum == 0 {
            return None;
        }
        let inv = 1.0 / f64::from(sum);
        Some([
            f64::from(row[0]) * inv,
            f64::from(row[1]) * inv,
            f64::from(row[2]) * inv,
            f64::from(row[3]) * inv,
            f64::from(row[4]) * inv,
        ])
    }

    /// Number of infosets with learned strategies.
    pub fn visited_infosets(&self) -> usize {
        self.strategies
            .iter()
            .filter(|row| row.iter().any(|&v| v > 0))
            .count()
    }
}

fn fallback_strategy(key: InfoSetKey) -> [f64; NUM_ACTIONS] {
    if key.action_ctx == 0 {
        if key.bucket >= 6 {
            [0.0, 0.25, 0.35, 0.35, 0.05]
        } else if key.bucket >= 4 {
            [0.0, 0.65, 0.25, 0.10, 0.0]
        } else {
            [0.0, 0.85, 0.10, 0.05, 0.0]
        }
    } else if key.bucket >= 6 {
        [0.0, 0.45, 0.25, 0.20, 0.10]
    } else if key.bucket >= 4 {
        [0.20, 0.70, 0.08, 0.02, 0.0]
    } else {
        [0.80, 0.18, 0.02, 0.0, 0.0]
    }
}

/// Encodes an OpenFelt `Card` into `0..52` (`rank_idx * 4 + suit_idx`).
#[inline]
pub fn encode_card(card: Card) -> u8 {
    let rank_idx = (card.rank as u8).saturating_sub(2).min(12);
    let suit_idx = match card.suit {
        Suit::Spades => 0,
        Suit::Hearts => 1,
        Suit::Diamonds => 2,
        Suit::Clubs => 3,
    };
    rank_idx * 4 + suit_idx
}

#[inline]
pub fn card_rank(code: u8) -> u8 {
    code / 4
}

#[inline]
pub fn card_suit(code: u8) -> u8 {
    code % 4
}

/// Zero-allocation exact 5-, 6-, or 7-card Hold'em hand ranker.
/// Higher `u32` strictly beats lower `u32`; equal `u32` indicates an exact tie.
pub fn rank_cards(cards: &[u8]) -> u32 {
    let mut suit_masks = [0u16; 4];
    let mut rank_counts = [0u8; 13];
    let mut all_mask = 0u16;

    for &c in cards {
        let r = (c / 4) as usize;
        let s = (c % 4) as usize;
        let bit = 1u16 << r;
        suit_masks[s] |= bit;
        rank_counts[r] += 1;
        all_mask |= bit;
    }

    // Check flush / straight flush
    let mut flush_suit: Option<usize> = None;
    for (s, &mask) in suit_masks.iter().enumerate() {
        if mask.count_ones() >= 5 {
            if let Some(high) = highest_straight(mask) {
                return pack_rank(8, high, 0, 0, 0, 0);
            }
            flush_suit = Some(s);
            break;
        }
    }

    // Collect quads, trips, pairs from highest rank to lowest
    let mut quad: Option<u8> = None;
    let mut trips = [0u8; 2];
    let mut trip_count = 0usize;
    let mut pairs = [0u8; 3];
    let mut pair_count = 0usize;

    for r in (0..13usize).rev() {
        match rank_counts[r] {
            4 if quad.is_none() => {
                quad = Some(r as u8);
            }
            3 if trip_count < 2 => {
                trips[trip_count] = r as u8;
                trip_count += 1;
            }
            2 if pair_count < 3 => {
                pairs[pair_count] = r as u8;
                pair_count += 1;
            }
            _ => {}
        }
    }

    if let Some(q) = quad {
        let kicker = highest_bit_excluding(all_mask, 1u16 << q);
        return pack_rank(7, q, kicker, 0, 0, 0);
    }

    if trip_count >= 1 && (pair_count >= 1 || trip_count >= 2) {
        let t = trips[0];
        let p = if trip_count >= 2 && (pair_count == 0 || trips[1] > pairs[0]) {
            trips[1]
        } else {
            pairs[0]
        };
        return pack_rank(6, t, p, 0, 0, 0);
    }

    if let Some(s) = flush_suit {
        let top = top_n_bits(suit_masks[s], 5);
        return pack_rank(5, top[0], top[1], top[2], top[3], top[4]);
    }

    if let Some(high) = highest_straight(all_mask) {
        return pack_rank(4, high, 0, 0, 0, 0);
    }

    if trip_count >= 1 {
        let t = trips[0];
        let kickers = top_n_bits(all_mask & !(1u16 << t), 2);
        return pack_rank(3, t, kickers[0], kickers[1], 0, 0);
    }

    if pair_count >= 2 {
        let p1 = pairs[0];
        let p2 = pairs[1];
        let kicker = highest_bit_excluding(all_mask, (1u16 << p1) | (1u16 << p2));
        return pack_rank(2, p1, p2, kicker, 0, 0);
    }

    if pair_count == 1 {
        let p = pairs[0];
        let kickers = top_n_bits(all_mask & !(1u16 << p), 3);
        return pack_rank(1, p, kickers[0], kickers[1], kickers[2], 0);
    }

    let top = top_n_bits(all_mask, 5);
    pack_rank(0, top[0], top[1], top[2], top[3], top[4])
}

#[inline]
fn pack_rank(cat: u8, r0: u8, r1: u8, r2: u8, r3: u8, r4: u8) -> u32 {
    ((cat as u32) << 20)
        | ((r0 as u32) << 16)
        | ((r1 as u32) << 12)
        | ((r2 as u32) << 8)
        | ((r3 as u32) << 4)
        | (r4 as u32)
}

#[inline]
fn highest_straight(mask: u16) -> Option<u8> {
    // Check A-K-Q-J-T (high=12) down to 6-5-4-3-2 (high=4)
    for high in (4..=12u8).rev() {
        let pattern = 0b1_1111u16 << (high - 4);
        if (mask & pattern) == pattern {
            return Some(high);
        }
    }
    // Check wheel A-5-4-3-2 (high=3, i.e., Five-high straight)
    const WHEEL: u16 = (1u16 << 12) | 0b1111;
    if (mask & WHEEL) == WHEEL {
        return Some(3);
    }
    None
}

#[inline]
fn highest_bit_excluding(mask: u16, exclude: u16) -> u8 {
    let rem = mask & !exclude;
    if rem == 0 {
        0
    } else {
        15 - (rem.leading_zeros() as u8)
    }
}

#[inline]
fn top_n_bits(mut mask: u16, n: usize) -> [u8; 5] {
    let mut out = [0u8; 5];
    let limit = n.min(5);
    for slot in out.iter_mut().take(limit) {
        if mask == 0 {
            break;
        }
        let bit = 15 - (mask.leading_zeros() as u8);
        *slot = bit;
        mask &= !(1u16 << bit);
    }
    out
}

/// Preflop hand bucket `0..=7` (`0` = weakest, `7` = strongest).
pub fn bucket_preflop(c0: u8, c1: u8) -> u8 {
    let r0 = card_rank(c0);
    let r1 = card_rank(c1);
    let hi = r0.max(r1);
    let lo = r0.min(r1);
    let pair = r0 == r1;
    let suited = card_suit(c0) == card_suit(c1);
    let gap = hi - lo;

    // 0=2, 1=3, 2=4, 3=5, 4=6, 5=7, 6=8, 7=9, 8=T, 9=J, 10=Q, 11=K, 12=A
    if (pair && hi >= 9) || (hi == 12 && lo == 11) {
        7 // AA, KK, QQ, JJ, AKs, AKo
    } else if (pair && hi >= 7)
        || (hi == 12 && lo == 10)
        || (suited && ((hi == 12 && lo == 9) || (hi == 11 && lo == 10)))
    {
        6 // TT, 99, AQs, AQo, AJs, KQs
    } else if (pair && hi >= 5)
        || (hi == 12 && lo == 9)
        || (hi == 11 && lo == 10)
        || (suited
            && ((hi == 12 && lo == 8)
                || (hi == 11 && lo == 9)
                || (hi == 10 && lo == 9)
                || (hi == 9 && lo == 8)))
    {
        5 // 88, 77, AJo, KQo, ATs, KJs, QJs, JTs
    } else if pair
        || (hi == 12 && suited)
        || (hi == 12 && lo == 8)
        || (hi == 11 && lo == 9)
        || (hi == 10 && lo == 9)
        || (suited && ((hi >= 10 && lo >= 8) || (gap == 1 && hi >= 6)))
    {
        4 // 66-22, A9s-A2s, ATo, KJo, QJo, KTs, QTs, T9s, 98s, 87s
    } else if (hi == 11 && suited)
        || (hi == 12 && lo >= 5)
        || (hi >= 9 && lo >= 8)
        || (suited && ((hi >= 9 && lo >= 7) || (gap == 1 && hi >= 3)))
    {
        3 // K9s-K2s, A9o-A7o, KTo, QTo, JTo, Q9s, J9s, 76s, 65s, 54s
    } else if hi == 12
        || (hi == 11 && lo >= 6)
        || (suited && ((hi >= 8 && lo >= 4) || (gap <= 2 && hi >= 4)))
    {
        2 // A6o-A2o, K9o-K8o, suited broadway-gappers & suited connectors/1-gappers
    } else if (hi >= 9 && lo >= 7)
        || (hi == 11 && lo >= 3)
        || (gap == 1 && hi >= 6)
        || (suited && hi >= 6 && gap <= 3)
    {
        1 // Marginal offsuit connectors/broadways
    } else {
        0 // Trash
    }
}

/// Postflop hand bucket `0..=7` combining board-relative made hand strength and draw potential.
pub fn bucket_postflop(hole: [u8; 2], board: &[u8]) -> u8 {
    debug_assert!((3..=5).contains(&board.len()));
    let mut all = [0u8; 7];
    all[0] = hole[0];
    all[1] = hole[1];
    let n = 2 + board.len();
    all[2..n].copy_from_slice(board);

    let full_rank = rank_cards(&all[..n]);
    let cat = (full_rank >> 20) as u8;

    let r0 = card_rank(hole[0]);
    let r1 = card_rank(hole[1]);
    let hi_hole = r0.max(r1);
    let lo_hole = r0.min(r1);
    let pocket_pair = r0 == r1;

    let mut board_rank_counts = [0u8; 13];
    let mut board_distinct = [0u8; 5];
    let mut board_distinct_len = 0usize;
    for &b in board {
        let br = card_rank(b);
        board_rank_counts[br as usize] += 1;
    }
    for r in (0..13u8).rev() {
        if board_rank_counts[r as usize] > 0 {
            board_distinct[board_distinct_len] = r;
            board_distinct_len += 1;
        }
    }
    let board_top = board_distinct[0];
    let board_second = if board_distinct_len >= 2 {
        board_distinct[1]
    } else {
        0
    };
    let board_paired = board_rank_counts.iter().any(|&c| c >= 2);
    let board_two_pair_or_better = board_rank_counts.iter().filter(|&&c| c >= 2).count() >= 2
        || board_rank_counts.iter().any(|&c| c >= 3);

    let mut made = match cat {
        4..=8 => {
            if board.len() == 5 && full_rank == rank_cards(board) {
                // Playing the board on the river: not a monster relative to opponents.
                if hi_hole >= 12 {
                    3
                } else {
                    2
                }
            } else {
                7
            }
        }
        3 => {
            // Trips / set
            let trip_rank = ((full_rank >> 16) & 0xF) as u8;
            if r0 == trip_rank || r1 == trip_rank {
                7
            } else if hi_hole >= 12 {
                5
            } else {
                4
            }
        }
        2 => {
            // Two pair
            if board_two_pair_or_better {
                let p1 = ((full_rank >> 16) & 0xF) as u8;
                let p2 = ((full_rank >> 12) & 0xF) as u8;
                if r0 == p1 || r1 == p1 || r0 == p2 || r1 == p2 {
                    6
                } else if hi_hole >= 12 {
                    3
                } else {
                    2
                }
            } else if board_paired {
                // One pair on board + one pair from hole
                let hole_pair_rank = if pocket_pair || board_rank_counts[r0 as usize] == 1 {
                    Some(r0)
                } else if board_rank_counts[r1 as usize] == 1 {
                    Some(r1)
                } else {
                    None
                };
                match hole_pair_rank {
                    Some(pr) if pr >= board_top => 6,
                    Some(pr) if pr >= board_second => 5,
                    Some(_) => 4,
                    None => 2,
                }
            } else {
                // True two pair using both hole cards
                7
            }
        }
        1 => {
            if pocket_pair {
                if r0 > board_top {
                    6 // Overpair
                } else if r0 > board_second {
                    4 // Second-tier pocket pair
                } else {
                    3 // Underpair
                }
            } else if board_rank_counts[r0 as usize] == 1 || board_rank_counts[r1 as usize] == 1 {
                let (pair_rank, kicker) = if board_rank_counts[r0 as usize] == 1 {
                    (r0, r1)
                } else {
                    (r1, r0)
                };
                if pair_rank == board_top {
                    if kicker >= 9 {
                        6 // Top pair good kicker (J+)
                    } else {
                        5 // Top pair weaker kicker
                    }
                } else if pair_rank == board_second {
                    4 // Second pair
                } else {
                    3 // Bottom pair
                }
            } else {
                // Only board pair
                if hi_hole == 12 {
                    2
                } else if hi_hole >= 10 {
                    1
                } else {
                    0
                }
            }
        }
        _ => {
            // High card
            if hi_hole == 12 && lo_hole >= 9 {
                2
            } else if hi_hole >= 11 {
                1
            } else {
                0
            }
        }
    };

    // On flop/turn, incorporate draw equity so CFR learns semi-bluffing and calling with draws.
    if board.len() < 5 {
        let mut suit_counts = [0u8; 4];
        let mut hole_suit_counts = [0u8; 4];
        let mut rank_mask = 0u16;
        let mut board_mask = 0u16;
        for &c in &all[..n] {
            suit_counts[card_suit(c) as usize] += 1;
            rank_mask |= 1u16 << card_rank(c);
        }
        for &c in &hole {
            hole_suit_counts[card_suit(c) as usize] += 1;
        }
        for &b in board {
            board_mask |= 1u16 << card_rank(b);
        }
        let flush_draw = (0..4).any(|s| suit_counts[s] == 4 && hole_suit_counts[s] >= 1);
        let (oesd, gutshot) = detect_straight_draws(rank_mask, board_mask);
        let two_overcards = lo_hole > board_top;

        if flush_draw && (oesd || gutshot) {
            made = made.max(6); // Combo draw
        } else if flush_draw || oesd {
            made = made.max(if two_overcards || hi_hole == 12 { 5 } else { 4 });
        } else if gutshot && two_overcards {
            made = made.max(3);
        } else if gutshot || two_overcards {
            made = made.max(2);
        }
    }

    made.min(7)
}

fn detect_straight_draws(rank_mask: u16, board_mask: u16) -> (bool, bool) {
    // Include ace-low bit at bit 0 by shifting regular ranks 2..A to bits 1..13, ace also at bit 0.
    let ext = (rank_mask << 1) | ((rank_mask >> 12) & 1);
    let ext_board = (board_mask << 1) | ((board_mask >> 12) & 1);
    let mut oesd = false;
    let mut gutshot = false;
    for start in 0..=9u16 {
        let window = 0b1_1111u16 << start;
        let present = ext & window;
        if present.count_ones() == 4 && (present & !ext_board) != 0 {
            let missing = window & !present;
            let low_end = 1u16 << start;
            let high_end = 1u16 << (start + 4);
            // An open-ended draw has 4 consecutive ranks inside a non-edge range (not A-2-3-4 or J-Q-K-A).
            if (missing == low_end && start < 9) || (missing == high_end && start > 0) {
                // Confirm the 4 present cards are actually consecutive (no internal gap).
                let four_run = if missing == low_end {
                    0b1111u16 << (start + 1)
                } else {
                    0b1111u16 << start
                };
                if (present & four_run) == four_run {
                    // Exclude wheel/broadway one-sided runs (A-2-3-4 at start=0 missing high, J-Q-K-A at start=9 missing low)
                    let is_one_sided = (start == 0 && missing == high_end)
                        || (start == 9 && missing == low_end)
                        || (start == 0 && (present & 1) != 0)
                        || (start == 9 && (present & (1 << 13)) != 0);
                    if is_one_sided {
                        gutshot = true;
                    } else {
                        oesd = true;
                    }
                }
            } else {
                gutshot = true;
            }
        }
    }
    (oesd, gutshot)
}

/// Maps a real OpenFelt `Observation` to an abstracted `InfoSetKey`, plus active player count.
pub fn observation_to_infoset(o: &Observation) -> (InfoSetKey, usize) {
    let street = match o.phase {
        MultiwayPhase::Preflop => 0,
        MultiwayPhase::Flop => 1,
        MultiwayPhase::Turn => 2,
        MultiwayPhase::River | MultiwayPhase::Showdown | MultiwayPhase::HandComplete => 3,
    };

    let h0 = encode_card(o.hole_cards[0]);
    let h1 = encode_card(o.hole_cards[1]);
    let mut bucket = if o.board.len() < 3 {
        bucket_preflop(h0, h1)
    } else {
        let board_codes: Vec<u8> = o.board.iter().map(|&c| encode_card(c)).collect();
        bucket_postflop([h0, h1], &board_codes)
    };

    let active_seats: Vec<_> = o
        .seats
        .iter()
        .filter(|s| {
            matches!(
                s.participation,
                HandParticipation::Live | HandParticipation::AllIn
            )
        })
        .collect();
    let active_count = active_seats.len().max(2);

    // On multiway preflop tables, tighten early/middle position hand buckets by 1 step.
    if street == 0 && active_count >= 3 {
        let pos = table_position(o);
        if matches!(pos, TablePosition::Early | TablePosition::Middle) {
            bucket = bucket.saturating_sub(1);
        }
    }

    let in_position = if street == 0 {
        o.actor == o.button || table_position(o) == TablePosition::Late
    } else {
        let n = o.seats.len() as u8;
        let dist = |seat: crate::game::seat::SeatId| {
            let d = (seat.as_u8() + n - o.button.as_u8()) % n;
            if d == 0 {
                n
            } else {
                d
            }
        };
        let own_dist = dist(o.actor);
        let ahead = active_seats
            .iter()
            .filter(|s| s.seat != o.actor && dist(s.seat) > own_dist)
            .count();
        ahead == 0
    };

    let own_stack = o.own().stack;
    let max_opp_stack = active_seats
        .iter()
        .filter(|s| s.seat != o.actor)
        .map(|s| s.stack)
        .max()
        .unwrap_or(own_stack);
    let eff_stack = own_stack.min(max_opp_stack.max(1));
    let bb = o.big_blind_chips.max(1);
    let pot_base = o.pot.max(bb);
    let spr_tier = if street == 0 {
        let eff_bb = f64::from(eff_stack) / f64::from(bb);
        if eff_bb < 30.0 {
            0
        } else if eff_bb < 70.0 {
            1
        } else {
            2
        }
    } else {
        let spr = f64::from(eff_stack) / f64::from(pot_base);
        if spr < 3.0 {
            0
        } else if spr < 8.0 {
            1
        } else {
            2
        }
    };

    let call_cost = o.call_cost();
    let street_aggressions = if !o.public_history.is_empty() {
        o.public_history
            .iter()
            .filter(|a| {
                a.phase == o.phase
                    && matches!(
                        a.action,
                        Action::Bet(_) | Action::Raise(_) | Action::AllIn(_)
                    )
            })
            .count()
    } else {
        o.history
            .iter()
            .filter(|(_, a)| matches!(a, Action::Bet(_) | Action::Raise(_) | Action::AllIn(_)))
            .count()
    };

    let action_ctx = if (street == 0 && street_aggressions == 0) || call_cost == 0 {
        0
    } else if o.legal.call_amount.is_none() || u64::from(call_cost) * 10 >= u64::from(pot_base) * 11
    {
        4
    } else if street_aggressions >= 2 {
        3
    } else if (street == 0 && o.wager <= o.big_blind_chips.saturating_mul(3))
        || (street > 0 && u64::from(call_cost) * 2 <= u64::from(pot_base))
    {
        1
    } else {
        2
    };

    (
        InfoSetKey {
            street,
            bucket,
            in_position,
            spr_tier,
            action_ctx,
        },
        active_count,
    )
}

/// Computes the concrete legal `Action` corresponding to each `AbstractAction` for `o`.
/// Returns `None` for any abstract action that is not legal or duplicates another slot.
pub fn concrete_actions(o: &Observation) -> [Option<Action>; NUM_ACTIONS] {
    let mut out = [None; NUM_ACTIONS];
    if o.legal.can_fold && !o.legal.can_check {
        out[AbstractAction::Fold.index()] = Some(Action::Fold);
    }
    out[AbstractAction::CheckCall.index()] = Some(o.check_call());

    let can_aggress = o.legal.can_all_in()
        && o.legal.all_in_to > o.own().street_contribution
        && (o.legal.can_check || o.legal.raise_reopened);

    let min_aggress = o.legal.min_raise_to.or(o.legal.min_bet_to);
    if can_aggress {
        let all_in_to = o.legal.all_in_to;
        if let Some(min_to) = min_aggress {
            if min_to < all_in_to {
                let (small_target, big_target) = desired_targets(o);
                let small_to = small_target.max(min_to).min(all_in_to - 1);
                let big_to = big_target.max(min_to).min(all_in_to - 1);
                let make_aggress = |to: u32| {
                    if o.legal.min_raise_to.is_some() {
                        Action::Raise(to)
                    } else {
                        Action::Bet(to)
                    }
                };
                out[AbstractAction::BetSmall.index()] = Some(make_aggress(small_to));
                if big_to != small_to {
                    out[AbstractAction::BetBig.index()] = Some(make_aggress(big_to));
                }
            }
        }
        out[AbstractAction::AllIn.index()] = Some(Action::AllIn(all_in_to));
    }

    out
}

fn desired_targets(o: &Observation) -> (u32, u32) {
    let bb = o.big_blind_chips.max(1);
    let pot = o.pot.max(bb);
    let call_cost = o.call_cost();
    if o.board.is_empty() {
        // Preflop sizing
        if o.wager <= bb {
            // Unopened: ~2.5 BB small, ~3.5 BB big
            let small = ((bb * 5) / 2).max(bb * 2);
            let big = ((bb * 7) / 2).max(small + bb);
            (small, big)
        } else {
            // Facing open/raise: ~2.7x and ~3.5x
            let small = o.wager.saturating_mul(27) / 10;
            let big = o.wager.saturating_mul(35) / 10;
            (small.max(o.wager + bb), big.max(small + bb))
        }
    } else if call_cost == 0 {
        // Postflop first bet: ~35% pot small, ~75% pot big
        let small = o.wager.saturating_add((pot * 35 / 100).max(bb));
        let big = o.wager.saturating_add((pot * 75 / 100).max(bb * 2));
        (small, big)
    } else {
        // Postflop raise: ~2.5x wager (or ~60% pot) vs ~3.4x wager (or ~100% pot)
        let small = o
            .wager
            .saturating_mul(25)
            .saturating_div(10)
            .max(o.wager.saturating_add(pot / 2));
        let big = o
            .wager
            .saturating_mul(34)
            .saturating_div(10)
            .max(o.wager.saturating_add(pot));
        (small, big)
    }
}

/// Maps any concrete `Action` taken at `o` to its closest `AbstractAction` slot.
pub fn classify_action(o: &Observation, action: Action) -> AbstractAction {
    match action {
        Action::Fold => AbstractAction::Fold,
        Action::Check | Action::Call(_) => AbstractAction::CheckCall,
        Action::AllIn(_) => AbstractAction::AllIn,
        Action::Bet(to) | Action::Raise(to) => {
            if to >= o.legal.all_in_to {
                return AbstractAction::AllIn;
            }
            let (small_target, big_target) = desired_targets(o);
            let midpoint = u64::from(small_target).midpoint(u64::from(big_target));
            if u64::from(to) <= midpoint {
                AbstractAction::BetSmall
            } else {
                AbstractAction::BetBig
            }
        }
    }
}

/// Evaluates how well a concrete `action` aligns with the CFR blueprint at `o` (`0.0..=1.0`).
/// Returns `1.0` when the action matches the blueprint's highest-probability choice.
pub fn cfr_action_alignment(blueprint: &CfrBlueprint, o: &Observation, action: Action) -> f64 {
    let (key, active_count) = observation_to_infoset(o);
    let mut probs = blueprint.strategy(key);
    let concrete = concrete_actions(o);
    apply_multiway_adjustment(&mut probs, key, active_count);
    let normalized = mask_and_normalize(probs, &concrete);
    let best = normalized.iter().copied().fold(0.0_f64, f64::max).max(1e-6);
    let chosen_slot = classify_action(o, action);
    let mut chosen_prob = normalized[chosen_slot.index()];
    // If BetBig was consolidated into BetSmall in concrete_actions, credit the active bet slot.
    if chosen_prob == 0.0 && chosen_slot == AbstractAction::BetBig {
        chosen_prob = normalized[AbstractAction::BetSmall.index()];
    }
    (chosen_prob / best).clamp(0.0, 1.0)
}

/// Adjusts a heads-up CFR blueprint distribution gently when 3+ players are active in the pot.
pub fn apply_multiway_adjustment(
    probs: &mut [f64; NUM_ACTIONS],
    key: InfoSetKey,
    active_count: usize,
) {
    if active_count <= 2 {
        return;
    }
    let extra = (active_count - 2).min(4) as f64;
    // Multiway pots tighten pure bluffs and marginal calls; value stays aggressive.
    if key.bucket <= 2 {
        let bluff_scale = (1.0 - 0.14 * extra).max(0.35);
        probs[AbstractAction::BetSmall.index()] *= bluff_scale;
        probs[AbstractAction::BetBig.index()] *= bluff_scale;
        probs[AbstractAction::AllIn.index()] *= bluff_scale * 0.7;
        if key.action_ctx > 0 {
            probs[AbstractAction::Fold.index()] += 0.06 * extra;
        }
    } else if key.bucket <= 4 && key.action_ctx >= 2 {
        // Facing big multiway aggression with medium hands: fold slightly more, raise less.
        probs[AbstractAction::BetBig.index()] *= 0.65;
        probs[AbstractAction::AllIn.index()] *= 0.5;
        probs[AbstractAction::Fold.index()] += 0.04 * extra;
    }
}

/// Masks out illegal abstract actions and renormalizes remaining probabilities to sum to 1.0.
pub fn mask_and_normalize(
    probs: [f64; NUM_ACTIONS],
    concrete: &[Option<Action>; NUM_ACTIONS],
) -> [f64; NUM_ACTIONS] {
    let mut out = [0.0; NUM_ACTIONS];
    let mut sum = 0.0;
    for i in 0..NUM_ACTIONS {
        if concrete[i].is_some() && probs[i].is_finite() && probs[i] > 0.0 {
            out[i] = probs[i];
            sum += probs[i];
        }
    }
    if sum <= 1e-12 {
        // Fallback: prefer CheckCall if available, otherwise uniform over legal actions.
        if concrete[AbstractAction::CheckCall.index()].is_some() {
            out[AbstractAction::CheckCall.index()] = 1.0;
        } else {
            let count = concrete.iter().filter(|a| a.is_some()).count().max(1) as f64;
            for i in 0..NUM_ACTIONS {
                if concrete[i].is_some() {
                    out[i] = 1.0 / count;
                }
            }
        }
        return out;
    }
    let inv = 1.0 / sum;
    for p in &mut out {
        *p *= inv;
    }
    out
}

/// Samples a concrete legal `Action` from a probability distribution over abstract actions.
pub fn sample_action<R: Rng + ?Sized>(
    probs: [f64; NUM_ACTIONS],
    concrete: &[Option<Action>; NUM_ACTIONS],
    rng: &mut R,
) -> Action {
    let normalized = mask_and_normalize(probs, concrete);
    let draw: f64 = rng.gen();
    let mut acc = 0.0;
    let mut last_legal = None;
    for i in 0..NUM_ACTIONS {
        if let Some(action) = concrete[i] {
            last_legal = Some(action);
            acc += normalized[i];
            if draw <= acc {
                return action;
            }
        }
    }
    last_legal.expect("at least one legal action must exist")
}

// ---------------------------------------------------------------------------
// Self-Play External Sampling MCCFR+ Trainer
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct CfrNode {
    regret_sum: [f32; NUM_ACTIONS],
    strategy_sum: [f32; NUM_ACTIONS],
}

#[derive(Clone, Copy)]
struct SampledDeal {
    buckets: [[u8; NUM_STREETS]; 2],
    /// +1.0 if P0 wins showdown, -1.0 if P1 wins showdown, 0.0 for split pot.
    showdown_p0: f32,
}

#[derive(Clone, Copy)]
struct SimState {
    street: u8,
    /// Player index (0 = BTN/SB = IP postflop, 1 = BB = OOP postflop).
    to_act: usize,
    stacks: [i32; 2],
    invested: [i32; 2],
    street_contrib: [i32; 2],
    street_aggressions: u8,
    checks_in_street: u8,
    preflop_actions: u8,
    /// Last aggressive action was an all-in or overbet.
    facing_all_in: bool,
    terminal: Option<TerminalKind>,
}

#[derive(Clone, Copy)]
enum TerminalKind {
    Folded { winner: usize },
    Showdown,
}

/// Trains a Hold'em blueprint via External Sampling MCCFR+ with linear strategy averaging.
/// Runs across short (25BB), medium (60BB), and deep (100BB) stacks using real 52-card deals.
pub fn train_blueprint(iterations: u64, seed: u64) -> CfrBlueprint {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut nodes = vec![CfrNode::default(); NUM_INFOSETS];
    let mut deck: [u8; 52] = core::array::from_fn(|i| i as u8);
    let stack_profiles = [50i32, 120, 200]; // 25BB, 60BB, 100BB (with BB = 2)
    let warmup = iterations / 10;

    for iter in 1..=iterations {
        let deal = sample_deal(&mut deck, &mut rng);
        let starting_stack = stack_profiles[(iter as usize) % stack_profiles.len()];
        let root = SimState::new_hand(starting_stack);
        let weight = if iter > warmup {
            (iter - warmup) as f32
        } else {
            1.0
        };
        let traverser = (iter & 1) as usize;
        cfr_traverse(&deal, root, traverser, weight, &mut nodes, &mut rng);
    }

    let strategies = nodes
        .iter()
        .map(|node| encode_average_strategy(&node.strategy_sum))
        .collect();

    CfrBlueprint {
        version: 1,
        iterations,
        seed,
        strategies,
    }
}

fn encode_average_strategy(strategy_sum: &[f32; NUM_ACTIONS]) -> [u16; NUM_ACTIONS] {
    let total: f64 = strategy_sum.iter().map(|&v| f64::from(v.max(0.0))).sum();
    if total <= 1e-9 {
        return [0; NUM_ACTIONS];
    }
    let mut out = [0u16; NUM_ACTIONS];
    let mut assigned = 0u16;
    let mut max_idx = 0usize;
    let mut max_val = -1.0f64;
    for i in 0..NUM_ACTIONS {
        let p = f64::from(strategy_sum[i].max(0.0)) / total;
        if p > max_val {
            max_val = p;
            max_idx = i;
        }
        let scaled = (p * f64::from(PROB_SCALE)).round() as u16;
        out[i] = scaled;
        assigned = assigned.saturating_add(scaled);
    }
    if assigned > PROB_SCALE {
        let excess = assigned - PROB_SCALE;
        out[max_idx] = out[max_idx].saturating_sub(excess);
    } else if assigned < PROB_SCALE {
        out[max_idx] = out[max_idx].saturating_add(PROB_SCALE - assigned);
    }
    out
}

fn sample_deal(deck: &mut [u8; 52], rng: &mut StdRng) -> SampledDeal {
    // Partial Fisher-Yates for 9 cards: 2 for P0, 2 for P1, 5 board.
    for i in 0..9 {
        let j = rng.gen_range(i..52);
        deck.swap(i, j);
    }
    let h0 = [deck[0], deck[1]];
    let h1 = [deck[2], deck[3]];
    let board = &deck[4..9];

    let b0 = [
        bucket_preflop(h0[0], h0[1]),
        bucket_postflop(h0, &board[..3]),
        bucket_postflop(h0, &board[..4]),
        bucket_postflop(h0, board),
    ];
    let b1 = [
        bucket_preflop(h1[0], h1[1]),
        bucket_postflop(h1, &board[..3]),
        bucket_postflop(h1, &board[..4]),
        bucket_postflop(h1, board),
    ];

    let mut c0 = [0u8; 7];
    c0[0..2].copy_from_slice(&h0);
    c0[2..7].copy_from_slice(board);
    let mut c1 = [0u8; 7];
    c1[0..2].copy_from_slice(&h1);
    c1[2..7].copy_from_slice(board);
    let r0 = rank_cards(&c0);
    let r1 = rank_cards(&c1);
    let showdown_p0 = match r0.cmp(&r1) {
        std::cmp::Ordering::Greater => 1.0,
        std::cmp::Ordering::Less => -1.0,
        std::cmp::Ordering::Equal => 0.0,
    };

    SampledDeal {
        buckets: [b0, b1],
        showdown_p0,
    }
}

impl SimState {
    fn new_hand(starting_stack: i32) -> Self {
        // P0 = BTN/SB posts 1, P1 = BB posts 2. P0 acts first preflop.
        Self {
            street: 0,
            to_act: 0,
            stacks: [starting_stack - 1, starting_stack - 2],
            invested: [1, 2],
            street_contrib: [1, 2],
            street_aggressions: 0,
            checks_in_street: 0,
            preflop_actions: 0,
            facing_all_in: false,
            terminal: None,
        }
    }

    #[inline]
    fn pot(&self) -> i32 {
        self.invested[0] + self.invested[1]
    }

    #[inline]
    fn to_call(self) -> i32 {
        let opp = 1 - self.to_act;
        (self.street_contrib[opp] - self.street_contrib[self.to_act])
            .max(0)
            .min(self.stacks[self.to_act])
    }

    fn infoset_index(&self, deal: &SampledDeal) -> usize {
        let p = self.to_act;
        let bucket = deal.buckets[p][self.street as usize];
        let in_position = p == 0; // P0 is BTN (IP throughout)
        let eff_stack = self.stacks[0].min(self.stacks[1]).max(0);
        let pot = self.pot().max(2);
        let spr_tier = if self.street == 0 {
            let eff_bb = (eff_stack as f32) * 0.5;
            if eff_bb < 30.0 {
                0
            } else if eff_bb < 70.0 {
                1
            } else {
                2
            }
        } else {
            let spr = (eff_stack as f32) / (pot as f32);
            if spr < 3.0 {
                0
            } else if spr < 8.0 {
                1
            } else {
                2
            }
        };

        let call = self.to_call();
        let opp_contrib = self.street_contrib[1 - p];
        let action_ctx = if (self.street == 0 && self.street_aggressions == 0) || call == 0 {
            0
        } else if self.facing_all_in || call >= self.stacks[p] || call * 10 >= pot * 11 {
            4
        } else if self.street_aggressions >= 2 {
            3
        } else if (self.street == 0 && opp_contrib <= 6) || (self.street > 0 && call * 2 <= pot) {
            1
        } else {
            2
        };

        InfoSetKey {
            street: self.street,
            bucket,
            in_position,
            spr_tier,
            action_ctx,
        }
        .to_index()
    }

    fn legal_mask(&self) -> [bool; NUM_ACTIONS] {
        let mut mask = [false; NUM_ACTIONS];
        let call = self.to_call();
        let stack = self.stacks[self.to_act];
        mask[AbstractAction::Fold.index()] = call > 0;
        mask[AbstractAction::CheckCall.index()] = true;

        // Limit raises per street to keep tree bounded and fast-converging.
        let max_aggressions = if self.street == 0 { 3 } else { 2 };
        let opp_stack = self.stacks[1 - self.to_act];
        if stack > call && opp_stack > 0 && self.street_aggressions < max_aggressions {
            let (small_add, big_add) = self.bet_adds();
            let eff_rem = stack.min(call + opp_stack);
            if small_add > call && small_add < eff_rem {
                mask[AbstractAction::BetSmall.index()] = true;
            }
            if big_add > small_add && big_add < eff_rem {
                mask[AbstractAction::BetBig.index()] = true;
            }
            // Only offer AllIn where jamming is a realistic Hold'em abstraction
            // (short-stacked, facing a 3-bet/raise, low SPR, or when no smaller bet fits).
            let allow_all_in = if self.street == 0 {
                eff_rem <= 70 || self.street_aggressions >= 2
            } else {
                eff_rem * 10 <= self.pot().max(2) * 35 || self.street_aggressions >= 1
            };
            if allow_all_in
                || (!mask[AbstractAction::BetSmall.index()]
                    && !mask[AbstractAction::BetBig.index()])
            {
                mask[AbstractAction::AllIn.index()] = true;
            }
        }
        mask
    }

    /// Additional chips to put in for BetSmall and BetBig on this street.
    fn bet_adds(&self) -> (i32, i32) {
        let call = self.to_call();
        let pot = self.pot().max(2);
        let opp_contrib = self.street_contrib[1 - self.to_act];
        let own_contrib = self.street_contrib[self.to_act];
        if self.street == 0 {
            if opp_contrib <= 2 {
                // Open to 5 (2.5BB) or 7 (3.5BB)
                (
                    (5 - own_contrib).max(call + 2),
                    (7 - own_contrib).max(call + 4),
                )
            } else {
                let small_to = (opp_contrib * 27 / 10).max(opp_contrib + 2);
                let big_to = (opp_contrib * 35 / 10).max(small_to + 2);
                (small_to - own_contrib, big_to - own_contrib)
            }
        } else if call == 0 {
            let small = (pot * 35 / 100).max(2);
            let big = (pot * 75 / 100).max(small + 2);
            (small, big)
        } else {
            let small = (call + (pot * 60 / 100).max(2)).max(call * 2);
            let big = (call + pot.max(4)).max(small + 2);
            (small, big)
        }
    }

    fn apply(&self, action: AbstractAction) -> Self {
        let mut next = *self;
        let p = self.to_act;
        let opp = 1 - p;
        let call = self.to_call();

        match action {
            AbstractAction::Fold => {
                next.terminal = Some(TerminalKind::Folded { winner: opp });
                return next;
            }
            AbstractAction::CheckCall => {
                next.stacks[p] -= call;
                next.invested[p] += call;
                next.street_contrib[p] += call;
                if self.street == 0 {
                    next.preflop_actions += 1;
                }
                if call > 0 {
                    // Calling closes the street unless it was BTN's opening preflop limp.
                    let is_preflop_limp = self.street == 0
                        && self.preflop_actions == 0
                        && p == 0
                        && self.street_contrib[1] == 2;
                    if is_preflop_limp && next.stacks[0] > 0 && next.stacks[1] > 0 {
                        next.to_act = opp;
                        next.facing_all_in = false;
                    } else if next.stacks[0] == 0 || next.stacks[1] == 0 {
                        next.terminal = Some(TerminalKind::Showdown);
                    } else {
                        next.advance_street();
                    }
                } else {
                    next.checks_in_street += 1;
                    let street_done = if self.street == 0 {
                        // BB checking option closes preflop.
                        p == 1
                    } else {
                        next.checks_in_street >= 2
                    };
                    if street_done {
                        next.advance_street();
                    } else {
                        next.to_act = opp;
                    }
                }
            }
            AbstractAction::BetSmall | AbstractAction::BetBig | AbstractAction::AllIn => {
                let (small_add, big_add) = self.bet_adds();
                let max_effective_add = self.stacks[p].min(call + self.stacks[opp]);
                let raw_add = match action {
                    AbstractAction::BetSmall => small_add,
                    AbstractAction::BetBig => big_add,
                    AbstractAction::AllIn => max_effective_add,
                    _ => unreachable!(),
                };
                let add = raw_add
                    .min(max_effective_add)
                    .max(call + 1)
                    .min(self.stacks[p]);
                let is_all_in = add >= self.stacks[p] || add >= call + self.stacks[opp];
                next.stacks[p] -= add;
                next.invested[p] += add;
                next.street_contrib[p] += add;
                next.street_aggressions += 1;
                next.checks_in_street = 0;
                if self.street == 0 {
                    next.preflop_actions += 1;
                }
                next.facing_all_in = is_all_in;
                next.to_act = opp;
            }
        }
        next
    }

    fn advance_street(&mut self) {
        if self.street >= 3 {
            self.terminal = Some(TerminalKind::Showdown);
            return;
        }
        self.street += 1;
        self.street_contrib = [0, 0];
        self.street_aggressions = 0;
        self.checks_in_street = 0;
        self.facing_all_in = false;
        // Postflop: P1 (BB / OOP) acts first.
        self.to_act = 1;
    }

    fn terminal_utility(&self, deal: &SampledDeal, traverser: usize) -> f32 {
        let p0_profit = match self.terminal.expect("terminal state") {
            TerminalKind::Folded { winner: 0 } => self.invested[1] as f32,
            TerminalKind::Folded { winner: _ } => -(self.invested[0] as f32),
            TerminalKind::Showdown => {
                if deal.showdown_p0 > 0.0 {
                    self.invested[1] as f32
                } else if deal.showdown_p0 < 0.0 {
                    -(self.invested[0] as f32)
                } else {
                    0.5 * (self.invested[1] - self.invested[0]) as f32
                }
            }
        };
        // Express utility in big blinds (BB = 2).
        let bb_profit = p0_profit * 0.5;
        if traverser == 0 {
            bb_profit
        } else {
            -bb_profit
        }
    }
}

#[inline]
fn regret_matching(
    regrets: &[f32; NUM_ACTIONS],
    legal: &[bool; NUM_ACTIONS],
) -> [f32; NUM_ACTIONS] {
    let mut sigma = [0.0f32; NUM_ACTIONS];
    let mut sum = 0.0f32;
    let mut count = 0u32;
    for i in 0..NUM_ACTIONS {
        if legal[i] {
            count += 1;
            let pos = regrets[i].max(0.0);
            sigma[i] = pos;
            sum += pos;
        }
    }
    if sum > 1e-9 {
        let inv = 1.0 / sum;
        for i in 0..NUM_ACTIONS {
            if legal[i] {
                sigma[i] *= inv;
            }
        }
    } else if count > 0 {
        let uniform = 1.0 / (count as f32);
        for i in 0..NUM_ACTIONS {
            if legal[i] {
                sigma[i] = uniform;
            }
        }
    }
    sigma
}

fn cfr_traverse(
    deal: &SampledDeal,
    state: SimState,
    traverser: usize,
    iter_weight: f32,
    nodes: &mut [CfrNode],
    rng: &mut StdRng,
) -> f32 {
    if state.terminal.is_some() {
        return state.terminal_utility(deal, traverser);
    }

    let idx = state.infoset_index(deal);
    let legal = state.legal_mask();
    let sigma = regret_matching(&nodes[idx].regret_sum, &legal);

    if state.to_act == traverser {
        let mut util = [0.0f32; NUM_ACTIONS];
        let mut node_util = 0.0f32;
        for action in AbstractAction::ALL {
            let i = action.index();
            if legal[i] {
                let next = state.apply(action);
                util[i] = cfr_traverse(deal, next, traverser, iter_weight, nodes, rng);
                node_util += sigma[i] * util[i];
            }
        }
        let regrets = &mut nodes[idx].regret_sum;
        for i in 0..NUM_ACTIONS {
            if legal[i] {
                // CFR+ floors cumulative regrets at 0 for faster equilibrium convergence.
                regrets[i] = (regrets[i] + (util[i] - node_util)).max(0.0);
            }
        }
        node_util
    } else {
        let strat_sum = &mut nodes[idx].strategy_sum;
        for i in 0..NUM_ACTIONS {
            if legal[i] {
                strat_sum[i] += iter_weight * sigma[i];
            }
        }
        // Sample one opponent action according to current strategy sigma.
        let r: f32 = rng.gen();
        let mut acc = 0.0f32;
        let mut chosen = AbstractAction::CheckCall;
        for action in AbstractAction::ALL {
            let i = action.index();
            if legal[i] {
                chosen = action;
                acc += sigma[i];
                if r <= acc {
                    break;
                }
            }
        }
        let next = state.apply(chosen);
        cfr_traverse(deal, next, traverser, iter_weight, nodes, rng)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::deck::Rank;
    use crate::game::hand::evaluate_hand;

    fn card(rank: Rank, suit: Suit) -> Card {
        Card::new(rank, suit)
    }

    #[test]
    fn fast_ranker_matches_game_evaluator_across_random_deals() {
        let mut rng = StdRng::seed_from_u64(0x5EED_CAFE);
        let mut deck: Vec<Card> = Vec::with_capacity(52);
        for suit in [Suit::Spades, Suit::Hearts, Suit::Diamonds, Suit::Clubs] {
            for rank in Rank::ALL {
                deck.push(Card::new(rank, suit));
            }
        }

        for _ in 0..400 {
            for i in 0..9 {
                let j = rng.gen_range(i..52);
                deck.swap(i, j);
            }
            let h0 = &deck[0..2];
            let h1 = &deck[2..4];
            let board = &deck[4..9];

            let eval0 = evaluate_hand(h0, board);
            let eval1 = evaluate_hand(h1, board);
            let expected = eval0
                .rank
                .cmp(&eval1.rank)
                .then_with(|| eval0.kickers.cmp(&eval1.kickers));

            let mut c0 = [0u8; 7];
            let mut c1 = [0u8; 7];
            c0[0] = encode_card(h0[0]);
            c0[1] = encode_card(h0[1]);
            c1[0] = encode_card(h1[0]);
            c1[1] = encode_card(h1[1]);
            for k in 0..5 {
                let code = encode_card(board[k]);
                c0[2 + k] = code;
                c1[2 + k] = code;
            }
            let got = rank_cards(&c0).cmp(&rank_cards(&c1));
            assert_eq!(got, expected, "h0={h0:?} h1={h1:?} board={board:?}");
        }
    }

    #[test]
    fn fast_ranker_handles_wheel_straight_flush_and_ties() {
        let wheel_sf = [
            card(Rank::Ace, Suit::Spades),
            card(Rank::Two, Suit::Spades),
            card(Rank::Three, Suit::Spades),
            card(Rank::Four, Suit::Spades),
            card(Rank::Five, Suit::Spades),
        ]
        .map(encode_card);
        let six_sf = [
            card(Rank::Six, Suit::Hearts),
            card(Rank::Two, Suit::Hearts),
            card(Rank::Three, Suit::Hearts),
            card(Rank::Four, Suit::Hearts),
            card(Rank::Five, Suit::Hearts),
        ]
        .map(encode_card);
        assert!(rank_cards(&six_sf) > rank_cards(&wheel_sf));
        assert_eq!(rank_cards(&wheel_sf) >> 20, 8);
    }

    #[test]
    fn bucketing_separates_premiums_draws_and_air() {
        let aa = bucket_preflop(
            encode_card(card(Rank::Ace, Suit::Spades)),
            encode_card(card(Rank::Ace, Suit::Hearts)),
        );
        let trash = bucket_preflop(
            encode_card(card(Rank::Seven, Suit::Clubs)),
            encode_card(card(Rank::Two, Suit::Diamonds)),
        );
        assert_eq!(aa, 7);
        assert_eq!(trash, 0);

        let board = [
            encode_card(card(Rank::King, Suit::Spades)),
            encode_card(card(Rank::Nine, Suit::Spades)),
            encode_card(card(Rank::Four, Suit::Diamonds)),
        ];
        let set_kings = bucket_postflop(
            [
                encode_card(card(Rank::King, Suit::Hearts)),
                encode_card(card(Rank::King, Suit::Clubs)),
            ],
            &board,
        );
        let nut_flush_draw = bucket_postflop(
            [
                encode_card(card(Rank::Ace, Suit::Spades)),
                encode_card(card(Rank::Two, Suit::Spades)),
            ],
            &board,
        );
        let air = bucket_postflop(
            [
                encode_card(card(Rank::Seven, Suit::Clubs)),
                encode_card(card(Rank::Two, Suit::Hearts)),
            ],
            &board,
        );
        assert_eq!(set_kings, 7);
        assert!(nut_flush_draw >= 4);
        assert_eq!(air, 0);
    }

    #[test]
    fn cfr_trainer_produces_deterministic_valid_blueprint() {
        let a = train_blueprint(5_000, 42);
        let b = train_blueprint(5_000, 42);
        assert_eq!(a.strategies, b.strategies);
        assert!(a.visited_infosets() > 150);
    }

    #[test]
    fn embedded_blueprint_learns_value_betting_bluffing_and_folding() {
        let bp = CfrBlueprint::embedded();
        assert_eq!(bp.strategies.len(), NUM_INFOSETS);
        assert!(bp.visited_infosets() > 500);

        // Preflop OOP facing an open: premiums 3-bet aggressively, trash folds heavily.
        let preflop_prem = bp.strategy(InfoSetKey {
            street: 0,
            bucket: 7,
            in_position: false,
            spr_tier: 2,
            action_ctx: 1,
        });
        let preflop_trash = bp.strategy(InfoSetKey {
            street: 0,
            bucket: 0,
            in_position: false,
            spr_tier: 2,
            action_ctx: 1,
        });
        assert!(
            preflop_prem[2] + preflop_prem[3] + preflop_prem[4] > 0.65,
            "expected preflop OOP premiums to 3-bet often, got {preflop_prem:?}"
        );
        assert!(
            preflop_trash[0] > 0.75,
            "expected preflop OOP trash to fold often, got {preflop_trash:?}"
        );

        // Strong river hands (bucket 7) checked-to should value bet far more than check.
        let river_nuts = bp.strategy(InfoSetKey {
            street: 3,
            bucket: 7,
            in_position: true,
            spr_tier: 1,
            action_ctx: 0,
        });
        let value_bet_freq = river_nuts[2] + river_nuts[3] + river_nuts[4];
        assert!(
            value_bet_freq > 0.80,
            "expected high value bet frequency with river bucket 7, got {river_nuts:?}"
        );

        // Pure river air (bucket 0) facing a big river bet should fold most of the time.
        let river_air_facing_big = bp.strategy(InfoSetKey {
            street: 3,
            bucket: 0,
            in_position: true,
            spr_tier: 1,
            action_ctx: 2,
        });
        assert!(
            river_air_facing_big[0] > 0.65,
            "expected river air facing big bet to fold often, got {river_air_facing_big:?}"
        );

        // CFR discovers non-zero bluffing with river air when checked to.
        let river_air_open = bp.strategy(InfoSetKey {
            street: 3,
            bucket: 0,
            in_position: true,
            spr_tier: 1,
            action_ctx: 0,
        });
        let bluff_freq = river_air_open[2] + river_air_open[3] + river_air_open[4];
        assert!(
            bluff_freq > 0.05,
            "expected non-zero CFR bluff frequency with river air, got {river_air_open:?}"
        );
    }
}
