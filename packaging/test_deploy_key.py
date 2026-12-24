import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "deploy-key.sh"
ENVIRONMENT = "repos/hsrcpay/cli/environments/stores"
POLICIES = ENVIRONMENT + "/deployment-branch-policies"

# A gh that logs every call, answers from state.json through the real jq and fails where it is told to.
FAKE_GH = r'''
import json, os, pathlib, subprocess, sys

root = pathlib.Path(os.environ["FAKE"])
state = json.loads((root / "state.json").read_text())
args = sys.argv[1:]
with open(root / "calls", "a") as log:
    log.write(json.dumps(args) + "\n")
if any(" ".join(args).startswith(prefix) for prefix in state["fail"]):
    sys.exit("gh: failed (HTTP 500)")
if args[:2] == ["secret", "set"]:
    (root / "secret").write_text(sys.stdin.read())
if args[:3] == ["repo", "deploy-key", "add"]:
    (root / "public").write_text(pathlib.Path(args[3]).read_text())
if args[0] != "api" or "--method" in args:
    if "--input" in args:
        (root / "put").write_text(pathlib.Path(args[args.index("--input") + 1]).read_text())
    sys.exit()
path = args[1].split("?")[0]
if path.endswith("/environments/stores"):
    if state["environment"] is None:
        sys.exit("gh: Not Found (HTTP 404)")
    answer = state["environment"]
elif path.endswith("/deployment-branch-policies"):
    answer = {"branch_policies": state["policies"]}
elif path.endswith("/keys"):
    answer = state["keys"]
else:
    answer = {"full_name": path}
jq = subprocess.run(["jq", "-r", args[args.index("--jq") + 1]], input=json.dumps(answer), text=True)
sys.exit(jq.returncode)
'''

LIMITED = {"protected_branches": False, "custom_branch_policies": True}
BOTH = [{"type": "branch", "name": "main"}, {"type": "tag", "name": "v*"}]


