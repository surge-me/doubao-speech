//! 服务生命周期与健康检查（CLI 与 UI 共用）。

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use doubao_core::client::Transcription;
use doubao_core::config::BridgeConfig;

use crate::spawn::spawn_detached;
use crate::{CtlError, CtlResult};

/// 健康检查超时（连接/读/写各 1 秒）。
const HEALTH_TIMEOUT: Duration = Duration::from_secs(1);
/// 启动后等待 `/health` 的最长时间。
const START_WAIT: Duration = Duration::from_secs(8);
/// 启动轮询间隔。
const POLL_INTERVAL: Duration = Duration::from_millis(200);
/// 健康响应读取上限（字节）。
const MAX_HEALTH_BYTES: usize = 64 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 服务状态快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceStatus {
    /// 进程存活（PID 文件指向的进程存在）。
    pub running: bool,
    /// PID 文件中的进程号。
    pub pid: Option<u32>,
    /// `GET /health` 是否成功。
    pub health: bool,
    /// 监听端口。
    pub port: u16,
    /// 对外的 base_url。
    pub base_url: String,
}

/// 运行目录：`<配置目录>/../run`（词法归一化）。
pub fn run_dir(config_path: &Path) -> PathBuf {
    let base = config_path.parent().unwrap_or_else(|| Path::new(""));
    normalize_lexical(&base.join("..").join("run"))
}

/// PID 文件：`<run_dir>/doubao-server.pid`。
pub fn pid_file(config_path: &Path) -> PathBuf {
    run_dir(config_path).join("doubao-server.pid")
}

