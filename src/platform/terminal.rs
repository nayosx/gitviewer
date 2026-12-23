use std::fs;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::i18n::{self, t};
use crate::persistence::TerminalPreset;
use crate::platform::launcher::{parse_terminal_args, resolve_command_path};

#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

#[cfg(windows)]
fn resolve_powershell_path() -> Option<String> {
    resolve_command_path("pwsh.exe").or_else(|| resolve_command_path("powershell.exe"))
}

#[cfg(windows)]
fn resolve_git_bash_path() -> Option<String> {
    if let Some(p) = resolve_command_path("git-bash.exe") {
        return Some(p);
    }
    if let Some(git_exe) = resolve_command_path("git.exe") {
        if let Some(root) = Path::new(&git_exe).parent().and_then(|p| p.parent()) {
            let candidate = root.join("git-bash.exe");
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(base) = std::env::var(env_key) {
            let candidate = Path::new(&base).join("Git").join("git-bash.exe");
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    if let Ok(local_app) = std::env::var("LocalAppData") {
        let candidate = Path::new(&local_app)
            .join("Programs")
            .join("Git")
            .join("git-bash.exe");
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn resolve_macos_app(app_name: &str) -> Option<String> {
    let sys_app = format!("/Applications/{app_name}.app");
    if Path::new(&sys_app).exists() {
        return Some(sys_app);
    }
    if let Ok(home) = std::env::var("HOME") {
        let user_app = Path::new(&home)
            .join("Applications")
            .join(format!("{app_name}.app"));
        if user_app.exists() {
            return Some(user_app.to_string_lossy().into_owned());
        }
    }
    None
}

fn spawn_terminal_command(
    program: &str,
    args: &[String],
    target_path: &str,
    needs_new_console: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let low = program.to_ascii_lowercase();
        let mut cmd = if low.ends_with(".cmd") || low.ends_with(".bat") {
            let mut c = Command::new("cmd.exe");
            c.arg("/C").arg(program).args(args);
            c
        } else {
            let mut c = Command::new(program);
            c.args(args);
            c
        };
        cmd.current_dir(target_path);
        if needs_new_console {
            cmd.creation_flags(CREATE_NEW_CONSOLE);
        }
        cmd.spawn().map_err(|e| {
            if i18n::is_es() {
                format!("No se pudo abrir la terminal '{program}': {e}")
            } else {
                format!("Could not open terminal '{program}': {e}")
            }
        })?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = needs_new_console;
        Command::new(program)
            .args(args)
            .current_dir(target_path)
            .spawn()
            .map_err(|e| {
                if i18n::is_es() {
                    format!("No se pudo abrir la terminal '{program}': {e}")
                } else {
                    format!("Could not open terminal '{program}': {e}")
                }
            })?;
        Ok(())
    }
}

pub fn check_terminal_available(
    preset: TerminalPreset,
    custom_command: &str,
) -> Result<String, String> {
    match preset {
        TerminalPreset::None => Err(t(
            "La terminal externa está oculta.",
            "External terminal is hidden.",
        )
        .to_string()),
        TerminalPreset::Custom => {
            let cmd = custom_command.trim();
            if cmd.is_empty() {
                return Err(t(
                    "Ingresa un comando o ejecutable.",
                    "Enter a command or executable.",
                )
                .to_string());
            }
            resolve_command_path(cmd).ok_or_else(|| {
                if i18n::is_es() {
                    format!("No se encontró '{cmd}' en PATH o disco.")
                } else {
                    format!("'{cmd}' was not found in PATH or on disk.")
                }
            })
        }
        TerminalPreset::Kitty => {
            if let Some(p) = resolve_command_path("kitty") {
                return Ok(p);
            }
            #[cfg(target_os = "macos")]
            if let Some(app) = resolve_macos_app("kitty") {
                return Ok(app);
            }
            Err(t(
                "No se encontró 'kitty' en el sistema.",
                "'kitty' was not found on the system.",
            )
            .to_string())
        }
        TerminalPreset::Alacritty => {
            if let Some(p) = resolve_command_path("alacritty") {
                return Ok(p);
            }
            #[cfg(target_os = "macos")]
            if let Some(app) = resolve_macos_app("Alacritty") {
                return Ok(app);
            }
            Err(t(
                "No se encontró 'alacritty' en el sistema.",
                "'alacritty' was not found on the system.",
            )
            .to_string())
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Auto => resolve_command_path("wt.exe")
            .or_else(resolve_powershell_path)
            .or_else(|| resolve_command_path("cmd.exe"))
            .ok_or_else(|| {
                t(
                    "No se encontró ninguna terminal compatible en Windows.",
                    "No compatible terminal was found on Windows.",
                )
                .to_string()
            }),
        #[cfg(target_os = "windows")]
        TerminalPreset::WindowsTerminal => resolve_command_path("wt.exe").ok_or_else(|| {
            t(
                "No se encontró Windows Terminal ('wt.exe') en el sistema.",
                "Windows Terminal ('wt.exe') was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(target_os = "windows")]
        TerminalPreset::PowerShell => resolve_powershell_path().ok_or_else(|| {
            t(
                "No se encontró PowerShell ('pwsh.exe' / 'powershell.exe').",
                "PowerShell ('pwsh.exe' / 'powershell.exe') was not found.",
            )
            .to_string()
        }),
        #[cfg(target_os = "windows")]
        TerminalPreset::Cmd => resolve_command_path("cmd.exe").ok_or_else(|| {
            t(
                "No se encontró 'cmd.exe' en el sistema.",
                "'cmd.exe' was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(target_os = "windows")]
        TerminalPreset::GitBash => resolve_git_bash_path().ok_or_else(|| {
            t(
                "No se encontró 'git-bash.exe' en el sistema.",
                "'git-bash.exe' was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(target_os = "macos")]
        TerminalPreset::Auto | TerminalPreset::MacTerminal => {
            if resolve_command_path("open").is_some() {
                Ok("Terminal.app".to_string())
            } else {
                Err(t(
                    "No se encontró el comando 'open' en macOS.",
                    "The 'open' command was not found on macOS.",
                )
                .to_string())
            }
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::ITerm => resolve_macos_app("iTerm").ok_or_else(|| {
            t(
                "No se encontró iTerm2 en /Applications o ~/Applications.",
                "iTerm2 was not found in /Applications or ~/Applications.",
            )
            .to_string()
        }),
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Auto => {
            if let Ok(term_env) = std::env::var("TERMINAL") {
                let trimmed = term_env.trim();
                if !trimmed.is_empty() {
                    if let Some(resolved) = resolve_command_path(trimmed) {
                        return Ok(resolved);
                    }
                }
            }
            for candidate in [
                "x-terminal-emulator",
                "gnome-terminal",
                "konsole",
                "xfce4-terminal",
                "kitty",
                "alacritty",
                "wezterm",
                "ghostty",
                "xterm",
            ] {
                if let Some(resolved) = resolve_command_path(candidate) {
                    return Ok(resolved);
                }
            }
            Err(t(
                "No se encontró ninguna terminal compatible en el sistema.",
                "No compatible terminal was found on the system.",
            )
            .to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::GnomeTerminal => resolve_command_path("gnome-terminal").ok_or_else(|| {
            t(
                "No se encontró 'gnome-terminal' en el sistema.",
                "'gnome-terminal' was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Konsole => resolve_command_path("konsole").ok_or_else(|| {
            t(
                "No se encontró 'konsole' en el sistema.",
                "'konsole' was not found on the system.",
            )
            .to_string()
        }),
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::XfceTerminal => resolve_command_path("xfce4-terminal").ok_or_else(|| {
            t(
                "No se encontró 'xfce4-terminal' en el sistema.",
                "'xfce4-terminal' was not found on the system.",
            )
            .to_string()
        }),
        _ => Err(t(
            "Esta opción de terminal no corresponde al sistema operativo actual. Usa 'Automática' o 'Personalizada'.",
            "This terminal option does not match the current operating system. Use 'Automatic' or 'Custom'.",
        )
        .to_string()),
    }
}

pub fn open_in_terminal(
    preset: TerminalPreset,
    custom_command: &str,
    custom_args: &str,
    target_path: &str,
) -> Result<(), String> {
    if !Path::new(target_path).is_dir() {
        return Err(if i18n::is_es() {
            format!("La carpeta del proyecto no existe o no es accesible: {target_path}")
        } else {
            format!("The project folder does not exist or is not accessible: {target_path}")
        });
    }

    match preset {
        TerminalPreset::None => Err(t(
            "La terminal externa está desactivada en Configuración.",
            "External terminal is disabled in Settings.",
        )
        .to_string()),
        TerminalPreset::Custom => {
            let resolved = resolve_command_path(custom_command).ok_or_else(|| {
                if i18n::is_es() {
                    format!("No se encontró la terminal '{custom_command}' en el sistema.")
                } else {
                    format!("Terminal '{custom_command}' was not found on the system.")
                }
            })?;
            let args = parse_terminal_args(custom_args, target_path);
            spawn_terminal_command(&resolved, &args, target_path, true)
        }
        TerminalPreset::Kitty => {
            if let Some(resolved) = resolve_command_path("kitty") {
                let args = vec!["--directory".to_string(), target_path.to_string()];
                return spawn_terminal_command(&resolved, &args, target_path, false);
            }
            #[cfg(target_os = "macos")]
            if resolve_macos_app("kitty").is_some() {
                let args = vec![
                    "-a".to_string(),
                    "kitty".to_string(),
                    "--args".to_string(),
                    "--directory".to_string(),
                    target_path.to_string(),
                ];
                return spawn_terminal_command("open", &args, target_path, false);
            }
            Err(t(
                "No se encontró 'kitty' en el sistema.",
                "'kitty' was not found on the system.",
            )
            .to_string())
        }
        TerminalPreset::Alacritty => {
            if let Some(resolved) = resolve_command_path("alacritty") {
                let args = vec!["--working-directory".to_string(), target_path.to_string()];
                return spawn_terminal_command(&resolved, &args, target_path, false);
            }
            #[cfg(target_os = "macos")]
            if resolve_macos_app("Alacritty").is_some() {
                let args = vec![
                    "-a".to_string(),
                    "Alacritty".to_string(),
                    "--args".to_string(),
                    "--working-directory".to_string(),
                    target_path.to_string(),
                ];
                return spawn_terminal_command("open", &args, target_path, false);
            }
            Err(t(
                "No se encontró 'alacritty' en el sistema.",
                "'alacritty' was not found on the system.",
            )
            .to_string())
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Auto => {
            if let Some(wt) = resolve_command_path("wt.exe") {
                let args = vec!["-d".to_string(), target_path.to_string()];
                return spawn_terminal_command(&wt, &args, target_path, false);
            }
            if let Some(ps) = resolve_powershell_path() {
                return spawn_terminal_command(&ps, &[], target_path, true);
            }
            let cmd = resolve_command_path("cmd.exe").ok_or_else(|| {
                t(
                    "No se encontró ninguna terminal compatible en Windows.",
                    "No compatible terminal was found on Windows.",
                )
                .to_string()
            })?;
            spawn_terminal_command(&cmd, &[], target_path, true)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::WindowsTerminal => {
            let wt = resolve_command_path("wt.exe").ok_or_else(|| {
                t(
                    "No se encontró Windows Terminal ('wt.exe') en el sistema.",
                    "Windows Terminal ('wt.exe') was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec!["-d".to_string(), target_path.to_string()];
            spawn_terminal_command(&wt, &args, target_path, false)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::PowerShell => {
            let ps = resolve_powershell_path().ok_or_else(|| {
                t(
                    "No se encontró PowerShell ('pwsh.exe' / 'powershell.exe').",
                    "PowerShell ('pwsh.exe' / 'powershell.exe') was not found.",
                )
                .to_string()
            })?;
            spawn_terminal_command(&ps, &[], target_path, true)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Cmd => {
            let cmd = resolve_command_path("cmd.exe").ok_or_else(|| {
                t(
                    "No se encontró 'cmd.exe' en el sistema.",
                    "'cmd.exe' was not found on the system.",
                )
                .to_string()
            })?;
            spawn_terminal_command(&cmd, &[], target_path, true)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::GitBash => {
            let bash = resolve_git_bash_path().ok_or_else(|| {
                t(
                    "No se encontró 'git-bash.exe' en el sistema.",
                    "'git-bash.exe' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![format!("--cd={target_path}")];
            spawn_terminal_command(&bash, &args, target_path, false)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::Auto | TerminalPreset::MacTerminal => {
            let args = vec![
                "-a".to_string(),
                "Terminal".to_string(),
                target_path.to_string(),
            ];
            spawn_terminal_command("open", &args, target_path, false)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::ITerm => {
            if resolve_macos_app("iTerm").is_none() {
                return Err(t(
                    "No se encontró iTerm2 en /Applications o ~/Applications.",
                    "iTerm2 was not found in /Applications or ~/Applications.",
                )
                .to_string());
            }
            let args = vec![
                "-a".to_string(),
                "iTerm".to_string(),
                target_path.to_string(),
            ];
            spawn_terminal_command("open", &args, target_path, false)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Auto => {
            if let Ok(term_env) = std::env::var("TERMINAL") {
                let trimmed = term_env.trim();
                if !trimmed.is_empty() {
                    if let Some(resolved) = resolve_command_path(trimmed) {
                        return spawn_terminal_command(&resolved, &[], target_path, false);
                    }
                }
            }
            let candidates: [(&str, Vec<String>); 9] = [
                ("x-terminal-emulator", Vec::new()),
                (
                    "gnome-terminal",
                    vec![format!("--working-directory={target_path}")],
                ),
                (
                    "konsole",
                    vec!["--workdir".to_string(), target_path.to_string()],
                ),
                (
                    "xfce4-terminal",
                    vec![format!("--working-directory={target_path}")],
                ),
                (
                    "kitty",
                    vec!["--directory".to_string(), target_path.to_string()],
                ),
                (
                    "alacritty",
                    vec!["--working-directory".to_string(), target_path.to_string()],
                ),
                (
                    "wezterm",
                    vec![
                        "start".to_string(),
                        "--cwd".to_string(),
                        target_path.to_string(),
                    ],
                ),
                (
                    "ghostty",
                    vec![format!("--working-directory={target_path}")],
                ),
                ("xterm", Vec::new()),
            ];
            for (bin, args) in candidates {
                if let Some(resolved) = resolve_command_path(bin) {
                    return spawn_terminal_command(&resolved, &args, target_path, false);
                }
            }
            Err(t(
                "No se encontró ninguna terminal compatible en el sistema.",
                "No compatible terminal was found on the system.",
            )
            .to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::GnomeTerminal => {
            let resolved = resolve_command_path("gnome-terminal").ok_or_else(|| {
                t(
                    "No se encontró 'gnome-terminal' en el sistema.",
                    "'gnome-terminal' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![format!("--working-directory={target_path}")];
            spawn_terminal_command(&resolved, &args, target_path, false)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Konsole => {
            let resolved = resolve_command_path("konsole").ok_or_else(|| {
                t(
                    "No se encontró 'konsole' en el sistema.",
                    "'konsole' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec!["--workdir".to_string(), target_path.to_string()];
            spawn_terminal_command(&resolved, &args, target_path, false)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::XfceTerminal => {
            let resolved = resolve_command_path("xfce4-terminal").ok_or_else(|| {
                t(
                    "No se encontró 'xfce4-terminal' en el sistema.",
                    "'xfce4-terminal' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![format!("--working-directory={target_path}")];
            spawn_terminal_command(&resolved, &args, target_path, false)
        }
        _ => Err(t(
            "Esta opción de terminal no corresponde al sistema operativo actual. Usa 'Automática' o 'Personalizada'.",
            "This terminal option does not match the current operating system. Use 'Automatic' or 'Custom'.",
        )
        .to_string()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalCommandLaunchMode {
    ReadyToConfirm,
    ClipboardFallback,
}

pub(super) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };

        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(super) fn encode_powershell_encoded_command(script: &str) -> String {
    let utf16_le: Vec<u8> = script
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    encode_base64(&utf16_le)
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(super) fn build_powershell_confirm_script(command_text: &str) -> String {
    let cmd_b64 = encode_base64(command_text.as_bytes());
    let header = t(
        "Comando listo para probar (también copiado al portapapeles):",
        "Command ready to test (also copied to clipboard):",
    );
    let prompt = t(
        "Presiona [Enter] para ejecutar, [N] para cancelar (o escribe otro comando)",
        "Press [Enter] to run, [N] to cancel (or type another command)",
    );
    let canceled = t(
        "Cancelado. Puedes recuperarlo con la flecha arriba o Ctrl+V.",
        "Canceled. You can recall it with the Up arrow or Ctrl+V.",
    );
    format!(
        "$__cmd = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{cmd_b64}'))\n\
         try {{ [Microsoft.PowerShell.PSConsoleReadLine]::AddToHistory($__cmd) }} catch {{}}\n\
         Write-Host ''\n\
         Write-Host '{header}' -ForegroundColor Cyan\n\
         Write-Host ('  ' + $__cmd) -ForegroundColor Yellow\n\
         Write-Host ''\n\
         $__ans = Read-Host '{prompt}'\n\
         if ($null -eq $__ans -or $__ans.Trim() -eq '') {{\n\
             Invoke-Expression $__cmd\n\
         }} elseif ($__ans.Trim() -match '^(n|no|c|cancel|cancelar)$') {{\n\
             Write-Host '{canceled}' -ForegroundColor DarkGray\n\
         }} else {{\n\
             Invoke-Expression $__ans\n\
         }}"
    )
}

#[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
pub(super) fn build_bash_confirm_script(command_text: &str) -> String {
    let cmd_b64 = encode_base64(command_text.as_bytes());
    let header = t(
        "Comando listo para probar (también copiado al portapapeles):",
        "Command ready to test (also copied to clipboard):",
    );
    let prompt = t(
        "Presiona [Enter] para ejecutar o [N] para cancelar: ",
        "Press [Enter] to run or [N] to cancel: ",
    );
    let canceled = t("Cancelado.", "Canceled.");
    format!(
        "(\n\
         __cmd=$(printf '%s' '{cmd_b64}' | base64 -d 2>/dev/null || printf '%s' '{cmd_b64}' | base64 -D)\n\
         printf '\\n{header}\\n'\n\
         if [[ \"$__cmd\" != *$'\\n'* ]]; then\n\
             read -r -e -i \"$__cmd\" -p '$ ' __edited\n\
             if [[ -n \"${{__edited//[[:space:]]/}}\" ]]; then\n\
                 eval \"$__edited\"\n\
             fi\n\
         else\n\
             printf '  %s\\n\\n' \"$__cmd\"\n\
             read -r -p '{prompt}' __ans\n\
             __ans_low=$(printf '%s' \"$__ans\" | tr '[:upper:]' '[:lower:]')\n\
             case \"$__ans_low\" in\n\
                 n|no|c|cancel|cancelar) printf '{canceled}\\n' ;;\n\
                 *) eval \"$__cmd\" ;;\n\
             esac\n\
         fi\n\
         );\n\
         exec bash -i"
    )
}

#[cfg(target_os = "macos")]
fn create_macos_confirm_command_file(
    target_path: &str,
    command_text: &str,
) -> Result<std::path::PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let script_path = std::env::temp_dir().join(format!(
        "gitviewer_shortcut_{}_{}.command",
        std::process::id(),
        nanos
    ));
    let dir_b64 = encode_base64(target_path.as_bytes());
    let cmd_b64 = encode_base64(command_text.as_bytes());
    let header = t(
        "Comando listo para probar (también copiado al portapapeles):",
        "Command ready to test (also copied to clipboard):",
    );
    let prompt = t(
        "Presiona [Enter] para ejecutar o [N] para cancelar: ",
        "Press [Enter] to run or [N] to cancel: ",
    );
    let canceled = t("Cancelado.", "Canceled.");
    let script = format!(
        "#!/bin/zsh\n\
         rm -f -- \"$0\"\n\
         __dir=$(printf '%s' '{dir_b64}' | base64 -D 2>/dev/null || printf '%s' '{dir_b64}' | base64 -d)\n\
         cd -- \"$__dir\" || exit 1\n\
         (\n\
         __cmd=$(printf '%s' '{cmd_b64}' | base64 -D 2>/dev/null || printf '%s' '{cmd_b64}' | base64 -d)\n\
         printf '\\n{header}\\n'\n\
         if [[ \"$__cmd\" != *$'\\n'* ]]; then\n\
             __edited=\"$__cmd\"\n\
             vared -p '%~ %# ' __edited\n\
             if [[ -n \"${{__edited//[[:space:]]/}}\" ]]; then\n\
                 eval \"$__edited\"\n\
             fi\n\
         else\n\
             printf '  %s\\n\\n' \"$__cmd\"\n\
             printf '{prompt}'\n\
             read -r __ans\n\
             case \"${{__ans:l}}\" in\n\
                 n|no|c|cancel|cancelar) printf '{canceled}\\n' ;;\n\
                 *) eval \"$__cmd\" ;;\n\
             esac\n\
         fi\n\
         )\n\
         exec \"${{SHELL:-/bin/zsh}}\" -i\n"
    );
    fs::write(&script_path, script).map_err(|e| {
        format!(
            "{}: {e}",
            t(
                "No se pudo preparar el script temporal de terminal",
                "Could not prepare temporary terminal script",
            )
        )
    })?;
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o700)).map_err(|e| {
        format!(
            "{}: {e}",
            t(
                "No se pudo asignar permisos al script temporal",
                "Could not set permissions on temporary script",
            )
        )
    })?;
    Ok(script_path)
}

pub fn open_in_terminal_with_command(
    preset: TerminalPreset,
    custom_command: &str,
    custom_args: &str,
    target_path: &str,
    command_text: &str,
) -> Result<TerminalCommandLaunchMode, String> {
    if !Path::new(target_path).is_dir() {
        return Err(if i18n::is_es() {
            format!("La carpeta del proyecto no existe o no es accesible: {target_path}")
        } else {
            format!("The project folder does not exist or is not accessible: {target_path}")
        });
    }
    let trimmed_cmd = command_text.trim();
    if trimmed_cmd.is_empty() {
        return Err(t(
            "El comando del atajo está vacío.",
            "The shortcut command is empty.",
        )
        .to_string());
    }

    match preset {
        TerminalPreset::None => Err(t(
            "La terminal externa está desactivada en Configuración.",
            "External terminal is disabled in Settings.",
        )
        .to_string()),
        TerminalPreset::Custom => {
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Auto => {
            let ps_opt = resolve_powershell_path();
            if let (Some(wt), Some(ps)) = (resolve_command_path("wt.exe"), ps_opt.as_ref()) {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "-d".to_string(),
                    target_path.to_string(),
                    "--".to_string(),
                    ps.clone(),
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&wt, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            if let Some(ps) = ps_opt {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&ps, &args, target_path, true)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::WindowsTerminal => {
            let wt = resolve_command_path("wt.exe").ok_or_else(|| {
                t(
                    "No se encontró Windows Terminal ('wt.exe') en el sistema.",
                    "Windows Terminal ('wt.exe') was not found on the system.",
                )
                .to_string()
            })?;
            if let Some(ps) = resolve_powershell_path() {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "-d".to_string(),
                    target_path.to_string(),
                    "--".to_string(),
                    ps,
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&wt, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::PowerShell => {
            let ps = resolve_powershell_path().ok_or_else(|| {
                t(
                    "No se encontró PowerShell ('pwsh.exe' / 'powershell.exe').",
                    "PowerShell ('pwsh.exe' / 'powershell.exe') was not found.",
                )
                .to_string()
            })?;
            let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
            let args = vec![
                "-NoLogo".to_string(),
                "-NoExit".to_string(),
                "-EncodedCommand".to_string(),
                encoded,
            ];
            spawn_terminal_command(&ps, &args, target_path, true)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::GitBash => {
            let bash = resolve_git_bash_path().ok_or_else(|| {
                t(
                    "No se encontró 'git-bash.exe' en el sistema.",
                    "'git-bash.exe' was not found on the system.",
                )
                .to_string()
            })?;
            let script = build_bash_confirm_script(trimmed_cmd);
            let args = vec![format!("--cd={target_path}"), "-c".to_string(), script];
            spawn_terminal_command(&bash, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Cmd => {
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Kitty => {
            let kitty = resolve_command_path("kitty").ok_or_else(|| {
                t(
                    "No se encontró 'kitty' en el sistema.",
                    "'kitty' was not found on the system.",
                )
                .to_string()
            })?;
            if let Some(ps) = resolve_powershell_path() {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "--directory".to_string(),
                    target_path.to_string(),
                    ps,
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&kitty, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "windows")]
        TerminalPreset::Alacritty => {
            let alacritty = resolve_command_path("alacritty").ok_or_else(|| {
                t(
                    "No se encontró 'alacritty' en el sistema.",
                    "'alacritty' was not found on the system.",
                )
                .to_string()
            })?;
            if let Some(ps) = resolve_powershell_path() {
                let encoded = encode_powershell_encoded_command(&build_powershell_confirm_script(trimmed_cmd));
                let args = vec![
                    "--working-directory".to_string(),
                    target_path.to_string(),
                    "-e".to_string(),
                    ps,
                    "-NoLogo".to_string(),
                    "-NoExit".to_string(),
                    "-EncodedCommand".to_string(),
                    encoded,
                ];
                spawn_terminal_command(&alacritty, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            open_in_terminal(preset, custom_command, custom_args, target_path)?;
            Ok(TerminalCommandLaunchMode::ClipboardFallback)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::Auto | TerminalPreset::MacTerminal => {
            let script_path = create_macos_confirm_command_file(target_path, trimmed_cmd)?;
            let args = vec![
                "-a".to_string(),
                "Terminal".to_string(),
                script_path.to_string_lossy().into_owned(),
            ];
            spawn_terminal_command("open", &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::ITerm => {
            if resolve_macos_app("iTerm").is_none() {
                return Err(t(
                    "No se encontró iTerm2 en /Applications o ~/Applications.",
                    "iTerm2 was not found in /Applications or ~/Applications.",
                )
                .to_string());
            }
            let script_path = create_macos_confirm_command_file(target_path, trimmed_cmd)?;
            let args = vec![
                "-a".to_string(),
                "iTerm".to_string(),
                script_path.to_string_lossy().into_owned(),
            ];
            spawn_terminal_command("open", &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::Kitty => {
            let script_path = create_macos_confirm_command_file(target_path, trimmed_cmd)?;
            let script_str = script_path.to_string_lossy().into_owned();
            if let Some(resolved) = resolve_command_path("kitty") {
                let args = vec![
                    "--directory".to_string(),
                    target_path.to_string(),
                    "/bin/zsh".to_string(),
                    script_str,
                ];
                spawn_terminal_command(&resolved, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            if resolve_macos_app("kitty").is_some() {
                let args = vec![
                    "-a".to_string(),
                    "kitty".to_string(),
                    "--args".to_string(),
                    "--directory".to_string(),
                    target_path.to_string(),
                    "/bin/zsh".to_string(),
                    script_str,
                ];
                spawn_terminal_command("open", &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            let _ = fs::remove_file(&script_path);
            Err(t(
                "No se encontró 'kitty' en el sistema.",
                "'kitty' was not found on the system.",
            )
            .to_string())
        }
        #[cfg(target_os = "macos")]
        TerminalPreset::Alacritty => {
            let script_path = create_macos_confirm_command_file(target_path, trimmed_cmd)?;
            let script_str = script_path.to_string_lossy().into_owned();
            if let Some(resolved) = resolve_command_path("alacritty") {
                let args = vec![
                    "--working-directory".to_string(),
                    target_path.to_string(),
                    "-e".to_string(),
                    "/bin/zsh".to_string(),
                    script_str,
                ];
                spawn_terminal_command(&resolved, &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            if resolve_macos_app("Alacritty").is_some() {
                let args = vec![
                    "-a".to_string(),
                    "Alacritty".to_string(),
                    "--args".to_string(),
                    "--working-directory".to_string(),
                    target_path.to_string(),
                    "-e".to_string(),
                    "/bin/zsh".to_string(),
                    script_str,
                ];
                spawn_terminal_command("open", &args, target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
            }
            let _ = fs::remove_file(&script_path);
            Err(t(
                "No se encontró 'alacritty' en el sistema.",
                "'alacritty' was not found on the system.",
            )
            .to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Auto => {
            if let Ok(term_env) = std::env::var("TERMINAL") {
                let trimmed = term_env.trim();
                if !trimmed.is_empty() && resolve_command_path(trimmed).is_some() {
                    open_in_terminal(preset, custom_command, custom_args, target_path)?;
                    return Ok(TerminalCommandLaunchMode::ClipboardFallback);
                }
            }
            let bash_script = build_bash_confirm_script(trimmed_cmd);
            let candidates: [(&str, Vec<String>); 8] = [
                (
                    "gnome-terminal",
                    vec![
                        format!("--working-directory={target_path}"),
                        "--".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "konsole",
                    vec![
                        "--workdir".to_string(),
                        target_path.to_string(),
                        "-e".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "xfce4-terminal",
                    vec![
                        format!("--working-directory={target_path}"),
                        "-x".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "kitty",
                    vec![
                        "--directory".to_string(),
                        target_path.to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "alacritty",
                    vec![
                        "--working-directory".to_string(),
                        target_path.to_string(),
                        "-e".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "wezterm",
                    vec![
                        "start".to_string(),
                        "--cwd".to_string(),
                        target_path.to_string(),
                        "--".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "ghostty",
                    vec![
                        format!("--working-directory={target_path}"),
                        "-e".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script.clone(),
                    ],
                ),
                (
                    "xterm",
                    vec![
                        "-e".to_string(),
                        "bash".to_string(),
                        "-c".to_string(),
                        bash_script,
                    ],
                ),
            ];
            for (bin, args) in candidates {
                if let Some(resolved) = resolve_command_path(bin) {
                    spawn_terminal_command(&resolved, &args, target_path, false)?;
                    return Ok(TerminalCommandLaunchMode::ReadyToConfirm);
                }
            }
            if let Some(resolved) = resolve_command_path("x-terminal-emulator") {
                spawn_terminal_command(&resolved, &[], target_path, false)?;
                return Ok(TerminalCommandLaunchMode::ClipboardFallback);
            }
            Err(t(
                "No se encontró ninguna terminal compatible en el sistema.",
                "No compatible terminal was found on the system.",
            )
            .to_string())
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::GnomeTerminal => {
            let resolved = resolve_command_path("gnome-terminal").ok_or_else(|| {
                t(
                    "No se encontró 'gnome-terminal' en el sistema.",
                    "'gnome-terminal' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                format!("--working-directory={target_path}"),
                "--".to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Konsole => {
            let resolved = resolve_command_path("konsole").ok_or_else(|| {
                t(
                    "No se encontró 'konsole' en el sistema.",
                    "'konsole' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                "--workdir".to_string(),
                target_path.to_string(),
                "-e".to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::XfceTerminal => {
            let resolved = resolve_command_path("xfce4-terminal").ok_or_else(|| {
                t(
                    "No se encontró 'xfce4-terminal' en el sistema.",
                    "'xfce4-terminal' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                format!("--working-directory={target_path}"),
                "-x".to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Kitty => {
            let resolved = resolve_command_path("kitty").ok_or_else(|| {
                t(
                    "No se encontró 'kitty' en el sistema.",
                    "'kitty' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                "--directory".to_string(),
                target_path.to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        TerminalPreset::Alacritty => {
            let resolved = resolve_command_path("alacritty").ok_or_else(|| {
                t(
                    "No se encontró 'alacritty' en el sistema.",
                    "'alacritty' was not found on the system.",
                )
                .to_string()
            })?;
            let args = vec![
                "--working-directory".to_string(),
                target_path.to_string(),
                "-e".to_string(),
                "bash".to_string(),
                "-c".to_string(),
                build_bash_confirm_script(trimmed_cmd),
            ];
            spawn_terminal_command(&resolved, &args, target_path, false)?;
            Ok(TerminalCommandLaunchMode::ReadyToConfirm)
        }
        _ => Err(t(
            "Esta opción de terminal no corresponde al sistema operativo actual. Usa 'Automática' o 'Personalizada'.",
            "This terminal option does not match the current operating system. Use 'Automatic' or 'Custom'.",
        )
        .to_string()),
    }
}
