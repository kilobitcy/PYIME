# 语言模型重排原型 实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 验证通用小语言模型对 PYIME 吃满输入的候选重排,能否在准确率、延迟、体积三方面同时达到设计文档的判定线。

**Architecture:** 引擎新增仅供评测的 `Engine::nbest`(整段词 + 束内全部整句路径及引擎得分),三个评测测试可选导出候选长表;Python 原型(`experiments/lm-rerank/`)用 llama-cpp-python 在 CPU 上算 log P(候选 | 提示+上文),与引擎得分线性融合,在 Chime dev 上定唯一配置,再一次性跑 holdout、留一法、回归;另测本机每键延迟,并给出笔记本 `llama-bench` 折算方法。

**Tech Stack:** Rust(pyime-engine 测试)、Python 3.12 + numpy + llama-cpp-python 0.3.38(uv 虚拟环境)、llama.cpp b13361(`llama-bench`、`llama-quantize`、`convert_hf_to_gguf.py`)、模型 Qwen3-0.6B-Base 与 Qwen2.5-0.5B(均 Apache-2.0,由官方 safetensors 转 Q4_K_M)。

设计文档:`docs/superpowers/specs/2026-12-16-lm-rerank-prototype-design.md`。

## Global Constraints

- 不改现有候选:`candidates`/`candidates_after` 的输出逐例不变(Chime dev 名次比对"救回 0、跌出 0、其余变化 0";回归名次同样零变化)。
- 判定线(全部满足才进接入设计):holdout 全拼首位比基线高 ≥ 8 个百分点;笔记本每键重排 p95 ≤ 50 ms;模型文件 ≤ 500 MB;常驻内存增量 ≤ 600 MB;带 `user.txt` 的留一法首位不低于不重排时。
- 归一化方式、λ、句首提示、K、模型、先验口径**只在 `dev_suite` 上选**;选定后先把 `config.json` 提交,再跑 holdout,holdout 只跑一次;不按个别用例调。
- Chime 数据钉在提交 9972eed(本机 `/tmp/chime-src/chime`)。
- 模型、虚拟环境、llama.cpp 源码与构建、导出与打分结果放 `/tmp/lmr/`,不入库;下载物各放独立目录;读取下载物(GGUF、safetensors)的 Python 一律 `python -I`。
- 代码注释、commit message 用简体中文;commit 用 `git commit -F /tmp/pyime-commit-msg.txt`,消息末尾 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`。不 push(要 push 先问用户)。
- clippy 告警数不得增加(改动前后用同一命令计数)。

## 文件结构

| 文件 | 职责 |
|---|---|
| `crates/pyime-engine/src/engine.rs` | 拆出 `sentence_paths`(不限名额的整句路径);新增 `Scored`、`Engine::nbest` 与单测 |
| `crates/pyime-engine/tests/common/mod.rs`(新) | 导出长表的表头与逐例格式化 `cands_lines` |
| `crates/pyime-engine/tests/chime_bench.rs` | `PYIME_CANDS_OUT`、`PYIME_CANDS_PREFIXES` 导出 |
| `crates/pyime-engine/tests/loo_bench.rs` | `PYIME_CANDS_OUT` 导出(cat=`loo`) |
| `crates/pyime-engine/tests/regression.rs` | `PYIME_CANDS_OUT` 导出(cat=`reg`) |
| `experiments/lm-rerank/lmr.py`(新) | 读导出与打分、重排、可达上限、统计(只用标准库) |
| `experiments/lm-rerank/fuse.py`(新) | 命令行:`ceiling` / `grid` / `eval` |
| `experiments/lm-rerank/score.py`(新) | 语言模型打分(`Scorer`、`token_logprobs`) |
| `experiments/lm-rerank/timing.py`(新) | 每键延迟与内存 |
| `experiments/lm-rerank/setup.sh`(新) | 构建 llama.cpp、建虚拟环境、下载并转换模型 |
| `experiments/lm-rerank/test_lmr.py`(新) | Python 单测 |
| `experiments/lm-rerank/README.md`(新) | 运行方法、模型来源、笔记本 `llama-bench` 步骤与折算方法 |
| `experiments/lm-rerank/config.json`(新) | dev 上选定的唯一配置 |
| `docs/superpowers/specs/2026-12-16-lm-rerank-prototype-design.md` | 追加"实测"节与结论 |

导出长表格式(制表符分隔,UTF-8,首行表头,每个 N-best 候选一行;N-best 为空的例写一行、后四列为空):

```
id	cat	ctx	keys	want	base_top	text	source	score	plain
```

`base_top` 是 `candidates_after` 的首位(现产品首位);`score` 是引擎排序分(整句含句中模型分),`plain` 是扣掉句中模型分的分(整段词两者相同);`want` 为 `|` 分隔的备选。

---

### Task 1: 引擎 `nbest` 测试入口

**Files:**
- Modify: `crates/pyime-engine/src/engine.rs`(`sentences` 约 670–752 行;`Engine` impl 内 `candidates_after` 之后;tests 模块)

**Interfaces:**
- Produces: `pub struct Scored { pub cand: Candidate, pub score: f64, pub plain: f64 }`;`pub fn nbest(&self, input: &str, context: &str) -> Vec<Scored>`(只含 `consumed == input.len()` 的整段词与整句,按文字去重留高分,按 `score` 从高到低)。

- [ ] **Step 1: 记录改动前基线**

```bash
cd /data/bak20250527/PYIME && mkdir -p /tmp/lmr/out
CHIME_TSV=/tmp/chime-src/chime/benchmarks/dev_suite.tsv PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram \
  PYIME_RANKS_OUT=/tmp/lmr/out/base-dev-ranks.tsv cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture | tail -3
PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram PYIME_EN=$PWD/installer/pyime.en \
  PYIME_RANKS_OUT=/tmp/lmr/out/base-reg-ranks.tsv cargo test -q -p pyime-engine --release --test regression -- --ignored --nocapture 2>&1 | grep '^通过 [0-9]*/[0-9]*$'
cargo clippy -q --workspace --all-targets 2>&1 | grep -c '^warning' > /tmp/lmr/out/clippy-base.txt; cat /tmp/lmr/out/clippy-base.txt
```
Expected:chime 合计行首位 855;回归 `通过 76/78`(回归测试本身因 2 例未过而失败,属既有状态);记下 clippy 计数。

- [ ] **Step 2: 写失败的单测**(加到 `engine.rs` 的 `mod tests` 末尾)

```rust
    #[test]
    fn nbest覆盖现有吃满候选且不受整句名额限制() {
        let e = engine(&[
            ("yi", "一", 50_000), ("yi", "以", 40_000), ("yi", "已", 30_000), ("yi", "意", 20_000),
            ("ge", "个", 50_000), ("ge", "各", 40_000), ("ge", "歌", 30_000), ("ge", "格", 20_000),
            ("yi ge", "一个", 60_000),
        ]);
        let all = e.nbest("yige", "");
        let texts: Vec<&str> = all.iter().map(|s| s.cand.text.as_str()).collect();
        for c in e.candidates("yige").iter().filter(|c| c.consumed == 4 && matches!(c.source, Source::Whole | Source::Sentence)) {
            assert!(texts.contains(&c.text.as_str()), "{} 不在 nbest", c.text);
        }
        // 4×4 种整句,现有候选只出 3+2+1 条整句;nbest 应给出束内全部(精确束宽 12)
        let sents = all.iter().filter(|s| s.cand.source == Source::Sentence).count();
        assert!(sents > SENTENCES + 3, "整句只有 {sents} 条");
        assert!(all.iter().all(|s| s.cand.consumed == 4), "混进了没吃满的候选");
        assert!(all.windows(2).all(|w| w[0].score >= w[1].score), "未按得分排序");
        let mut uniq = texts.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), texts.len(), "文字重复");
        let whole = all.iter().find(|s| s.cand.text == "一个").unwrap();
        assert_eq!(whole.score, whole.plain, "整段词的两种得分应相同");
    }
```

- [ ] **Step 3: 运行,确认编译失败**

Run: `cargo test -q -p pyime-engine --lib nbest 2>&1 | tail -5`
Expected: 编译错误 `no method named nbest`。

- [ ] **Step 4: 拆出 `sentence_paths`**

把 `fn sentences(...)` 从开头到 `let mut out: Vec<(Candidate, f64, bool, f64)> = Vec::new();` 之后的路径回溯循环(到 `// 三档:` 注释之前)整体移入新函数 `sentence_paths`,并把循环里的 `out.len() < BEAM` 改为 `out.len() < limit`;`sentences` 改为调用它再分档。改后两个函数的头与衔接处如下(函数体中间部分原样保留):

```rust
/// 在 [0, far] 上做束搜索 Viterbi,返回至多 `SENTENCES` 条拆成 ≥2 个词的整句(得分从高到低)。
/// `bigram(上文, 词)` 给相邻词的搭配加分,`model` 是其中来自语法模型的部分;
/// 返回 (候选, 得分, 是否精确, 扣掉句中语法模型分后的得分)。
/// 相邻两词之间若是抢音切分(见 `pinyin::steals`),另扣 `SPLIT_PENALTY` 及后一词的个人学习加分。
fn sentences(input: &str, words: &[Word], far: usize, bigram: &dyn Fn(&str, &str) -> f64, model: &dyn Fn(&str, &str) -> f64) -> Vec<(Candidate, f64, bool, f64)> {
    let out = sentence_paths(input, words, far, bigram, model, BEAM);
    // 三档:精确 / 仅模糊 / 含残缺音节;各档按得分,取 3+2+1 条,免得被前一档的噪声挤掉
    let class = |s: &(Candidate, f64, bool, f64)| if s.2 { 0 } else if s.0.fuzzy > 0 { 1 } else { 2 };
    // ……(原有分档与合排代码不变)……
    picked
}

/// 束搜索到达 `far` 的整句路径:拆成 ≥2 个词、按文字去重、得分从高到低,至多 `limit` 条。
/// 返回值各项同 `sentences`。
fn sentence_paths(input: &str, words: &[Word], far: usize, bigram: &dyn Fn(&str, &str) -> f64, model: &dyn Fn(&str, &str) -> f64, limit: usize) -> Vec<(Candidate, f64, bool, f64)> {
    // best[pos] = 到达 pos 的前 BEAM 条路径:(得分, 词下标, 前驱位置上的名次, 路径末尾几个字)
    // ……(原有束搜索与回溯代码,仅 `out.len() < BEAM` 改为 `out.len() < limit`)……
    out
}
```

- [ ] **Step 5: 加 `Scored` 与 `nbest`**

在 `pub enum Source` 定义之后加:

```rust
/// 仅供评测(语言模型重排原型):吃满输入的候选及引擎得分。
/// `score` 为排序分(整句含句中语法模型分),`plain` 为扣掉句中模型分的分;整段词两者相同,均为 `词分 - WORD_COST`。
#[derive(Debug, Clone)]
pub struct Scored {
    pub cand: Candidate,
    pub score: f64,
    pub plain: f64,
}
```

在 `impl Engine` 的 `candidates_after` 之后加:

