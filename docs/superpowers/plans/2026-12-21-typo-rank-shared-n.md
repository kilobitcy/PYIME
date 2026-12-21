# 按键纠错按分排位与共用 n 实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 能完整切开的输入,纠错候选比现有最佳高出 `TYPO_FIRST_MARGIN` 时排首位,否则仍排第 2;另加"共用 n"变体(xinian→xinnian,名次封顶第 2),长度上限放宽到 16。

**Architecture:** 保持"整串只改一处"的现行架构(`typo.rs` 的 `edits` + `engine.rs` 的 `typo()`)。`typo()` 额外返回"是否排首位",`candidates_after` 据此从第 0 或第 1 位插入;`typo.rs` 新增 `shared_n`,其变体在 `typo()` 里标为共用 n,不参与首位判断。评测靠 `chime_bench` 新增的 `PYIME_TYPO_EVAL` 开关。

**Tech Stack:** Rust(`crates/pyime-engine`),cargo test;评测数据 Chime(/tmp/chime,提交 9972eed);留一法需用户 `user.txt`。

设计:`docs/superpowers/specs/2026-12-21-lattice-typo-design.md`(第 4 版)。

## Global Constraints

- 只新增一个参数 `TYPO_FIRST_MARGIN`(初值 2.5,只在 Chime dev 上调);`TYPO_PENALTY`(5.0)、`TYPO_MAX`(2)、`TYPO_MIN_LEN`(4)不变;`TYPO_MAX_LEN` 由 12 改为 16;`typo_unsegmented` 及其常量不变。
- 触发条件、变体收法、`bar`、门槛 `t > bar`、同文字去重、至多 `TYPO_MAX` 个,都同现行。
- 首位判断看去重后首个**普通**(非共用 n)候选的 `t − bar > TYPO_FIRST_MARGIN`;共用 n 候选名次封顶第 2。
- 学习仍按 `fixed` 记,`session.rs`、`inputlog` 不改;`fuzzy.txt` 的 `纠错` 行仍关闭全部纠错;末尾残缺仍不纠(`tuij` 不出 突击)。
- 不做:按键距分级、末尾残缺时纠错、共用 g、有精确整段词时纠错、长句中间纠错、一处以上编辑、用户短语参与纠错、托盘菜单。
- 现有纠错单测保留,名次断言按新规则改,不放宽;不为通过测试削弱测试。
- 代码注释、commit message 用简体中文;commit 信息写入 `/tmp/pyime-commit-msg.txt` 后 `git commit -F /tmp/pyime-commit-msg.txt`,末尾一行 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`。
- 不 push、不打 tag。不打印用户 `user.txt` 与留一法逐例输出的内容(只看汇总计数行)。
- 外科手术式改动:不顺手重构无关代码。
- 评测命令统一带 gram:`PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram`;Chime dev 为 `/tmp/chime/benchmarks/dev_suite.tsv`。若 /tmp/chime 不存在:`git clone https://github.com/tyrchen/chime /tmp/chime && git -C /tmp/chime checkout 9972eed`。若 `installer/pyime.gram` 不存在:`scripts/fetch-gram.sh`。
- 评测输出统一写到 `/tmp/typo-eval/`(先 `mkdir -p /tmp/typo-eval`)。

## 文件结构

| 文件 | 改动 | 任务 |
|---|---|---|
| `crates/pyime-engine/src/engine.rs` | 新增 `pub fn cover_name`(仅供评测);`TYPO_FIRST_MARGIN`;`typo()` 返回 `(Vec<Candidate>, bool)` 并区分共用 n;`candidates_after` 按返回值定插入位;`TYPO_MAX_LEN` 16;单测 | 1、2、3 |
| `crates/pyime-engine/src/typo.rs` | 新增 `pub fn shared_n` 及单测 | 3 |
| `crates/pyime-engine/tests/chime_bench.rs` | `PYIME_TYPO_EVAL` 评估(前缀首位纠错计数、motor 分桶、计时) | 1 |
| `crates/pyime-engine/tests/regression.rs` | `kailv`、`tuojian` 注释 | 2 |
| `CLAUDE.md` | `typo` 条目、待办条目 | 2、3、4 |
| `test-kit/tsf.txt` | 第九节第 19、20 项 | 2 |
| `docs/superpowers/specs/2026-12-21-lattice-typo-design.md` | 追加"实测结果"节 | 4 |

工作分支:`typo-rank`(由执行方按 superpowers:using-git-worktrees 建工作树,起点为当前 main)。

---

### Task 1: 评估工具与基线(不改行为)

**Files:**
- Modify: `crates/pyime-engine/src/engine.rs`(`nbest` 之后加 `cover_name`;tests 模块加一个单测)
- Modify: `crates/pyime-engine/tests/chime_bench.rs`(文件头注释、`chime评测集` 末尾调用、新增 `fn typo_eval`)

