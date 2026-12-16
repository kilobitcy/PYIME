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

## 笔记本测速(联想 YogaPro 14s APH8,Ryzen 7 7840HS)
1. 下载 llama.cpp 官方预编译包 `llama-b13361-bin-win-cpu-x64.zip`(https://github.com/ggml-org/llama.cpp/releases/tag/b13361),解压到新建空目录,如 `C:\lmr\llama`。
2. 把本机 `/tmp/lmr/models/qwen3-0.6b-base-q4_k_m.gguf` 拷到 `C:\lmr\`,核对 `certutil -hashfile C:\lmr\qwen3-0.6b-base-q4_k_m.gguf SHA256` 等于 `1b7bf3fee4559b1f8d1ae0f4123278220a388e4a157d7e47b1e89376fd86800a`。
3. 接电源、关闭其他大程序,在 `C:\lmr\llama` 的 cmd 中运行:
   `llama-bench.exe -m C:\lmr\qwen3-0.6b-base-q4_k_m.gguf -p 16,32,64,128,256 -n 0 -t 4,8,16 -r 5 -o md > C:\lmr\bench-laptop.md 2> C:\lmr\bench-laptop-err.txt`
4. (可选)拔掉电源再跑一次,输出改名 `bench-laptop-battery.md`,并记下是否明显发热/掉电。
5. 把 `bench-laptop*.md`、`bench-laptop-err.txt` 贴回。
注:llama-bench 的 stderr 不含指令集信息(本机也是);本机构建用 `-march=native`(Xeon E5-2673 v3:AVX2、FMA,无 AVX-512),预编译包的指令集以其 release 说明为准。

## 折算方法
每键只算候选续算,约为一次处理"每键 token 数"个 token 的提示。设本机同线程数下 `llama-bench` 在最接近每键 token p95(本机实测 112)的 `pp` 档速度为 v本机(t/s),
本机实测每键 p95 为 T本机(ms),校正系数 r = T本机 ÷ (每键 token p95 ÷ v本机 × 1000)(反映逐候选续算、Python 开销与小批量固定开销)。
笔记本估计 p95 = r × 每键 token p95 ÷ v笔记本 × 1000,v笔记本取笔记本同档最快线程数的速度。
估计值与判定线 50 ms 相差不到 2 倍(25–100 ms)时,请用户在笔记本上装 Python 跑 `timing.py` 定论。

本机实测(Xeon E5-2673 v3,Python/llama-cpp-python,样本 2000,每键平均 11.2 候选、token p50 35 / p95 112):
| 线程 | 每键 p50 / p95 ms | pp128 t/s | 理想 p95(112 ÷ v)ms | r |
|---|---|---|---|---|
| 4 | 551.5 / 1556.1 | 228.0 | 491 | 3.17 |
| 8 | 347.8 / 960.4 | 437.1 | 256 | 3.75 |
RSS 增量约 730 MB(旧注"含 logits_all 缓冲约 148 MB"为未实测的上界,已被下文实测取代)。

### 新跑(复核后,8 线程,2000 样本,timing.py 加了分阶段 RSS 与提示 p95/最大)
`/tmp/lmr/out/timing-t8-v2.txt`:每键耗时 p50 347.0 / p95 949.1 / 最大 1967.6 ms(与上表 347.8 / 960.4 基本一致,保留上表);
提示耗时 p50 20.3 / p95 21.6 / 最大 81.1 ms。

### 常驻内存(实测,口径)
口径:读 `/proc/self/status` 的 VmRSS;基线在读完 prefix.tsv 之后取(已含 `llama_cpp` 导入,246 MB);权重 mmap 计入 RSS;线程 8。
旧报告里的"logits_all 缓冲约 148 MB"是按 `N_CTX × n_vocab × 4` 算的上界,未实测(scores 数组未初始化,只有写到的页才常驻),现已改为实测:

| 配置 | 基线 | 载入后 | 首次提示后 | 结束 | 增量 |
|---|---|---|---|---|---|
| logits_all=True(打分路径,2000 例) | 246 | 907 | 912 | 976 | 730 MB |
| logits_all=False 对照(`timing.py --no-logits`,50 例:载入 + 提示 + 各候选 eval,不算对数概率) | 246 | 907 | 909 | 913 | 667 MB |

- 逐 token logits 缓冲实际只多占约 63 MB(976 对 913;两次例数不同,仅作量级),不是 148 MB。
- 不含该缓冲的增量 667 MB,仍高于判定线 600 MB;载入后一步就到 907(权重 mmap 约 378 MB,其余约 280 MB 为 llama.cpp 的上下文、n_batch=256 的计算与输出缓冲等,未逐项拆分)。
  判定时以 667 MB 为准,不能按"扣除 148 后约 580 MB"过线;产品实现能否压到 600 MB 内(如减小 n_batch、n_ctx)未验证。
- 复现对照:`/tmp/lmr/venv/bin/python -I timing.py --cands /tmp/lmr/out/prefix.tsv --config config.json --threads 8 --no-logits`。

### 折算的局限
- r 里含 Python 分词、numpy 整词表 softmax(`score.py` `token_logprobs`)、`logits_all` 整词表 lm_head 等产品里不会有的开销,所以估计偏悲观。
- r 随线程数变化(4 线程 3.17、8 线程 3.75):笔记本估计应选与所用线程档对应的 r;笔记本线程数超过 8 时用 8 线程的 r,并注明。
- v 取的是 pp128 大批吞吐,而每键实际是几十 token 的小批;且 p95 时间与 p95 token 来自不同的边缘分布(并非同一批按键),所以只是近似。
