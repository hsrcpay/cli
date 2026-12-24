//! What a shell loads: the completion of `hsrcpay` and of its short name `hpy`.

use std::ffi::OsString;
use std::io::{Result, Write};
use std::path::Path;

use clap_complete::env::{Bash, EnvCompleter, Fish, Powershell, Shells, Zsh};

pub const SHELLS: Shells<'static> =
    Shells(&[&BothNames(Bash), &BothNames(Zsh), &BothNames(Fish), &BothNames(Powershell)]);

/// Registers both names. A profile runs `hsrcpay` alone: a program named `hpy` may be somebody else's.
struct BothNames<T>(T);

impl<T: EnvCompleter> EnvCompleter for BothNames<T> {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn is(&self, name: &str) -> bool {
        self.0.is(name)
    }
    fn write_registration(&self, var: &str, _: &str, _: &str, completer: &str, buf: &mut dyn Write) -> Result<()> {
        for name in ["hsrcpay", "hpy"] {
            self.0.write_registration(var, name, name, completer, buf)?;
        }
        Ok(())
    }
    fn write_complete(
        &self,
        command: &mut clap::Command,
        args: Vec<OsString>,
        current_dir: Option<&Path>,
        buf: &mut dyn Write,
    ) -> Result<()> {
        self.0.write_complete(command, args, current_dir, buf)
    }
}
