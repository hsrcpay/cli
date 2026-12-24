//! `hpy` is the same program as `hsrcpay`.
#![allow(clippy::unwrap_used)]

mod support;

use support::binary::{Machine, Out};

fn both(machine: &Machine, args: &[&str], env: &[(&str, &str)]) -> [Out; 2] {
    [env!("CARGO_BIN_EXE_hsrcpay"), env!("CARGO_BIN_EXE_hpy")].map(|program| {
        let mut command = machine.command_of(program, args);
        command.envs(env.iter().copied());
        Machine::finish(command.spawn().unwrap())
    })
}

#[test]
fn version_help_and_a_command_say_the_same() {
    let machine = Machine::new("http://127.0.0.1:1");
    for args in [&["--version"][..], &["--help"], &["payments", "--help"], &["status", "-o", "json"], &["nope"]] {
        let [long, short] = both(&machine, args, &[]);
        assert_eq!((long.code, &long.stdout, &long.stderr), (short.code, &short.stdout, &short.stderr), "{args:?}");
    }
    let [_, version] = both(&machine, &["--version"], &[]);
    assert_eq!(version.stdout, format!("hsrcpay {}\n", env!("CARGO_PKG_VERSION")));
}

/// A profile runs `hsrcpay` alone, so what it prints registers both names.
#[test]
fn hsrcpay_registers_both_names() {
    let machine = Machine::new("http://127.0.0.1:1");
    let registrations = [
        ("bash", "-F _clap_complete_{name} {name}\n"),
        ("zsh", "compdef _clap_dynamic_completer_{name} {name}\n"),
        ("fish", "--command {name} "),
        ("powershell", "-CommandName {name} "),
    ];
    for (shell, registers) in registrations {
        let out = machine.run_with(&[], &[("COMPLETE", shell)]);
        assert_eq!(out.code, 0, "{out:?}");
        for name in ["hsrcpay", "hpy"] {
            assert!(out.stdout.contains(&registers.replace("{name}", name)), "{shell} {name}: {out:?}");
        }
    }
}
