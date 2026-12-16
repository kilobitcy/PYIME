"""语言模型打分:对导出候选算 log P(候选 | 提示 + 上文末尾 CTX_CHARS 字),自然对数。
  /tmp/lmr/venv/bin/python -I score.py --model /tmp/lmr/models/qwen3-0.6b-base-q4_k_m.gguf \
      --cands /tmp/lmr/out/dev.tsv --prompt nl --out /tmp/lmr/lm/qwen3-nl-dev.tsv [--threads 16] [--limit 40]
多候选共用同一提示的 KV:提示只算一次,每个候选从提示末尾续算(llama-cpp-python 的 eval 会先删掉 n_tokens 之后的 KV)。
"""
import argparse
import os
import sys
import time

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lmr  # noqa: E402

# 句首提示(超参,只在 dev 上选);有上文时接在提示之后
PROMPTS = {"nl": "\n", "say": "他说：", "doc": "以下是一段中文文字。\n"}
CTX_CHARS = 32
N_CTX = 256


def token_logprobs(rows, tokens):
    """rows[i] 为预测 tokens[i] 的 logits 行;返回各 token 的自然对数概率。"""
    x = np.asarray(rows, dtype=np.float64)
    m = x.max(axis=1, keepdims=True)
    lse = m[:, 0] + np.log(np.exp(x - m).sum(axis=1))
    return x[np.arange(len(tokens)), tokens] - lse


def to_score(case, limit):
    """要打分的候选:按 score 与 plain 两种先验各取前 limit 个的并集(融合时 K ≤ limit)。"""
    seen = {}
    for prior in ("score", "plain"):
        for r in lmr.top_k(case, prior, limit):
            seen.setdefault(r.text, r)
    return list(seen.values())


class Scorer:
    def __init__(self, model_path, threads):
        from llama_cpp import Llama

        self.llm = Llama(model_path=model_path, n_ctx=N_CTX, n_batch=N_CTX, n_threads=threads,
                         n_threads_batch=threads, logits_all=True, verbose=False)
        self.p = 0

    def prompt(self, text):
        """算提示的 KV 与 logits,返回提示 token 数(提示非空,至少 1 个 token)。"""
        self.llm.reset()
        toks = self.llm.tokenize(text.encode("utf-8"), add_bos=True)
        self.llm.eval(toks)
        self.p = len(toks)
        return self.p

    def score(self, text):
        """从提示末尾续算候选,返回 (对数概率总和, token 数)。"""
        toks = self.llm.tokenize(text.encode("utf-8"), add_bos=False)
        if self.p + len(toks) > N_CTX:
            raise ValueError(f"超出上下文:{self.p}+{len(toks)}")
        self.llm.n_tokens = self.p
        self.llm.eval(toks)
        rows = self.llm.scores[self.p - 1: self.p - 1 + len(toks)]
        return float(token_logprobs(rows, toks).sum()), len(toks)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("--cands", required=True)
    ap.add_argument("--prompt", choices=sorted(PROMPTS), required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--threads", type=int, default=16)
    ap.add_argument("--limit", type=int, default=40)
    a = ap.parse_args()
    cases = lmr.read_cases(a.cands)
    s = Scorer(a.model, a.threads)
    t0 = time.time()
    os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
    with open(a.out, "w", encoding="utf-8") as f:
        f.write("id\ttext\tlp\tntok\n")
        for i, c in enumerate(cases):
            rows = to_score(c, a.limit)
            if not rows:
                continue
            s.prompt(PROMPTS[a.prompt] + c.ctx[-CTX_CHARS:])
            for r in rows:
                lp, n = s.score(r.text)
                f.write(f"{c.id}\t{r.text}\t{lp:.4f}\t{n}\n")
            if (i + 1) % 100 == 0:
                print(f"{i + 1}/{len(cases)} {time.time() - t0:.0f}s", file=sys.stderr)
    print(f"完成 {len(cases)} 例,{time.time() - t0:.0f}s", file=sys.stderr)


if __name__ == "__main__":
    main()
