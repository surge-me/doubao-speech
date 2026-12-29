[中文](README.zh.md) | English

# Doubao Speech

**中文** | [English](README.md)

</div>

> 在 Windows 本机运行的 OpenAI 兼容语音转写服务。
> 把豆包输入法自带的云端语音识别，包装成任何工具都能调用的 `/v1/audio/transcriptions`。
> 免登录、免 API Key，自带桌面界面与命令行。

![概览页截图](docs/screenshot-overview.png)

## 它解决什么问题

你写了一个需要语音转文字的工具，想接入 OpenAI 的转写接口，但不想申请 Key、不想按量付费。
豆包输入法的语音输入本身很快、中文识别很好，却只能在输入框里用。

Doubao Speech 在本机起一个服务，把这条识别能力变成标准接口：

```
你的工具 ──POST /v1/audio/transcriptions──▶ Doubao Speech（127.0.0.1:18765）
                                                  │
                                                  ▼
                                       豆包输入法云端语音识别
```

任何允许自定义 `base_url` 的 OpenAI 客户端、SDK 或工具，改一行地址就能用。

## 特性

- **OpenAI 兼容**：`POST /v1/audio/transcriptions`（`json` / `text` / `verbose_json`），另有 `/v1/models` 与 `/health`。
- **免登录、免 Key**：与豆包输入法一致，无需账号；设备号在本地随机生成，不读取输入法的任何数据。
- **格式自动识别**：按文件头判断 wav、WebM/Opus、MP4（Opus 或 AAC，含 `.m4a` 与浏览器 MediaRecorder 录音）。
- **上游流式**：音频按 20 ms 包逐个发送，上传过程中即返回增量文本；默认以 16 倍速上传以缩短等待。
- **桌面界面**：概览 / 设置 / 测试 / 日志四个页面，托盘常驻，关窗不退出，接入信息一键复制。
- **命令行**：`start` / `stop` / `status` / `doctor` / `test` / `config` / `url`。
- **只监听本机**：绑定 `127.0.0.1`，默认端口 `18765`，不对外网暴露。
- **纯 Rust**：无 `unsafe`，TLS 使用 rustls，单目录即可运行。

## 快速开始

### 1. 下载运行

到 [Releases](https://github.com/surge-me/doubao-speech/releases) 下载 `doubao-speech-<版本>-windows-x86_64.zip`，
解压后双击 `doubao-speech-ui.exe`。

> 程序没有数字签名，Windows 可能提示「Windows 已保护你的电脑」。点「更多信息」→「仍要运行」即可。

### 2. 启动服务

在界面「概览」页点「启动」，或在解压目录打开终端：

```powershell
.\doubao-speech.exe start
```

### 3. 调用接口

```bash
curl http://127.0.0.1:18765/v1/audio/transcriptions \
  -F model=doubao-ime-asr \
  -F file=@test.wav
```

```json
{"text":"这是一次语音测试。"}
```

Python（OpenAI SDK）：

```python
from openai import OpenAI

client = OpenAI(base_url="http://127.0.0.1:18765/v1", api_key="unused")
with open("test.wav", "rb") as f:
    print(client.audio.transcriptions.create(model="doubao-ime-asr", file=f).text)
```

## 接入信息

| 项 | 值 |
| --- | --- |
| base_url | `http://127.0.0.1:18765/v1` |
| api_key | 任意值，服务端不校验 |
| model | `doubao-ime-asr` |

## 命令行

```
doubao-speech start | stop | restart      启停本地服务
doubao-speech status                        服务状态、接入地址、设备号
doubao-speech test <音频文件>               直接识别一个文件（wav / webm / mp4 / m4a）
doubao-speech doctor                        运行环境体检
doubao-speech config show | set <k> <v>    查看 / 修改配置
doubao-speech url [--copy]                  打印（或复制）接口地址
```

## 从源码构建

需要 Rust 1.85+ 与 Visual Studio Build Tools。

```bash
cargo build --release --workspace
cargo test --workspace
python scripts/package.py     # 生成 dist/doubao-speech/
```

## 常见问题

**识别结果是从哪里来的？**
来自豆包输入法的云端服务，需要联网。本项目不包含任何识别模型。

**会被封吗？**
本项目使用的是输入法自身的公开接口，但服务方随时可能调整。不保证长期可用。

**支持流式识别吗？**
上游链路本身是流式的：音频按 20 ms 包逐个发送，服务端边收边返回增量文本，默认以 16 倍速上传以缩短等待。
但对外接口是「上传一个完整音频文件，返回最终文本」，目前不提供麦克风实时采集和增量结果回调。

**支持 Linux / macOS 吗？**
目前只提供 Windows 版本。

## 声明

- 本项目为个人项目，与豆包、字节跳动、OpenAI 均无关联。「OpenAI 兼容」仅指接口格式。
- 识别能力由豆包输入法的云端服务提供，使用时请遵守其服务条款。请合理使用，不要用于高频或商业用途。
- 仅供学习与个人使用。

## 许可证

[MIT](LICENSE)
