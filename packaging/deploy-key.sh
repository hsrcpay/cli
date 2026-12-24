#!/usr/bin/env bash
# Gives release CI write access to one store repository with a deploy key. Run it once per store with your own
# signed-in gh. The private key goes from a temporary file straight into a secret; it is never shown or kept.
set -euo pipefail

repo=hsrcpay/cli
environment=stores
title="hsrcpay/cli release"
api="repos/$repo/environments/$environment"

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

say() {
  printf '%s\n' "$*"
}

case "${1:-}:$#" in
  homebrew:1) target=hsrcpay/homebrew-tap secret=TAP_DEPLOY_KEY variable=PUBLISH_HOMEBREW ;;
  scoop:1) target=hsrcpay/scoop-bucket secret=SCOOP_DEPLOY_KEY variable=PUBLISH_SCOOP ;;
  *)
    echo "usage: $0 <homebrew|scoop>" >&2
    exit 2
    ;;
esac

for tool in gh ssh-keygen; do
  command -v "$tool" >/dev/null 2>&1 || die "$tool is needed"
done
gh auth status --active --hostname github.com >/dev/null 2>&1 || die "gh is not signed in: run gh auth login"
gh api "repos/$target" --jq .full_name >/dev/null || die "cannot read $target; create it with a README first"

work=$(mktemp -d "${TMPDIR:-/tmp}/hsrcpay-key.XXXXXX")
# True while the secret is written and its public key is not yet on the repository.
unpaired=false
cleanup() {
  rm -rf "$work"
  if "$unpaired"; then
    if gh secret delete "$secret" --env "$environment" --repo "$repo" >/dev/null; then
      echo "Deleted the secret $secret again, so that no half pair stays." >&2
    else
      echo "Could not delete the secret $secret of the environment $environment: delete it by hand." >&2
    fi
  fi
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

# The environment: only branch main and tags v* may use its secrets. What is set already is kept.
if mode=$(gh api "$api" --jq '.deployment_branch_policy
    | if . == null then "all" elif .custom_branch_policies then "custom" else "protected" end' 2>"$work/error"); then
  [ "$mode" != protected ] ||
    die "the environment $environment allows protected branches. In Settings, Environments, choose" \
      "\"Selected branches and tags\" and run this again."
elif grep -q 'HTTP 404' "$work/error"; then
  mode=missing
else
  cat "$work/error" >&2
  die "cannot read the environment $environment"
fi

case "$mode" in
  missing)
    echo '{"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}' >"$work/environment.json"
    ;;
  all)
    # This request replaces the protection rules, so it sends the ones that are there.
    gh api "$api" --jq '{
        wait_timer: ([.protection_rules[]? | select(.type == "wait_timer") | .wait_timer][0] // 0),
        prevent_self_review:
          ([.protection_rules[]? | select(.type == "required_reviewers") | .prevent_self_review][0] // false),
        reviewers:
          [.protection_rules[]? | select(.type == "required_reviewers") | .reviewers[] | {type, id: .reviewer.id}],
        deployment_branch_policy: {protected_branches: false, custom_branch_policies: true}
      }' >"$work/environment.json"
    ;;
esac
if [ "$mode" != custom ]; then
  gh api --method PUT "$api" --input "$work/environment.json" >/dev/null
  say "Limited the environment $environment of $repo to selected branches and tags."
fi

policies=$(gh api "$api/deployment-branch-policies?per_page=100" --jq '.branch_policies[] | "\(.type) \(.name)"')
extra=$(printf '%s\n' "$policies" | grep -v -x -e 'branch main' -e 'tag v\*' -e '' || true)
[ -z "$extra" ] ||
  die "the environment $environment also allows ($(printf '%s' "$extra" | tr '\n' ';')). Remove that in" \
    "Settings, Environments, and run this again."
for policy in 'branch main' 'tag v*'; do
  if ! grep -q -x -F -- "$policy" <<<"$policies"; then
    gh api --method POST "$api/deployment-branch-policies" -f type="${policy%% *}" -f name="${policy#* }" >/dev/null
    say "Allowed the ${policy%% *} ${policy#* } in the environment $environment."
  fi
done

old=$(gh api "repos/$target/keys?per_page=100" --jq ".[] | select(.title == \"$title\") | .id")

ssh-keygen -q -t ed25519 -N "" -C "$title" -f "$work/key"
gh secret set "$secret" --env "$environment" --repo "$repo" <"$work/key"
unpaired=true
gh repo deploy-key add "$work/key.pub" --repo "$target" --title "$title" --allow-write ||
  die "GitHub refused the key for $target. You need admin rights there, and the organization must allow deploy keys:" \
    "organization ${target%%/*}, Settings, Member privileges, Deploy keys, Enabled. Then run this again."
unpaired=false
say "Wrote the secret $secret and added its public key to $target with write access, titled \"$title\"."

for id in $old; do
  if gh repo deploy-key delete "$id" --repo "$target" >/dev/null; then
    say "Removed the older deploy key $id from $target."
  else
    say "Could not remove the older deploy key $id: delete it in $target, Settings, Deploy keys." >&2
  fi
done

gh variable set "$variable" --repo "$repo" --body true
say "Set the variable $variable to true."
say "The key belongs to your gh sign-in: \"gh auth logout\" deletes it from $target. Then run this script again."
say "The private key was never shown, and its file is deleted."
