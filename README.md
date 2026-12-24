# HSRCPay CLI

`hsrcpay`, the command line tool for [HSRCPay](https://hsrcpay.com). Works on macOS, Linux and Windows.

## Install

The package lines work from the first release on, once that store is turned on
([distribution](docs/distribution.md)). Until then, build from source.

| Where | Command |
| --- | --- |
| Homebrew (macOS, Linux) | `brew install hsrcpay/tap/hsrcpay` |
| Scoop (Windows) | `scoop bucket add hsrcpay https://github.com/hsrcpay/scoop-bucket` then `scoop install hsrcpay/hsrcpay` |
| winget (Windows) | `winget install HSRCPay.CLI` |
| npm, pnpm, yarn, bun | `npm install -g @hsrcpay/cli` (`pnpm add -g`, `yarn global add`, `bun add -g`) |
| Cargo | `cargo install hsrcpay-cli --locked` |
| Script (macOS, Linux) | `curl -fsSL https://github.com/hsrcpay/cli/releases/latest/download/install.sh \| sh` |
| Debian, Ubuntu | download the `.deb` from the [releases](https://github.com/hsrcpay/cli/releases), then `sudo apt install ./hsrcpay_<version>_<amd64 or arm64>.deb` |
| Fedora, RHEL | download the `.rpm` from the [releases](https://github.com/hsrcpay/cli/releases), then `sudo dnf install ./hsrcpay-<version>-1.<x86_64 or aarch64>.rpm` |

The script installs to `~/.local/bin`; `... | sh -s -- --dir <folder> --version <version>` changes that.

From source (Rust 1.89 or newer):

```sh
git clone https://github.com/hsrcpay/cli && cd cli
cargo install --path . --locked
```

## The short name `hpy`

Every install gives `hsrcpay` and `hpy`. They are the same program; help, errors and these docs say `hsrcpay`.

## Sign in

```sh
hsrcpay login      # sign in with your browser
hsrcpay status
hsrcpay logout
```

- The sign-in is kept in the system keychain. Without one (headless Linux), use `hsrcpay login --insecure-storage`:
  a file in the config folder (on Unix only your user can read it).
- `HSRCPAY_API_KEY` (a test key `sk_test_...`, or a live key `sk_...` with `--live`) wins over a saved sign-in.
- Keys and tokens are never accepted as a flag and never printed.

## Accounts

```sh
hsrcpay accounts list
hsrcpay accounts use                  # choose one; `use <id|name>` in scripts
hsrcpay payments list --account <id>  # another one for this command
```

An API key names its account, so `--account` is not used with it.

## Sandbox and live

The sandbox is the default. With a sign-in, nothing live is read or changed without `--live`. A change with `--live`
asks `y/N` first; `--yes` skips the question (needed without a terminal).

Some requests wait for your approval in the dashboard. On a terminal the link is shown and the command waits. Without
one it exits with code 3; after approving, run it again with the `--idempotency-key` the message names.

## Resource commands

```sh
hsrcpay --help                        # every group
hsrcpay payments --help               # the commands of a group
hsrcpay payments list --status SUCCEEDED --all
hsrcpay payments refund <PAYMENT_ID> --amount 500
hsrcpay customers update <CUSTOMER_ID> --phone null    # clears a field that can be cleared
```

Every body field has a flag. `--data <json>`, `--data @file` or `--data -` gives the whole body, and single flags win
over it. Secrets and card data are taken only from a file or stdin.

## Webhooks on your machine

```sh
hsrcpay webhooks listen --forward-to localhost:3000/webhooks
hsrcpay webhooks listen --forward-to 3000 --events payment.succeeded,refund.created
```

Forwards the events of the account (sandbox, or live with `--live`) to your app, signed like real deliveries, until
Ctrl-C. A failed forward is reported and not repeated. Events that happen while the stream reconnects are not forwarded.

The signing secret is shown at start; set it as `HSRCPAY_WEBHOOK_SECRET` in your app. With a sign-in it is kept on this
computer until `hsrcpay logout`; without one it is new on every run. Set `HSRCPAY_WEBHOOK_SECRET` for the CLI to sign
with a secret of your own.

## Any route: `api`

```sh
hsrcpay api GET /v1/payments --query limit=5
hsrcpay api POST /v1/products --data @product.json
```

## Output and exit codes

Results go to stdout, everything else to stderr. `--output json` (`-o json`) prints the data of the answer, and errors
as one JSON object on stderr.

| Code | Meaning |
| --- | --- |
| 0 | done |
| 1 | failed |
| 2 | wrong usage |
| 3 | a person must approve or allow it first |

## Environment variables

| Variable | Meaning |
| --- | --- |
| `HSRCPAY_API_KEY` | secret key to use |
| `HSRCPAY_ACCOUNT` | account to work on |
| `HSRCPAY_WEBHOOK_SECRET` | signing secret of `webhooks listen` |
| `HSRCPAY_API_URL` | API address (https; http for localhost only) |
| `HSRCPAY_CONFIG_DIR` | where settings are kept |
| `NO_COLOR` | no colors |

## Completion

```sh
hsrcpay completions install     # Tab completion for bash, zsh, fish or PowerShell
hsrcpay completions uninstall
```

Completion works for `hsrcpay` and `hpy`.

## Code

| Path | Holds |
| --- | --- |
| `build_support/` | the file based router, the catalog generator |
| `src/commands/` | the commands |
| `src/api/` | HTTP client, retries, confirmation, approval wait |
| `src/api/catalog/` | the operations of the public API and the command built from each |
| `src/auth/` | keys, browser sign-in, token refresh |
| `src/store/` | keychain or file, `config.json` |
| `src/output/` | tables and JSON |
| `src/completions/` | shell profiles |
| `src/listen/` | `webhooks listen`: event stream, signing, forwarding |
| `tests/` | the real binary against a local fake API |
| `packaging/` | the store packages of a release |

### Commands are files

`src/commands/` is the command tree: `payments/list.rs` is `hsrcpay payments list`, `gift_codes/` is `gift-codes`,
and every folder has a `_group.rs` with `pub const ABOUT`. `build.rs` generates the routes, so nothing is registered by
hand.

To add a command, add a file with `pub fn command() -> clap::Command` and `pub async fn run(matches, ctx)`. A command
that calls one operation of the API is one line:

```rust
crate::api_command!("listRefunds", columns: ["id", "status", "amount"]);
```

Every operation must have a command or a reason in `src/api/catalog/left_out.rs`; a test checks it.

### Regenerate the catalog

`src/api/catalog/operations.json` is made from `v1.json`, the public OpenAPI document behind the API reference at
[hsrcpay.com](https://hsrcpay.com). The document is not part of this repository.

```sh
cargo run --example update-catalog -- <path to v1.json>
```

### Check

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Release

1. Merge changes into `main` with [Conventional Commits](https://www.conventionalcommits.org): `fix:` makes a patch,
   `feat:` a minor, and below 1.0.0 a breaking change makes a minor too.
2. release-please keeps a release pull request with the version and `CHANGELOG.md`; do not edit either by hand. Merge
   it.
3. CI makes the tag, builds the binaries, the `.deb` and `.rpm` files and `install.sh`, publishes the release on
   GitHub and sends it to the stores that are turned on. Prereleases go to no store.
   See [distribution](docs/distribution.md).

## Not built

- An apt or yum repository, homebrew/core, AUR, Chocolatey and Snap ([why](docs/distribution.md#not-done)).
- Commands for the operations listed in `src/api/catalog/left_out.rs`, such as members, account transfers and card
  payments.

## License

[HSRCPAY API Client License](LICENSE).
