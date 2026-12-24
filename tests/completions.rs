//! `completions install` and `uninstall` with the real binary. The profile folder is moved with `HOME`, which
//! Windows does not use; the block and the paths of every OS are unit tested.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

mod support;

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

#[test]
fn every_shell_gets_a_registration_script() {
    let machine = Machine::new("http://127.0.0.1:1");
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let out = machine.run_with(&[], &[("COMPLETE", shell)]);
        assert_eq!(out.code, 0, "{out:?}");
        assert!(out.stdout.contains("hsrcpay"), "{shell}: {out:?}");
    }
}