```rust
    /// 仅供评测:吃满整段输入的整段词与束内全部整句路径(不受 3+2+1 名额限制),按文字去重留高分,
    /// 按 `score` 从高到低。不含英文、符号、纠错与前缀词;不影响 `candidates*`。
    pub fn nbest(&self, input: &str, context: &str) -> Vec<Scored> {
        let len = input.len();
        let words = self.words(input, context);
        let mut out: Vec<Scored> = words
            .iter()
            .filter(|w| w.start == 0 && w.end == len)
            .map(|w| {
                let s = w.score - WORD_COST;
                let cand = Candidate { text: w.text.clone(), consumed: len, fuzzy: w.fuzzy, pairs: w.pairs, cuts: w.cuts.clone(), parts: Vec::new(), source: Source::Whole, fixed: None };
                Scored { cand, score: s, plain: s }
            })
            .collect();
        if words.iter().any(|w| w.end == len) {
            let bigram = |ctx: &str, w: &str| self.gram_bonus(ctx, w);
            let model = |ctx: &str, w: &str| self.model_bonus(ctx, w);
            for (cand, score, _, plain) in sentence_paths(input, &words, len, &bigram, &model, usize::MAX) {
                out.push(Scored { cand, score, plain });
            }
        }
        out.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut seen = std::collections::HashSet::new();
        out.retain(|s| seen.insert(s.cand.text.clone()));
        out
    }
```

- [ ] **Step 6: 跑单测与全部测试**

Run: `cargo test -q -p pyime-engine --lib nbest && cargo test -q --workspace 2>&1 | grep -E '^test result|FAILED|panicked'`
Expected: 新测试 PASS;所有 `test result: ok`。

- [ ] **Step 7: 验证现有候选零变化与 clippy**

```bash
CHIME_TSV=/tmp/chime-src/chime/benchmarks/dev_suite.tsv PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram \
  PYIME_RANKS_BASE=/tmp/lmr/out/base-dev-ranks.tsv cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture | grep '与基线比对'
PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram PYIME_EN=$PWD/installer/pyime.en \
  PYIME_RANKS_BASE=/tmp/lmr/out/base-reg-ranks.tsv cargo test -q -p pyime-engine --release --test regression -- --ignored --nocapture 2>&1 | grep '与基线比对'
cargo clippy -q --workspace --all-targets 2>&1 | grep -c '^warning'; cat /tmp/lmr/out/clippy-base.txt
```
Expected:两行都是 `救回首位 0,跌出首位 0,其余变化 0`;clippy 两个计数相同。

- [ ] **Step 8: 提交**

`/tmp/pyime-commit-msg.txt`:
```
引擎:新增仅供评测的 nbest(吃满输入的整段词与束内全部整句及得分)

整句束搜索拆出 sentence_paths(名额上限作参数),sentences 行为不变;
Chime dev 与回归逐例名次零变化。供语言模型重排原型导出候选。

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```
```bash
git add crates/pyime-engine/src/engine.rs && git commit -F /tmp/pyime-commit-msg.txt
```

---

### Task 2: 评测导出候选长表

**Files:**
- Create: `crates/pyime-engine/tests/common/mod.rs`
- Modify: `crates/pyime-engine/tests/chime_bench.rs`、`tests/loo_bench.rs`、`tests/regression.rs`

**Interfaces:**
- Consumes: `Engine::nbest`、`Scored`(Task 1)。
- Produces: `common::CANDS_HEADER: &str`;`common::cands_lines(id: &str, cat: &str, ctx: &str, keys: &str, want: &str, base_top: &str, nbest: &[Scored]) -> String`;导出文件 `/tmp/lmr/out/{dev,holdout,prefix,loo,reg}.tsv`(格式见文件结构节)。

- [ ] **Step 1: 写失败的格式单测**(加到 `chime_bench.rs` 的 `解析只取全拼并拆备选` 之后,文件顶部加 `mod common;`)

```rust
#[test]
fn 导出行格式() {
    use pyime_engine::engine::{Candidate, Scored, Source};
    let c = |t: &str, s: Source| Candidate { text: t.into(), consumed: 4, fuzzy: 0, pairs: 0, cuts: vec![], parts: vec![], source: s, fixed: None };
    let v = [
        Scored { cand: c("一个", Source::Whole), score: -3.5, plain: -3.5 },
        Scored { cand: c("以各", Source::Sentence), score: -9.25, plain: -10.0 },
    ];
    assert_eq!(
        common::cands_lines("7", "c", "上文", "yige", "一个", "一个", &v),
        "7\tc\t上文\tyige\t一个\t一个\t一个\tWhole\t-3.5000\t-3.5000\n7\tc\t上文\tyige\t一个\t一个\t以各\tSentence\t-9.2500\t-10.0000\n"
    );
    // N-best 为空也留一行,保证每例都在导出里
    assert_eq!(common::cands_lines("8", "c", "", "x", "某", "", &[]), "8\tc\t\tx\t某\t\t\t\t\t\n");
}
```

- [ ] **Step 2: 运行确认失败**

Run: `cargo test -q -p pyime-engine --test chime_bench 导出行格式 2>&1 | tail -3`
Expected: 编译错误(找不到 `common` 模块文件)。

- [ ] **Step 3: 写 `tests/common/mod.rs`**

```rust
//! 评测共用:导出吃满输入的 N-best 候选长表,供语言模型重排原型(experiments/lm-rerank/README.md)。
use pyime_engine::engine::Scored;

/// 长表表头;每个 N-best 候选一行。
pub const CANDS_HEADER: &str = "id\tcat\tctx\tkeys\twant\tbase_top\ttext\tsource\tscore\tplain\n";

/// 一例的导出行。`base_top` 为现产品首位,`want` 为 `|` 分隔的备选;N-best 为空时写一行、后四列为空。
pub fn cands_lines(id: &str, cat: &str, ctx: &str, keys: &str, want: &str, base_top: &str, nbest: &[Scored]) -> String {
    let head = format!("{id}\t{cat}\t{ctx}\t{keys}\t{want}\t{base_top}");
    if nbest.is_empty() {
        return format!("{head}\t\t\t\t\n");
    }
    nbest.iter().map(|s| format!("{head}\t{}\t{:?}\t{:.4}\t{:.4}\n", s.cand.text, s.cand.source, s.score, s.plain)).collect()
}
```