/// 词法归一化 `..`/`.`，不访问文件系统。
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else if !matches!(
                    out.components().next_back(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 轻量 HTTP 健康检查：`GET {base_url}/health` 返回 200 且含 `"ok":true`。
pub fn health(base_url: &str) -> bool {
    let Some((host, port)) = parse_http_base_url(base_url) else {
        return false;
    };
    let Ok(mut stream) = connect_with_timeout(&host, port, HEALTH_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(HEALTH_TIMEOUT));
    let _ = stream.set_write_timeout(Some(HEALTH_TIMEOUT));
    let host_header = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let request = format!(
        "GET /health HTTP/1.1\r\nHost: {host_header}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() >= MAX_HEALTH_BYTES {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    parse_health_response(&text)
}

/// 解析 `http://host:port[/...]`（只支持明文 http），返回 (host, port)。
fn parse_http_base_url(base_url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = base_url.trim().split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return None;
    }
    if let Some(bracketed) = authority.strip_prefix('[') {
        let (host, after) = bracketed.split_once(']')?;
        if host.is_empty() {
            return None;
        }
        let port = match after {
            "" => 80,
            _ => after.strip_prefix(':')?.parse::<u16>().ok()?,
        };
        return Some((host.to_string(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => {
            if host.is_empty() {
                return None;
            }
            Some((host.to_string(), port.parse::<u16>().ok()?))
        }
        None => Some((authority.to_string(), 80)),
    }
}

/// 解析健康检查响应：状态行 200 且响应体 `ok == true`（或字面含 `"ok":true`）。
fn parse_health_response(raw: &str) -> bool {
    let (head, body) = raw
        .split_once("\r\n\r\n")
        .or_else(|| raw.split_once("\n\n"))
        .unwrap_or((raw, ""));
    let status_ok = head.lines().next().is_some_and(|line| {
        let mut parts = line.split_whitespace();
        let version = parts.next().unwrap_or("");
        let code = parts.next().unwrap_or("");
        version.starts_with("HTTP/") && code == "200"
    });
    if !status_ok {
        return false;
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body.trim())
        && value.get("ok").and_then(serde_json::Value::as_bool) == Some(true)
    {
        return true;
    }
    body.contains("\"ok\":true")
}

/// 带总时限的连接（逐个解析地址尝试）。
fn connect_with_timeout(host: &str, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    let addrs = (host, port).to_socket_addrs()?;
    let deadline = Instant::now() + timeout;
    let mut last_err: Option<std::io::Error> = None;
    for addr in addrs {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match TcpStream::connect_timeout(&addr, remaining) {
            Ok(stream) => return Ok(stream),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::TimedOut, "连接超时")))
}

/// 查询服务状态（读 PID 文件 + 判进程存活 + /health）。
///
/// PID 文件第一行是进程号、第二行是启动时的实际端口（`start --port` 临时覆盖时也记录）；
/// 进程存活时以记录端口为准，否则用配置端口。
pub fn service_status(config_path: &Path, cfg: &BridgeConfig) -> ServiceStatus {
    let entry = read_pid_entry(&pid_file(config_path));
    let pid = entry.as_ref().map(|(pid, _)| *pid);
    let running = pid.is_some_and(process_alive);
    let port = if running {
        entry.and_then(|(_, port)| port).unwrap_or(cfg.port)
    } else {
        cfg.port
    };
    let base_url = format!("http://{}:{port}", cfg.host);
    let health_ok = health(&base_url);
    ServiceStatus {
        running,
        pid,
        health: health_ok,
        port,
        base_url,
    }
}

/// 从 PID 文件读取进程号（第一行；文件缺失/内容非法返回 None）。
fn read_pid(path: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().next()?.trim().parse::<u32>().ok()
}

/// 从 PID 文件读取（进程号, 可选端口）：第一行进程号，第二行端口。
fn read_pid_entry(path: &Path) -> Option<(u32, Option<u16>)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    let pid = lines.next()?.trim().parse::<u32>().ok()?;
    let port = lines
        .next()
        .and_then(|line| line.trim().parse::<u16>().ok());
    Some((pid, port))
}

/// 后台拉起 `doubao-server`（detached，写 PID 文件），等待 /health 通过（最多 8 秒）。
pub fn start_service(config_path: &Path, cfg: &BridgeConfig) -> CtlResult<ServiceStatus> {
    let status = service_status(config_path, cfg);
    if status.health {
        return Ok(status);
    }
    let log_path = cfg.log_path(config_path);
    if status.running {
        return Err(CtlError::Other(format!(
            "已有进程在运行（pid {}），但 {}/health 不可达；请先 stop 或检查日志 {}",
            status.pid.unwrap_or(0),
            status.base_url,
            log_path.display()
        )));
    }
    let exe = server_binary();
    if !exe.is_file() {
        return Err(CtlError::Other(format!(
            "找不到 doubao-server 可执行文件：{}（先 cargo build --workspace）",
            exe.display()
        )));
    }
    let abs_config = absolutize(config_path);
    let args = vec![
        "--config".to_string(),
        abs_config.to_string_lossy().into_owned(),
        "--host".to_string(),
        cfg.host.clone(),
        "--port".to_string(),
        cfg.port.to_string(),
    ];
    let pid = spawn_detached(&exe, &args)?;
    let pid_path = pid_file(config_path);
    if let Some(dir) = pid_path.parent()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        let _ = kill_pid(pid);
        return Err(CtlError::Other(format!(
            "创建运行目录失败 {}：{e}",
            dir.display()
        )));
    }
    if let Err(e) = std::fs::write(&pid_path, format!("{pid}\n{}\n", cfg.port)) {
        let _ = kill_pid(pid);
        return Err(CtlError::Other(format!(
            "写入 PID 文件失败 {}：{e}",
            pid_path.display()
        )));
    }
    let base_url = cfg.base_url();
    let deadline = Instant::now() + START_WAIT;
    loop {
        if health(&base_url) {
            return Ok(service_status(config_path, cfg));
        }
        if !process_alive(pid) {
            let _ = std::fs::remove_file(&pid_path);
            return Err(CtlError::Other(format!(
                "doubao-server 启动后提前退出（pid {pid}）；请查看日志 {}",
                log_path.display()
            )));
        }
        if Instant::now() >= deadline {
            let _ = kill_pid(pid);
            let _ = std::fs::remove_file(&pid_path);
            return Err(CtlError::Other(format!(
                "等待 {base_url}/health 超时（8 秒）；请查看日志 {}",
                log_path.display()
            )));
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// 停止服务：读 PID 文件并结束进程（Windows 用 taskkill /PID <pid> /F），清理 PID 文件。
///
/// 返回是否真的停了一个进程（无 PID 文件或进程已不存在返回 `Ok(false)`）。
pub fn stop_service(config_path: &Path, _cfg: &BridgeConfig) -> CtlResult<bool> {
    let pid_path = pid_file(config_path);
    if !pid_path.is_file() {
        return Ok(false);
    }
    let text = std::fs::read_to_string(&pid_path)
        .map_err(|e| CtlError::Other(format!("读取 PID 文件失败 {}：{e}", pid_path.display())))?;
    let pid = match read_pid(&pid_path) {
        Some(pid) => pid,
        None => {
            let _ = std::fs::remove_file(&pid_path);
            return Err(CtlError::Other(format!(
                "PID 文件内容非法：{}（{:?}）",
                pid_path.display(),
                text.lines().next().unwrap_or("")
            )));
        }
    };
    if !process_alive(pid) {
        let _ = std::fs::remove_file(&pid_path);
        return Ok(false);
    }
    kill_pid(pid)?;
    let _ = std::fs::remove_file(&pid_path);
    Ok(true)
}

/// 重启 = 停 + 起。
pub fn restart_service(config_path: &Path, cfg: &BridgeConfig) -> CtlResult<ServiceStatus> {
    let _ = stop_service(config_path, cfg)?;
    start_service(config_path, cfg)
}

/// 日志末尾 n 行（文件不存在返回空）。
pub fn tail_log(cfg: &BridgeConfig, config_path: &Path, n: usize) -> Vec<String> {
    if n == 0 {
        return Vec::new();
    }
    let path = cfg.log_path(config_path);
    let Ok(bytes) = std::fs::read(&path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if lines.len() > n {
        lines.drain(..lines.len() - n);
    }
    lines
}

/// 直接用核心客户端识别一个音频文件（wav / WebM / MP4，按魔数嗅探；同步包装：内部建 tokio 运行时）。
pub fn run_transcribe(cfg: &BridgeConfig, audio: &Path) -> CtlResult<Transcription> {
    let bytes = std::fs::read(audio)
        .map_err(|e| CtlError::Other(format!("读取音频失败 {}：{e}", audio.display())))?;
    let opts = doubao_core::client::TranscribeOptions::from_config(cfg)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(doubao_core::client::transcribe_audio(&bytes, &opts))?;
    Ok(result)
}

/// 找到 `doubao-server` 可执行文件：优先与当前 exe 同目录，其次 PATH。
pub fn server_binary() -> PathBuf {
    let name = if cfg!(windows) {
        "doubao-server.exe"
    } else {
        "doubao-server"
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(name);
        if sibling.is_file() {
            return sibling;
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from(name)
}

/// 校验并返回错误（占位，便于 UI 统一错误类型）。
pub fn to_ctl_error(err: doubao_core::CoreError) -> CtlError {
    CtlError::Core(err)
}

/// 进程是否存活（Windows 用 tasklist 按 PID 过滤）。
#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    let filter = format!("PID eq {pid}");
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", filter.as_str(), "/NH", "/FO", "CSV"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    match cmd.output() {
        Ok(out) if out.status.success() => {
            tasklist_has_pid(&String::from_utf8_lossy(&out.stdout), pid)
        }
        _ => false,
    }
}

/// 从 `tasklist /FO CSV /NH` 输出判断是否包含指定 PID。
fn tasklist_has_pid(stdout: &str, pid: u32) -> bool {
    let needle = pid.to_string();
    stdout.lines().any(|line| {
        let trimmed = line.trim().trim_matches('"');
        let cols: Vec<&str> = trimmed.split("\",\"").collect();
        cols.get(1).is_some_and(|col| col.trim() == needle)
    })
}

/// 进程是否存活（非 Windows 用 `kill -0`）。
#[cfg(not(windows))]
fn process_alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// 结束进程（Windows：`taskkill /PID <pid> /F`，CREATE_NO_WINDOW）。
#[cfg(windows)]
fn kill_pid(pid: u32) -> CtlResult<()> {
    let pid_text = pid.to_string();
    let output = Command::new("taskkill")
        .args(["/PID", pid_text.as_str(), "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| CtlError::Other(format!("执行 taskkill 失败：{e}")))?;
    if output.status.success() || !process_alive(pid) {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(CtlError::Other(format!(
        "taskkill /PID {pid} /F 失败（退出码 {:?}）：{} {}",
        output.status.code(),
        stdout.trim(),
        stderr.trim()
    )))
}

/// 结束进程（非 Windows：`kill -9`）。
#[cfg(not(windows))]
fn kill_pid(pid: u32) -> CtlResult<()> {
    let status = Command::new("kill")
        .args(["-9", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| CtlError::Other(format!("执行 kill -9 失败：{e}")))?;
    if status.success() || !process_alive(pid) {
        return Ok(());
    }
    Err(CtlError::Other(format!(
        "kill -9 {pid} 失败（退出码 {:?}）",
        status.code()
    )))
}

/// 相对路径转绝对路径（用于把 `--config` 传给子进程）。
fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        dir.push(format!(
            "doubao-ctl-svc-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    #[test]
    fn run_dir_normalizes_config_parent() {
        assert_eq!(
            run_dir(Path::new("config/doubao-speech.toml")),
            PathBuf::from("run")
        );
        assert_eq!(
            run_dir(Path::new("a/b/doubao-speech.toml")),
            PathBuf::from("a/run")
        );
        assert_eq!(
            run_dir(Path::new("a/b/../c/doubao-speech.toml")),
            PathBuf::from("a/run")
        );
        assert_eq!(
            run_dir(Path::new("doubao-speech.toml")),
            PathBuf::from("../run")
        );
        assert_eq!(
            run_dir(Path::new("../config/doubao-speech.toml")),
            PathBuf::from("../run")
        );
        assert_eq!(
            run_dir(Path::new("/opt/app/config/doubao-speech.toml")),
            PathBuf::from("/opt/app/run")
        );
    }

    #[test]
    fn pid_file_lives_in_run_dir() {
        assert_eq!(
            pid_file(Path::new("config/doubao-speech.toml")),
            PathBuf::from("run/doubao-server.pid")
        );
        assert_eq!(
            pid_file(Path::new("/opt/app/config/doubao-speech.toml")),
            PathBuf::from("/opt/app/run/doubao-server.pid")
        );
    }

    #[test]
    fn normalize_lexical_handles_dots_and_parents() {
        assert_eq!(normalize_lexical(Path::new(".")), PathBuf::new());
        assert_eq!(normalize_lexical(Path::new("a/./b")), PathBuf::from("a/b"));
        assert_eq!(
            normalize_lexical(Path::new("a/b/../../..")),
            PathBuf::from("..")
        );
        assert_eq!(normalize_lexical(Path::new("/a/../b")), PathBuf::from("/b"));
        assert_eq!(
            normalize_lexical(Path::new("a/b/../c/./d")),
            PathBuf::from("a/c/d")
        );
    }

    #[test]
    fn parse_health_response_checks_status_and_ok() {
        let ok = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"ok\":true,\"service\":\"doubao-speech\",\"version\":\"0.1.0\"}";
        assert!(parse_health_response(ok));

        let spaced = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{ \"ok\" : true }";
        assert!(parse_health_response(spaced));

        let lf_only = "HTTP/1.0 200 OK\nContent-Type: application/json\n\n{\"ok\":true}";
        assert!(parse_health_response(lf_only));

        let chunked = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1d\r\n{\"ok\":true,\"service\":\"doubao-speech\"}\r\n0\r\n\r\n";
        assert!(parse_health_response(chunked));

        let not_ok = "HTTP/1.1 200 OK\r\n\r\n{\"ok\":false}";
        assert!(!parse_health_response(not_ok));

        let missing_ok = "HTTP/1.1 200 OK\r\n\r\n{\"service\":\"doubao-speech\"}";
        assert!(!parse_health_response(missing_ok));

        let server_error = "HTTP/1.1 503 Service Unavailable\r\n\r\n{\"ok\":true}";
        assert!(!parse_health_response(server_error));

        assert!(!parse_health_response("garbage"));
        assert!(!parse_health_response(""));
    }

    #[test]
    fn parse_http_base_url_extracts_host_and_port() {
        assert_eq!(
            parse_http_base_url("http://127.0.0.1:18765"),
            Some(("127.0.0.1".to_string(), 18765))
        );
        assert_eq!(
            parse_http_base_url("http://localhost:8080/"),
            Some(("localhost".to_string(), 8080))
        );
        assert_eq!(
            parse_http_base_url("http://127.0.0.1"),
            Some(("127.0.0.1".to_string(), 80))
        );
        assert_eq!(
            parse_http_base_url("HTTP://example.test:9000/prefix"),
            Some(("example.test".to_string(), 9000))
        );
        assert_eq!(
            parse_http_base_url("http://[::1]:18765"),
            Some(("::1".to_string(), 18765))
        );
        assert_eq!(parse_http_base_url("https://127.0.0.1:18765"), None);
        assert_eq!(parse_http_base_url("127.0.0.1:18765"), None);
        assert_eq!(parse_http_base_url("http://"), None);
        assert_eq!(parse_http_base_url("http://127.0.0.1:abc"), None);
        assert_eq!(parse_http_base_url("http://:18765"), None);
    }

    fn spawn_health_server(response: &'static str) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
        let addr = listener.local_addr().expect("本地地址");
        listener.set_nonblocking(true).expect("非阻塞监听");
        let handle = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                        let mut buf = [0u8; 1024];
                        let _ = stream.read(&mut buf);
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            break;
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn health_gets_ok_from_local_listener() {
        let (base_url, handle) = spawn_health_server(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"ok\":true,\"service\":\"doubao-speech\"}",
        );
        assert!(health(&base_url));
        let _ = handle.join();
    }

    #[test]
    fn health_rejects_unhealthy_listener() {
        let (base_url, handle) = spawn_health_server(
            "HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\n\r\n{\"ok\":false}",
        );
        assert!(!health(&base_url));
        let _ = handle.join();
    }

    #[test]
    fn health_rejects_malformed_url() {
        assert!(!health("not-a-url"));
        assert!(!health("https://127.0.0.1:18765"));
    }

    #[test]
    fn tasklist_csv_matches_exact_pid_column() {
        let csv = "\"doubao-server.exe\",\"1234\",\"Console\",\"1\",\"10,000 K\"\r\n";
        assert!(tasklist_has_pid(csv, 1234));
        assert!(!tasklist_has_pid(csv, 123));
        assert!(!tasklist_has_pid(csv, 234));
        assert!(!tasklist_has_pid(
            "INFO: No tasks are running which match the specified criteria.\r\n",
            1234
        ));
    }

    #[test]
    fn tail_log_returns_last_lines_or_empty() {
        let dir = unique_temp_dir("tail");
        let config_path = dir.join("config").join("doubao-speech.toml");
        std::fs::create_dir_all(config_path.parent().expect("父目录")).expect("建配置目录");
        let cfg = BridgeConfig {
            log_file: "../logs/test.log".to_string(),
            ..BridgeConfig::default()
        };
        let log_path = cfg.log_path(&config_path);
        assert!(tail_log(&cfg, &config_path, 5).is_empty());

        std::fs::create_dir_all(log_path.parent().expect("日志父目录")).expect("建日志目录");
        std::fs::write(&log_path, "line1\nline2\nline3\n").expect("写日志");
        assert_eq!(
            tail_log(&cfg, &config_path, 2),
            vec!["line2".to_string(), "line3".to_string()]
        );
        assert_eq!(tail_log(&cfg, &config_path, 10).len(), 3);
        assert!(tail_log(&cfg, &config_path, 0).is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stop_service_without_pid_file_reports_not_stopped() {
        let dir = unique_temp_dir("stop");
        let config_path = dir.join("config").join("doubao-speech.toml");
        let cfg = BridgeConfig::default();
        assert!(!stop_service(&config_path, &cfg).expect("停止应成功返回 false"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn server_binary_name_is_doubao_server() {
        let path = server_binary();
        let name = path.file_name().expect("文件名").to_string_lossy();
        let expected = if cfg!(windows) {
            "doubao-server.exe"
        } else {
            "doubao-server"
        };
        assert_eq!(name, expected);
    }

    #[test]
    fn read_pid_entry_parses_pid_and_optional_port() {
        let dir = unique_temp_dir("pidentry");
        let path = dir.join("doubao-server.pid");
        std::fs::write(&path, "4321\n18799\n").expect("写 pid 文件");
        assert_eq!(read_pid_entry(&path), Some((4321, Some(18799))));
        assert_eq!(read_pid(&path), Some(4321));
        std::fs::write(&path, "77\n").expect("写 pid 文件");
        assert_eq!(read_pid_entry(&path), Some((77, None)));
        std::fs::write(&path, "77\nnotaport\n").expect("写 pid 文件");
        assert_eq!(read_pid_entry(&path), Some((77, None)));
        std::fs::write(&path, "abc\n").expect("写 pid 文件");
        assert_eq!(read_pid_entry(&path), None);
        assert_eq!(read_pid_entry(&dir.join("missing.pid")), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
