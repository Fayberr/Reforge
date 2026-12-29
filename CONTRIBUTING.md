# Contributing to Reforge

Reforge is licensed under the [Apache License, Version 2.0](LICENSE) (see [NOTICE](NOTICE)). Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Reforge by you shall be licensed under Apache-2.0, without any additional terms or conditions.

Start with [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/COMPONENTS.md](docs/COMPONENTS.md), and [docs/SAFETY.md](docs/SAFETY.md).

## Building and checking

The runtime target is Windows 11 x86_64 (`x86_64-pc-windows-msvc`). Host unit tests and cross-compilation checks work on Linux as well:

```sh
cargo fmt --all --check
cargo test --workspace
cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings
cargo xwin build --release --target x86_64-pc-windows-msvc
```

On Windows, run `cargo build --release`.

## Rules

- **Reversible by design.** Never edit or delete Windows system files. Any hook must be recorded, undoable, and default to dry-run (`reforge install <component>`). See [docs/SAFETY.md](docs/SAFETY.md).
- **No copied Windows assets.** Do not commit Microsoft screenshots, cropped stock icon bitmaps, or personal paths/account names. Machine-specific captures live untracked under `references/`.
- **Measured, not guessed.** Back up speed and visual parity claims with repeatable measurements (see [docs/MEASURING.md](docs/MEASURING.md)).
- **Code hygiene.** Keep `unsafe` blocks narrow with a `// SAFETY:` comment explaining why they hold. No GPL, LGPL, or AGPL-only dependencies. No em-dashes in source or docs.
- **Honest reports.** In pull requests, state what was tested on real Windows hardware versus only checked/cross-built on Linux, and call out anything still unverified.