- [ ] **Step 4: 运行确认通过**

Run: `cargo test -q -p pyime-engine --test chime_bench 导出行格式`
Expected: PASS。

- [ ] **Step 5: chime_bench 导出**

文件头注释末尾加两行:
```rust
//! `PYIME_CANDS_OUT=文件` 导出每例吃满输入的 N-best 候选长表(语言模型重排原型用);
//! 再设 `PYIME_CANDS_PREFIXES=1` 时改为导出每例拼音的各个前缀(cat=prefix,测每键延迟用)。
```
`chime评测集` 中,`let mut ranks = String::new();` 之后加:
```rust
    let cands_out = std::env::var("PYIME_CANDS_OUT").ok();
    let prefixes = std::env::var("PYIME_CANDS_PREFIXES").is_ok();
    let mut dump = String::from(common::CANDS_HEADER);
```
把 `for c in &cases {` 改为 `for (id, c) in cases.iter().enumerate() {`,并在循环体末尾(`ranks += …` 之后)加:
```rust
        if cands_out.is_some() {
            if prefixes {
                for end in c.keys.char_indices().map(|(i, ch)| i + ch.len_utf8()) {
                    let keys = &c.keys[..end];
                    let top = engine.candidates_after(keys, &c.ctx).first().map_or(String::new(), |x| x.text.clone());
                    dump += &common::cands_lines(&format!("{id}.{end}"), "prefix", &c.ctx, keys, &c.want.join("|"), &top, &engine.nbest(keys, &c.ctx));
                }
            } else {
                let top = cands.first().map_or("", |x| x.text.as_str());
                dump += &common::cands_lines(&id.to_string(), &c.cat, &c.ctx, &c.keys, &c.want.join("|"), top, &engine.nbest(&c.keys, &c.ctx));
            }
        }
```
函数末尾(`PYIME_RANKS_OUT` 写盘之后)加:
```rust
    if let Some(p) = cands_out {
        std::fs::write(p, &dump).unwrap();
    }
```

- [ ] **Step 6: loo_bench 导出**

文件头 `use` 之前加 `mod common;`;头注释末尾加 `//! 加 `PYIME_CANDS_OUT=文件` 导出每例(忘掉该词后)的 N-best 候选长表(cat=loo)。`。在 `let (mut h1, mut h3, mut h6) = (0, 0, 0);` 之后加:
```rust
    let cands_out = std::env::var("PYIME_CANDS_OUT").ok();
    let mut dump = String::from(common::CANDS_HEADER);
```
把循环改为带编号并复用候选:
```rust
    for (n, (typed, word)) in samples.iter().enumerate() {
        engine.set_user(UserModel::import(&text, 0));
        engine.forget(word);
        let cands = engine.candidates(typed);
        let rank = cands.iter().position(|c| &c.text == word).map_or(0, |i| i + 1);
        if cands_out.is_some() {
            let top = cands.first().map_or("", |c| c.text.as_str());
            dump += &common::cands_lines(&n.to_string(), "loo", "", typed, word, top, &engine.nbest(typed, ""));
        }
        // ……(原有 h1/h3/h6 与 ranks.insert 不变)……
    }
```
`println!("样本 …")` 之后加:
```rust
    if let Some(p) = cands_out {
        std::fs::write(p, &dump).unwrap();
    }
```

- [ ] **Step 7: regression 导出**

文件头 `use` 之前加 `mod common;`;头注释加 `//! `PYIME_CANDS_OUT=文件` 导出每例 N-best 候选长表(cat=reg),在断言前写盘。`。`let mut ranks = String::new();` 之后加:
```rust
    let cands_out = std::env::var("PYIME_CANDS_OUT").ok();
    let mut dump = String::from(common::CANDS_HEADER);
```
`for &(input, want, max) in &cases {` 改为 `for (id, &(input, want, max)) in cases.iter().enumerate() {`,循环末尾加:
```rust
        if cands_out.is_some() {
            let top = cands.first().map_or("", |c| c.text.as_str());
            dump += &common::cands_lines(&id.to_string(), "reg", "", input, want, top, &engine.nbest(input, ""));
        }
```
`PYIME_RANKS_OUT` 写盘之后、最后的 `println!("通过 …")` 之前加:
```rust
    if let Some(p) = cands_out {
        std::fs::write(p, &dump).unwrap();
    }
```

- [ ] **Step 8: 测试、零变化与 clippy**

```bash
cargo test -q --workspace 2>&1 | grep -E '^test result|FAILED|panicked'
CHIME_TSV=/tmp/chime-src/chime/benchmarks/dev_suite.tsv PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram \
  PYIME_RANKS_BASE=/tmp/lmr/out/base-dev-ranks.tsv cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture | grep '与基线比对'
cargo clippy -q --workspace --all-targets 2>&1 | grep -c '^warning'; cat /tmp/lmr/out/clippy-base.txt
```
Expected:全部 ok;`救回首位 0,跌出首位 0,其余变化 0`;clippy 计数相同。

- [ ] **Step 9: 生成五份导出**

