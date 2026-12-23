use std::fs;

use crate::persistence::TerminalPreset;
use crate::platform::launcher::{parse_editor_args, parse_terminal_args};
use crate::platform::terminal::{
    build_bash_confirm_script, build_powershell_confirm_script, encode_base64,
    encode_powershell_encoded_command, open_in_terminal,
};

#[test]
fn parses_editor_args_with_quotes_and_placeholder() {
    let args = parse_editor_args("--reuse-window \"{path}\"", r"C:\My Projects\repo");
    assert_eq!(args, vec!["--reuse-window", r"C:\My Projects\repo"]);

    let appended = parse_editor_args("-n", r"C:\My Projects\repo");
    assert_eq!(appended, vec!["-n", r"C:\My Projects\repo"]);
}

#[test]
fn parses_terminal_args_without_forcing_path() {
    assert!(parse_terminal_args("", r"C:\My Projects\repo").is_empty());
    assert_eq!(
        parse_terminal_args("-d \"{path}\"", r"C:\My Projects\repo"),
        vec!["-d", r"C:\My Projects\repo"]
    );
    assert_eq!(
        parse_terminal_args("--login", r"C:\My Projects\repo"),
        vec!["--login"]
    );
}

#[test]
fn open_in_terminal_rejects_missing_directory() {
    let missing = std::env::temp_dir().join("git_diff_ui_nonexistent_terminal_dir_999999");
    let _ = fs::remove_dir_all(&missing);
    let res = open_in_terminal(TerminalPreset::Auto, "", "", &missing.to_string_lossy());
    assert!(res.is_err());
}

#[test]
fn base64_and_terminal_confirm_scripts_are_safe() {
    assert_eq!(encode_base64(b""), "");
    assert_eq!(encode_base64(b"f"), "Zg==");
    assert_eq!(encode_base64(b"fo"), "Zm8=");
    assert_eq!(encode_base64(b"foo"), "Zm9v");
    assert_eq!(encode_base64(b"git status"), "Z2l0IHN0YXR1cw==");

    let tricky_cmd = "git log --grep=\"árbol\" --format='%h %s' | head -n 5 && echo $PATH";
    let expected_b64 = encode_base64(tricky_cmd.as_bytes());

    let ps_script = build_powershell_confirm_script(tricky_cmd);
    assert!(ps_script.contains(&expected_b64));
    assert!(!ps_script.contains(tricky_cmd));
    assert!(ps_script.contains("Read-Host"));

    let ps_encoded = encode_powershell_encoded_command(ps_script.as_str());
    assert!(!ps_encoded.is_empty());
    assert!(
        ps_encoded
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
    );

    let bash_script = build_bash_confirm_script(tricky_cmd);
    assert!(bash_script.contains(&expected_b64));
    assert!(!bash_script.contains(tricky_cmd));
    assert!(bash_script.contains("read -r -e -i"));
    assert!(bash_script.contains("exec bash -i"));
}
