# Distribution

How a release reaches the package stores, and what the owner sets up once. No secret value belongs in this file.

## How it works

1. Every push to `main` runs `release-please.yml`. It keeps one release pull request with the next version (in
   `Cargo.toml`, `Cargo.lock` and `.release-please-manifest.json`) and its `CHANGELOG.md` entry.
2. Merging that pull request makes the tag `v<version>` and a draft release, and starts `release.yml` on the tag.
3. `release.yml` builds the archives for six targets, `.deb` and `.rpm` for amd64 and arm64, `install.sh` and
   `SHA256SUMS`, adds them to the draft, publishes it and starts `publish.yml`.
4. `publish.yml` sends the release to each store whose repository variable is `true`. It uses the release files,
   checks them against `SHA256SUMS` and builds nothing.

- Versions come from [Conventional Commits](https://www.conventionalcommits.org) (a squash merge takes the title of
  its pull request): `fix`, `perf`, `revert` and `docs` make a patch, `feat` a minor. A breaking change makes a minor
  below 1.0.0 and a major from then on.
- release-please writes `CHANGELOG.md`. Never edit it by hand.
- CI does not start by itself on the release pull request, because `GITHUB_TOKEN` made it. Close and reopen the pull
  request to run it.
- A tag `v<version>` that a person pushes goes through steps 3 and 4 too. It must match `Cargo.toml`; set the same
  version in `.release-please-manifest.json`, or release-please does not know of it.
- To redo a release that failed before it was published: `gh workflow run release.yml --ref v<version>`.
- A store gets nothing until its variable is `true` (GitHub: Settings, Secrets and variables, Actions, Variables).
- Prereleases go to no store.
- A published release is locked (immutable releases, below). Fix a bad one with a new version, never by replacing a
  file: `SHA256SUMS` lies next to the files it checks.
- Every job can run again: a version that is there already counts as done. Homebrew and Scoop never go back to an
  older version.
- To send a release that is published already (after a fix, or when `publish.yml` did not start):
  `gh workflow run publish.yml -f tag=v<version>`. This needs `publish.yml` on the default branch.
- The package files come from `packaging/dist.py` (Python 3, standard library). Its tests:
  `python3 -m unittest discover --start-directory packaging`.

| Store | Variable | Secret (environment `stores`) | First release |
| --- | --- | --- | --- |
| Homebrew tap | `PUBLISH_HOMEBREW` | `TAP_DEPLOY_KEY` | by CI |
| Scoop bucket | `PUBLISH_SCOOP` | `SCOOP_DEPLOY_KEY` | by CI |
| npm | `PUBLISH_NPM` | none | by hand |
| winget | `PUBLISH_WINGET` | `WINGET_TOKEN` | by CI, a person signs the CLA |
| crates.io | `PUBLISH_CRATES` | none | by hand |

The `.deb`, `.rpm` and `install.sh` files need no setup: they are release files.

## The first release to the stores, in order

1. Merge to `main`. Protect the releases (below).
2. Set up Homebrew, Scoop and winget, with their variables. Leave `PUBLISH_NPM` and `PUBLISH_CRATES` unset.
3. Send the latest published release to the stores just set up: `gh workflow run publish.yml -f tag=v<version>`. A
   store that has it already is left as it is.
4. winget: sign the CLA on the pull request.
5. npm and crates.io: publish the first version by hand.
6. crates.io: add the trusted publisher and set the variable.
7. npm: at most 2 days before the second release, add the trusted publishers and set the variable.

## Protect the releases (once, before any store)

The store jobs run in the environment `stores`. These rules say who and which ref can reach it.

1. Settings, Environments, New environment `stores`. Deployment branches and tags: "Selected branches and tags", add
   branch `main` and tag `v*`. Anyone with write access can make a `v*` tag on any commit and so pass this
   rule. Optional: a required reviewer (free for public repositories) closes that gap, but each release then waits
   for an approval before it goes to a store.
