# HSRCPay CLI

`hsrcpay`, the command line tool for [HSRCPay](https://hsrcpay.com). Skeleton: every command is defined, none is built.

```sh
cargo run -- --help
cargo test
source <(COMPLETE=zsh hsrcpay)   # Tab completion, with the binary on PATH
```

## Layout

| Path | Holds |
| --- | --- |
| `src/cli.rs` | the command line (clap), no logic |
| `src/commands/` | one file per command group |
| `src/error.rs` | errors and exit codes |

## Rules

- API calls go through the [`hsrcpay`](https://crates.io/crates/hsrcpay) crate, no second HTTP client for typed routes.
- Sandbox is the default; live needs `--live`, and a live write asks for confirmation.
- Keys come from `HSRCPAY_API_KEY`, then the system keychain. Never from a flag (shell history), never printed.
- Results go to stdout, everything else to stderr. `--output json` is a stable format for scripts.
- Exit codes: 0 done, 1 failed, 2 wrong usage.

## Build order

1. `login`, `logout`, `status`
2. `payments list`, `payments get`
3. `api`
4. `completions install`
5. `webhooks listen`: needs an event stream for secret keys in the backend first

## Not decided

- License, GitHub repository and release channels (Homebrew, npm, GitHub releases).
