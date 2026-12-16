#!/usr/bin/env bash
# 准备语言模型重排原型环境(全部放工作目录,不进项目):
# llama.cpp b13361(llama-bench、llama-quantize、转换脚本)、uv 虚拟环境、两个模型的 Q4_K_M GGUF。
# 用法:experiments/lm-rerank/setup.sh [工作目录,缺省 /tmp/lmr]
set -euo pipefail
W=${1:-/tmp/lmr}
TAG=b13361
mkdir -p "$W/models" "$W/hf"

if [ ! -d "$W/llama.cpp" ]; then
  git clone --depth 1 --branch "$TAG" https://github.com/ggml-org/llama.cpp "$W/llama.cpp"
fi
cmake -S "$W/llama.cpp" -B "$W/llama.cpp/build" -DCMAKE_BUILD_TYPE=Release -DGGML_NATIVE=ON -DLLAMA_CURL=OFF >/dev/null
cmake --build "$W/llama.cpp/build" -j --target llama-bench llama-quantize >/dev/null

if [ ! -x "$W/venv/bin/python" ]; then
  uv venv "$W/venv" --python 3.12
fi
uv pip install --python "$W/venv/bin/python" -r "$W/llama.cpp/requirements/requirements-convert_hf_to_gguf.txt"
CMAKE_ARGS="-DGGML_NATIVE=ON" uv pip install --python "$W/venv/bin/python" numpy "llama-cpp-python==0.3.38"

# 模型:官方 safetensors(钉修订号)→ F16 GGUF → Q4_K_M
fetch() {  # $1 仓库 $2 修订 $3 输出名
  local dir="$W/hf/$3"
  mkdir -p "$dir"
  for f in config.json generation_config.json merges.txt model.safetensors tokenizer.json tokenizer_config.json vocab.json LICENSE; do
    [ -s "$dir/$f" ] || curl -fsSL --retry 3 -o "$dir/$f" "https://huggingface.co/$1/resolve/$2/$f"
  done
  if [ ! -s "$W/models/$3-q4_k_m.gguf" ]; then
    # 转换脚本依赖其同目录的 conversion 包,而 -I 不含脚本目录:显式只加 llama.cpp 目录,不引入当前目录
    "$W/venv/bin/python" -I -c 'import sys, runpy; d = sys.argv[1]; sys.path.insert(0, d); sys.argv = [d + "/convert_hf_to_gguf.py"] + sys.argv[2:]; runpy.run_path(sys.argv[0], run_name="__main__")' \
      "$W/llama.cpp" "$dir" --outtype f16 --outfile "$W/models/$3-f16.gguf"
    "$W/llama.cpp/build/bin/llama-quantize" "$W/models/$3-f16.gguf" "$W/models/$3-q4_k_m.gguf" Q4_K_M >/dev/null
    rm -f "$W/models/$3-f16.gguf"
  fi
}
fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd qwen3-0.6b-base
fetch Qwen/Qwen2.5-0.5B 060db6499f32faf8b98477b0a26969ef7d8b9987 qwen2.5-0.5b

ls -l "$W/models"
sha256sum "$W/models"/*.gguf