2. Settings, Rules, Rulesets: a branch ruleset for `main` (pull request required, no force push) and a tag ruleset
   for `v*` (restrict updates and deletions only; restricting creations would block the tag that release-please
   makes).
3. Settings, General, Releases: turn on immutable releases. A published release then keeps its files and its tag.
4. Settings, Actions, General, Workflow permissions: turn on "Allow GitHub Actions to create and approve pull
   requests", in the organization first and then in the repository. Without it there is no release pull request.

The secrets belong to the environment, not to the repository.

## Homebrew

`brew install hsrcpay/tap/hsrcpay`, from our tap `hsrcpay/homebrew-tap`. The formula installs the released archives
for macOS and Linux (arm64 and x86_64). The full name also tells Homebrew 6 to trust this formula.

First, as an owner of the organization `hsrcpay`: Settings, Member privileges, Deploy keys: "Enabled", Save. GitHub
turns this off in new organizations; turning it off later also disables the keys that exist.
You need `gh` (`brew install gh`, then `gh auth login`) and admin rights in both repositories.

Then set up, from a checkout:

```sh
bash packaging/deploy-key.sh homebrew
```

It makes the environment `stores` if it is missing (branch `main` and tags `v*`; it keeps rules that are there),
makes a new SSH key, stores the private key as the secret `TAP_DEPLOY_KEY` without showing it, adds the public key to
the tap as a deploy key with write access, deletes the key files, and sets `PUBLISH_HOMEBREW` to `true`. That key
reaches the tap and nothing else. Run it again to replace the key.

GitHub ties the key to the `gh` sign-in that made it: `gh auth logout`, or removing "GitHub CLI" from your authorized
apps, deletes it from the tap, and the next release fails at the checkout of the tap. Then run the script again.
Before you merge a release pull request, see that the key is there:
`gh repo deploy-key list --repo hsrcpay/homebrew-tap`.
(GitHub does not say whether the automatic token refresh of gh 2.108 and newer keeps the key.)

First and later releases: CI writes `Formula/hsrcpay.rb`.

## Scoop

`scoop bucket add hsrcpay https://github.com/hsrcpay/scoop-bucket`, then `scoop install hsrcpay/hsrcpay`. x64 and
arm64.

Set up: create the public repository `hsrcpay/scoop-bucket` with a README if it does not exist, then:

```sh
bash packaging/deploy-key.sh scoop
```

The same as for Homebrew, the note on `gh auth logout` included, with the secret `SCOOP_DEPLOY_KEY` and the
variable `PUBLISH_SCOOP`.

First and later releases: CI writes `bucket/hsrcpay.json`.

## npm

`@hsrcpay/cli` holds a small launcher. The binary comes from one package per platform
(`@hsrcpay/cli-linux-x64`, `-linux-arm64`, `-darwin-x64`, `-darwin-arm64`, `-win32-x64`, `-win32-arm64`), listed as
optional dependencies. No package has an install script. CI uses trusted publishing: no npm token exists.

Set up and first release (needs Node 22.14 or newer, npm 11.15 or newer and Python 3):

1. Use the npm organization `hsrcpay` (it exists). The account needs the right to publish new packages there, and
   two-factor authentication.
2. From a checkout of the tag of a published release:

   ```sh
   npm login
   python3 packaging/dist.py npm --version <version>             # a dry run
   python3 packaging/dist.py npm --version <version> --publish   # platform packages first
   ```

   If it stops half way, run it again: published packages are skipped.
3. Shortly before the next release (see the limit below), let `publish.yml` publish each package:

   ```sh
   for name in cli cli-darwin-arm64 cli-darwin-x64 cli-linux-arm64 cli-linux-x64 cli-win32-arm64 cli-win32-x64; do
     npm trust github "@hsrcpay/$name" --repo hsrcpay/cli --file publish.yml --env stores --allow-publish --yes
     sleep 2
   done
   ```

   The same on npmjs.com, for each package: Settings, Trusted publishing, GitHub Actions, owner `hsrcpay`,
   repository `cli`, workflow `publish.yml`, environment `stores`, allow `npm publish`.
