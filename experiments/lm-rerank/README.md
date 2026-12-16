# 语言模型重排原型(路线图第 7 项)

设计:`docs/superpowers/specs/2026-12-16-lm-rerank-prototype-design.md`;计划:`docs/superpowers/plans/2026-12-16-lm-rerank-prototype.md`。
只作可行性验证,不进产品。模型、虚拟环境、导出与打分结果都在 `/tmp/lmr/`,不入库。

## 准备
`experiments/lm-rerank/setup.sh /tmp/lmr`:llama.cpp b13361(llama-bench、llama-quantize、转换脚本)、uv 虚拟环境(llama-cpp-python 0.3.38)、
两个模型由官方 safetensors 转 Q4_K_M:

| 模型 | 来源(修订) | 许可证 | GGUF 大小 | sha256 |
|---|---|---|---|---|
| Qwen3-0.6B-Base | `Qwen/Qwen3-0.6B-Base`@da87bfb6 | Apache-2.0 | 396710400 字节(378 MiB) | `1b7bf3fee4559b1f8d1ae0f4123278220a388e4a157d7e47b1e89376fd86800a` |
| Qwen2.5-0.5B | `Qwen/Qwen2.5-0.5B`@060db649 | Apache-2.0 | 397812992 字节(379 MiB) | `711a474120ab848d195e4703e803ab7345822eb543fb999d280f83531f826748` |

## 流程
1. 导出候选(见计划 Task 2 Step 9):`/tmp/lmr/out/{dev,holdout,prefix,loo,reg}.tsv`。
2. 可达上限:`python3 fuse.py ceiling --cands /tmp/lmr/out/dev.tsv`。
3. 打分:`/tmp/lmr/venv/bin/python -I score.py --model … --cands … --prompt nl|say|doc --out …`。
4. 融合分 = LM 对数概率(sum 或按 token 平均) + λ×先验 + β×(是否引擎现首位);β 是现首位加成,足够大即退回不重排,只在 dev 上选。
   只在 dev 上选配置:`python3 fuse.py grid --cands /tmp/lmr/out/dev.tsv --lm <模型>-<提示>=<文件> … --write-config config.json`,提交 config.json。
5. holdout 只跑一次,再跑留一法与回归:`python3 fuse.py eval --cands … --lm … --config config.json`。
6. 延迟与内存:`timing.py`;笔记本见下节。

## 单测
`cd experiments/lm-rerank && /tmp/lmr/venv/bin/python -m unittest test_lmr -v`