```bash
D="PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram"
B=/tmp/chime-src/chime/benchmarks
env $D CHIME_TSV=$B/dev_suite.tsv PYIME_CANDS_OUT=/tmp/lmr/out/dev.tsv cargo test -q -p pyime-engine --release --test chime_bench -- --ignored >/dev/null
env $D CHIME_TSV=$B/test_holdout.tsv PYIME_CANDS_OUT=/tmp/lmr/out/holdout.tsv cargo test -q -p pyime-engine --release --test chime_bench -- --ignored >/dev/null
env $D CHIME_TSV=$B/test_holdout.tsv PYIME_CANDS_OUT=/tmp/lmr/out/prefix.tsv PYIME_CANDS_PREFIXES=1 cargo test -q -p pyime-engine --release --test chime_bench -- --ignored >/dev/null
env $D PYIME_USER=/tmp/user.txt PYIME_CANDS_OUT=/tmp/lmr/out/loo.tsv cargo test -q -p pyime-engine --release --test loo_bench -- --ignored >/dev/null
env $D PYIME_EN=$PWD/installer/pyime.en PYIME_CANDS_OUT=/tmp/lmr/out/reg.tsv cargo test -q -p pyime-engine --release --test regression -- --ignored >/dev/null 2>&1
for f in dev holdout prefix loo reg; do printf '%s ' $f; cut -f1 /tmp/lmr/out/$f.tsv | tail -n +2 | sort -u | wc -l; done
```
Expected:各文件例数 dev 1186、holdout 950、loo 与 `loo_bench` 打印的样本数相同、reg 与回归用例数相同(含英文用例);prefix 例数等于 holdout 全部拼音的字符数之和。回归命令因既有 2 例未过返回失败,属预期,文件已在断言前写出。

- [ ] **Step 10: 提交**

`/tmp/pyime-commit-msg.txt`:
```
评测:chime_bench/loo_bench/regression 可选导出 N-best 候选长表

PYIME_CANDS_OUT 写每例吃满输入的候选与引擎得分,PYIME_CANDS_PREFIXES 导出各前缀
(测每键延迟);不设时行为不变。供语言模型重排原型使用。

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```
```bash
git add crates/pyime-engine/tests && git commit -F /tmp/pyime-commit-msg.txt
```

---

### Task 3: 重排与统计函数、可达上限

**Files:**
- Create: `experiments/lm-rerank/lmr.py`、`experiments/lm-rerank/fuse.py`、`experiments/lm-rerank/test_lmr.py`

**Interfaces:**
- Consumes: Task 2 的导出长表。
- Produces(`lmr.py`):`Row(text, source, score, plain)`;`Case(id, cat, ctx, keys, want: list[str], base_top, rows: list[Row])`;`read_cases(path) -> list[Case]`;`read_lm(path) -> dict[(id, text), (lp: float, ntok: int)]`;`top_k(case, prior: "score"|"plain", k: int|None) -> list[Row]`;`rerank(case, lm, lam, norm: "sum"|"mean", prior, k) -> list[str]`;`reachable(case, prior, k) -> bool`;`evaluate(cases, ranked: dict[id, list[str]]) -> dict`。打分文件格式:表头 `id\ttext\tlp\tntok`。

- [ ] **Step 1: 写失败的单测** `experiments/lm-rerank/test_lmr.py`

```python
"""lmr/fuse 单测:cd experiments/lm-rerank && python3 -m unittest test_lmr -v"""
import os
import tempfile
import unittest

import lmr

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


if __name__ == "__main__":
    unittest.main()
```

- [ ] **Step 2: 运行确认失败**

Run: `cd experiments/lm-rerank && python3 -m unittest test_lmr -v 2>&1 | tail -3`
Expected: `ModuleNotFoundError: No module named 'lmr'`。

- [ ] **Step 3: 写 `lmr.py`**

```python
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


def rerank(case, lm, lam, norm, prior, k):
    """重排后的候选文字序列。引擎首位不在前 k 个吃满候选里时(英文、纠错、前缀词等)原样保留引擎首位。"""
    rows = top_k(case, prior, k)
    if case.base_top not in {r.text for r in rows}:
        return [case.base_top]

    def fused(r):
        lp, n = lm[(case.id, r.text)]
        return (lp if norm == "sum" else lp / n) + lam * getattr(r, prior)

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
```

- [ ] **Step 4: 运行确认通过**

Run: `cd experiments/lm-rerank && python3 -m unittest test_lmr -v 2>&1 | tail -3`
Expected: `OK`。

- [ ] **Step 5: 写 `fuse.py`**

```python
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
    return lmr.evaluate(cases, {c.id: lmr.rerank(c, lm, cfg["lam"], cfg["norm"], cfg["prior"], cfg["k"]) for c in cases})


def grid(cases, lms, write):
    results = []
    for tag, lm in lms:
        for norm in ("sum", "mean"):
            for prior in ("score", "plain"):
                for k in KS:
                    for lam in LAMS:
                        cfg = {"lm_tag": tag, "norm": norm, "prior": prior, "k": k, "lam": lam}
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
```

- [ ] **Step 6: 跑扩池上限(不涉及语言模型)**

```bash
cd experiments/lm-rerank && for f in dev holdout; do echo "== $f"; python3 fuse.py ceiling --cands /tmp/lmr/out/$f.tsv | tee /tmp/lmr/out/ceiling-$f.txt; done
```
Expected:"现首位"dev 855/1186、holdout 531/950(与基线一致,用于核对导出正确);各 K 的上限输出。记下 holdout 的 K=None 上限,与现候选池上限 71.1% 对比,供"实测"节。

- [ ] **Step 7: 提交**

`/tmp/pyime-commit-msg.txt`:
```
实验:语言模型重排原型的重排、统计与可达上限脚本

experiments/lm-rerank/lmr.py 读导出、重排(引擎首位不在前 K 个时保留)、统计;
fuse.py 提供 ceiling/grid/eval 三个子命令;附单测。

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```
```bash
git add experiments/lm-rerank && git commit -F /tmp/pyime-commit-msg.txt
```

---

### Task 4: 环境、模型与打分

**Files:**
- Create: `experiments/lm-rerank/setup.sh`、`experiments/lm-rerank/score.py`、`experiments/lm-rerank/README.md`
- Modify: `experiments/lm-rerank/test_lmr.py`(加打分单测)

