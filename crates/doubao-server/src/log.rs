//! tracing 日志：同时写日志文件与 stderr。
//!
//! 访问日志（`target: "access"`）单行格式：`[HH:MM:SS] POST /path 200 12ms text_len=3`；
//! 其余事件格式：`[HH:MM:SS] LEVEL target: 消息`。

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::{FormatEvent, FormatFields, Writer};
use tracing_subscriber::fmt::{FmtContext, MakeWriter};
use tracing_subscriber::registry::LookupSpan;

/// 访问日志的 tracing target。
pub const ACCESS_TARGET: &str = "access";

/// 向 stderr 写一行提示；服务被后台拉起时 stderr 可能无效（DETACHED_PROCESS），写入失败直接忽略，
/// 不能用 `eprintln!`（写失败会 panic）。
pub fn note(message: &str) {
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "{message}");
    let _ = stderr.flush();
}

/// 初始化全局 tracing subscriber：写 `path`（追加）与 stderr；级别默认 `info`，可用 `RUST_LOG` 覆盖。
///
/// 只安装 tracing 本身，不安装 `log` crate 桥（`try_init` 会自动桥接 `log`）：音频解码依赖 symphonia 用 `log`
/// 打 INFO 噪声（如 `stream is seekable with len=...`），桥接后 target 统一成 `log`、无法按模块过滤，
/// 会混进访问日志文件。桥服务自身只用 tracing，不桥接即可让这些记录落空。
pub fn init_logging(path: &Path) {
    let sink = LogSink::open(path);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(sink)
        .event_format(LineFormat)
        .finish();
    if let Err(err) = tracing::subscriber::set_global_default(subscriber) {
        note(&format!("[doubao-server] tracing 初始化失败：{err}"));
    }
}

/// 同时写 stderr 与日志文件的输出端（`MakeWriter`）。
#[derive(Clone)]
pub struct LogSink {
    file: Arc<Mutex<Option<File>>>,
}

impl LogSink {
    /// 打开日志文件（追加写、自动创建父目录）；失败时在 stderr 告警并退化为仅 stderr。
    pub fn open(path: &Path) -> Self {
        let file = match open_log_file(path) {
            Ok(f) => Some(f),
            Err(msg) => {
                note(&format!(
                    "[doubao-server] 无法打开日志文件 {}：{msg}（仅写 stderr）",
                    path.display()
                ));
                None
            }
        };
        Self {
            file: Arc::new(Mutex::new(file)),
        }
    }

    fn write_bytes(&self, buf: &[u8]) {
        {
            let mut err = io::stderr().lock();
            let _ = err.write_all(buf);
            let _ = err.flush();
        }
        if let Ok(mut guard) = self.file.lock() {
            if let Some(file) = guard.as_mut() {
                if let Err(err) = file.write_all(buf).and_then(|()| file.flush()) {
                    let mut stderr = io::stderr().lock();
                    let _ = writeln!(stderr, "[doubao-server] 写日志文件失败：{err}");
                }
            }
        }
    }
}

fn open_log_file(path: &Path) -> Result<File, String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())
}

impl<'a> MakeWriter<'a> for LogSink {
    type Writer = SinkWriter;

    fn make_writer(&'a self) -> Self::Writer {
        SinkWriter {
            sink: self.clone(),
            buf: Vec::new(),
        }
    }
}

/// 按行缓冲的写入器：一行拼完整后一次性写入 stderr 与文件，避免并发请求互相穿插。
pub struct SinkWriter {
    sink: LogSink,
    buf: Vec<u8>,
}

impl Write for SinkWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        if self.buf.contains(&b'\n') {
            self.sink.write_bytes(&self.buf);
            self.buf.clear();
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.buf.is_empty() {
            self.sink.write_bytes(&self.buf);
            self.buf.clear();
        }
        Ok(())
    }
}

impl Drop for SinkWriter {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

/// 事件格式化器：访问日志只输出 `[HH:MM:SS] 消息`，其余事件带级别与 target。
pub struct LineFormat;

impl<S, N> FormatEvent<S, N> for LineFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        write!(writer, "[{}] ", chrono::Local::now().format("%H:%M:%S"))?;
        if meta.target() == ACCESS_TARGET {
            let mut visitor = MessageVisitor {
                writer: &mut writer,
            };
            event.record(&mut visitor);
        } else {
            write!(writer, "{} {}: ", meta.level(), meta.target())?;
            ctx.field_format().format_fields(writer.by_ref(), event)?;
        }
        writeln!(writer)
    }
}

struct MessageVisitor<'a, 'b> {
    writer: &'a mut Writer<'b>,
}

impl Visit for MessageVisitor<'_, '_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            let _ = write!(self.writer, "{value}");
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.writer, "{value:?}");
        }
    }
}
