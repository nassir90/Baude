//! The user's shell, as a terminal runs it: $SHELL as a login shell; on Windows PowerShell, the newest there is, as
//! Windows Terminal picks it. (A SHELL there is Git's or Cygwin's own, set for what's started from it.)

/// The shell itself: what a terminal runs when nothing is asked for.
pub fn login() -> Vec<String> {
    #[cfg(windows)]
    return vec![powershell(), "-NoLogo".into()];
    #[cfg(not(windows))]
    vec![shell(), "-l".into()]
}

/// The shell run on a line of its own language, ended with it.
pub fn running(line: &str) -> Vec<String> {
    #[cfg(windows)]
    return vec![powershell(), "-NoLogo".into(), "-Command".into(), line.into()];
    #[cfg(not(windows))]
    vec![shell(), "-lc".into(), line.into()]
}

#[cfg(not(windows))]
fn shell() -> String {
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into())
}

/// pwsh.exe where it's installed, else the one Windows comes with.
#[cfg(windows)]
fn powershell() -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let newest = std::env::split_paths(&path).any(|dir| dir.join("pwsh.exe").is_file());
    if newest { "pwsh.exe" } else { "powershell.exe" }.into()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_line_is_run_by_the_shell_and_its_status_is_the_shells() {
        let argv = super::running("exit 7");
        let ran = std::process::Command::new(&argv[0]).args(&argv[1..]).status().unwrap();
        assert_eq!(ran.code(), Some(7));
        assert_eq!(super::login()[0], argv[0]);
    }
}
