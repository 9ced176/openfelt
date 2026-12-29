<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/openfelt-dark.png">
    <img src="assets/openfelt-light.png" width="370" alt="OpenFelt">
  </picture>
</p>

<p align="center"><strong>Play No-Limit Hold’em in your terminal. Learn from every hand.</strong></p>

<h2 align="center"><a href="#install-it-yourself">Install OpenFelt ↓</a></h2>

<p align="center">
  macOS Apple silicon · Linux x86_64 · Windows x86_64 · Play-money trainer<br>
  Adaptive self-play CFR bots · Local river solver · No account or API key required<br>
  <a href="docs/openfelt/INSTALL.md">Install guide</a> · <a href="THIRD_PARTY_NOTICES.md">AGPL-3.0 license</a> · <a href="docs/solver/README.md">River solver practice</a> · <a href="docs/solver/live-feedback.md">Live solver feedback</a>
</p>

<p align="center">
  <img src="docs/screenshots/openfelt-readable-flop-176x48.png" width="760" alt="OpenFelt terminal poker table on the flop">
</p>

## Ask an AI assistant to install OpenFelt

Copy this prompt into your assistant of choice.

```text
Help me install OpenFelt from
https://github.com/9ced176/openfelt
Check my OS and architecture (macOS Apple silicon, Linux x86_64,
or Windows x86_64). If a published stable release exists, prefer
the official installer and verify its checksum before running it;
otherwise build and install from source with Cargo
(`cargo install --locked --path . --bin openfelt`). Confirm
`openfelt --version` works. Leave security prompts and optional
API keys to me. Without shell access, guide me step by step.
```

## Install it yourself