**Interfaces:**
- Consumes: `lmr.read_cases`、`lmr.top_k`(Task 3)。
- Produces(`score.py`):`PROMPTS: dict[str, str]`、`CTX_CHARS = 32`、`N_CTX = 256`;`token_logprobs(rows, tokens) -> np.ndarray`;`to_score(case, limit) -> list[Row]`;`class Scorer(model_path, threads)`,方法 `prompt(text) -> int`(返回提示 token 数)、`score(text) -> (lp: float, ntok: int)`;打分文件 `/tmp/lmr/lm/<模型>-<提示>-<集合>.tsv`。模型文件 `/tmp/lmr/models/qwen3-0.6b-base-q4_k_m.gguf`、`/tmp/lmr/models/qwen2.5-0.5b-q4_k_m.gguf`。

- [ ] **Step 1: 写 `setup.sh`**

```bash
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
    "$W/venv/bin/python" -I "$W/llama.cpp/convert_hf_to_gguf.py" "$dir" --outtype f16 --outfile "$W/models/$3-f16.gguf"
    "$W/llama.cpp/build/bin/llama-quantize" "$W/models/$3-f16.gguf" "$W/models/$3-q4_k_m.gguf" Q4_K_M >/dev/null
    rm -f "$W/models/$3-f16.gguf"
  fi
}
fetch Qwen/Qwen3-0.6B-Base da87bfb608c14b7cf20ba1ce41287e8de496c0cd qwen3-0.6b-base
fetch Qwen/Qwen2.5-0.5B 060db6499f32faf8b98477b0a26969ef7d8b9987 qwen2.5-0.5b

ls -l "$W/models"
sha256sum "$W/models"/*.gguf
```

- [ ] **Step 2: 运行 setup.sh**

Run(预计 ≥ 2 分钟,后台运行并按全局规则登记进度):`chmod +x experiments/lm-rerank/setup.sh && experiments/lm-rerank/setup.sh /tmp/lmr 2>&1 | tail -8`
Expected:列出两个 `*-q4_k_m.gguf`,大小均 ≤ 500 MB,并打印 sha256(记下,写入 README)。若某个模型 > 500 MB,按设计不选,记入"实测"节。若 `llama-cpp-python` 载入 GGUF 失败(下一步报错),停下报告用户,不自行换版本。

- [ ] **Step 3: 写失败的打分单测**(追加到 `test_lmr.py`,`import lmr` 下方加 `import score`)

```python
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
```

- [ ] **Step 4: 运行确认失败**

Run: `cd experiments/lm-rerank && /tmp/lmr/venv/bin/python -m unittest test_lmr -v 2>&1 | tail -3`
Expected: `ModuleNotFoundError: No module named 'score'`。

- [ ] **Step 5: 写 `score.py`**

```python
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
```

- [ ] **Step 6: 运行单测确认通过**

Run: `cd experiments/lm-rerank && /tmp/lmr/venv/bin/python -m unittest test_lmr -v 2>&1 | tail -3`
Expected: `OK`。

- [ ] **Step 7: 冒烟检查打分合理性**

```bash
cd experiments/lm-rerank && /tmp/lmr/venv/bin/python -I -c '
import sys; sys.path.insert(0, ".")
import score
s = score.Scorer("/tmp/lmr/models/qwen3-0.6b-base-q4_k_m.gguf", 8)
for t in ["今天天气很好", "金田天七狠号"]:
    s.prompt(score.PROMPTS["nl"]); print(t, s.score(t))
'
```
Expected:`今天天气很好` 的对数概率明显高于 `金田天七狠号`(差值通常 > 10)。若反过来或报错,停下排查(systematic-debugging),不继续跑全量。

- [ ] **Step 8: dev 全量打分(两模型 × 三提示)**

```bash
cd experiments/lm-rerank
for m in qwen3-0.6b-base qwen2.5-0.5b; do for p in nl say doc; do
  /tmp/lmr/venv/bin/python -I score.py --model /tmp/lmr/models/$m-q4_k_m.gguf --cands /tmp/lmr/out/dev.tsv \
    --prompt $p --out /tmp/lmr/lm/$m-$p-dev.tsv --threads 20
done; done
```
预计 ≥ 2 分钟,后台运行并登记进度。Expected:六个文件,每个首行表头、行数 > 1186。

- [ ] **Step 9: 写 README.md**

```markdown
# 语言模型重排原型(路线图第 7 项)

设计:`docs/superpowers/specs/2026-12-16-lm-rerank-prototype-design.md`;计划:`docs/superpowers/plans/2026-12-16-lm-rerank-prototype.md`。
只作可行性验证,不进产品。模型、虚拟环境、导出与打分结果都在 `/tmp/lmr/`,不入库。

## 准备
`experiments/lm-rerank/setup.sh /tmp/lmr`:llama.cpp b13361(llama-bench、llama-quantize、转换脚本)、uv 虚拟环境(llama-cpp-python 0.3.38)、
两个模型由官方 safetensors 转 Q4_K_M:

| 模型 | 来源(修订) | 许可证 | GGUF 大小 | sha256 |
|---|---|---|---|---|
| Qwen3-0.6B-Base | `Qwen/Qwen3-0.6B-Base`@da87bfb6 | Apache-2.0 | (setup.sh 输出) | (setup.sh 输出) |
| Qwen2.5-0.5B | `Qwen/Qwen2.5-0.5B`@060db649 | Apache-2.0 | (setup.sh 输出) | (setup.sh 输出) |

(执行 Step 2 后把"setup.sh 输出"换成实际大小与 sha256。)

## 流程
1. 导出候选(见计划 Task 2 Step 9):`/tmp/lmr/out/{dev,holdout,prefix,loo,reg}.tsv`。
2. 可达上限:`python3 fuse.py ceiling --cands /tmp/lmr/out/dev.tsv`。
3. 打分:`/tmp/lmr/venv/bin/python -I score.py --model … --cands … --prompt nl|say|doc --out …`。
4. 只在 dev 上选配置:`python3 fuse.py grid --cands /tmp/lmr/out/dev.tsv --lm <模型>-<提示>=<文件> … --write-config config.json`,提交 config.json。
5. holdout 只跑一次,再跑留一法与回归:`python3 fuse.py eval --cands … --lm … --config config.json`。
6. 延迟与内存:`timing.py`;笔记本见下节。

## 单测
`cd experiments/lm-rerank && /tmp/lmr/venv/bin/python -m unittest test_lmr -v`
```

