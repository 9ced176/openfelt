# Changelog

## 1.1.0

OpenFelt's first public release brings play-money No-Limit Hold’em to your terminal.

- Play heads-up or at a full table against adaptive bots.
- Pause after each decision in Learn mode, or play a whole hand and review it afterward.
- Bookmark decisions, practice starting hands, and try the local heads-up river solver.
- Play offline without an account or API key. Cloud coaching is optional.

Install on Apple silicon Macs, x86_64 Linux, or x86_64 Windows. Run `openfelt` in a terminal with at least 80 columns and 30 rows. See the [install guide](https://github.com/9ced176/openfelt/blob/v1.1.0/docs/openfelt/INSTALL.md) for verification and upgrades.

### Terminal rendering

- Fix heart suit glyph rendering as outlined/hollow in Ghostty terminal. Switched from U+2665 (BLACK HEART SUIT, missing from Menlo) to U+2764 (HEAVY BLACK HEART, present in Menlo) to avoid Nerd Font fallback providing an incorrect glyph.