1. **[From the latest release](https://github.com/9ced176/openfelt/releases/latest)** (no Rust toolchain needed)

   macOS or Linux:
   ```sh
   curl --proto '=https' --tlsv1.2 -LsSf https://github.com/9ced176/openfelt/releases/latest/download/openfelt-installer.sh | sh
   ```

   Windows PowerShell:
   ```powershell
   irm https://github.com/9ced176/openfelt/releases/latest/download/openfelt-installer.ps1 | iex
   ```

   Open a new terminal and run `openfelt` (installed to `~/.local/bin` or `%USERPROFILE%\.local\bin`). See [installation, upgrade, and checksum instructions](docs/openfelt/INSTALL.md).

2. **From source** (works today with any current stable Rust toolchain):

   ```sh
   git clone https://github.com/9ced176/openfelt.git
   cd openfelt
   cargo install --locked --path . --bin openfelt
   openfelt
   ```

3. Use a terminal at least **80 columns × 30 rows** (**100 × 36** gives more room).

## Play a hand

Start heads-up 1-on-1 against the adaptive bot, sit at a six-player table, or jump straight into river solver practice:

```sh
openfelt --seats 2                      # 1-on-1 vs Adaptive CFR bot (matches your level)
openfelt                                # 6-seat table, 100 BB, Learn pace
openfelt --opponents cfr                # Full-strength self-play CFR blueprint
openfelt --solver-practice              # Local heads-up river solver exercise
openfelt --drill starting-hands         # 3-question offline drill
openfelt --stats                        # View saved progress and adaptive level
```

| Key | Action |
| --- | --- |
| **F** | Fold when facing a wager |
| **C** | Check or call the legal amount (all-in calls ask for confirmation) |
| **R** | Enter a bet or raise **TO** a total street contribution in chips |
| **A** | Review an all-in (`Enter` confirms, `Esc` cancels) |
| **Enter** | Submit an amount, continue after teaching, or deal the next hand |
| **?** | Expand teaching details, or open help |
| **V / R** | Between hands: browse saved hands and review decisions |
| **G** | Open local heads-up river solver practice (`Esc` returns to the table) |
| **S** | Open settings (`?` explains the selected setting) |
| **B / W** | Between hands: rebuy to 100 BB (`B`) or withdraw chips (`W`) |
| **Q** | Quit at any time |

In the default **Learn** pace, every accepted decision freezes the table and pauses bots until you press `Enter`, showing what you faced and why another line might be worth considering. Switch to **S → Practice pace → Play** to play uninterrupted and review decisions between hands.

<p align="center">
  <img src="docs/screenshots/openfelt-readable-coaching-80x30.png" width="680" alt="OpenFelt Learn pace post-decision coaching review">
</p>

## Adaptive CFR bots and local solver

- **Adaptive (default):** Powered by a locally trained self-play **MCCFR+ Hold’em blueprint** ([src/trainer/cfr.rs](src/trainer/cfr.rs), 2M iterations across 25/60/100 BB stacks). It smoothly scales from **Lv 1 (Relaxed)** to **Lv 10 (CFR Master)** using both your decision quality and variance-clamped hand results (capped per hand so one bad beat won’t swing your level). Your level persists across sessions in `progress.json` and shows live at the table and in `openfelt --stats`.
- **CFR & heuristic profiles:** Switch anytime in **S → Opponents** or with `--opponents cfr|adaptive|fundamentals|recreational|competent`. Every opponent sees only its own hole cards and public table state — never your cards or future deck order.
- **Local river solver:** Press **G** at the table (or run `openfelt --solver-practice`) for bounded heads-up river exercises powered by a vendored copy of `b-inary/postflop-solver`, showing estimated EV loss and strategy frequencies with no API key required. Turn on **S → Solver feedback → On** for local solver reviews on eligible heads-up river decisions during normal play. See [river practice](docs/solver/README.md) and [live feedback assumptions](docs/solver/live-feedback.md).
- **Offline drills & hand replay:** Practice `starting-hands`, `position`, `calling-prices`, or `value-betting` with `--drill <topic>`, and inspect past hands anytime with `V` / `R` in-app or `openfelt-replay list`.

## Privacy, optional coaching, and updates

OpenFelt runs completely locally by default. No account, subscription, API key, telemetry, or hosted service is required.

- **Local private data:** Settings, hand history, drill progress, and your adaptive skill level live in your local OpenFelt data folder (on macOS, `~/Library/Application Support/openfelt`) with owner-only file permissions on Unix. Pass `--data-dir PATH` for an isolated folder.
- **Optional OpenAI or Anthropic coaching (BYOK):** Open **S** to choose Local, Off, OpenAI, or Anthropic, pick a curated model (or press `E` for a custom model ID), set a session request cap, and optionally save an API key in your OS credential store (macOS local Data Protection keychain without iCloud sync / login keychain fallback, Linux Secret Service, Windows Credential Manager). Keys are never saved in `settings.json`, prompts, or logs, and are only read when you explicitly test or use cloud coaching.
- **Updates:** Between hands, **S → Updates** can check GitHub Releases for a newer stable build. Checking never installs automatically, and OpenFelt never replaces source, Cargo, or package-manager installs.

<details>
<summary><strong>More CLI options, cloud budget limits, and development checks</strong></summary>

### Additional CLI examples

```sh
openfelt --seats 6 --small-blind 1 --big-blind 2 --opponents fundamentals
openfelt --opponents recreational --aggression 0.6 --bluff-rate 0.08 --mistake-rate 0.15
openfelt --opponent-style loose --opponent-difficulty practiced
openfelt --coaching off
openfelt --solver-scenario docs/solver/river-example.json
openfelt --save-settings
```

### Optional cloud coaching & local budget safeguards

Set `OPENAI_API_KEY` or `ANTHROPIC_API_KEY` privately in your environment (API keys are deliberately not accepted as CLI flags):

```sh
openfelt --coaching openai --model YOUR_MODEL_ID \
  --max-requests 30 --max-output-tokens 600 \
  --input-usd-per-million YOUR_INPUT_PRICE \
  --output-usd-per-million YOUR_OUTPUT_PRICE \
  --pricing-as-of YOUR_PRICE_DATE_AND_SOURCE --budget-usd YOUR_BUDGET
```

Curated model lists in Settings: OpenAI (`gpt-5.4-nano`, `gpt-4o-mini`, `gpt-4o`, `gpt-4.1`, `gpt-5`) and Anthropic (`claude-haiku-4-5-20251001`, `claude-sonnet-5`, `claude-opus-5`). Cloud feedback is schema-checked, labeled heuristic, and rejects invented numerical or solver claims. Budget tracking is a conservative local estimate, not a guaranteed provider billing cap.

### Replay, evaluation, and CFR retraining

```sh
openfelt-replay list
openfelt-replay show HAND_ID --decision 0
openfelt-replay outcome HAND_ID
openfelt-replay bookmark HAND_ID DECISION
openfelt-eval
cargo run --locked --release --bin poker-train -- --cfr-iterations 2000000 --seed 20260401 --cfr-out src/trainer/cfr_blueprint.json
```

### Development and verification

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
cargo build --locked --release --bin openfelt --bin sneakyblinders --bin poker-server
python3 scripts/test_openfelt_pty.py target/release/openfelt
python3 scripts/test_solver_pty.py target/release/openfelt
```

### Licensing and provenance

The combined OpenFelt application is licensed under **AGPL-3.0-or-later** because it incorporates a vendored copy of `b-inary/postflop-solver` (`vendor/postflop-solver`). Derived from [ashxudev/terminal-poker](https://github.com/ashxudev/terminal-poker) at `2e6cfe7454476ecd292797bb1801e4a6b2f70fb2`, preserving Git history and the original MIT license/copyright.

See [third-party notices](THIRD_PARTY_NOTICES.md), [verified baseline](docs/openfelt/BASELINE.md), [trainer validation](docs/openfelt/VALIDATION.md), [requirements](docs/openfelt/REQUIREMENTS.md), [implementation plan](docs/openfelt/PLAN.md), [contributing](CONTRIBUTING.md), and [security](SECURITY.md).

</details>
