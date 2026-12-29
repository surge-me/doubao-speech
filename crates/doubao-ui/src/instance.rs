//! 单实例：`%APPDATA%\doubao-speech\ui.lock`（主实例 PID）+ `ui.show`（第二实例请求唤起主窗口）。
//!
//! `--smoke-render` 不参与单实例锁，可随时并行自检。

use std::io::Write;
use std::path::{Path, PathBuf};

/// 单实例锁的持有者：退出时删除 `ui.lock`（进程被强杀时由存活检测回收陈旧锁）。
pub struct InstanceGuard {
    lock_path: Option<PathBuf>,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if let Some(path) = &self.lock_path {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// 单实例判定结果。
pub enum InstanceRole {
    Primary(InstanceGuard),
    Secondary,
}

/// 普通启动入口：已是第二实例则写 `ui.show` 后退出 0，否则返回主实例锁守卫；`smoke` 为真时跳过。
pub fn instance_guard(smoke: bool) -> Option<InstanceGuard> {
    if smoke {
        return None;
    }
    match acquire_single_instance() {
        InstanceRole::Primary(guard) => Some(guard),
        InstanceRole::Secondary => {
            if signal_show() {
                println!("doubao-speech-ui: 已有实例在运行，已请求其显示主窗口");
            } else {
                eprintln!("doubao-speech-ui: 已有实例在运行，但写入 ui.show 信号失败");
            }
            std::process::exit(0);
        }
    }
}

/// 在 `%APPDATA%\doubao-speech` 下申请单实例锁。
pub fn acquire_single_instance() -> InstanceRole {
    match doubao_core::config::appdata_dir() {
        Some(dir) => acquire_single_instance_in(&dir),
        None => InstanceRole::Primary(InstanceGuard { lock_path: None }),
    }
}

/// 在指定目录申请单实例锁：新建 `ui.lock` 成功即主实例；已存在且持有者存活即第二实例；
/// 持有者已不存在则回收陈旧锁后重试。
pub fn acquire_single_instance_in(dir: &Path) -> InstanceRole {
    if let Err(e) = std::fs::create_dir_all(dir) {
        eprintln!(
            "doubao-speech-ui: 创建 {} 失败：{e}（跳过单实例检查）",
            dir.display()
        );
        return InstanceRole::Primary(InstanceGuard { lock_path: None });
    }
    let lock = dir.join("ui.lock");
    for _ in 0..3 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
        {
            Ok(mut file) => {
                let _ = writeln!(file, "{}", std::process::id());
                return InstanceRole::Primary(InstanceGuard {
                    lock_path: Some(lock),
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let holder = std::fs::read_to_string(&lock)
                    .ok()
                    .and_then(|text| text.trim().parse::<u32>().ok());
                if holder.is_some_and(process_alive) {
                    return InstanceRole::Secondary;
                }
                let _ = std::fs::remove_file(&lock);
            }
            Err(e) => {
                eprintln!(
                    "doubao-speech-ui: 写入 {} 失败：{e}（跳过单实例检查）",
                    lock.display()
                );
                return InstanceRole::Primary(InstanceGuard { lock_path: None });
            }
        }
    }
    InstanceRole::Secondary
}

/// 进程是否存活（Windows 用 `tasklist` 按 PID 过滤，非 Windows 查 `/proc` 或 `kill -0`）。
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let filter = format!("PID eq {pid}");
        match Command::new("tasklist")
            .args(["/FI", &filter, "/NH", "/FO", "CSV"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                text.contains(&format!("\"{pid}\""))
            }
            _ => false,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        Path::new("/proc").join(pid.to_string()).is_dir()
            || std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .status()
                .map(|status| status.success())
                .unwrap_or(false)
    }
}

/// 在指定目录写入 `ui.show` 信号。
pub fn signal_show_in(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    std::fs::write(dir.join("ui.show"), format!("{}\n", std::process::id())).is_ok()
}

/// 在指定目录消费 `ui.show` 信号：存在则删除并返回 `true`。
pub fn take_show_signal_in(dir: &Path) -> bool {
    let path = dir.join("ui.show");
    if !path.is_file() {
        return false;
    }
    let _ = std::fs::remove_file(&path);
    true
}

/// 第二实例写入 `%APPDATA%\doubao-speech\ui.show`。
pub fn signal_show() -> bool {
    doubao_core::config::appdata_dir().is_some_and(|dir| signal_show_in(&dir))
}

/// 主实例轮询：存在 `ui.show` 则删除并返回 `true`。
pub fn take_show_signal() -> bool {
    doubao_core::config::appdata_dir().is_some_and(|dir| take_show_signal_in(&dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "doubao-ui-instance-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    #[test]
    fn primary_creates_lock_and_drop_removes_it() {
        let dir = temp_dir("primary");
        let guard = match acquire_single_instance_in(&dir) {
            InstanceRole::Primary(guard) => guard,
            InstanceRole::Secondary => panic!("首次应为实例主"),
        };
        let lock = dir.join("ui.lock");
        assert!(lock.is_file());
        let text = std::fs::read_to_string(&lock).expect("读锁");
        assert_eq!(text.trim(), std::process::id().to_string());
        drop(guard);
        assert!(!lock.exists(), "主实例退出应删除锁");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn second_acquire_reports_secondary_while_holder_alive() {
        let dir = temp_dir("secondary");
        let _guard = match acquire_single_instance_in(&dir) {
            InstanceRole::Primary(guard) => guard,
            InstanceRole::Secondary => panic!("首次应为实例主"),
        };
        assert!(matches!(
            acquire_single_instance_in(&dir),
            InstanceRole::Secondary
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stale_lock_is_reclaimed() {
        let dir = temp_dir("stale");
        std::fs::write(dir.join("ui.lock"), "999999999\n").expect("写陈旧锁");
        let guard = match acquire_single_instance_in(&dir) {
            InstanceRole::Primary(guard) => guard,
            InstanceRole::Secondary => panic!("陈旧锁应被回收"),
        };
        let text = std::fs::read_to_string(dir.join("ui.lock")).expect("读锁");
        assert_eq!(text.trim(), std::process::id().to_string());
        drop(guard);
        assert!(!dir.join("ui.lock").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn show_signal_roundtrip() {
        let dir = temp_dir("show");
        assert!(!take_show_signal_in(&dir));
        assert!(signal_show_in(&dir));
        assert!(dir.join("ui.show").is_file());
        assert!(take_show_signal_in(&dir));
        assert!(!dir.join("ui.show").exists());
        assert!(!take_show_signal_in(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn process_alive_detects_self_and_rejects_zero() {
        assert!(process_alive(std::process::id()));
        assert!(!process_alive(0));
    }
}
