#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""doubao-speech 端到端验收：CLI 直连识别、服务生命周期 + HTTP 识别、UI 截图冒烟。

用法：
  python scripts/e2e-check.py [--bin-dir DIR] [--cwd DIR] [--wav PATH] [--port 18799]

  --bin-dir  可执行文件目录（缺省：DOUBAO_BIN_DIR → CARGO_TARGET_DIR/debug → 仓库 target/debug）
  --cwd      运行 CLI/UI 时的工作目录（缺省：仓库根；测打包目录时传 dist/doubao-speech）

步骤：
  A. `doubao-speech test <wav> --json` → text 含期望关键字
  B. `doubao-speech start --port <port>` → GET /health、POST /v1/audio/transcriptions → text；`status`；`stop`
  C. `doubao-speech-ui --smoke-render <png> --smoke-page overview` → 退出 0 且 PNG 非空
  D. `doubao-speech doctor`（只记录输出，不强制通过：联网检查可能受环境影响）
"""
import argparse
import json
import os
import subprocess
import sys
import time
import urllib.request
import uuid

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXPECT = "语音测试"


def find_bin_dir(explicit):
    if explicit:
        return explicit
    cands = []
    env = os.environ.get("DOUBAO_BIN_DIR")
    if env:
        cands.append(env)
    cargo_target = os.environ.get("CARGO_TARGET_DIR")
    if cargo_target:
        cands.append(os.path.join(cargo_target, "debug"))
    cands.append(os.path.join(ROOT, "target", "debug"))
    for c in cands:
        if os.path.isfile(os.path.join(c, "doubao-speech.exe")):
            return c
    return cands[0]


def run(cmd, timeout=120, cwd=None):
    # 子进程（Rust）输出 UTF-8；显式指定编码，避免中文 Windows 控制台按 GBK 解码出替换字符。
    p = subprocess.run(
        cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout, cwd=cwd
    )
    return p.returncode, (p.stdout or "") + (p.stderr or "")


def multipart(fields):
    boundary = "----doubao" + uuid.uuid4().hex
    out = bytearray()
    for name, (filename, data) in fields.items():
        out += ("--%s\r\n" % boundary).encode()
        if filename is not None:
            out += ('Content-Disposition: form-data; name="%s"; filename="%s"\r\n' % (name, filename)).encode()
            out += b"Content-Type: application/octet-stream\r\n\r\n"
        else:
            out += ('Content-Disposition: form-data; name="%s"\r\n\r\n' % name).encode()
        out += data + b"\r\n"
    out += ("--%s--\r\n" % boundary).encode()
    return "multipart/form-data; boundary=" + boundary, bytes(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin-dir", default="")
    ap.add_argument("--cwd", default=ROOT)
    ap.add_argument("--wav", default=os.path.join(ROOT, "data", "test-voice.wav"))
    ap.add_argument("--port", type=int, default=18799)
    args = ap.parse_args()
    bd = find_bin_dir(args.bin_dir)
    cli = os.path.join(bd, "doubao-speech.exe")
    ui = os.path.join(bd, "doubao-speech-ui.exe")
    cwd = os.path.abspath(args.cwd)
    print("bin-dir:", bd, "cwd:", cwd)
    for p in (cli, ui):
        if not os.path.isfile(p):
            print("MISSING:", p)
            return 2
    wav = open(args.wav, "rb").read()
    fails = []

    # A. CLI 直连识别
    rc, out = run([cli, "test", args.wav, "--json"], cwd=cwd)
    print("A test:", rc, out.strip()[-300:])
    try:
        j = json.loads(out[out.find("{"):out.rfind("}") + 1])
        if rc != 0 or EXPECT not in (j.get("text") or ""):
            fails.append("A")
    except Exception:
        fails.append("A")

    # B. 服务生命周期 + HTTP
    rc, out = run([cli, "start", "--port", str(args.port)], cwd=cwd)
    print("B start:", rc, out.strip()[-200:])
    if rc != 0:
        fails.append("B-start")
    else:
        try:
            with urllib.request.urlopen("http://127.0.0.1:%d/health" % args.port, timeout=5) as r:
                print("B health:", r.status, r.read()[:120])
            ctype, body = multipart({"file": ("a.wav", wav), "model": (None, b"whisper-1")})
            req = urllib.request.Request("http://127.0.0.1:%d/v1/audio/transcriptions" % args.port, data=body,
                                         headers={"Content-Type": ctype})
            with urllib.request.urlopen(req, timeout=120) as r:
                j = json.loads(r.read().decode("utf-8", "replace"))
                print("B transcribe:", r.status, j)
                if EXPECT not in (j.get("text") or ""):
                    fails.append("B-transcribe")
        except Exception as e:
            print("B http ERR:", repr(e)[:200])
            fails.append("B-http")
        rc, out = run([cli, "status"], cwd=cwd)
        print("B status:", rc, out.strip()[-300:])
        rc, out = run([cli, "stop"], cwd=cwd)
        print("B stop:", rc, out.strip()[-200:])
        if rc != 0:
            fails.append("B-stop")
        time.sleep(0.3)

    # C. UI 截图冒烟
    png = os.path.join(ROOT, "logs", "smoke-overview.png")
    os.makedirs(os.path.dirname(png), exist_ok=True)
    if os.path.exists(png):
        os.remove(png)
    rc, out = run([ui, "--smoke-render", png, "--smoke-page", "overview"], timeout=90, cwd=cwd)
    ok = rc == 0 and os.path.isfile(png) and os.path.getsize(png) > 0
    print("C ui smoke:", rc, os.path.getsize(png) if os.path.isfile(png) else 0, out.strip()[-200:])
    if not ok:
        fails.append("C")

    # D. doctor（仅记录）
    rc, out = run([cli, "doctor"], cwd=cwd)
    print("D doctor rc=%d:" % rc, out.strip()[-600:])

    print("RESULT:", "PASS" if not fails else "FAIL " + ",".join(fails))
    return 0 if not fails else 1


if __name__ == "__main__":
    sys.exit(main())
