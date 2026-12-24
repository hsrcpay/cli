//! `completions install` and `uninstall` with the real binary. The profile folder is moved with `HOME`, which
//! Windows does not use; the block and the paths of every OS are unit tested.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use support::binary::Machine;

#[test]
fn install_twice_then_uninstall_restores_the_profile() {
    let machine = Machine::new("http://127.0.0.1:1");
    let home = machine.dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let home = home.to_str().unwrap();
    let env = [("HOME", home), ("SHELL", "/bin/zsh"), ("ZDOTDIR", home), ("XDG_CONFIG_HOME", home)];
    let profile = machine.dir.path().join("home/.zshrc");
    let original: &[u8] = b"export A=1\n# caf\xe9, no final line break";
    std::fs::write(&profile, original).unwrap();

    assert_eq!(machine.run_with(&["completions", "install"], &env).code, 0);
    let installed = std::fs::read(&profile).unwrap();
    assert!(installed.starts_with(original));
    assert_eq!(machine.run_with(&["completions", "install"], &env).code, 0);
    assert_eq!(std::fs::read(&profile).unwrap(), installed);
    assert_eq!(machine.run_with(&["completions", "uninstall"], &env).code, 0);
    assert_eq!(std::fs::read(&profile).unwrap(), original);

    for (shell, file) in [("fish", "fish/config.fish"), ("powershell", "powershell/Microsoft.PowerShell_profile.ps1")] {
        let out = machine.run_with(&["completions", "install", "--shell", shell], &env);
        assert_eq!(out.code, 0, "{out:?}");
        let text = std::fs::read_to_string(std::path::Path::new(home).join(file)).unwrap();
        assert!(text.contains("hsrcpay completion"), "{text}");
    }
}

#[test]
fn an_unknown_shell_is_wrong_usage() {
    let machine = Machine::new("http://127.0.0.1:1");
    assert_eq!(machine.run_with(&["completions", "install"], &[("SHELL", "/bin/tcsh")]).code, 2);
}

/// A shell that loads the installed profile and completes `<name> comp`.
struct Completing {
    shell: &'static str,
    program: &'static str,
    profile: &'static str,
    args: &'static [&'static str],
    /// `{profile}` and `{name}` are replaced.
    script: &'static str,
}

const SHELLS: [Completing; 4] = [
    Completing {
        shell: "bash",
        program: "bash",
        profile: if cfg!(target_os = "macos") { ".bash_profile" } else { ".bashrc" },
        args: &["--norc", "--noprofile", "-c"],
        script: r#"source '{profile}' || exit 1
            complete -p {name} >/dev/null || exit 1
            COMP_WORDS=({name} comp) COMP_CWORD=1
            _clap_complete_{name} {name} comp {name}
            echo "${COMPREPLY[@]}""#,
    },
    // `_describe` only works inside a key press, so it prints the list it is given instead.
    Completing {
        shell: "zsh",
        program: "zsh",
        profile: ".zshrc",
        args: &["-f", "-c"],
        script: r#"autoload -Uz compinit && compinit -D -u
            source '{profile}' || exit 1
            _describe() { print -rl -- "${(@P)@[-1]}" }
            words=({name} comp) CURRENT=2
            $_comps[{name}]"#,
    },
    Completing {
        shell: "fish",
        program: "fish",
        profile: "fish/config.fish",
        args: &["--no-config", "-c"],
        script: r#"source '{profile}'; complete -C '{name} comp'"#,
    },
    Completing {
        shell: "powershell",
        program: "pwsh",
        profile: "powershell/Microsoft.PowerShell_profile.ps1",
        args: &["-NoProfile", "-NonInteractive", "-Command"],
        script: r#". '{profile}'; (TabExpansion2 '{name} comp' ('{name} comp').Length).CompletionMatches.CompletionText"#,
    },
];

fn on_path(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(program)).find(|path| path.is_file())
}

/// The block in a real shell, with our `hpy` on `PATH` and with somebody else's, which must never run.
#[test]
fn both_names_complete_in_the_installed_shells() {
    for completing in &SHELLS {
        let Some(program) = on_path(completing.program) else { continue };
        for foreign in [false, true] {
            let machine = Machine::new("http://127.0.0.1:1");
            let home = machine.dir.path();
            let env = [("HOME", home.to_str().unwrap()), ("XDG_CONFIG_HOME", home.to_str().unwrap()), ("ZDOTDIR", "")];
            let out = machine.run_with(&["completions", "install", "--shell", completing.shell], &env);
            assert_eq!(out.code, 0, "{out:?}");
            let bin = home.join("bin");
            std::fs::create_dir(&bin).unwrap();
            std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_hsrcpay"), bin.join("hsrcpay")).unwrap();
            if foreign {
                let hpy = bin.join("hpy");
                std::fs::write(&hpy, "#!/bin/sh\necho foreign >&2\n").unwrap();
                std::fs::set_permissions(&hpy, std::fs::Permissions::from_mode(0o755)).unwrap();
            } else {
                std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_hpy"), bin.join("hpy")).unwrap();
            }
            for name in ["hsrcpay", "hpy"] {
                let out = complete(completing, &program, home, &bin, name);
                assert!(out.contains("completions"), "{} {name} foreign={foreign}: {out}", completing.shell);
            }
        }
    }
}

/// What the shell offers for `<name> comp`. It must load the profile without a word on stderr.
fn complete(completing: &Completing, program: &Path, home: &Path, bin: &Path, name: &str) -> String {
    let profile = home.join(completing.profile);
    let script = completing.script.replace("{profile}", profile.to_str().unwrap()).replace("{name}", name);
    let output = Command::new(program)
        .args(completing.args)
        .arg(script)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("PATH", std::env::join_paths([bin, Path::new("/usr/bin"), Path::new("/bin")]).unwrap())
        .env_remove("COMPLETE")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && stderr.is_empty(), "{} {name}: {stderr}", completing.shell);
    String::from_utf8(output.stdout).unwrap()
}
