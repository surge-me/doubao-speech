#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""把 doubao-speech 打包成一个可直接双击运行的小软件目录（dist/doubao-speech/）。

用法：
  python scripts/package.py [--bin-dir DIR] [--out DIR] [--debug]

目录内容：
  doubao-speech.exe      控制台（CLI）
  doubao-server.exe      桥服务
  doubao-speech-ui.exe   桌面设置界面
  config/doubao-speech.toml   运行配置（exe 目录下的 config/ 会被自动发现）
  data/test-voice.wav    测试音频
  使用说明.txt

打包后无需仓库或当前目录：双击 doubao-speech-ui.exe 即可（配置按 exe 目录的 config/ 发现）。
"""
import argparse
import os
import shutil
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXES = ["doubao-speech.exe", "doubao-server.exe", "doubao-speech-ui.exe"]

USAGE = """Doubao Speech · 本地语音识别桥（豆包输入法语音识别 → OpenAI 兼容接口）
=====================================================================

一、给别的软件用（复制粘贴即可）
  接口地址：http://127.0.0.1:18765/v1
  API Key：sk-doubao-speech（随便填，也可留空）
  模型：doubao-ime-asr
  用法：先启动服务（下面任一种），再在桌面界面「概览」页点「复制接入信息」一键复制上面三行。
    - 桌面界面：双击 doubao-speech-ui.exe → 概览 → 启动
    - 命令行：  doubao-speech.exe start
  其他工具：凡支持自定义 OpenAI base_url 的客户端，填上面的接口地址和模型即可，API Key 可留空。

二、桌面界面（doubao-speech-ui.exe）
  概览：接入信息一键复制、启动/停止/重启服务、设备号与文件位置。
  设置：改配置（保存前自动备份）；测试：选音频文件（wav / webm / mp4 / m4a）直接识别；日志：看服务日志。
  关窗缩到右下角托盘；托盘菜单可启动/停止/重启/退出；重复打开只会唤起已有窗口。

三、命令行（doubao-speech.exe）
  doubao-speech status            配置、接入地址、服务状态、设备号
  doubao-speech url [--copy]      打印接口地址（--copy 写入剪贴板）
  doubao-speech start | stop | restart
  doubao-speech test <音频>       直接识别一次（wav / webm / mp4 / m4a，如 data\\test-voice.wav）
  doubao-speech doctor            运行环境体检
  doubao-speech logs -n 40        查看日志末尾
  doubao-speech config show|path|set <key> <value>|use <path>

四、配置与文件
  配置：config\\doubao-speech.toml（端口等都在这里改；相对路径相对配置文件所在目录）
  设备号：留空 = 运行时随机生成并保存到 %APPDATA%\\doubao-speech\\device_id.txt（不复用豆包输入法设备号；填写须为非零整数）
  运行文件：run\\doubao-server.pid；日志：logs\\doubao-speech.log
  本目录的 config\\ 会被自动发现；若把 exe 放到别处：doubao-speech config use <配置文件路径>
"""


def find_bin_dir(explicit, debug):
    """定位 cargo 产物目录，顺序：--bin-dir → DOUBAO_BIN_DIR → CARGO_TARGET_DIR/<profile> → 仓库 target/<profile>。"""
    if explicit:
        return explicit
    env = os.environ.get("DOUBAO_BIN_DIR")
    if env:
        return env
    profile = "debug" if debug else "release"
    cargo_target = os.environ.get("CARGO_TARGET_DIR")
    if cargo_target:
        return os.path.join(cargo_target, profile)
    return os.path.join(ROOT, "target", profile)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin-dir", default="")
    ap.add_argument("--out", default=os.path.join(ROOT, "dist", "doubao-speech"))
    ap.add_argument("--debug", action="store_true", help="使用 debug 产物而非 release")
    args = ap.parse_args()
    bd = find_bin_dir(args.bin_dir, args.debug)
    missing = [e for e in EXES if not os.path.isfile(os.path.join(bd, e))]
    if missing:
        print("缺少可执行文件（先 cargo build --workspace --release）：", ", ".join(missing), "in", bd)
        return 2
    out = os.path.abspath(args.out)
    if os.path.isdir(out):
        shutil.rmtree(out)
    os.makedirs(os.path.join(out, "config"), exist_ok=True)
    os.makedirs(os.path.join(out, "data"), exist_ok=True)
    for e in EXES:
        shutil.copy2(os.path.join(bd, e), os.path.join(out, e))
        print("copy", e, os.path.getsize(os.path.join(out, e)), "bytes")
    shutil.copy2(os.path.join(ROOT, "config", "doubao-speech.toml"), os.path.join(out, "config", "doubao-speech.toml"))
    shutil.copy2(os.path.join(ROOT, "data", "test-voice.wav"), os.path.join(out, "data", "test-voice.wav"))
    with open(os.path.join(out, "使用说明.txt"), "w", encoding="utf-8", newline="\r\n") as f:
        f.write(USAGE)
    print("packaged:", out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
