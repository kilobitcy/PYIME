"""语言模型重排原型共用函数:读导出与打分、重排、可达上限、统计。只用标准库。"""
import csv
from dataclasses import dataclass, field


@dataclass
class Row:
    text: str
    source: str
    score: float
    plain: float


@dataclass
class Case:
    id: str
    cat: str
    ctx: str
    keys: str
    want: list
    base_top: str
    rows: list = field(default_factory=list)


def _reader(f):
    return csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE)


def read_cases(path):
    """读 Rust 导出的长表,按 id 归并、保持出现顺序;空候选行只建例不加候选。"""
    cases = {}
    with open(path, encoding="utf-8", newline="") as f:
        for r in _reader(f):
            c = cases.get(r["id"])
            if c is None:
                c = cases[r["id"]] = Case(r["id"], r["cat"], r["ctx"], r["keys"], r["want"].split("|"), r["base_top"])
            if r["text"]:
                c.rows.append(Row(r["text"], r["source"], float(r["score"]), float(r["plain"])))
    return list(cases.values())


def read_lm(path):
    """读打分结果:(id, 候选) → (对数概率总和, token 数)。"""
    with open(path, encoding="utf-8", newline="") as f:
        return {(r["id"], r["text"]): (float(r["lp"]), int(r["ntok"])) for r in _reader(f)}


def top_k(case, prior, k):
    """按先验(score 或 plain)取前 k 个吃满候选;k 为 None 取全部。"""
    rows = sorted(case.rows, key=lambda r: -getattr(r, prior))
    return rows if k is None else rows[:k]


def rerank(case, lm, lam, norm, prior, k, beta=0.0):
    """重排后的候选文字序列。融合分 = LM 项 + lam × 先验 + beta × (是否引擎现首位)。
    beta 是引擎现首位加成,足够大即退回不重排。引擎首位不在前 k 个吃满候选里时(英文、纠错、前缀词等)原样保留引擎首位。"""
    rows = top_k(case, prior, k)
    if case.base_top not in {r.text for r in rows}:
        return [case.base_top]

    def fused(r):
        lp, n = lm[(case.id, r.text)]
        return (lp if norm == "sum" else lp / n) + lam * getattr(r, prior) + (beta if r.text == case.base_top else 0.0)

    return [r.text for r in sorted(rows, key=fused, reverse=True)]


def reachable(case, prior, k):
    """按 rerank 的规则,首位能否是期望:可重排时看期望是否在前 k 个里,否则看引擎首位。"""
    texts = {r.text for r in top_k(case, prior, k)}
    if case.base_top not in texts:
        return case.base_top in case.want
    return any(w in texts for w in case.want)


def evaluate(cases, ranked):
    """ranked: id → 重排后序列。返回用例数、基线首位、重排首位、重排前 3、救回与跌出的例。"""
    out = {"n": len(cases), "base1": 0, "top1": 0, "top3": 0, "saved": [], "broken": []}
    for c in cases:
        seq = ranked[c.id]
        before = c.base_top in c.want
        after = bool(seq) and seq[0] in c.want
        out["base1"] += before
        out["top1"] += after
        out["top3"] += any(t in c.want for t in seq[:3])
        if after and not before:
            out["saved"].append(c)
        if before and not after:
            out["broken"].append(c)
    return out