@unittest.skipUnless(os.name == "posix" and shutil.which("jq") and shutil.which("ssh-keygen"), "needs jq, ssh-keygen")
class DeployKey(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.dir = pathlib.Path(temporary.name)
        (self.dir / "tmp").mkdir()
        gh = self.dir / "gh"
        gh.write_text(f"#!{sys.executable}\n{FAKE_GH}")
        gh.chmod(0o755)

    def run_script(self, store="homebrew", environment=None, policies=(), keys=(), fail=()):
        state = {"environment": environment, "policies": list(policies), "keys": list(keys), "fail": list(fail)}
        (self.dir / "state.json").write_text(json.dumps(state))
        env = {
            **os.environ,
            "PATH": f"{self.dir}{os.pathsep}{os.environ['PATH']}",
            "TMPDIR": str(self.dir / "tmp"),
            "FAKE": str(self.dir),
        }
        done = subprocess.run(["bash", str(SCRIPT), store], env=env, capture_output=True, text=True, check=False)
        log = self.dir / "calls"
        calls = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
        self.assertEqual(list((self.dir / "tmp").iterdir()), [], "the key folder is left behind")
        secret = self.dir / "secret"
        if secret.exists():
            private = secret.read_text()
            self.assertIn("PRIVATE KEY", private)
            seen = done.stdout + done.stderr + json.dumps(calls)
            self.assertNotIn("PRIVATE KEY", seen)
            for line in private.splitlines()[1:-1]:
                self.assertNotIn(line, seen)
        return done, calls

    @staticmethod
    def changes(calls):
        """The calls that write, each as a short name, in order."""
        names = []
        for call in calls:
            if call[0] == "api" and "--method" in call:
                names.append(f"{call[2]} {'policy' if call[3] == POLICIES else 'environment'}")
            elif call[:2] in (["secret", "set"], ["secret", "delete"], ["variable", "set"]):
                names.append(" ".join(call[:3]))
            elif call[:2] == ["repo", "deploy-key"]:
                names.append(f"key {call[2]}")
        return names

    def test_a_first_run(self):
        done, calls = self.run_script()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(
            self.changes(calls),
            [
                "PUT environment",
                "POST policy",
                "POST policy",
                "secret set TAP_DEPLOY_KEY",
                "key add",
                "variable set PUBLISH_HOMEBREW",
            ],
        )
        self.assertIn(["auth", "status", "--active", "--hostname", "github.com"], calls)
        self.assertIn('"gh auth logout" deletes it from hsrcpay/homebrew-tap.', done.stdout)
        self.assertTrue((self.dir / "public").read_text().startswith("ssh-ed25519 "))
        add = next(call for call in calls if call[:3] == ["repo", "deploy-key", "add"])
        self.assertEqual(add[4:], ["--repo", "hsrcpay/homebrew-tap", "--title", "hsrcpay/cli release", "--allow-write"])
        posted = [call[-3::2] for call in calls if "POST" in call]
        self.assertEqual(posted, [["type=branch", "name=main"], ["type=tag", "name=v*"]])

    def test_a_second_run_changes_no_rule_and_replaces_the_key_last(self):
        keys = [{"id": 7, "title": "hsrcpay/cli release"}, {"id": 8, "title": "somebody's"}]
        done, calls = self.run_script(
            "scoop", environment={"deployment_branch_policy": LIMITED}, policies=BOTH, keys=keys
        )
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(
            self.changes(calls),
            ["secret set SCOOP_DEPLOY_KEY", "key add", "key delete", "variable set PUBLISH_SCOOP"],
        )
        self.assertIn(["repo", "deploy-key", "delete", "7", "--repo", "hsrcpay/scoop-bucket"], calls)

    def test_reviewers_of_an_open_environment_are_kept(self):
        environment = {
            "deployment_branch_policy": None,
            "protection_rules": [
                {"type": "wait_timer", "wait_timer": 5},
                {
                    "type": "required_reviewers",
                    "prevent_self_review": True,
                    "reviewers": [{"type": "Team", "reviewer": {"id": 42}}],
                },
            ],
        }
        done, _ = self.run_script(environment=environment)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(
            json.loads((self.dir / "put").read_text()),
            {
                "wait_timer": 5,
                "prevent_self_review": True,
                "reviewers": [{"type": "Team", "id": 42}],
                "deployment_branch_policy": LIMITED,
            },
        )

    def test_rules_of_somebody_else_stop_it(self):
        for environment, policies in (
            ({"deployment_branch_policy": LIMITED}, [*BOTH, {"type": "branch", "name": "dev"}]),
            ({"deployment_branch_policy": {"protected_branches": True, "custom_branch_policies": False}}, []),
        ):
            done, calls = self.run_script(environment=environment, policies=policies)
            self.assertEqual(done.returncode, 1, done.stderr)
            self.assertEqual(self.changes(calls), [])

    def test_an_environment_that_cannot_be_read_is_not_written(self):
        done, calls = self.run_script(fail=[f"api {ENVIRONMENT} "])
        self.assertEqual(done.returncode, 1)
        self.assertEqual(self.changes(calls), [])

    def test_a_refused_key_takes_the_secret_back(self):
        keys = [{"id": 7, "title": "hsrcpay/cli release"}]
        done, calls = self.run_script(
            environment={"deployment_branch_policy": LIMITED}, policies=BOTH, keys=keys, fail=["repo deploy-key add"]
        )
        self.assertEqual(done.returncode, 1)
        self.assertIn("organization hsrcpay, Settings, Member privileges, Deploy keys, Enabled.", done.stderr)
        # The old key stays, and no variable is set.
        self.assertEqual(
            self.changes(calls), ["secret set TAP_DEPLOY_KEY", "key add", "secret delete TAP_DEPLOY_KEY"]
        )

    def test_a_refused_secret_adds_no_key(self):
        done, calls = self.run_script(
            environment={"deployment_branch_policy": LIMITED}, policies=BOTH, fail=["secret set"]
        )
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(self.changes(calls), ["secret set TAP_DEPLOY_KEY"])

    def test_the_target_must_exist(self):
        done, calls = self.run_script(fail=["api repos/hsrcpay/homebrew-tap "])
        self.assertEqual(done.returncode, 1)
        self.assertEqual(self.changes(calls), [])

    def test_wrong_usage(self):
        done, calls = self.run_script("npm")
        self.assertEqual((done.returncode, calls), (2, []))


if __name__ == "__main__":
    unittest.main()
