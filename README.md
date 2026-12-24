# HSRCPay CLI

`hsrcpay`, the command line tool for [HSRCPay](https://hsrcpay.com). Works on macOS, Linux and Windows.

```sh
cargo run -- --help
hsrcpay login                 # sign in with your browser
hsrcpay accounts use          # choose an account
hsrcpay status
hsrcpay logout
hsrcpay completions install   # Tab completion for bash, zsh, fish or PowerShell
```

Sandbox is the default; `--live` works on live data and asks before a change (`--yes` skips the question).

## Sign-in

- `HSRCPAY_API_KEY` (`sk_test_...`, or `sk_live_...` with `--live`) wins over a saved sign-in.
- `hsrcpay login` keeps the sign-in in the system keychain. Without one (headless Linux), use
  `hsrcpay login --insecure-storage`: a file only your user can read.
- Keys and tokens are never accepted as a flag and never printed.

| Variable | Meaning |
| --- | --- |
| `HSRCPAY_API_KEY` | secret key to use |
| `HSRCPAY_ACCOUNT` | account to work on |
| `HSRCPAY_API_URL` | API address (https; http for localhost only) |
| `HSRCPAY_CONFIG_DIR` | where settings are kept |

## Scripts

Results go to stdout, everything else to stderr. `--output json` prints the data of the answer, and errors as one
JSON object on stderr. Exit codes: 0 done, 1 failed, 2 wrong usage, 3 a person must approve or allow it first.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

`src/commands/` is the command tree: `accounts/use.rs` is `hsrcpay accounts use`, and every folder has a `_group.rs`
with `pub const ABOUT`. A command file has `pub fn command() -> clap::Command` and
`pub async fn run(matches, ctx)`. `build.rs` generates the routes, so a new file needs no registration.

| Path | Holds |
| --- | --- |
| `build_support/` | the file based router |
| `src/commands/` | the commands |
| `src/api/` | HTTP client, retries, confirmation, approval wait |
| `src/auth/` | keys, browser sign-in, token refresh |
| `src/store/` | keychain or file, `config.json` |
| `src/output/` | tables and JSON |
| `src/completions/` | shell profiles |
| `tests/` | the real binary against a local fake API |
