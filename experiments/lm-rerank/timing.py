"""每键重排延迟与内存(按 config.json 的模型、提示、先验、K):
  /tmp/lmr/venv/bin/python -I timing.py --cands /tmp/lmr/out/prefix.tsv --config config.json --threads 4 [--sample 2000]
每键耗时只计候选续算(输入过程中提示与上文不变,其 KV 可跨键复用);提示耗时另列。
"""
import argparse
import json
import os
import random
import statistics
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lmr  # noqa: E402
import score  # noqa: E402


def rss_mb():
    with open("/proc/self/status") as f:
        for line in f:
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) / 1024
    return float("nan")


def p(data, q):
    return statistics.quantiles(data, n=100)[q - 1]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cands", required=True)
    ap.add_argument("--config", required=True)
    ap.add_argument("--threads", type=int, required=True)
    ap.add_argument("--sample", type=int, default=2000)
    a = ap.parse_args()
    with open(a.config, encoding="utf-8") as f:
        cfg = json.load(f)
    model = cfg["lm_tag"].rsplit("-", 1)[0]
    prompt = cfg["lm_tag"].rsplit("-", 1)[1]
    path = f"/tmp/lmr/models/{model}-q4_k_m.gguf"
    cases = [c for c in lmr.read_cases(a.cands) if c.rows]
    cases = random.Random(0).sample(cases, min(a.sample, len(cases)))
    before = rss_mb()
    s = score.Scorer(path, a.threads)
    loaded = rss_mb()
    key_ms, prompt_ms, ncand, ntok = [], [], [], []
    for c in cases:
        rows = lmr.top_k(c, cfg["prior"], cfg["k"])
        t0 = time.perf_counter()
        s.prompt(score.PROMPTS[prompt] + c.ctx[-score.CTX_CHARS:])
        t1 = time.perf_counter()
        n = sum(s.score(r.text)[1] for r in rows)
        t2 = time.perf_counter()
        prompt_ms.append((t1 - t0) * 1000)
        key_ms.append((t2 - t1) * 1000)
        ncand.append(len(rows))
        ntok.append(n)
    end = rss_mb()
    buf = score.N_CTX * s.llm.n_vocab() * 4 / 2**20
    print(f"模型 {path}({os.path.getsize(path) / 2**20:.0f} MB),线程 {a.threads},样本 {len(cases)}")
    print(f"每键候选数 平均 {statistics.mean(ncand):.1f};每键 token p50 {p(ntok, 50):.0f} p95 {p(ntok, 95):.0f}")
    print(f"每键耗时 ms p50 {p(key_ms, 50):.1f} p95 {p(key_ms, 95):.1f} 最大 {max(key_ms):.1f};提示 p50 {p(prompt_ms, 50):.1f}")
    print(f"RSS MB 载入前 {before:.0f} 载入后 {loaded:.0f} 结束 {end:.0f};增量 {end - before:.0f}"
          f"(其中 logits_all 缓冲约 {buf:.0f},产品实现不需要)")


if __name__ == "__main__":
    main()