**Interfaces:**
- Produces: `Engine::cover_name(&self, input: &str, context: &str) -> &'static str`,返回 `"None"` / `"Partial"` / `"Exact"`(同私有 `cover`)。
- Produces: 环境变量 `PYIME_TYPO_EVAL`(`1` = 全部;`bucket` = 只做分桶、不跑逐前缀)、`PYIME_TYPO_TOP_OUT=文件`(导出首位为纠错的前缀清单)。输出行格式见 Step 5。
- Produces: 基线文件 `/tmp/typo-eval/base-dev.tsv`、`base-dev.txt`、`base-holdout.txt`、`base-holdout10k.txt`、`base-reg.tsv`、`base-reg.txt`、`base-typo-top.tsv`。

- [ ] **Step 1: 写失败的单测**

在 `engine.rs` 的 tests 模块,`fn 超长输入不纠` 之前加:

```rust
    #[test]
    fn cover_name按切分情况() {
        let e = typo_engine(&[]);
        assert_eq!(e.cover_name("tuojian", ""), "Exact");
        assert_eq!(e.cover_name("tuoj", ""), "Partial");
        assert_eq!(e.cover_name("vvv", ""), "None");
    }
```

- [ ] **Step 2: 跑单测确认失败**

Run: `cargo test -q -p pyime-engine --lib cover_name按切分情况`
Expected: 编译失败,`no method named cover_name`。

- [ ] **Step 3: 实现 `cover_name`**

在 `engine.rs` 的 `pub fn nbest(...)` 结束的 `}` 之后加:

```rust
    /// 仅供评测:输入的切分情况("None" / "Partial" / "Exact",同私有的 `cover`)。
    pub fn cover_name(&self, input: &str, context: &str) -> &'static str {
        match cover(&self.words(input, context), input.len()) {
            Cover::None => "None",
            Cover::Partial => "Partial",
            Cover::Exact => "Exact",
        }
    }
```

- [ ] **Step 4: 跑单测确认通过**

Run: `cargo test -q -p pyime-engine --lib cover_name按切分情况`
Expected: `1 passed`。若 `tuoj` 不是 `"Partial"`,停下报告(说明对残缺音节的理解有误),不要改断言。

- [ ] **Step 5: 在 chime_bench 加 `typo_eval`**

文件头注释(`//! 再设 PYIME_CANDS_PREFIXES=1 …` 那行之后)加三行:

```rust
//! `PYIME_TYPO_EVAL=1` 做按键纠错评估:逐前缀统计首位为纠错候选的中间前缀(不含整串)数(`PYIME_TYPO_TOP_OUT=文件` 导出清单)、
//! `*motor_typos` 中 ≤16 键的用例按原串切分情况分桶的首位/前 3/未召回、逐前缀每键耗时 p95 与 13–16 键可切开前缀的最大耗时;
//! `PYIME_TYPO_EVAL=bucket` 只做分桶(留出集用例多,跳过逐前缀)。
```

在 `chime评测集` 函数末尾(`if let Some(p) = cands_out { … }` 之后、函数结束 `}` 之前)加:

```rust
    if let Ok(mode) = std::env::var("PYIME_TYPO_EVAL") {
        typo_eval(&engine, &cases, mode != "bucket");
    }
```

在 `fn diff` 之前加:

```rust
/// 按键纠错评估,见文件头注释。`prefixes` 为 false 时只做分桶。
fn typo_eval(engine: &Engine, cases: &[Case], prefixes: bool) {
    use pyime_engine::engine::Source;
    // 切分情况 → (用例数, 首位, 前 3, 未召回)
    let mut buckets: BTreeMap<&str, (usize, usize, usize, usize)> = BTreeMap::new();
    for c in cases.iter().filter(|c| c.cat.ends_with("motor_typos") && c.keys.len() <= 16) {
        let cands = engine.candidates_after(&c.keys, &c.ctx);
        let rank = cands.iter().position(|x| c.want.contains(&x.text)).map(|i| i + 1);
        let b = buckets.entry(engine.cover_name(&c.keys, &c.ctx)).or_default();
        b.0 += 1;
        b.1 += (rank == Some(1)) as usize;
        b.2 += rank.is_some_and(|r| r <= 3) as usize;
        b.3 += rank.is_none() as usize;
    }
    println!("纠错评估 motor(≤16 键)按原串切分分桶:   用例  首位  前3  未召回");
    for (k, b) in &buckets {
        println!("  {k:<8} {:>5} {:>5} {:>5} {:>6}", b.0, b.1, b.2, b.3);
    }
    if !prefixes {
        return;
    }
    let (mut n, mut typo_top, mut list) = (0usize, 0usize, String::new());
    let (mut times, mut long_max) = (Vec::new(), 0f64);
    for c in cases {
        for end in c.keys.char_indices().map(|(i, ch)| i + ch.len_utf8()) {
            let keys = &c.keys[..end];
            let t0 = std::time::Instant::now();
            let cands = engine.candidates_after(keys, &c.ctx);
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            n += 1;
            times.push(ms);
            if (13..=16).contains(&keys.len()) && engine.cover_name(keys, &c.ctx) == "Exact" {
                long_max = long_max.max(ms);
            }
            // 只计中间态(不含整串):整串上纠错排首位是本意,中间前缀上排首位才是打字途中的误伤
            if let Some(top) = cands.first().filter(|x| end < c.keys.len() && x.source == Source::Typo) {
                typo_top += 1;
                list += &format!("{}\t{}\t{}\t{}\n", c.cat, c.ctx, keys, top.text);
            }
        }
    }
    times.sort_by(f64::total_cmp);
    let p95 = times.get(((n as f64 * 0.95).ceil() as usize).saturating_sub(1)).copied().unwrap_or(0.0);
    println!("纠错评估 前缀 {n},中间前缀首位为纠错 {typo_top}");
    println!("纠错评估 每键耗时 p95 {p95:.2} ms,13–16 键可切开前缀最大 {long_max:.2} ms");
    if let Ok(p) = std::env::var("PYIME_TYPO_TOP_OUT") {
        std::fs::write(p, &list).unwrap();
    }
}
```

