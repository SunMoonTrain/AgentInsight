#!/bin/sh
# 出正式安装包：去掉本机路径再编译，打包后检查没有夹带用户名和口令。不会上传。
set -e
cd "$(dirname "$0")/.."
home=$(cygpath -w "$HOME"); here=$(cygpath -w "$PWD")
CARGO_ENCODED_RUSTFLAGS=$(printf '%s\037%s' "--remap-path-prefix=$home=home" "--remap-path-prefix=$here=src")
export CARGO_ENCODED_RUSTFLAGS
cargo build --release
# 只借用 Tauri 的打包器生成 NSIS 安装包，程序本身不依赖 Tauri
npx --yes @tauri-apps/cli@2.13.1 bundle
exe=target/release/agentinsight.exe
name=$(basename "$HOME")
if grep -aqi "users.$name" "$exe"; then echo "程序里还有本机路径，不要发布" >&2; exit 1; fi
cfg="$APPDATA/AgentInsight/config.json"
if [ -f "$cfg" ]; then
  token=$(sed -n 's/.*"token": *"\([0-9a-f]*\)".*/\1/p' "$cfg")
  if [ -n "$token" ] && grep -aqF "$token" "$exe"; then echo "程序里有口令，不要发布" >&2; exit 1; fi
fi
ls -l target/release/bundle/nsis/*.exe
