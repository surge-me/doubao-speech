//! doubao-speech：本地语音识别桥服务控制台（CLI 入口；逻辑在 doubao-ctl 库，供 doubao-speech-ui 复用）。

use std::process::ExitCode;

use clap::Parser;
use doubao_ctl::Cli;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match doubao_ctl::commands::run(cli) {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            eprintln!("错误：{err}");
            ExitCode::from(err.exit_code())
        }
    }
}