- [ ] **Step 6: 编译、单测、clippy**

Run: `cargo test -q -p pyime-engine 2>&1 | grep -E "test result|error"` 与 `cargo clippy -q -p pyime-engine --tests 2>&1 | grep -c "^warning" || true`
Expected: 全部 `test result: ok`;clippy 警告数与改动前相同(改动前先 `git stash` 跑一次记下数,或在 Task 开始前记录)。

- [ ] **Step 7: 记录基线(此时行为未变)**

```bash
mkdir -p /tmp/typo-eval
E="PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram"
env $E CHIME_TSV=/tmp/chime/benchmarks/dev_suite.tsv PYIME_RANKS_OUT=/tmp/typo-eval/base-dev.tsv \
  PYIME_TYPO_EVAL=1 PYIME_TYPO_TOP_OUT=/tmp/typo-eval/base-typo-top.tsv \
  cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture > /tmp/typo-eval/base-dev.txt 2>&1
env $E CHIME_TSV=/tmp/chime/benchmarks/test_holdout.tsv PYIME_TYPO_EVAL=bucket \
  cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture > /tmp/typo-eval/base-holdout.txt 2>&1
env $E CHIME_TSV=/tmp/chime/benchmarks/test_holdout_10k.tsv PYIME_TYPO_EVAL=bucket \
  cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture > /tmp/typo-eval/base-holdout10k.txt 2>&1
env $E PYIME_EN=$PWD/installer/pyime.en PYIME_RANKS_OUT=/tmp/typo-eval/base-reg.tsv \
  cargo test -q -p pyime-engine --release --test regression -- --ignored --nocapture > /tmp/typo-eval/base-reg.txt 2>&1
grep -E "^motor_typos|^合计|纠错评估|^  (Exact|Partial|None)" /tmp/typo-eval/base-dev.txt
grep -E "纠错评估|^  (Exact|Partial|None)" /tmp/typo-eval/base-holdout.txt /tmp/typo-eval/base-holdout10k.txt
tail -5 /tmp/typo-eval/base-reg.txt
```

Expected:dev `motor_typos` 行为 `75 44 56 15`,合计 `1186 855 976 192`(与 2026-12-21 实测一致;若不一致,停下报告,不要继续)。回归通过 76/78。计时会有噪声:逐前缀部分再跑一次(只需 `PYIME_TYPO_EVAL=1`,不写 ranks),取两次 p95 的较小值记为基线。

- [ ] **Step 8: 提交**

```bash
git add crates/pyime-engine/src/engine.rs crates/pyime-engine/tests/chime_bench.rs
cat > /tmp/pyime-commit-msg.txt <<'EOF'
评测:chime_bench 加按键纠错评估开关 PYIME_TYPO_EVAL

逐前缀统计首位为纠错的前缀数、motor_typos 按原串切分分桶、每键耗时 p95;
引擎加仅供评测的 cover_name。不改候选行为。

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
EOF
git commit -q -F /tmp/pyime-commit-msg.txt && git log --oneline -1
```

报告里写明全部基线数字:dev 各类别与合计、首位为纠错的前缀数、p95(两次及取值)、13–16 键最大耗时、两个留出集的分桶表、回归通过数。

---

### Task 2: 第一步 —— 按分排位

**Files:**
- Modify: `crates/pyime-engine/src/engine.rs`(常量区 56–66 行附近、`candidates_after`、`typo()`、tests 模块)
- Modify: `crates/pyime-engine/tests/regression.rs:86-87`(注释)
- Modify: `CLAUDE.md`(Project Layout 里 `typo` 条目)
- Modify: `test-kit/tsf.txt:44-45`(第 19、20 项)

**Interfaces:**
- Consumes: Task 1 的 `PYIME_TYPO_EVAL` 与 `/tmp/typo-eval/base-*` 基线。
- Produces: `const TYPO_FIRST_MARGIN: f64`;`fn typo(&self, input: &str, words: &[Word], best_sentence: Option<f64>, existing: &[Candidate]) -> (Vec<Candidate>, bool)`,第二项为 true 表示纠错候选从首位起插。Task 3 在此基础上改。

- [ ] **Step 1: 改写/新增单测(先红)**

把 `fn 无精确整段词时纠错词排第二_带纠正后拼音` 整个替换为下面两个测试(实测分差:推荐 50000 时 11.845,推荐 2 时 1.719):

