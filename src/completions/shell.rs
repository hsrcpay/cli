//! The supported shells: which one runs, where its profile is, what the block says. Pure.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
    #[value(alias = "pwsh")]
    Powershell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    MacOs,
    Windows,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// What the profile paths depend on.
#[derive(Clone, Debug, Default)]
pub struct Places {
    pub home: PathBuf,
    /// The Documents folder, which OneDrive may move.
    pub documents: Option<PathBuf>,
    /// The first of `.bash_profile`, `.bash_login` and `.profile` that exists.
    pub bash_login: Option<PathBuf>,
    pub zdotdir: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    /// `SHELL`.
    pub shell: Option<String>,
    /// `PSModulePath`.
    pub ps_module_path: Option<String>,
}

/// The shell of this session, from `SHELL`; on Windows without it, PowerShell.
pub fn detect(os: Os, places: &Places) -> Option<Shell> {
    let Some(path) = places.shell.as_deref() else {
        return (os == Os::Windows).then_some(Shell::Powershell);
    };
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.trim_end_matches(".exe") {
        "bash" => Some(Shell::Bash),
        "zsh" => Some(Shell::Zsh),
        "fish" => Some(Shell::Fish),
        "pwsh" | "powershell" => Some(Shell::Powershell),
        _ => None,
    }
}

/// PowerShell 7 puts its own module folder in the path; Windows PowerShell 5 does not know it.
fn is_powershell_7(places: &Places, documents: &Path) -> bool {
    let plain = |path: &str| path.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let own = plain(&format!("{}\\PowerShell\\Modules", documents.display()));
    places.ps_module_path.as_deref().is_some_and(|paths| paths.split(';').any(|path| plain(path) == own))
}

pub fn profile_path(shell: Shell, os: Os, places: &Places) -> PathBuf {
    let home: &Path = &places.home;
    let config = || places.xdg_config_home.clone().unwrap_or_else(|| home.join(".config"));
    match shell {
        // macOS terminals start login shells, which read the first of their profiles alone: making a new
        // .bash_profile would hide an existing .profile.
        Shell::Bash if os == Os::MacOs => places.bash_login.clone().unwrap_or_else(|| home.join(".bash_profile")),
        Shell::Bash => home.join(".bashrc"),
        Shell::Zsh => places.zdotdir.clone().unwrap_or_else(|| home.to_owned()).join(".zshrc"),
        Shell::Fish => config().join("fish").join("config.fish"),
        Shell::Powershell => {
            let folder = if os == Os::Windows {
                let documents = places.documents.clone().unwrap_or_else(|| home.join("Documents"));
                let edition = if is_powershell_7(places, &documents) { "PowerShell" } else { "WindowsPowerShell" };
                documents.join(edition)
            } else {
                config().join("powershell")
            };
            folder.join("Microsoft.PowerShell_profile.ps1")
        }
    }
}

/// The lines that load the completion, only when `hsrcpay` is on `PATH`.
pub fn block_lines(shell: Shell) -> &'static [&'static str] {
    match shell {
        // `source <(...)` does not work in the bash 3.2 of macOS.
        // .profile is also read by sh, which must not run this.
        Shell::Bash => &[
            r#"if [ -n "$BASH_VERSION" ] && command -v hsrcpay >/dev/null 2>&1; then eval "$(COMPLETE=bash hsrcpay)"; fi"#,
        ],
        Shell::Zsh => &[
            "if command -v hsrcpay >/dev/null 2>&1; then",
            "  (( $+functions[compdef] )) || { autoload -Uz compinit && compinit }",
            r#"  eval "$(COMPLETE=zsh hsrcpay)""#,
            "fi",
        ],
        Shell::Fish => &["command -q hsrcpay; and COMPLETE=fish hsrcpay | source"],
        Shell::Powershell => &[
            "if (Get-Command hsrcpay -ErrorAction SilentlyContinue) {",
            r#"    $env:COMPLETE = "powershell""#,
            "    try {",
            "        hsrcpay | Out-String | Invoke-Expression",
            "    } finally {",
            r"        Remove-Item Env:\COMPLETE",
            "    }",
            "}",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places() -> Places {
        Places { home: "/h".into(), ..Places::default() }
    }

    #[test]
    fn profiles_per_shell_and_os() {
        let path = profile_path;
        let p = places();
        assert_eq!(path(Shell::Bash, Os::Linux, &p), Path::new("/h/.bashrc"));
        assert_eq!(path(Shell::Bash, Os::MacOs, &p), Path::new("/h/.bash_profile"));
        assert_eq!(path(Shell::Bash, Os::Windows, &p), Path::new("/h").join(".bashrc"));
        assert_eq!(path(Shell::Zsh, Os::MacOs, &p), Path::new("/h/.zshrc"));
        assert_eq!(path(Shell::Fish, Os::Linux, &p), Path::new("/h/.config/fish/config.fish"));
        let ps = "/h/.config/powershell/Microsoft.PowerShell_profile.ps1";
        assert_eq!(path(Shell::Powershell, Os::Linux, &p), Path::new(ps));
        assert_eq!(path(Shell::Powershell, Os::MacOs, &p), Path::new(ps));
        let moved = Places { zdotdir: Some("/z".into()), xdg_config_home: Some("/x".into()), ..places() };
        assert_eq!(path(Shell::Zsh, Os::Linux, &moved), Path::new("/z/.zshrc"));
        assert_eq!(path(Shell::Fish, Os::Linux, &moved), Path::new("/x/fish/config.fish"));
    }

    #[test]
    fn bash_on_macos_takes_the_login_profile_that_exists() {
        let existing = Places { bash_login: Some("/h/.profile".into()), ..places() };
        assert_eq!(profile_path(Shell::Bash, Os::MacOs, &existing), Path::new("/h/.profile"));
        assert_eq!(profile_path(Shell::Bash, Os::Linux, &existing), Path::new("/h/.bashrc"));
    }

    #[test]
    fn both_powershell_editions_on_windows() {
        let profile = "Microsoft.PowerShell_profile.ps1";
        let documents = r"C:\U\OneDrive\Documents";
        let other = r"C:\U\Documents\PowerShell\Modules;C:\x\WindowsPowerShell\v1.0\Modules";
        let old = Places { documents: Some(documents.into()), ps_module_path: Some(other.into()), ..places() };
        let expected = Path::new(documents).join("WindowsPowerShell").join(profile);
        assert_eq!(profile_path(Shell::Powershell, Os::Windows, &old), expected);
        let modules = r"c:\u\onedrive\documents\powershell\modules\;C:\x\WindowsPowerShell\v1.0\Modules";
        let new = Places { ps_module_path: Some(modules.into()), ..old };
        let expected = Path::new(documents).join("PowerShell").join(profile);
        assert_eq!(profile_path(Shell::Powershell, Os::Windows, &new), expected);
    }

    #[test]
    fn detects_from_shell_or_windows() {
        let with = |shell: &str| Places { shell: Some(shell.into()), ..places() };
        assert_eq!(detect(Os::Linux, &with("/usr/bin/zsh")), Some(Shell::Zsh));
        assert_eq!(detect(Os::Windows, &with(r"C:\Git\bin\bash.exe")), Some(Shell::Bash));
        assert_eq!(detect(Os::Windows, &places()), Some(Shell::Powershell));
        assert_eq!(detect(Os::Linux, &places()), None);
        assert_eq!(detect(Os::Linux, &with("/bin/tcsh")), None);
    }
}
