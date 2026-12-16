use std::collections::BTreeMap;
use std::error::Error;
use std::path::PathBuf;

use clap::Parser;
use terminal_poker::game::seat::SeatId;
use terminal_poker::trainer::cfr::{train_blueprint, InfoSetKey};
use terminal_poker::training::{ArenaConfig, CheckCallPolicy, DealPlanV1, Policy, TrainingArena};

#[derive(Debug, Parser)]
#[command(about = "Run one deterministic projection-native training hand or train a CFR blueprint")]
struct Args {
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long, default_value_t = 100)]
    stack: u32,
    /// Train a self-play MCCFR+ Hold'em blueprint for N iterations instead of a single arena hand.
    #[arg(long)]
    cfr_iterations: Option<u64>,
    /// Output JSON path when training a CFR blueprint.
    #[arg(long)]
    cfr_out: Option<PathBuf>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    if let Some(iterations) = args.cfr_iterations {
        let started = std::time::Instant::now();
        let blueprint = train_blueprint(iterations, args.seed);
        let elapsed = started.elapsed();
        eprintln!(
            "Trained CFR+ blueprint: {} iterations, {} visited infosets in {:.2}s",
            blueprint.iterations,
            blueprint.visited_infosets(),
            elapsed.as_secs_f64()
        );
        for (label, key) in [
            (
                "Preflop IP Premium (b7) open",
                InfoSetKey {
                    street: 0,
                    bucket: 7,
                    in_position: true,
                    spr_tier: 2,
                    action_ctx: 0,
                },
            ),
            (
                "Preflop IP Trash (b0) open",
                InfoSetKey {
                    street: 0,
                    bucket: 0,
                    in_position: true,
                    spr_tier: 2,
                    action_ctx: 0,
                },
            ),
            (
                "Preflop OOP Premium (b7) vs open",
                InfoSetKey {
                    street: 0,
                    bucket: 7,
                    in_position: false,
                    spr_tier: 2,
                    action_ctx: 1,
                },
            ),
            (
                "Preflop OOP Trash (b0) vs open",
                InfoSetKey {
                    street: 0,
                    bucket: 0,
                    in_position: false,
                    spr_tier: 2,
                    action_ctx: 1,
                },
            ),
            (
                "River IP Nuts (b7) checked-to",
                InfoSetKey {
                    street: 3,
                    bucket: 7,
                    in_position: true,
                    spr_tier: 1,
                    action_ctx: 0,
                },
            ),
            (
                "River IP Air (b0) checked-to (bluff!)",
                InfoSetKey {
                    street: 3,
                    bucket: 0,
                    in_position: true,
                    spr_tier: 1,
                    action_ctx: 0,
                },
            ),
            (
                "River IP Air (b0) facing big bet",
                InfoSetKey {
                    street: 3,
                    bucket: 0,
                    in_position: true,
                    spr_tier: 1,
                    action_ctx: 2,
                },
            ),
        ] {
            let s = blueprint.strategy(key);
            eprintln!(
                "  {label:<38} F={:.1}% C={:.1}% Bs={:.1}% Bb={:.1}% AI={:.1}%",
                s[0] * 100.0,
                s[1] * 100.0,
                s[2] * 100.0,
                s[3] * 100.0,
                s[4] * 100.0
            );
        }
        let json = serde_json::to_string(&blueprint)?;
        if let Some(path) = args.cfr_out {
            std::fs::write(&path, format!("{json}\n"))?;
            eprintln!(
                "Wrote blueprint ({} bytes) to {}",
                json.len(),
                path.display()
            );
        } else {
            println!("{json}");
        }
        return Ok(());
    }
    let mut arena = TrainingArena::new(
        ArenaConfig::heads_up(args.stack),
        DealPlanV1::seeded(args.seed),
    )?;
    let mut policies: BTreeMap<SeatId, Box<dyn Policy>> = BTreeMap::new();
    policies.insert(SeatId::new(0)?, Box::<CheckCallPolicy>::default());
    policies.insert(SeatId::new(1)?, Box::<CheckCallPolicy>::default());
    let episode = arena.run_to_terminal(&mut policies)?;

    println!("{}", serde_json::to_string_pretty(&episode.safe_history)?);
    Ok(())
}