```rust
    #[test]
    fn 分差大时纠错词排首位_带纠正后拼音() {
        // 推荐 比现有最佳(拖见)高出约 11.8 > TYPO_FIRST_MARGIN
        let c = typo_engine(&[]).candidates("tuojian");
        assert_eq!((c[0].text.as_str(), c[0].source, c[0].fixed.as_deref()), ("推荐", Source::Typo, Some("tuijian")));
        assert_eq!(c[0].consumed, 7);
        assert!(c[0].cuts.is_empty() && c[0].parts.is_empty());
        assert_eq!(c[1].text, "拖见");
        assert!(c.iter().filter(|c| c.source != Source::Typo).all(|c| c.fixed.is_none()));
    }

    #[test]
    fn 分差小时纠错词排第二() {
        // 推荐 只有 2 的词频,过了门槛 bar 但只高出约 1.7 ≤ TYPO_FIRST_MARGIN
        let c = engine(&[("tuo", "拖", 8000), ("jian", "见", 8000), ("tui jian", "推荐", 2)]).candidates("tuojian");
        assert_eq!(c[0].text, "拖见");
        assert_eq!((c[1].text.as_str(), c[1].source), ("推荐", Source::Typo));
    }
```

把 `fn 模糊整段词不挡纠错` 的断言改为(推荐 分差 11.8,排到模糊整段词 脱缰 之前):

```rust
        assert_eq!(texts(&e, "tuojian")[..2], ["推荐", "脱缰"]);
```

Run: `cargo test -q -p pyime-engine --lib 纠错 2>&1 | grep -E "test result|FAILED|panicked"` 以及 `cargo test -q -p pyime-engine --lib 模糊整段词不挡纠错`
Expected: `分差大时纠错词排首位_带纠正后拼音`、`模糊整段词不挡纠错` 失败(现行固定第 2 位);`分差小时纠错词排第二` 通过。

- [ ] **Step 2: 实现**

常量区,`const TYPO_PENALTY` 之后加:

```rust
/// 按键纠错:能完整切开的输入,纠错候选得分比现有最佳(整段词与整句)高出此值以上时排首位,否则排第 2。
/// 只在 Chime dev 上调(设计 2026-12-21-lattice-typo-design.md)。
const TYPO_FIRST_MARGIN: f64 = 2.5;
```

`candidates_after` 中把

```rust
            // 按键纠错候选插在第 2 位起;原本没有候选时不插,保持空格原样上屏字母
            let fixes = self.typo(input, &words, best_sentence, &out);
            for (i, c) in fixes.into_iter().enumerate() {
                out.insert(1 + i, c);
            }
```

替换为

```rust
            // 按键纠错候选分差够大时从首位起插,否则从第 2 位起;原本没有候选时不插,保持空格原样上屏字母
            let (fixes, first) = self.typo(input, &words, best_sentence, &out);
            let at = if first { 0 } else { 1 };
            for (i, c) in fixes.into_iter().enumerate() {
                out.insert(at + i, c);
            }
```

`typo()`:文档注释末尾加一句"首个纠错候选得分比 `bar` 高出 `TYPO_FIRST_MARGIN` 以上时第二项为 true(排首位)。";签名返回类型改为 `(Vec<Candidate>, bool)`;两处 `return Vec::new();` 改为 `return (Vec::new(), false);`;函数尾部

```rust
        let mut out: Vec<Candidate> = Vec::new();
        for (_, w, fixed) in found {
            if out.len() == TYPO_MAX {
                break;
            }
            if out.iter().chain(existing).any(|c| c.text == w.text) {
                continue;
            }
            out.push(Candidate { text: w.text, consumed: len, fuzzy: w.fuzzy, pairs: w.pairs, cuts: Vec::new(), parts: Vec::new(), source: Source::Typo, fixed: Some(fixed) });
        }
        out
```

替换为

```rust
        let mut out: Vec<Candidate> = Vec::new();
        let mut first = false;
        for (score, w, fixed) in found {
            if out.len() == TYPO_MAX {
                break;
            }
            if out.iter().chain(existing).any(|c| c.text == w.text) {
                continue;
            }
            if out.is_empty() {
                // 比分不含语法模型分与上文加分(bar 的整句口径同现行,变体按空上文计),由留一法护栏兜底
                first = score - bar > TYPO_FIRST_MARGIN;
            }
            out.push(Candidate { text: w.text, consumed: len, fuzzy: w.fuzzy, pairs: w.pairs, cuts: Vec::new(), parts: Vec::new(), source: Source::Typo, fixed: Some(fixed) });
        }
        (out, first)
```

- [ ] **Step 3: 跑引擎全部单测**

Run: `cargo test -q -p pyime-engine 2>&1 | grep -E "test result|FAILED|panicked"`
Expected: 全部 ok。若 `超长输入不纠`、`模糊整段词得分更高时不纠` 等未改的纠错单测失败,停下报告,不要改它们的断言。

- [ ] **Step 4: 在 dev 上调 `TYPO_FIRST_MARGIN`**

对 M ∈ {1.5, 2.0, 2.5, 3.0, 3.5, 4.0} 逐个改常量后跑(每次覆盖输出):

