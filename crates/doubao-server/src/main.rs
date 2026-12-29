//! doubao-server：豆包输入法语音识别的本机 OpenAI 兼容桥（axum）。

mod app;
mod cli;
mod error;
mod log;
mod multipart;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::process::ExitCode;

use doubao_core::config::BridgeConfig;

use crate::app::{AppState, build_router};
use crate::cli::Cli;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match cli::parse_args(args) {
        Ok(cli) => cli,
        Err(message) => {
            log::note(&format!("错误：{message}\n\n{}", cli::USAGE));
            return ExitCode::from(2);
        }
    };
    if cli.help {
        print!("{}", cli::USAGE);
        return ExitCode::SUCCESS;
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}

/// 加载配置并应用 `--host/--port` 覆盖；返回（配置路径, 配置）。
fn load_config(cli: &Cli) -> Result<(PathBuf, BridgeConfig), (String, u8)> {
    let (path, mut cfg) = if let Some(explicit) = &cli.config {
        BridgeConfig::discover(Some(explicit)).map_err(|err| (err.to_string(), 2))?
    } else {
        match BridgeConfig::discover(None) {
            Ok(found) => found,
            Err(err) => {
                // 只有「找不到配置文件」才回退默认；配置存在但非法必须报错
                if BridgeConfig::candidates().iter().any(|p| p.is_file()) {
                    return Err((err.to_string(), 2));
                }
                let default_path = PathBuf::from("config").join("doubao-speech.toml");
                log::note(&format!(
                    "提示：未找到配置文件，使用默认配置（{}）",
                    default_path.display()
                ));
                (default_path, BridgeConfig::default())
            }
        }
    };
    if let Some(host) = &cli.host {
        cfg.host = host.clone();
    }
    if let Some(port) = cli.port {
        cfg.port = port;
    }
    cfg.validate().map_err(|err| (err.to_string(), 2))?;
    Ok((path, cfg))
}

fn run(cli: Cli) -> Result<(), u8> {
    let (config_path, cfg) = load_config(&cli).map_err(|(message, code)| {
        log::note(&format!("错误：{message}"));
        code
    })?;
    if cli.check {
        print!("{}", cli::render_summary(&cfg, &config_path));
        return Ok(());
    }

    let log_path = cfg.log_path(&config_path);
    log::init_logging(&log_path);
    tracing::info!(
        "doubao-server 启动：监听 {}，配置 {}，日志 {}",
        cfg.listen_addr(),
        config_path.display(),
        log_path.display()
    );

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| {
            tracing::error!("创建 tokio 运行时失败：{err}");
            log::note(&format!("错误：创建 tokio 运行时失败：{err}"));
            1
        })?;
    runtime.block_on(serve(cfg))
}

async fn serve(cfg: BridgeConfig) -> Result<(), u8> {
    let listener = tokio::net::TcpListener::bind(cfg.listen_addr())
        .await
        .map_err(|err| {
            tracing::error!("监听 {} 失败：{err}", cfg.listen_addr());
            log::note(&format!("错误：监听 {} 失败：{err}", cfg.listen_addr()));
            1
        })?;
    tracing::info!("doubao-server 已就绪：{}", cfg.base_url());
    let state = AppState::with_real_transcribe(cfg);
    let router = build_router(state);
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|err| {
            tracing::error!("服务异常退出：{err}");
            1
        })?;
    tracing::info!("doubao-server 已停止");
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
