#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""配布する exe 向けの THIRD_PARTY_LICENSES.txt を生成する。

使い方: python tools/third_party_licenses.py <出力ファイルのパス> [--edition standard|business]

- 版（standard＝通常版、business＝Business 版）ごとに、その版の exe に入るクレートだけを載せる。
- Rust クレート: cargo metadata の依存グラフ（通常依存のみ）をたどる。
- 画面側: package.json の dependencies と、その推移的な本番依存を node_modules から集める。
- PDFium: pdfium.dll のライセンスは同梱の pdfium-licenses フォルダを参照させる。
"""
import json
import os
import re
import subprocess
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
SEP = "=" * 78
LICENSE_RE = re.compile(r"^(licen[sc]e|copying|notice)", re.IGNORECASE)
TARGET = "x86_64-pc-windows-msvc"


def read_text(path):
    with open(path, "rb") as f:
        data = f.read()
    for enc in ("utf-8-sig", "utf-16", "cp932"):
        try:
            return data.decode(enc)
        except (UnicodeDecodeError, UnicodeError):
            continue
    return data.decode("utf-8", errors="replace")


def license_files(folder):
    """フォルダ直下のライセンス関連ファイルを名前順で返す。"""
    if not os.path.isdir(folder):
        return []
    out = []
    for name in sorted(os.listdir(folder)):
        p = os.path.join(folder, name)
        if os.path.isfile(p) and LICENSE_RE.match(name):
            out.append(p)
    return out


def package_version():
    text = read_text(os.path.join(ROOT, "src-tauri", "Cargo.toml"))
    in_pkg = False
    for line in text.splitlines():
        s = line.strip()
        if s.startswith("["):
            in_pkg = s == "[package]"
            continue
        if in_pkg:
            m = re.match(r'version\s*=\s*"([^"]+)"', s)
            if m:
                return m.group(1)
    return "不明"


EDITIONS = {
    "standard": ("LLMFileRename", []),
    "business": ("LLMFileRename Business", ["--no-default-features", "--features", "bedrock"]),
}


def rust_crates(feature_args):
    cmd = [
        "cargo", "metadata", "--format-version", "1",
        "--manifest-path", os.path.join(ROOT, "src-tauri", "Cargo.toml"),
        "--filter-platform", TARGET,
    ] + feature_args
    res = subprocess.run(cmd, capture_output=True, check=True)
    meta = json.loads(res.stdout.decode("utf-8"))
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = next(p["id"] for p in meta["packages"] if p["name"] == "llm-file-rename")

    seen = set()
    stack = [root]
    while stack:
        cur = stack.pop()
        if cur in seen:
            continue
        seen.add(cur)
        for dep in nodes[cur]["deps"]:
            # 通常依存のみ（開発用・ビルド用は除く）
            if any(k.get("kind") is None for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    seen.discard(root)
    result = [pkgs[i] for i in seen if pkgs[i].get("source")]
    result.sort(key=lambda p: (p["name"].lower(), p["version"]))
    return result


def npm_packages():
    with open(os.path.join(ROOT, "package.json"), encoding="utf-8") as f:
        top = json.load(f)
    nm = os.path.join(ROOT, "node_modules")
    found = {}
    missing = []

    def locate(name, start):
        # start の node_modules を優先し、親方向へ探索する
        cur = start
        while True:
            cand = os.path.join(cur, "node_modules", *name.split("/"))
            if os.path.isfile(os.path.join(cand, "package.json")):
                return cand
            parent = os.path.dirname(cur)
            if parent == cur or len(cur) < len(ROOT):
                break
            cur = parent
        cand = os.path.join(nm, *name.split("/"))
        return cand if os.path.isfile(os.path.join(cand, "package.json")) else None

    def visit(name, start):
        folder = locate(name, start)
        if folder is None:
            missing.append(name)
            return
        folder = os.path.normpath(folder)
        if folder in found:
            return
        with open(os.path.join(folder, "package.json"), encoding="utf-8") as f:
            pj = json.load(f)
        found[folder] = pj
        for dep in sorted((pj.get("dependencies") or {}).keys()):
            visit(dep, folder)

    for dep in sorted((top.get("dependencies") or {}).keys()):
        visit(dep, ROOT)
    items = sorted(found.items(), key=lambda kv: (kv[1]["name"].lower(), kv[1].get("version", "")))
    return items, missing


def npm_license_expr(pj):
    lic = pj.get("license")
    if isinstance(lic, dict):
        lic = lic.get("type")
    if not lic and pj.get("licenses"):
        lic = " OR ".join(str(x.get("type", "")) for x in pj["licenses"])
    return lic or "不明"


def main():
    args = sys.argv[1:]
    edition = "standard"
    if len(args) == 3 and args[1] == "--edition" and args[2] in EDITIONS:
        edition = args[2]
        args = args[:1]
    if len(args) != 1:
        print("使い方: python tools/third_party_licenses.py <出力ファイルのパス> [--edition standard|business]", file=sys.stderr)
        return 2
    out_path = os.path.abspath(args[0])
    version = package_version()
    product, feature_args = EDITIONS[edition]

    lines = []
    w = lines.append
    w("%s %s - サードパーティのライセンス" % (product, version))
    w("")
    w("このファイルは、%s に組み込まれている（または同梱している）第三者のソフトウェアの" % product)
    w("ライセンスを記載したものです。")
    w("")

    # Rust クレート
    crates = rust_crates(feature_args)
    no_license = []
    w(SEP)
    w("Rust クレート（%d 件）" % len(crates))
    w(SEP)
    w("")
    for p in crates:
        folder = os.path.dirname(p["manifest_path"])
        files = license_files(folder)
        if not files:
            files = license_files(os.path.join(ROOT, "tools", "licenses", p["name"]))
        expr = p.get("license") or "不明"
        w(SEP)
        w("%s %s" % (p["name"], p["version"]))
        w("ライセンス: %s" % expr)
        if p.get("repository"):
            w("リポジトリ: %s" % p["repository"])
        w(SEP)
        w("")
        if files:
            for fp in files:
                if len(files) > 1:
                    w("--- %s ---" % os.path.basename(fp))
                w(read_text(fp).strip("\r\n").replace("\r\n", "\n"))
                w("")
        else:
            no_license.append("%s %s (%s)" % (p["name"], p["version"], expr))
            w("(ライセンス本文がクレートに含まれていません。ライセンス: %s)" % expr)
            w("")

    # npm パッケージ
    pkgs, missing = npm_packages()
    w(SEP)
    w("画面側（JavaScript）パッケージ（%d 件）" % len(pkgs))
    w(SEP)
    w("")
    for folder, pj in pkgs:
        w(SEP)
        w("%s %s" % (pj["name"], pj.get("version", "")))
        w("ライセンス: %s" % npm_license_expr(pj))
        repo = pj.get("repository")
        if isinstance(repo, dict):
            repo = repo.get("url")
        if repo:
            w("リポジトリ: %s" % repo)
        w(SEP)
        w("")
        files = license_files(folder)
        if files:
            for fp in files:
                if len(files) > 1:
                    w("--- %s ---" % os.path.basename(fp))
                w(read_text(fp).strip("\r\n").replace("\r\n", "\n"))
                w("")
        else:
            w("(ライセンス本文がパッケージに含まれていません。ライセンス: %s)" % npm_license_expr(pj))
            w("")

    # PDFium
    w(SEP)
    w("PDFium")
    w(SEP)
    w("")
    w("同梱の pdfium.dll（PDFium）のライセンスは、同じ場所にある pdfium-licenses フォルダに")
    w("収録されています。")
    w("")

    os.makedirs(os.path.dirname(out_path) or ".", exist_ok=True)
    with open(out_path, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(lines))

    print("出力: %s" % out_path)
    print("Rust クレート: %d 件 / JavaScript パッケージ: %d 件" % (len(crates), len(pkgs)))
    if no_license:
        print("警告: ライセンス本文が見つからないクレート（%d 件）:" % len(no_license))
        for s in no_license:
            print("  - " + s)
    if missing:
        print("警告: node_modules に見つからないパッケージ: " + ", ".join(sorted(set(missing))))
    return 0


if __name__ == "__main__":
    sys.exit(main())