```bash
E="PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram"
env $E CHIME_TSV=/tmp/chime/benchmarks/dev_suite.tsv PYIME_RANKS_BASE=/tmp/typo-eval/base-dev.tsv \
  PYIME_TYPO_EVAL=1 PYIME_TYPO_TOP_OUT=/tmp/typo-eval/s1-M.tsv \
  cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture > /tmp/typo-eval/s1-M.txt 2>&1
grep -E "^motor_typos|^合计|与基线比对|纠错评估 前缀" /tmp/typo-eval/s1-M.txt
sed -n '/^跌出首位/,/^其余变化/p' /tmp/typo-eval/s1-M.txt
```

(文件名里的 `M` 换成实际值,如 `s1-2.5.txt`。)

每个 M 记一行:motor 首位/前 3/未召回、合计、跌出首位条数(及其中非 `motor_typos` 的条数)、首位为纠错的前缀数(基线见 `base-dev.txt`)。

选取规则:在"非 `motor_typos` 零跌出首位"且"首位为纠错的前缀数不多于基线"的 M 里,取 motor 首位最多者;并列取较大的 M。若没有任何 M 满足这两条护栏,或满足护栏的 M 都达不到 motor 首位 ≥50,停下报告整张表,不要提交。把常量定为选中的值。

注:"首位为纠错的前缀数"只计中间前缀(不含整串),整串上救回的错键不计入。若该护栏在所有 M 下都不过,在报告里附上新增前缀清单(`diff <(cut -f3 /tmp/typo-eval/base-typo-top.tsv | sort) <(cut -f3 /tmp/typo-eval/s1-M.tsv | sort)` 的新增行),由控制方决定。

- [ ] **Step 5: 回归护栏**

```bash
env $E PYIME_EN=$PWD/installer/pyime.en PYIME_RANKS_BASE=/tmp/typo-eval/base-reg.tsv \
  cargo test -q -p pyime-engine --release --test regression -- --ignored --nocapture > /tmp/typo-eval/s1-reg.txt 2>&1
tail -25 /tmp/typo-eval/s1-reg.txt
```

Expected:逐例零变坏(名次变大或掉出);`kailv`、`tuojian` 由 2 变 1 属预期。有变坏的,停下报告。

- [ ] **Step 6: 更新文档**

`crates/pyime-engine/tests/regression.rs` 第 86–87 行改为(名次上限仍为 2,允许第 1):

```rust
    ("kailv", "考虑", 2),       // 按键纠错:i/o 相邻误按(用户日志 2026-11);分差够大时排首位
    ("tuojian", "推荐", 2),     // 按键纠错:用户例子,模糊整段词 脱缰 不应挡住;分差够大时排首位
```

`CLAUDE.md` 的 Project Layout 中把 `查改一处的整段词,第 2 位)` 改为 `查改一处的整段词;比现有最佳高出 TYPO_FIRST_MARGIN 时排首位,否则第 2 位)`。

`test-kit/tsf.txt` 第 44、45 行改为:

```
19. 记事本(默认英文,先单击 Shift 切到中文)打 tuojian:首位出现"推荐"(分差够大时纠错排首位);按空格上屏。再打 tuojian,"推荐"仍在首位。
20. 打 kailv:首位出现"考虑"。
```

- [ ] **Step 7: 全部单测、clippy、提交**

Run: `cargo test -q 2>&1 | grep -E "test result|FAILED"`,`cargo clippy -q -p pyime-engine --tests 2>&1 | grep -c "^warning" || true`
Expected: 全部 ok;clippy 警告数不多于 Task 1 记录值。

```bash
git add crates/pyime-engine/src/engine.rs crates/pyime-engine/tests/regression.rs CLAUDE.md test-kit/tsf.txt
cat > /tmp/pyime-commit-msg.txt <<'EOF'
按键纠错按分排位:比现有最佳高出 TYPO_FIRST_MARGIN 时排首位

TYPO_FIRST_MARGIN 在 Chime dev 上调定为 <选中值>;motor_typos 首位 44→<新值>,
非 motor 零跌出首位,回归零变坏(kailv、tuojian 由第 2 升到首位)。

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
EOF
```

把 `<选中值>`、`<新值>` 换成实际数字后:`git commit -q -F /tmp/pyime-commit-msg.txt && git log --oneline -1`。

报告里附 Step 4 的整张表、选中的 M 及理由、Step 5 的比对摘要。

- [ ] **Step 8(控制方执行,不交给实现子代理):留一法闸门**

用户已同意(2026-12-21)经 win 取 `user.txt`,只在本机用于留一法、不打印内容。

```bash
mkdir -p /tmp/pyime-loo && chmod 700 /tmp/pyime-loo
~/.local/bin/win get 'AppData/Local/PYIME/user.txt' /tmp/pyime-loo/user.txt
wc -l /tmp/pyime-loo/user.txt   # 只看行数
# 改动前:在主工作树(main,未含 typo-rank 改动)
E="PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram PYIME_USER=/tmp/pyime-loo/user.txt"
(cd /data/bak20250527/PYIME && env $E PYIME_RANKS_OUT=/tmp/pyime-loo/base.tsv cargo test -q -p pyime-engine --release --test loo_bench -- --ignored --nocapture > /tmp/pyime-loo/base.txt 2>&1)
# 改动后:在 typo-rank 工作树
env $E PYIME_RANKS_BASE=/tmp/pyime-loo/base.tsv cargo test -q -p pyime-engine --release --test loo_bench -- --ignored --nocapture > /tmp/pyime-loo/s1.txt 2>&1
```

