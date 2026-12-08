#!/usr/bin/env bash
# 取万象语法模型(CC BY 4.0,原样不改)到 installer/pyime.gram:先查本机缓存,哈希不对再下载。
# LTS 是可变标签;上游换文件后,换用须人工改下面的哈希与长度,并重跑回归与 chime_bench。
set -euo pipefail
cd "$(dirname "$0")/.."
URL=https://github.com/amzxyz/rime-wanxiang-data/releases/download/LTS/wanxiang-lts-zh-hans.gram
SHA=9f521bdb673cd6b75d48c720955b4fdccc0dcdf746bde605b810026e54448a2f
CACHE_DIR="$HOME/.cache/pyime"
CACHE="$CACHE_DIR/gram-${SHA:0:12}.gram"
ok() { [ -f "$1" ] && [ "$(sha256sum "$1" | cut -d' ' -f1)" = "$SHA" ]; }
if ! ok "$CACHE"; then
  mkdir -p "$CACHE_DIR"
  tmp=$(mktemp "$CACHE_DIR/download.XXXXXX")
  trap 'rm -f "$tmp"' EXIT
  echo "下载语法模型 $URL" >&2
  curl -fL --retry 3 -o "$tmp" "$URL"
  if ! ok "$tmp"; then
    echo "语法模型哈希不符(期望 $SHA),中止" >&2; exit 1
  fi
  mv "$tmp" "$CACHE"
fi
if ! ok installer/pyime.gram; then
  cp "$CACHE" installer/pyime.gram
fi
echo "installer/pyime.gram 就绪" >&2
