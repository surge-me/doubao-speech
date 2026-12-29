<div align="center">

# Doubao Speech

**English** | [中文](README.zh.md)

</div>

> An OpenAI-compatible speech-to-text server that runs on your Windows machine.
> It exposes the cloud speech recognition built into Doubao IME as `/v1/audio/transcriptions`.
> No login, no API key. Ships with a desktop app and a CLI.

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/surge-me/doubao-speech)](https://github.com/surge-me/doubao-speech/releases)

![Overview page](docs/screenshot-overview.png)

## Why

You are building a tool that needs speech-to-text and want to use the OpenAI transcription API,
but you do not want to sign up for a key or pay per minute.
Doubao IME (a Chinese input method by ByteDance) already ships with fast cloud speech recognition
with strong Chinese accuracy, yet that recognition only works inside its own input box.

Doubao Speech runs a small local server that turns that capability into a standard endpoint:

```
Your tool ──POST /v1/audio/transcriptions──▶ Doubao Speech (127.0.0.1:18765)
                                                    │
                                                    ▼
                                     Doubao IME cloud speech recognition
```

Any OpenAI client, SDK or tool that lets you set `base_url` works by changing one line.

## Features

- **OpenAI compatible**: `POST /v1/audio/transcriptions` (`json` / `text` / `verbose_json`), plus `/v1/models` and `/health`.
- **No login, no key**: works exactly like Doubao IME, no account needed. The device ID is generated locally at random;
  nothing is read from the IME itself.
- **Format auto-detection**: wav, WebM/Opus and MP4 (Opus or AAC, including `.m4a` and browser MediaRecorder output),
  detected by file signature.
- **Streaming upstream**: audio is sent in 20 ms packets and interim text arrives while uploading;
  uploads run at 16× real time by default to cut waiting.
- **Desktop app**: Overview / Settings / Test / Logs pages, lives in the system tray, closes to tray instead of quitting,
  one-click copy of connection details.
- **Command line**: `start`, `stop`, `status`, `doctor`, `test`, `config`, `url`.
- **Local only**: binds to `127.0.0.1`, default port `18765`, never exposed to the network.
- **Pure Rust**: no `unsafe`, TLS via rustls, runs from a single folder.

## Quick Start

### 1. Download and run

Download `doubao-speech-<version>-windows-x86_64.zip` from [Releases](https://github.com/surge-me/doubao-speech/releases),
extract it, then double-click `doubao-speech-ui.exe`.

> The binaries are not code-signed, so Windows may show "Windows protected your PC".
> Click **More info** → **Run anyway**.

### 2. Start the server

Click **Start** on the Overview page, or open a terminal in the extracted folder:

```powershell
.\doubao-speech.exe start
```

### 3. Call the API

```bash
curl http://127.0.0.1:18765/v1/audio/transcriptions \
  -F model=doubao-ime-asr \
  -F file=@test.wav
```

```json
{"text":"这是一次语音测试。"}
```

Python (OpenAI SDK):

```python
from openai import OpenAI

client = OpenAI(base_url="http://127.0.0.1:18765/v1", api_key="unused")
with open("test.wav", "rb") as f:
    print(client.audio.transcriptions.create(model="doubao-ime-asr", file=f).text)
```

## Connection details

| Item | Value |
| --- | --- |
| base_url | `http://127.0.0.1:18765/v1` |
| api_key | Any value; the server does not check it |
| model | `doubao-ime-asr` |

## Command line

```
doubao-speech start | stop | restart      Start, stop or restart the local server
doubao-speech status                        Server status, endpoint and device ID
doubao-speech test <audio file>             Transcribe one file directly (wav / webm / mp4 / m4a)
doubao-speech doctor                        Check the runtime environment
doubao-speech config show | set <k> <v>    Show or change configuration
doubao-speech url [--copy]                  Print (or copy) the endpoint URL
```

## Build from source

Requires Rust 1.85+ and Visual Studio Build Tools.

```bash
cargo build --release --workspace
cargo test --workspace
python scripts/package.py     # produces dist/doubao-speech/
```

## FAQ

**Where do the results come from?**
From the Doubao IME cloud service; an internet connection is required. This project contains no recognition model.

**Could it stop working?**
It uses the same endpoint the IME itself uses, but the provider may change it at any time.
Long-term availability is not guaranteed.

**Does it support streaming?**
The upstream link is streaming: audio goes out in 20 ms packets and interim text comes back while uploading,
with uploads running at 16× real time by default. The public HTTP endpoint, however, accepts one complete audio file
and returns the final text; live microphone capture and interim callbacks are not provided.

**Does it run on Linux or macOS?**
Only Windows builds are provided at the moment.

## Disclaimer

- This is a personal project, not affiliated with Doubao, ByteDance or OpenAI.
  "OpenAI compatible" refers to the API format only.
- Recognition is provided by the Doubao IME cloud service; please follow its terms of service.
  Use it reasonably and avoid high-volume or commercial use.
- For learning and personal use only.

## License

[MIT](LICENSE)