- [ ] **Step 10: 提交**(README 中两处"setup.sh 输出"已换成实际值)

`/tmp/pyime-commit-msg.txt`:
```
实验:语言模型重排原型的环境脚本与打分

setup.sh 构建 llama.cpp b13361、建虚拟环境,由官方 safetensors 转 Qwen3-0.6B-Base 与
Qwen2.5-0.5B 的 Q4_K_M;score.py 共用提示 KV 逐候选算对数概率;README 记录来源与流程。

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```
```bash
git add experiments/lm-rerank && git commit -F /tmp/pyime-commit-msg.txt
```

---

### Task 5: dev 上定配置,一次性跑 holdout、留一法、回归

**Files:**
- Create: `experiments/lm-rerank/config.json`

**Interfaces:**
- Consumes: `fuse.py grid/eval`(Task 3)、`score.py`(Task 4)、六个 dev 打分文件。
- Produces: `config.json`,键 `lm_tag`(`<模型>-<提示>`)、`norm`、`prior`、`k`、`lam`;holdout/loo/reg 的评估输出 `/tmp/lmr/out/eval-*.txt`。

- [ ] **Step 1: dev 网格搜索并写配置**

```bash
cd experiments/lm-rerank
args=""; for m in qwen3-0.6b-base qwen2.5-0.5b; do for p in nl say doc; do args="$args --lm $m-$p=/tmp/lmr/lm/$m-$p-dev.tsv"; done; done
python3 fuse.py grid --cands /tmp/lmr/out/dev.tsv $args --write-config config.json | tee /tmp/lmr/out/grid-dev.txt
cat config.json
```
Expected:打印前 15 个配置、每个 `模型-提示` 的最佳,写出 `config.json`。dev 首位若没有任何配置高于现首位 855,仍照写最佳配置继续(结论会如实反映)。

- [ ] **Step 2: 提交配置(先于 holdout)**

`/tmp/pyime-commit-msg.txt`:
```
实验:语言模型重排在 Chime dev 上选定的唯一配置

在 holdout 运行之前提交,holdout 只按此配置跑一次。

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```
```bash
git add experiments/lm-rerank/config.json && git commit -F /tmp/pyime-commit-msg.txt
```

- [ ] **Step 3: 对 holdout、loo、reg 按选定模型与提示打分**

```bash
cd experiments/lm-rerank
tag=$(python3 -c 'import json;print(json.load(open("config.json"))["lm_tag"])')
m=${tag%-*}; p=${tag##*-}
for s in holdout loo reg; do
  /tmp/lmr/venv/bin/python -I score.py --model /tmp/lmr/models/$m-q4_k_m.gguf --cands /tmp/lmr/out/$s.tsv --prompt $p --out /tmp/lmr/lm/$tag-$s.tsv --threads 20
done
```
Expected:三个打分文件。

- [ ] **Step 4: 一次性评估**

```bash
cd experiments/lm-rerank && tag=$(python3 -c 'import json;print(json.load(open("config.json"))["lm_tag"])')
for s in holdout loo reg; do echo "== $s"; python3 fuse.py eval --cands /tmp/lmr/out/$s.tsv --lm /tmp/lmr/lm/$tag-$s.tsv --config config.json | tee /tmp/lmr/out/eval-$s.txt | head -4; done
```
Expected:holdout"现首位"为 531/950;记下重排首位、提升百分点、可达上限与救回比例;loo 比较"重排首位"与"现首位"(判定线:不低于);reg 记下救回/跌出逐例。holdout 结果不论好坏都不再改配置重跑。

---

### Task 6: 延迟与内存

**Files:**
- Create: `experiments/lm-rerank/timing.py`
- Modify: `experiments/lm-rerank/README.md`(加"笔记本测速"节)

**Interfaces:**
- Consumes: `score.Scorer`、`score.PROMPTS`、`score.CTX_CHARS`、`score.N_CTX`、`lmr.read_cases`、`lmr.top_k`、`config.json`、`/tmp/lmr/out/prefix.tsv`。
- Produces: 本机 4/8 线程延迟与内存报告 `/tmp/lmr/out/timing-t{4,8}.txt`、本机 `llama-bench` 结果 `/tmp/lmr/out/bench-host.md`、README 笔记本步骤。

- [ ] **Step 1: 写 `timing.py`**

```python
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
```

- [ ] **Step 2: 本机计时(4 与 8 线程)**

```bash
cd experiments/lm-rerank && for t in 4 8; do /tmp/lmr/venv/bin/python -I timing.py --cands /tmp/lmr/out/prefix.tsv --config config.json --threads $t | tee /tmp/lmr/out/timing-t$t.txt; done
```
Expected:各打印四行;记下每键 token p95、每键耗时 p50/p95、RSS 增量(扣缓冲后)。

- [ ] **Step 3: 本机 llama-bench(折算基准)**

```bash
tag=$(python3 -c 'import json;print(json.load(open("experiments/lm-rerank/config.json"))["lm_tag"])'); m=${tag%-*}
/tmp/lmr/llama.cpp/build/bin/llama-bench -m /tmp/lmr/models/$m-q4_k_m.gguf -p 16,32,64,128,256 -n 0 -t 4,8 -r 5 -o md \
  > /tmp/lmr/out/bench-host.md 2> /tmp/lmr/out/bench-host-err.txt; cat /tmp/lmr/out/bench-host.md
grep -i -E 'avx|backend' /tmp/lmr/out/bench-host-err.txt | head -5
```
Expected:表中各 `pp16…pp256` 的 t/s;stderr 里能看到所用 CPU 后端/指令集信息(若看不到,README 笔记本步骤改为加 `-v` 收集,本步记下实际可用的方法)。