只用 `grep` 取两份输出里的汇总计数行(首位/前 3/救回/跌出的条数),不打印逐例行。判据:首位不降。

- 通过:记入进度账,继续 Task 3。
- 不通过,或取不到 `user.txt`:停下,向用户报告计数,并给出设计里的退路作为推荐——撤回 Task 2 的行为提交(`git revert`,保留 Task 1),Task 3 照做但纠错一律从第 2 位起插。由用户定。

---

### Task 3: 第二步 —— 共用 n 与长度上限 16

**Files:**
- Modify: `crates/pyime-engine/src/typo.rs`(新增 `shared_n` 与单测)
- Modify: `crates/pyime-engine/src/engine.rs`(`use` 行、`TYPO_MAX_LEN`、`typo()`、tests 模块)
- Modify: `CLAUDE.md`(`typo` 条目)

**Interfaces:**
- Consumes: Task 2 的 `typo() -> (Vec<Candidate>, bool)`、`TYPO_FIRST_MARGIN`。
- Produces: `pub fn shared_n(input: &str) -> Vec<String>`(`pyime_engine::typo`)。

- [ ] **Step 1: `shared_n` 的失败单测**

`typo.rs` tests 模块末尾加:

```rust
    #[test]
    fn 共用n在每个n后补一个n() {
        assert!(shared_n("xinian").contains(&"xinnian".to_string()));
        assert!(shared_n("chunuanhuakai").contains(&"chunnuanhuakai".to_string()));
        let v = shared_n("jianankunku");
        assert!(v.contains(&"jiannankunku".to_string()));
        assert!(!v.iter().any(|e| e == "jianankunku"));
        let mut u = v.clone();
        u.sort();
        u.dedup();
        assert_eq!(u.len(), v.len());
        assert_eq!(shared_n("nan"), ["nnan", "nann"]);
        assert_eq!(shared_n("nnan"), ["nnnan", "nnann"]); // 连续两个 n 后补出的同一串只留一个
        assert!(shared_n("abc").is_empty());
        assert!(shared_n("ni'an").is_empty());
    }
```

Run: `cargo test -q -p pyime-engine --lib 共用n在每个n后补一个n`
Expected: 编译失败,`cannot find function shared_n`。

- [ ] **Step 2: 实现 `shared_n`**

`typo.rs` 中 `pub fn edits` 之后加:

```rust
/// 共用 n:在某个 n 后再补一个 n(xinian→xinnian,前一音节的韵尾 n 与后一音节的声母 n 只打了一个)。
/// 去重,不含原串;输入为空或含小写字母以外的字符时返回空。
pub fn shared_n(input: &str) -> Vec<String> {
    let s = input.as_bytes();
    if s.is_empty() || !s.iter().all(u8::is_ascii_lowercase) {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for i in (0..s.len()).filter(|&i| s[i] == b'n') {
        let v = format!("{}n{}", &input[..=i], &input[i + 1..]);
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}
```

文件首行模块注释改为:`//! 按键纠错:把输入只改一处(相邻键替换、删一个字母、相邻互换、补一个常漏的字母),另有共用 n(在 n 后补一个 n),供整段词兜底查询。`

Run: `cargo test -q -p pyime-engine --lib typo::`
Expected: 全部通过。

- [ ] **Step 3: 引擎侧失败单测**

`engine.rs` tests 模块:把 `fn 超长输入不纠` 整个替换为下面三个测试,并在其后加两个共用 n 测试(实测:推荐科技吧 分差 47.9;新年 16.5、续年 14.1):

```rust
    fn long_engine() -> Engine {
        typo_engine(&[
            ("ke", "科", 8000),
            ("ji", "技", 8000),
            ("ba", "吧", 8000),
            ("tui jian ke ji ba", "推荐科技吧", 50000),
            ("tui jian ke ji ba ke ji", "推荐科技吧科技", 50000),
        ])
    }

    #[test]
    fn 十三到十六键能纠() {
        let c = long_engine().candidates("tuojiankejiba"); // 13 个字母
        assert!(c.iter().any(|c| c.text == "推荐科技吧" && c.source == Source::Typo));
    }

    #[test]
    fn 超长输入不纠() {
        assert!(!has_typo(&long_engine(), "tuojiankejibakeji")); // 17 个字母 > TYPO_MAX_LEN
    }

    fn xinian_engine(extra: &[(&str, &str, u32)]) -> Engine {
        let mut v = vec![("xi", "系", 8000), ("nian", "年", 8000), ("xin nian", "新年", 5_000_000)];
        v.extend_from_slice(extra);
        engine(&v)
    }

    #[test]
    fn 共用n纠错只排第二() {
        // xinian 少打一个 n:新年 分差约 16.5,远超 TYPO_FIRST_MARGIN,但共用 n 封顶第 2
        let c = xinian_engine(&[]).candidates("xinian");
        assert_eq!(c[0].text, "系年");
        assert_eq!((c[1].text.as_str(), c[1].source, c[1].fixed.as_deref()), ("新年", Source::Typo, Some("xinnian")));
    }

    #[test]
    fn 共用n领先时由普通纠错判首位() {
        // 新年(共用 n)得分最高,首位判断改看下一个普通纠错 续年(u/i 相邻,分差约 14.1)
        let c = xinian_engine(&[("xu nian", "续年", 500_000)]).candidates("xinian");
        assert_eq!((c[0].text.as_str(), c[0].fixed.as_deref()), ("续年", Some("xunian")));
        assert_eq!((c[1].text.as_str(), c[1].fixed.as_deref()), ("新年", Some("xinnian")));
        assert_eq!(c[2].text, "系年");
    }

    #[test]
    fn 开关关闭时不出共用n() {
        let mut e = xinian_engine(&[]);
        e.set_fuzzy(FuzzyConfig { typo: false, ..FuzzyConfig::default() });
        assert!(!has_typo(&e, "xinian"));
    }
```

