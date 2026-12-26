//! The user's shell, as a terminal runs it: $SHELL as a login shell; on Windows PowerShell, the newest there is, as
//! Windows Terminal picks it. (A SHELL there is Git's or Cygwin's own, set for what's started from it.)

/// The shell itself: what a terminal runs when nothing is asked for.
pub fn login() -> Vec<String> {
    #[cfg(windows)]
    return vec![powershell(), "-NoLogo".into()];
    #[cfg(not(windows))]
    vec![shell(), "-l".into()]
}

/// The shell run on a line of its own language, ended with it, by its status.
pub fn running(line: &str) -> Vec<String> {
    #[cfg(windows)]
    return vec![powershell(), "-NoLogo".into(), "-Command".into(), format!("{line}\n{STATUS}")];
    #[cfg(not(windows))]
    vec![shell(), "-lc".into(), line.into()]
}

/// PowerShell ends with 1 for any program that failed: with the program's own status instead.
#[cfg(windows)]
const STATUS: &str = "if ($?) { exit 0 } elseif ($LASTEXITCODE) { exit $LASTEXITCODE } else { exit 1 }";

/// Whatever this process starts from here on hears Ctrl+C in its terminal: on Windows a program started in a group of
/// its own, as these are by the host, has it off, and hands that on to all it starts.
#[cfg(windows)]
pub fn hear_ctrl_c() {
    // SAFETY: no handler's given: only this process's own setting is changed.
    unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0) };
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
        let program = if cfg!(windows) { "cmd /c exit 5" } else { "sh -c 'exit 5'" };
        for (line, status) in [("exit 7", 7), (program, 5), ("echo done # said", 0)] {
            let argv = super::running(line);
            let ran = std::process::Command::new(&argv[0]).args(&argv[1..]).status().unwrap();
            assert_eq!(ran.code(), Some(status), "{line}");
            assert_eq!(super::login()[0], argv[0]);
        }
    }
}
