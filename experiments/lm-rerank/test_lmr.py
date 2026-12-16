"""lmr/fuse 单测:cd experiments/lm-rerank && python3 -m unittest test_lmr -v"""
import os
import tempfile
import unittest

import lmr
import score

HEAD = "id\tcat\tctx\tkeys\twant\tbase_top\ttext\tsource\tscore\tplain\n"


def case(base_top, rows, want=("甲",), cid="1"):
    return lmr.Case(cid, "c", "", "k", list(want), base_top, [lmr.Row(t, "Sentence", s, p) for t, s, p in rows])


class ReadTest(unittest.TestCase):
    def test_按id归并并跳过空候选(self):
        text = HEAD + "1\tc\t上文\tyige\t一个|以个\t一个\t一个\tWhole\t-3.5\t-3.5\n" \
                      "1\tc\t上文\tyige\t一个|以个\t一个\t以各\tSentence\t-9.25\t-10\n" \
                      "2\tc\t\tx\t某\t\t\t\t\t\n"
        with tempfile.NamedTemporaryFile("w", encoding="utf-8", suffix=".tsv", delete=False) as f:
            f.write(text)
        try:
            cs = lmr.read_cases(f.name)
        finally:
            os.unlink(f.name)
        self.assertEqual([c.id for c in cs], ["1", "2"])
        self.assertEqual(cs[0].want, ["一个", "以个"])
        self.assertEqual([r.text for r in cs[0].rows], ["一个", "以各"])
        self.assertEqual(cs[0].rows[1].plain, -10.0)
        self.assertEqual(cs[1].rows, [])


class RerankTest(unittest.TestCase):
    def test_lm分高的排前(self):
        c = case("乙", [("乙", -1.0, -1.0), ("甲", -2.0, -2.0)])
        lm = {("1", "乙"): (-20.0, 2), ("1", "甲"): (-5.0, 2)}
        self.assertEqual(lmr.rerank(c, lm, 0.0, "sum", "score", 10), ["甲", "乙"])

    def test_lam大时按引擎分(self):
        c = case("乙", [("乙", -1.0, -1.0), ("甲", -2.0, -2.0)])
        lm = {("1", "乙"): (-6.0, 2), ("1", "甲"): (-5.0, 2)}
        self.assertEqual(lmr.rerank(c, lm, 5.0, "sum", "score", 10)[0], "乙")

    def test_mean按token平均(self):
        c = case("乙", [("乙", 0.0, 0.0), ("甲", 0.0, 0.0)])
        lm = {("1", "乙"): (-6.0, 6), ("1", "甲"): (-4.0, 2)}
        self.assertEqual(lmr.rerank(c, lm, 0.0, "mean", "score", 10)[0], "乙")

    def test_引擎首位不在前k个时保留(self):
        c = case("Hello", [("甲", -1.0, -1.0)])
        self.assertEqual(lmr.rerank(c, {}, 0.0, "sum", "score", 10), ["Hello"])

    def test_k按先验截取(self):
        c = case("乙", [("乙", -1.0, -9.0), ("甲", -2.0, -1.0)])
        lm = {("1", "乙"): (-9.0, 1), ("1", "甲"): (-1.0, 1)}
        # 按 score 取前 1 个只剩 乙
        self.assertEqual(lmr.rerank(c, lm, 0.0, "sum", "score", 1), ["乙"])
        # 按 plain 取前 1 个只剩 甲,引擎首位 乙 不在其中,保留引擎首位
        self.assertEqual(lmr.rerank(c, lm, 0.0, "sum", "plain", 1), ["乙"])


class EvaluateTest(unittest.TestCase):
    def test_统计救回与跌出(self):
        a = case("乙", [("乙", 0, 0), ("甲", 0, 0)], cid="a")
        b = case("甲", [("甲", 0, 0), ("乙", 0, 0)], cid="b")
        r = lmr.evaluate([a, b], {"a": ["甲", "乙"], "b": ["乙", "甲"]})
        self.assertEqual((r["n"], r["base1"], r["top1"], r["top3"]), (2, 1, 1, 2))
        self.assertEqual([c.id for c in r["saved"]], ["a"])
        self.assertEqual([c.id for c in r["broken"]], ["b"])

    def test_可达(self):
        self.assertTrue(lmr.reachable(case("乙", [("乙", 0, 0), ("甲", -1, -1)]), "score", 10))
        self.assertFalse(lmr.reachable(case("乙", [("乙", 0, 0), ("甲", -1, -1)]), "score", 1))
        # 引擎首位不在 N-best 里时原样保留:首位即期望则可达
        self.assertTrue(lmr.reachable(case("甲", [("乙", 0, 0)]), "score", 10))
        self.assertFalse(lmr.reachable(case("丙", [("乙", 0, 0)]), "score", None))


class BetaTest(unittest.TestCase):
    def _case(self):
        return case("乙", [("乙", -3.0, -3.0), ("甲", -1.0, -1.0)])

    def test_beta够大时首位为引擎首位(self):
        c = self._case()
        # LM 与先验都偏向 甲
        lm = {("1", "乙"): (-20.0, 2), ("1", "甲"): (-5.0, 2)}
        self.assertEqual(lmr.rerank(c, lm, 1.0, "sum", "score", 10)[0], "甲")
        self.assertEqual(lmr.rerank(c, lm, 1.0, "sum", "score", 10, beta=100.0)[0], "乙")

    def test_beta为0与未传一致(self):
        c = self._case()
        lm = {("1", "乙"): (-20.0, 2), ("1", "甲"): (-5.0, 2)}
        self.assertEqual(lmr.rerank(c, lm, 0.5, "mean", "plain", 10, beta=0.0),
                         lmr.rerank(c, lm, 0.5, "mean", "plain", 10))
        self.assertEqual(lmr.rerank(c, lm, 0.0, "sum", "score", 10, beta=0.0), ["甲", "乙"])


class ScoreTest(unittest.TestCase):
    def test_token_logprobs(self):
        import math
        # 两个 token 的 logits 行;第一行均匀,第二行偏向 token 0
        rows = [[0.0, 0.0], [math.log(3.0), 0.0]]
        lp = score.token_logprobs(rows, [1, 0])
        self.assertAlmostEqual(lp[0], math.log(0.5))
        self.assertAlmostEqual(lp[1], math.log(0.75))

    def test_to_score取两种先验前limit个的并集(self):
        c = case("乙", [("乙", -1.0, -9.0), ("甲", -2.0, -1.0), ("丙", -3.0, -3.0)])
        self.assertEqual(sorted(r.text for r in score.to_score(c, 1)), ["乙", "甲"])


if __name__ == "__main__":
    unittest.main()