Run: `cargo test -q -p pyime-engine --lib 2>&1 | grep -E "test result|FAILED|panicked"`
Expected: `十三到十六键能纠`、`共用n纠错只排第二`、`共用n领先时由普通纠错判首位` 失败;`超长输入不纠`、`开关关闭时不出共用n` 通过。

- [ ] **Step 4: 实现**

`engine.rs` 第 8 行 `use crate::typo::edits;` 改为 `use crate::typo::{edits, shared_n};`。

`const TYPO_MAX_LEN: usize = 12;` 改为 `16`,其注释若写了 12 一并改。

`typo()` 中:

```rust
        let mut found: Vec<(f64, Word, String)> = Vec::new();
        for fixed in edits(input) {
```

改为

```rust
        // 普通变体(只改一处)在前;共用 n 的变体与普通变体重复时按普通处理
        let normal = edits(input);
        let shared: Vec<String> = shared_n(input).into_iter().filter(|v| !normal.contains(v)).collect();
        let mut found: Vec<(f64, Word, String, bool)> = Vec::new();
        for (fixed, is_shared) in normal.into_iter().map(|v| (v, false)).chain(shared.into_iter().map(|v| (v, true))) {
```

同一循环里 `found.push((score, w, fixed.clone()));` 改为 `found.push((score, w, fixed.clone(), is_shared));`。

函数尾部(Task 2 写的那段)替换为:

```rust
        // (候选, 是否共用 n, 比 bar 高出的分)
        let mut kept: Vec<(Candidate, bool, f64)> = Vec::new();
        for (score, w, fixed, is_shared) in found {
            if kept.len() == TYPO_MAX {
                break;
            }
            if kept.iter().map(|k| &k.0).chain(existing).any(|c| c.text == w.text) {
                continue;
            }
            let c = Candidate { text: w.text, consumed: len, fuzzy: w.fuzzy, pairs: w.pairs, cuts: Vec::new(), parts: Vec::new(), source: Source::Typo, fixed: Some(fixed) };
            kept.push((c, is_shared, score - bar));
        }
        // 首位只看首个普通候选(共用 n 封顶第 2);比分不含语法模型分与上文加分,由留一法护栏兜底
        let lead = kept.iter().position(|k| !k.1);
        let first = lead.is_some_and(|i| kept[i].2 > TYPO_FIRST_MARGIN);
        if let (true, Some(i)) = (first, lead) {
            let k = kept.remove(i);
            kept.insert(0, k);
        }
        (kept.into_iter().map(|k| k.0).collect(), first)
```

`typo()` 文档注释改为:"按键纠错:输入没有精确整段词、末尾不是残缺音节、长度在范围内时,对"只改一处"的变体与共用 n 的变体收吃满整段的完整词;得分(整段词口径再减 `TYPO_PENALTY`)须高于现有最佳整段词与最佳整句,至多 `TYPO_MAX` 个,跳过已在 `existing` 中的。首个普通(非共用 n)纠错候选比 `bar` 高出 `TYPO_FIRST_MARGIN` 以上时第二项为 true,它被挪到最前、从首位起插。"

- [ ] **Step 5: 全部单测**

Run: `cargo test -q -p pyime-engine 2>&1 | grep -E "test result|FAILED|panicked"`
Expected: 全部 ok。

- [ ] **Step 6: dev 与护栏**

```bash
E="PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram"
env $E CHIME_TSV=/tmp/chime/benchmarks/dev_suite.tsv PYIME_RANKS_BASE=/tmp/typo-eval/base-dev.tsv \
  PYIME_TYPO_EVAL=1 PYIME_TYPO_TOP_OUT=/tmp/typo-eval/s2-top.tsv \
  cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture > /tmp/typo-eval/s2-dev.txt 2>&1
grep -E "^motor_typos|^合计|与基线比对|纠错评估" /tmp/typo-eval/s2-dev.txt
sed -n '/^跌出首位/,/^其余变化/p' /tmp/typo-eval/s2-dev.txt
env $E PYIME_EN=$PWD/installer/pyime.en PYIME_RANKS_BASE=/tmp/typo-eval/base-reg.tsv \
  cargo test -q -p pyime-engine --release --test regression -- --ignored --nocapture > /tmp/typo-eval/s2-reg.txt 2>&1
tail -25 /tmp/typo-eval/s2-reg.txt
```

