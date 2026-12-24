//! Tab completion in the shell profile.

pub mod block;
pub mod names;
pub mod shell;

use std::path::{Path, PathBuf};

use self::block::BlockError;
pub use self::shell::{Os, Places, Shell};
use crate::error::CliError;
use crate::store::fs;

/// The shell and the profile this run writes to. `wanted` is `--shell`.
pub fn target(wanted: Option<Shell>) -> Result<(Shell, PathBuf), CliError> {
    let (shell, os, places) = find(wanted)?;
    Ok((shell, shell::profile_path(shell, os, &places)))
}

/// Every profile the block may be in, the one of [`target`] first.
pub fn installed(wanted: Option<Shell>) -> Result<Vec<PathBuf>, CliError> {
    let (shell, os, places) = find(wanted)?;
    Ok(shell::profiles(shell, os, &places))
}

fn find(wanted: Option<Shell>) -> Result<(Shell, Os, Places), CliError> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let dir = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = dirs::home_dir().ok_or_else(|| CliError::failed("no_home", "No home folder found"))?;
    let places = Places {
        bash_login: shell::BASH_LOGIN.map(|name| home.join(name)).into_iter().find(|p| p.exists()),
        home,
        documents: dirs::document_dir(),
        zdotdir: dir("ZDOTDIR"),
        xdg_config_home: dir("XDG_CONFIG_HOME"),
        shell: var("SHELL"),
        ps_module_path: var("PSModulePath"),
    };
    let os = Os::current();
    let shell = wanted
        .or_else(|| shell::detect(os, &places))
        .ok_or_else(|| CliError::usage("unknown_shell", "Name your shell with --shell bash|zsh|fish|powershell"))?;
    Ok((shell, os, places))
}

fn refused(path: &Path, error: BlockError) -> CliError {
    let why = match error {
        BlockError::Unfinished => "has a `>>> hsrcpay completion >>>` line without its end line",
        BlockError::Utf16 => "is saved as UTF-16; save it as UTF-8 first",
    };
    CliError::failed("profile_unchanged", format!("{} {why}. Nothing was changed.", path.display()))
}

/// The bytes of the profile and the file they are in: a linked profile (dotfiles) keeps its link.
fn read(path: &Path) -> Result<(PathBuf, Option<Vec<u8>>), CliError> {
    match std::fs::canonicalize(path) {
        Ok(real) => {
            let content = std::fs::read(&real)?;
            Ok((real, Some(content)))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if path.is_symlink() {
                let message = format!("{} links to nothing. Nothing was changed.", path.display());
                return Err(CliError::failed("profile_unchanged", message));
            }
            Ok((path.to_owned(), None))
        }
        Err(error) => Err(error.into()),
    }
}

/// Writes or replaces the block. Returns whether the file changed.
pub fn install(shell: Shell, path: &Path) -> Result<bool, CliError> {
    let (real, content) = read(path)?;
    let old = content.as_deref().unwrap_or_default();
    let new = block::install(old, shell::block_lines(shell)).map_err(|error| refused(path, error))?;
    if content.is_some() && new == old {
        return Ok(false);
    }
    if let Some(parent) = real.parent() {
        std::fs::create_dir_all(parent)?;
    }
    fs::write_atomic(&real, &new, false)?;
    Ok(true)
}

/// Removes the block. Returns whether there was one.
pub fn uninstall(path: &Path) -> Result<bool, CliError> {
    let (real, Some(content)) = read(path)? else { return Ok(false) };
    let Some(new) = block::uninstall(&content).map_err(|error| refused(path, error))? else { return Ok(false) };
    fs::write_atomic(&real, &new, false)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_new_profile_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/.zshrc");
        assert!(!uninstall(&path).unwrap());
        assert!(install(Shell::Zsh, &path).unwrap());
        assert!(!install(Shell::Zsh, &path).unwrap());
        assert!(uninstall(&path).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"");
    }

    #[test]
    fn a_block_left_in_another_login_profile_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let places = Places { home: dir.path().into(), ..Places::default() };
        let (old, newer) = (dir.path().join(".profile"), dir.path().join(".bash_profile"));
        std::fs::write(&old, "x\n").unwrap();
        assert!(install(Shell::Bash, &old).unwrap());
        std::fs::write(&newer, "y\n").unwrap();
        // What a run finds once the newer profile exists.
        let places = Places { bash_login: Some(newer.clone()), ..places };
        let removed: Vec<PathBuf> = shell::profiles(Shell::Bash, Os::MacOs, &places)
            .into_iter()
            .filter(|path| uninstall(path).unwrap())
            .collect();
        assert_eq!(removed, std::slice::from_ref(&old));
        assert_eq!(std::fs::read(&old).unwrap(), b"x\n");
        assert_eq!(std::fs::read(&newer).unwrap(), b"y\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_profile_stays_a_link_and_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (real, link) = (dir.path().join("dotfiles"), dir.path().join(".bashrc"));
        std::fs::write(&real, "x\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        install(Shell::Bash, &link).unwrap();
        assert!(link.is_symlink());
        assert!(std::fs::read_to_string(&real).unwrap().contains("COMPLETE=bash"));
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
    }
}
