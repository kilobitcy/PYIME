"""融合与评估(只用标准库,不读下载物):
  python3 fuse.py ceiling --cands /tmp/lmr/out/dev.tsv
  python3 fuse.py grid --cands /tmp/lmr/out/dev.tsv --lm qwen3-nl=/tmp/lmr/lm/qwen3-nl-dev.tsv [--lm …] [--write-config config.json]
  python3 fuse.py eval --cands /tmp/lmr/out/holdout.tsv --lm /tmp/lmr/lm/qwen3-nl-holdout.tsv --config config.json
"""
import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lmr  # noqa: E402

LAMS = [0, 0.02, 0.05, 0.1, 0.2, 0.3, 0.5, 0.75, 1, 1.5, 2, 3, 5]
BETAS = [0, 1, 2, 3, 5, 8, 13, 20, 40]
KS = [5, 10, 20, 40]


def pct(x, n):
    return f"{x}/{n} ({100 * x / n:.1f}%)"


def ceiling(cases):
    n = len(cases)
    base = sum(c.base_top in c.want for c in cases)
    print(f"例数 {n};现首位 {pct(base, n)}")
    for prior in ("score", "plain"):
        parts = [f"K={k}: {pct(sum(lmr.reachable(c, prior, k) for c in cases), n)}" for k in KS + [None]]
        print(f"先验 {prior} 可达首位上限 " + ";".join(parts))


def run(cases, lm, cfg):
    return lmr.evaluate(cases, {c.id: lmr.rerank(c, lm, cfg["lam"], cfg["norm"], cfg["prior"], cfg["k"], cfg.get("beta", 0)) for c in cases})


def grid(cases, lms, write):
    results = []
    for tag, lm in lms:
        for norm in ("sum", "mean"):
            for prior in ("score", "plain"):
                for k in KS:
                    for lam in LAMS:
                        for beta in BETAS:
                            cfg = {"lm_tag": tag, "norm": norm, "prior": prior, "k": k, "lam": lam, "beta": beta}
                            r = run(cases, lm, cfg)
                            results.append((r["top1"], r["top3"], cfg))
    # 首位优先、其次前 3;同分保持枚举顺序(先出现者)
    results.sort(key=lambda x: (-x[0], -x[1]))
    n = len(cases)
    print(f"例数 {n};现首位 {pct(sum(c.base_top in c.want for c in cases), n)}")
    for top1, top3, cfg in results[:15]:
        print(f"首位 {pct(top1, n)}  前3 {pct(top3, n)}  {json.dumps(cfg, ensure_ascii=False)}")
    for tag, _ in lms:
        best = next(x for x in results if x[2]["lm_tag"] == tag)
        print(f"[{tag}] 最佳 首位 {pct(best[0], n)} {json.dumps(best[2], ensure_ascii=False)}")
    if write:
        with open(write, "w", encoding="utf-8") as f:
            json.dump(results[0][2], f, ensure_ascii=False, indent=2)
            f.write("\n")
        print(f"已写 {write}")


def evaluate(cases, lm, cfg):
    r = run(cases, lm, cfg)
    n = len(cases)
    reach = sum(lmr.reachable(c, cfg["prior"], cfg["k"]) for c in cases)
    gain, room = r["top1"] - r["base1"], reach - r["base1"]
    print(f"配置 {json.dumps(cfg, ensure_ascii=False)}")
    print(f"例数 {n};现首位 {pct(r['base1'], n)};重排首位 {pct(r['top1'], n)};重排前3 {pct(r['top3'], n)}")
    print(f"提升 {100 * gain / n:+.1f} 个百分点;可达上限 {pct(reach, n)};救回可救部分 {gain}/{room}"
          + (f" ({100 * gain / room:.0f}%)" if room > 0 else ""))
    for title, key in (("救回首位", "saved"), ("跌出首位", "broken")):
        print(f"{title} {len(r[key])}:")
        for c in r[key]:
            print(f"  [{c.cat}] {c.keys} 上文「{c.ctx}」→ {'|'.join(c.want)}(原首位 {c.base_top})")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["ceiling", "grid", "eval"])
    ap.add_argument("--cands", required=True)
    ap.add_argument("--lm", action="append", default=[])
    ap.add_argument("--config")
    ap.add_argument("--write-config")
    a = ap.parse_args()
    cases = lmr.read_cases(a.cands)
    if a.mode == "ceiling":
        ceiling(cases)
    elif a.mode == "grid":
        lms = [(s.split("=", 1)[0], lmr.read_lm(s.split("=", 1)[1])) for s in a.lm]
        grid(cases, lms, a.write_config)
    else:
        with open(a.config, encoding="utf-8") as f:
            cfg = json.load(f)
        evaluate(cases, lmr.read_lm(a.lm[0]), cfg)


if __name__ == "__main__":
    main()
