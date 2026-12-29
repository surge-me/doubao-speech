//! 系统剪贴板：`doubao-speech url --copy` 用（Windows 调 `clip.exe`，不弹窗口）。

use std::process::{Command, Stdio};

use crate::{CtlError, CtlResult};

/// 把文本写入系统剪贴板（Windows 用 `clip.exe`，不弹窗；其它平台报错）。
pub fn copy_to_clipboard(text: &str) -> CtlResult<()> {
    #[cfg(windows)]
    {
        use std::io::Write;
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = Command::new("clip")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| CtlError::Other(format!("调用 clip.exe 失败：{e}")))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .map_err(|e| CtlError::Other(format!("写入剪贴板失败：{e}")))?;
        }
        let status = child
            .wait()
            .map_err(|e| CtlError::Other(format!("等待 clip.exe 失败：{e}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(CtlError::Other(format!(
                "写入剪贴板失败：clip.exe 退出码 {:?}",
                status.code()
            )))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        Err(CtlError::Other(
            "当前平台不支持 --copy（仅 Windows）".to_string(),
        ))
    }
}