- [ ] **Step 4: README 加"笔记本测速"节**

追加(`<GGUF 文件名>`、`<sha256>` 用 Task 4 实际值替换;"每键 token p95"用 Step 2 实测值替换):

```markdown
## 笔记本测速(联想 YogaPro 14s APH8,Ryzen 7 7840HS)
1. 下载 llama.cpp 官方预编译包 `llama-b13361-bin-win-cpu-x64.zip`(https://github.com/ggml-org/llama.cpp/releases/tag/b13361),解压到新建空目录,如 `C:\lmr\llama`。
2. 把本机 `/tmp/lmr/models/<GGUF 文件名>` 拷到 `C:\lmr\`,核对 `certutil -hashfile C:\lmr\<GGUF 文件名> SHA256` 等于 `<sha256>`。
3. 接电源、关闭其他大程序,在 `C:\lmr\llama` 的 cmd 中运行:
   `llama-bench.exe -m C:\lmr\<GGUF 文件名> -p 16,32,64,128,256 -n 0 -t 4,8,16 -r 5 -o md > C:\lmr\bench-laptop.md 2> C:\lmr\bench-laptop-err.txt`
4. (可选)拔掉电源再跑一次,输出改名 `bench-laptop-battery.md`,并记下是否明显发热/掉电。
5. 把 `bench-laptop*.md`、`bench-laptop-err.txt` 贴回。

## 折算方法
每键只算候选续算,约为一次处理"每键 token 数"个 token 的提示。设本机同线程数下 `llama-bench` 在最接近每键 token p95 的 `pp` 档速度为 v本机(t/s),
本机实测每键 p95 为 T本机(ms),校正系数 r = T本机 ÷ (每键 token p95 ÷ v本机 × 1000)(反映逐候选续算、Python 开销与小批量固定开销)。
笔记本估计 p95 = r × 每键 token p95 ÷ v笔记本 × 1000,v笔记本取笔记本同档最快线程数的速度。
估计值与判定线 50 ms 相差不到 2 倍(25–100 ms)时,请用户在笔记本上装 Python 跑 `timing.py` 定论。
```

- [ ] **Step 5: 提交**

`/tmp/pyime-commit-msg.txt`:
```
实验:语言模型重排的每键延迟与内存测量、笔记本测速步骤

timing.py 按 holdout 各前缀抽样测每键续算耗时与 RSS;README 给出笔记本 llama-bench
命令与按本机校正系数折算的方法。

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```
```bash
git add experiments/lm-rerank && git commit -F /tmp/pyime-commit-msg.txt
```

- [ ] **Step 6: 请用户在笔记本上测速**

把 README"笔记本测速"节的步骤与 GGUF 文件位置发给用户,等用户贴回 `bench-laptop*.md` 与 `bench-laptop-err.txt`。不在用户回复前推断笔记本结果。

---

### Task 7: 实测记录与结论

**Files:**
- Modify: `docs/superpowers/specs/2026-12-16-lm-rerank-prototype-design.md`(末尾追加"实测"节)

**Interfaces:**
- Consumes: `/tmp/lmr/out/` 下 ceiling-*、grid-dev、eval-*、timing-t*、bench-host、用户贴回的 bench-laptop;README 中的模型大小与 sha256。

- [ ] **Step 1: 按折算方法算笔记本 p95**

用 README"折算方法"的公式,代入 timing-t4/t8 与 bench-host、bench-laptop 的数值,写出计算过程(每一项的取值与出处)。从 bench-laptop-err.txt 记下所用 CPU 后端(是否 AVX-512)。

- [ ] **Step 2: 追加"实测"节**

按以下结构写入设计文档末尾,每个数字注明来源文件;未测到的项写"未测"及原因:

```markdown
## 实测(2026-12-xx)
### 环境
llama.cpp b13361;llama-cpp-python 0.3.38;模型与 sha256 见 `experiments/lm-rerank/README.md`。
### 候选池上限(Task 3)
| 集合 | 现首位 | 现候选池上限 | 扩池(N-best 全部)上限 |
### dev 选型(Task 5)
各 模型-提示 的最佳配置与首位;选定配置(config.json 原文)。
### holdout 一次性结果
现首位 → 重排首位(提升 x 个百分点);可达上限;救回可救部分 a/b。
### 个人数据与回归
留一法:现首位 → 重排首位;回归:救回/跌出逐例。
### 延迟、体积、内存
本机 4/8 线程每键 p50/p95;笔记本折算 p95 及计算过程(或实测);GGUF 大小;RSS 增量(扣 logits 缓冲)。电量:定性记录。
### 判定
逐条对照判定线:达标/未达标。
### 结论
按设计"判定线"一节的分支给出下一步:进入接入设计 / 换更小模型或条件触发 / 约束解码另立项 / 结束第 7 项回到第 3–6 项;并回答"是否该走约束解码"。
```

- [ ] **Step 3: 自查数字**

逐项核对"实测"节中的每个数字与 `/tmp/lmr/out/` 对应文件一致(用 grep 取出原文对比),修正不一致处。

- [ ] **Step 4: 提交**

`/tmp/pyime-commit-msg.txt`:
```
设计:语言模型重排原型实测与结论

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
```
```bash
git add docs/superpowers/specs/2026-12-16-lm-rerank-prototype-design.md && git commit -F /tmp/pyime-commit-msg.txt
```

- [ ] **Step 5: 向用户汇报**

汇报判定结果与结论,附关键数字;问用户是否按结论进入下一步。不 push。
