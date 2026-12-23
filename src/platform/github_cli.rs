use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::platform::launcher::apply_macos_path;

/// Returns the active github.com account reported by gh, without exposing tokens.
pub(crate) fn active_account() -> Result<String, ()> {
    let executable = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .map(|home| home.join("apps").join("gh"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| "gh".into());
    let mut command = Command::new(executable);
    command
        .args([
            "auth",
            "status",
            "--hostname",
            "github.com",
            "--active",
            "--no-refresh",
            "--json",
            "hosts",
            "--jq",
            ".hosts.\"github.com\"[] | select(.active) | .login",
        ])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    apply_macos_path(&mut command);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(super::launcher::CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|_| ())?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < Duration::from_secs(8) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(());
            }
        }
    }
    let output = child.wait_with_output().map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    parse_account(&output.stdout).ok_or(())
}

fn parse_account(output: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(output).ok()?.trim();
    if name.is_empty()
        || name.len() > 100
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'[' | b']'))
    {
        return None;
    }
    Some(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::parse_account;

    #[test]
    fn accepts_only_one_account_name() {
        assert_eq!(parse_account(b"octo-user\n"), Some("octo-user".into()));
        assert_eq!(parse_account(b"octo_user\n"), Some("octo_user".into()));
        assert_eq!(parse_account(b"app[bot]\n"), Some("app[bot]".into()));
        assert_eq!(parse_account(b""), None);
        assert_eq!(parse_account(b"one\ntwo\n"), None);
        assert_eq!(parse_account(b"token: secret"), None);
    }
}
