//! 后台拉起与调用方脱钩的服务进程（Windows 走 PowerShell `Start-Process`，避免句柄继承）。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::{CtlError, CtlResult};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;

/// 拉起一个与调用方脱钩的服务进程，返回其 PID。
///
/// Windows 上不能直接用 `CreateProcess` 系（`Command::spawn`）：Rust 标准库以 `bInheritHandles=TRUE`
/// 创建子进程，子进程会继承调用方（如 `subprocess.run(capture_output=True)`、`$(doubao-speech start)`）
/// 的 stdout/stderr 管道写端，调用方要等到服务进程退出才能读到 EOF，`start` 表现为挂起。
/// 这里改走 PowerShell `Start-Process`（ShellExecuteEx，不继承调用方句柄）；PowerShell 不可用时退回直接启动。
#[cfg(windows)]
pub(crate) fn spawn_detached(exe: &Path, args: &[String]) -> CtlResult<u32> {
    match spawn_via_powershell(exe, args) {
        Ok(pid) => Ok(pid),
        Err(ps_err) => spawn_direct(exe, args).map_err(|direct_err| {
            CtlError::Other(format!(
                "启动 {} 失败：PowerShell 方式：{ps_err}；直接启动：{direct_err}",
                exe.display()
            ))
        }),
    }
}

/// 非 Windows：直接 spawn（无句柄继承问题）。
#[cfg(not(windows))]
pub(crate) fn spawn_detached(exe: &Path, args: &[String]) -> CtlResult<u32> {
    spawn_direct(exe, args)
        .map_err(|e| CtlError::Other(format!("启动 {} 失败：{e}", exe.display())))
}

/// 直接 spawn 子进程（stdin/stdout/stderr 接 NUL；Windows 另加 DETACHED_PROCESS）。
fn spawn_direct(exe: &Path, args: &[String]) -> std::result::Result<u32, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS);
    }
    let child = cmd.spawn().map_err(|e| e.to_string())?;
    Ok(child.id())
}

/// 通过 PowerShell `Start-Process -PassThru` 启动并取回 PID（stdout 只输出 PID 一行）。
#[cfg(windows)]
fn spawn_via_powershell(exe: &Path, args: &[String]) -> std::result::Result<u32, String> {
    let script = powershell_start_script(exe, args);
    let mut last_err = String::new();
    for candidate in powershell_candidates() {
        let mut cmd = Command::new(&candidate);
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", script.as_str()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        match cmd.output() {
            Ok(out) if out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                match parse_pid(&stdout) {
                    Some(pid) => return Ok(pid),
                    None => {
                        last_err = format!("未返回 PID（stdout={:?}）", stdout.trim());
                    }
                }
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                last_err = format!(
                    "退出码 {:?}：{}",
                    out.status.code(),
                    stderr.trim().chars().take(300).collect::<String>()
                );
            }
            Err(e) => last_err = format!("执行失败：{e}"),
        }
    }
    Err(last_err)
}

/// PowerShell 可执行文件候选：PATH 里的 `powershell.exe`，其次 `%SystemRoot%` 下的系统自带副本。
#[cfg(windows)]
fn powershell_candidates() -> Vec<PathBuf> {
    let mut out = vec![PathBuf::from("powershell.exe")];
    if let Some(root) = std::env::var_os("SystemRoot") {
        out.push(
            PathBuf::from(root)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe"),
        );
    }
    out
}

/// PowerShell 单引号字面量（内部 `'` 写成 `''`）。
#[cfg(windows)]
fn powershell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// `Start-Process -ArgumentList` 元素：含空白或引号的参数先按 Windows 命令行规则包成双引号，再做 PS 字面量转义。
#[cfg(windows)]
fn powershell_argument(value: &str) -> String {
    if value.is_empty() || value.contains([' ', '\t', '"']) {
        powershell_quote(&format!("\"{}\"", value.replace('"', "\\\"")))
    } else {
        powershell_quote(value)
    }
}

/// 生成 `Start-Process` 脚本：隐藏窗口启动、回显 PID。
#[cfg(windows)]
fn powershell_start_script(exe: &Path, args: &[String]) -> String {
    let exe_literal = powershell_quote(&exe.to_string_lossy());
    let arg_part = if args.is_empty() {
        String::new()
    } else {
        let list = args
            .iter()
            .map(|arg| powershell_argument(arg))
            .collect::<Vec<_>>()
            .join(",");
        format!(" -ArgumentList {list}")
    };
    format!(
        "$ErrorActionPreference = 'Stop'; \
         $p = Start-Process -FilePath {exe_literal}{arg_part} -WindowStyle Hidden -PassThru; \
         Write-Output $p.Id"
    )
}

/// 从 PowerShell stdout 取 PID：取最后一个非空行并解析为 u32。
#[cfg(windows)]
fn parse_pid(stdout: &str) -> Option<u32> {
    stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .and_then(|line| line.parse::<u32>().ok())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn powershell_quote_doubles_single_quotes() {
        assert_eq!(powershell_quote(r"a b\x.toml"), r"'a b\x.toml'");
        assert_eq!(powershell_quote("it's"), "'it''s'");
    }

    #[test]
    fn powershell_argument_quotes_whitespace_only() {
        assert_eq!(powershell_argument("--port"), "'--port'");
        assert_eq!(powershell_argument("18765"), "'18765'");
        assert_eq!(
            powershell_argument(r"Program Files\x.toml"),
            r#"'"Program Files\x.toml"'"#
        );
        assert_eq!(powershell_argument(""), r#"'""'"#);
    }

    #[test]
    fn powershell_start_script_contains_exe_args_and_pid() {
        let args = vec![
            "--config".to_string(),
            r"Users\a b\config.toml".to_string(),
            "--port".to_string(),
            "18765".to_string(),
        ];
        let script = powershell_start_script(Path::new(r"bin\doubao-server.exe"), &args);
        assert!(script.contains(r"-FilePath 'bin\doubao-server.exe'"));
        assert!(
            script
                .contains(r#"-ArgumentList '--config','"Users\a b\config.toml"','--port','18765'"#)
        );
        assert!(script.contains("-WindowStyle Hidden -PassThru"));
        assert!(script.contains("Write-Output $p.Id"));
        let empty = powershell_start_script(Path::new("x.exe"), &[]);
        assert!(!empty.contains("-ArgumentList"));
    }

    #[test]
    fn parse_pid_takes_last_non_empty_line() {
        assert_eq!(parse_pid("1234\r\n"), Some(1234));
        assert_eq!(parse_pid("warn\n5678\n\n"), Some(5678));
        assert_eq!(parse_pid("  42  "), Some(42));
        assert_eq!(parse_pid(""), None);
        assert_eq!(parse_pid("not-a-pid"), None);
        assert_eq!(parse_pid("-5"), None);
    }
}