逐前缀计时部分再跑一次取两次 p95 的较小值。判据(任一不过即停下报告,不提交):
- motor 前 3 ≥59、未召回 ≤12;
- 非 `motor_typos` 零跌出首位(对基线);
- 首位为纠错的前缀数不多于 Task 2 选定 M 时的值(共用 n 不得新增首位纠错);
- 回归零变坏(`kailv`、`tuojian` 为 1 属预期);
- 每键 p95 ≤ 基线 p95 × 1.2;13–16 键可切开前缀最大耗时 ≤15 ms。

- [ ] **Step 7: 文档、clippy、提交**

`CLAUDE.md` 的 `typo` 条目在 Task 2 改过的文字后补上共用 n,改为:`typo` 按键纠错(输入能完整切成音节且无精确整段词时,查改一处或共用 n(xinian→xinnian)的整段词;比现有最佳高出 TYPO_FIRST_MARGIN 时排首位,否则第 2 位,共用 n 封顶第 2)`。

Run: `cargo test -q 2>&1 | grep -E "test result|FAILED"`,`cargo clippy -q -p pyime-engine --tests 2>&1 | grep -c "^warning" || true`
Expected: 全部 ok;clippy 警告数不多于 Task 1 记录值。

```bash
git add crates/pyime-engine/src/typo.rs crates/pyime-engine/src/engine.rs CLAUDE.md
cat > /tmp/pyime-commit-msg.txt <<'EOF'
按键纠错加共用 n(xinian→xinnian),长度上限放宽到 16

共用 n 的候选名次封顶第 2,首位判断只看普通纠错候选。
dev motor_typos 前 3 <旧>→<新>,未召回 <旧>→<新>;非 motor 零跌出首位,回归零变坏。

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
EOF
```

换上实际数字后 `git commit -q -F /tmp/pyime-commit-msg.txt && git log --oneline -1`。报告附 Step 6 全部数字。

---

### Task 4: 留出集与结果落盘

**Files:**
- Modify: `docs/superpowers/specs/2026-12-21-lattice-typo-design.md`(文末追加"实测结果"节;状态行)
- Modify: `CLAUDE.md`(待办末尾加一条)

**Interfaces:**
- Consumes: Task 1 的 `base-holdout*.txt`,Task 2/3 的数字,Task 2 Step 8 的留一法汇总(控制方提供)。

- [ ] **Step 1: 留出集只跑一次**

```bash
E="PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram"
for f in test_holdout test_holdout_10k; do
  env $E CHIME_TSV=/tmp/chime/benchmarks/$f.tsv PYIME_TYPO_EVAL=bucket \
    cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture > /tmp/typo-eval/final-$f.txt 2>&1
done
grep -E "纠错评估|^  (Exact|Partial|None)" /tmp/typo-eval/base-holdout.txt /tmp/typo-eval/final-test_holdout.txt /tmp/typo-eval/base-holdout10k.txt /tmp/typo-eval/final-test_holdout_10k.txt
```

判据:两个文件的 Exact 桶首位、前 3 都不低于基线。Partial、None 桶只记录有无变化(本轮不改这两类,有变化须在报告里指出)。不过则停下报告,不要为留出集调参。

- [ ] **Step 2: 写实测结果节**

在设计文档末尾追加 `## 实测结果(2026-12-21)` 一节,列出:选定的 `TYPO_FIRST_MARGIN` 与调参表;dev motor 两步各自的首位/前 3/未召回;非 motor 跌出首位数;首位为纠错的前缀数(基线/第一步/第二步);回归比对;留一法汇总计数(首位、前 3,改动前后);留出集两文件三桶的前后数字;每键 p95 与 13–16 键最大耗时。只写测到的数,不写推断。状态行改为"已实现,待实机验证(test-kit/tsf.txt 第九节)。"

- [ ] **Step 3: CLAUDE.md 待办**

`### 待办` 末尾加一条:

```
- 按键纠错按分排位与共用 n(2026-12-21,分支 typo-rank,设计 `docs/superpowers/specs/2026-12-21-lattice-typo-design.md`):比现有最佳高出 `TYPO_FIRST_MARGIN`=<值> 时纠错排首位,共用 n(xinian→新年)封顶第 2,长度上限 16;dev motor_typos 首位 44→<值>、前 3 56→<值>,留一法首位 <前>→<后>。按键距分级经核与现行邻接表等价,不做。待按 `test-kit/tsf.txt` 第九节实机验证。
```

- [ ] **Step 4: 提交**

```bash
git add docs/superpowers/specs/2026-12-21-lattice-typo-design.md CLAUDE.md
cat > /tmp/pyime-commit-msg.txt <<'EOF'
设计:按键纠错按分排位与共用 n 写入实测结果

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
EOF
git commit -q -F /tmp/pyime-commit-msg.txt && git log --oneline -1
```
