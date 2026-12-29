#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""check-rust-structure.py —— Rust 等价结构门禁（顶替 check-code-structure.py / check-module-surface.py）。

为什么存在
    技能自带的 check-code-structure.py / check-module-surface.py 只扫 .cs / .py，
    对 Rust 工作区会以「扫描到 0 个文件」拒跑（REJECTED）。按
    docs/decisions/DECISION-Rust等价门禁.md 的裁定，用本脚本提供等价判据；
    模块边界本身由 Cargo crate 可见性（pub(crate) 默认）在编译期强制，不再另立白名单。

判据（任一命中即 FAIL，退出码 1；空扫描面拒跑，退出码 2）
    R1 产品代码落点：crates/ 下的 .rs 只允许出现在 crates/<crate>/src/ 或 crates/<crate>/tests/。
    R2 文件体量：crates/*/src 下单个 .rs 行数 ≤ 800；超限必须在
       scripts/rust-structure-exemptions.json 登记（target + deadline + card），
       且当前行数不得超过 target、不得过期。
    R3 机器绝对路径：crates/ 下 .rs 的非注释行不得出现盘符路径（X:\\ 或 X:/）。
    R4 unsafe：crates/ 下 .rs 的非注释行不得出现 unsafe 关键字。

用法
    python scripts/check-rust-structure.py --root .
    python scripts/check-rust-structure.py --root . --self-test
"""
from __future__ import annotations

import argparse
import contextlib
import datetime as _dt
import io
import json
import re
import shutil
import sys
import tempfile
from pathlib import Path

ARMS = ("产品代码落点", "文件体量", "机器绝对路径", "unsafe")
MAX_LINES = 800
EXEMPTIONS_REL = "scripts/rust-structure-exemptions.json"
DRIVE_RE = re.compile(r"[A-Za-z]:[\\/]")
UNSAFE_RE = re.compile(r"\bunsafe\b")


def _strip_comment(line: str) -> str:
    """去掉行内 // 注释（不处理字符串里的 //，宁可多报也不漏报）。"""
    idx = line.find("//")
    return line if idx < 0 else line[:idx]


def _scan(root: Path, max_lines: int = MAX_LINES, exemptions: dict | None = None,
          today: str | None = None) -> tuple[list[str], dict]:
    """返回 (问题列表, 读数)。空扫描面时抛 LookupError。"""
    crates = root / "crates"
    rs_files = sorted(p for p in crates.rglob("*.rs") if "target" not in p.parts) if crates.is_dir() else []
    if not rs_files:
        raise LookupError(f"crates/ 下没有 .rs 文件：{crates}")
    exemptions = exemptions or {}
    today = today or _dt.date.today().isoformat()
    problems: list[str] = []
    stats = {"files": len(rs_files), "over": 0, "abs": 0, "unsafe": 0}
    for f in rs_files:
        rel = f.relative_to(root).as_posix()
        parts = f.relative_to(crates).parts  # (crate, src|tests, ...)
        in_src = len(parts) >= 3 and parts[1] == "src"
        in_tests = len(parts) >= 3 and parts[1] == "tests"
        if not (in_src or in_tests):
            problems.append(f"[R1] {rel}：不在 crates/<crate>/src 或 crates/<crate>/tests 下")
        lines = f.read_text(encoding="utf-8", errors="replace").splitlines()
        if in_src and len(lines) > max_lines:
            stats["over"] += 1
            ex = exemptions.get(rel)
            if not ex:
                problems.append(f"[R2] {rel}：{len(lines)} 行 > {max_lines} 且未登记豁免")
            else:
                target = int(ex.get("target", max_lines))
                deadline = str(ex.get("deadline", ""))
                if len(lines) > target:
                    problems.append(f"[R2] {rel}：{len(lines)} 行 > 登记 target {target}")
                if not deadline or deadline < today:
                    problems.append(f"[R2] {rel}：豁免已过期（deadline={deadline!r}）")
        for no, raw in enumerate(lines, 1):
            code = _strip_comment(raw)
            if DRIVE_RE.search(code):
                stats["abs"] += 1
                problems.append(f"[R3] {rel}:{no}：出现机器绝对路径 {DRIVE_RE.search(code).group(0)!r}")
            if UNSAFE_RE.search(code):
                stats["unsafe"] += 1
                problems.append(f"[R4] {rel}:{no}：出现 unsafe")
    return problems, stats


def _load_exemptions(root: Path) -> dict:
    p = root / EXEMPTIONS_REL
    if not p.is_file():
        return {}
    return json.loads(p.read_text(encoding="utf-8")).get("exemptions", {})


def run(root: Path, max_lines: int = MAX_LINES, today: str | None = None) -> int:
    try:
        exemptions = _load_exemptions(root)
        problems, stats = _scan(root, max_lines, exemptions, today)
    except LookupError as exc:
        print(f"[REJECTED] {exc}（空集不等于全过）")
        return 2
    except (OSError, ValueError) as exc:
        print(f"[REJECTED] 无法读取豁免台账：{exc}")
        return 2
    print(f"[读数] .rs 文件 {stats['files']} 个；超限 {stats['over']}；绝对路径 {stats['abs']}；unsafe {stats['unsafe']}")
    for p in problems:
        print(f"[FAIL] {p}")
    if problems:
        print(f"VERDICT: FAIL（{len(problems)} 条）")
        return 1
    print("VERDICT: PASS")
    return 0


def self_test() -> int:
    rows: list[tuple[bool, str]] = []
    tmp = Path(tempfile.mkdtemp(prefix="doubao-rust-gate-"))

    def quiet_run(root: Path, **kw) -> int:
        with contextlib.redirect_stdout(io.StringIO()):
            return run(root, **kw)

    try:
        def make(name: str, files: dict[str, str]) -> Path:
            d = tmp / name
            for rel, body in files.items():
                p = d / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text(body, encoding="utf-8")
            return d

        good = make("good", {"crates/a/src/lib.rs": "pub fn ok() -> u32 { 1 }\n",
                             "crates/a/tests/t.rs": "fn main() {}\n"})
        rows.append((quiet_run(good, today="2026-01-01") == 0, "正例：合规工作区判 PASS"))

        big = make("big", {"crates/a/src/lib.rs": "\n".join(["// x"] * 30) + "\n"})
        rows.append((quiet_run(big, max_lines=20, today="2026-01-01") == 1, "反例：超限文件判 FAIL"))

        placed = make("placed", {"crates/a/misc/x.rs": "fn f() {}\n"})
        rows.append((quiet_run(placed, today="2026-01-01") == 1, "反例：产品代码落点越界判 FAIL"))

        absp = make("absp", {"crates/a/src/lib.rs": 'const P: &str = "C:\\\\Users\\\\x";\n'})
        rows.append((quiet_run(absp, today="2026-01-01") == 1, "反例：机器绝对路径判 FAIL"))

        uns = make("uns", {"crates/a/src/lib.rs": "fn f() { unsafe { } }\n"})
        rows.append((quiet_run(uns, today="2026-01-01") == 1, "反例：unsafe 判 FAIL"))

        empty = tmp / "empty"
        empty.mkdir()
        rows.append((quiet_run(empty, today="2026-01-01") == 2, "反例：空扫描面拒跑（exit 2）"))

        exp = make("exp", {"crates/a/src/lib.rs": "\n".join(["// x"] * 30) + "\n",
                           EXEMPTIONS_REL: json.dumps({"exemptions": {"crates/a/src/lib.rs": {"target": 40, "deadline": "2026-02-01", "card": "T"}}})})
        rows.append((quiet_run(exp, max_lines=20, today="2026-01-01") == 0, "正例：已登记豁免且未过期判 PASS"))
        rows.append((quiet_run(exp, max_lines=20, today="2026-03-01") == 1, "反例：豁免过期判 FAIL"))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    for ok, label in rows:
        print(f"[{'ok  ' if ok else 'SELF-FAIL'}] {label}")
    bad = [label for ok, label in rows if not ok]
    neg = sum(1 for _ok, label in rows if label.startswith("反例"))
    pos = len(rows) - neg
    if bad:
        print(f"[self-test] FAIL（{len(bad)} 条样本判错）")
        return 2
    print(f"[self-test] PASS（反例 {neg} 条 + 正例 {pos} 条）")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Rust 等价结构门禁")
    ap.add_argument("--root", default=".")
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--max-lines", type=int, default=MAX_LINES)
    args = ap.parse_args(argv)
    if args.self_test:
        return self_test()
    return run(Path(args.root).resolve(), args.max_lines)


if __name__ == "__main__":
    sys.exit(main())