4. `gh variable set PUBLISH_NPM --repo hsrcpay/cli --body true`

- Limit: npm drops a new trusted publisher that publishes nothing within 2 days. So do step 3 at most 2 days before
  a release, or delete the expired entry and add it again.
- `npm publish` must be allowed. With only `npm stage publish`, every package would wait for a person to approve it.
- Later, in each package: Settings, Publishing access, "Require two-factor authentication and disallow tokens".

## winget

`winget install HSRCPay.CLI`, from `microsoft/winget-pkgs`: a zip with two portable programs, x64 and arm64. CI opens
the pull request with [Komac](https://github.com/russellbanks/Komac). Microsoft checks and merges it, so a new
version shows up later.

Set up:

1. Make a separate GitHub account for this. It must have no access to any `hsrcpay` repository: a classic token can
   write to every public repository its account can write to. Fork `microsoft/winget-pkgs` with it (keep the name).
2. With that account, create a **classic** personal access token with the scope `public_repo` (fine-grained tokens
   cannot open the pull request). Give it an end date and note it.
3. `gh secret set WINGET_TOKEN --env stores --repo hsrcpay/cli` and paste the token.
4. `gh variable set PUBLISH_WINGET --repo hsrcpay/cli --body true`

First release: after CI opens the pull request, that account signs Microsoft's Contributor License Agreement when the
bot asks on the pull request (by a person allowed to sign for the company), and answers the reviewers. Later releases:
CI opens the pull request; watch that it is merged.

## crates.io

`cargo install hsrcpay-cli --locked` builds both programs from the published source. CI uses trusted publishing.

Set up and first release:

1. Sign in on crates.io with GitHub and verify an email address.
2. From a clean checkout of the released tag: `cargo login` (a token with the scopes `publish-new` and
   `change-owners`), then `cargo publish --locked`.
3. The crate belongs to the personal account that published it. So that it does not hang on one person:
   `cargo owner --add github:hsrcpay:<team> hsrcpay-cli`
4. `cargo logout` (`cargo login` keeps the token on disk), and revoke the token on crates.io.
5. In the settings of the crate, Trusted Publishing, add GitHub: owner `hsrcpay`, repository `cli`, workflow
   `publish.yml`, environment `stores`.
6. `gh variable set PUBLISH_CRATES --repo hsrcpay/cli --body true`

A published version cannot be replaced or deleted, only yanked. The crate makes the source code public on crates.io.

## Linux packages

`.deb` and `.rpm` files are made by `packaging/linux-packages.sh` with nfpm (`packaging/nfpm.yaml`), pinned by
checksum in `release.yml`. They put `hsrcpay` in `/usr/bin` and `hpy` next to it as a link. They are not signed:
install with `apt install ./file.deb` or `dnf install ./file.rpm` (`rpm -i` may refuse an unsigned file).

## install.sh

For macOS and Linux. Takes the latest release, or `--version`, checks the SHA-256 and installs into `~/.local/bin`,
or `--dir`. It never uses sudo and leaves a file named `hpy` alone that it did not make.
`HSRCPAY_INSTALL_BASE_URL` replaces the releases address and exists for tests only.

## Updating the pinned tools

Dependabot updates the actions, not these: nfpm (`release.yml`), Komac and npm (`publish.yml`). Change the version and
the SHA-256 together.

## Not done

- homebrew/core: it takes open source licenses only, and ours is not one.
- AUR: not set up. It blocked new accounts for parts of 2026; check before starting.
- Chocolatey and Snap: not set up.
- apt and yum repositories: the files are on the releases page only.
- Signing and notarizing: the binaries, `.deb` and `.rpm` are not signed.
