# 切分格内按键纠错设计

日期:2026-12-21 状态:草案,待用户复核(范围与方案 A 已与用户确认;分节设计尚未逐节确认)

## 背景

路线图第 3 项:错键代价按键距分级、重复字母、共用 n、按分排位(不再固定第 2)。

现行纠错(`2026-11-03-typo-correction-design.md`,`typo.rs` `edits` + `engine.rs` `typo()`/`typo_unsegmented()`):

- 对整串只改一处,代价一律 `TYPO_PENALTY`=5.0,不分键距。
- 能切成音节时,纠错候选固定插在第 2 位;切不开时插在最前。
- 不进整句 Viterbi,长句中间的一处错键纠不了。
- 有输入长度限制:能切开时 4–12,切不开时 ≤24。

在 Chime dev `motor_typos` 75 例上测当前 main(带 gram)的基线:

| 指标 | 例数 |
|---|---|
| 首位 | 44 |
| 前 3 | 56 |
| 未召回 | 15 |

未进首位的 31 例分类如下(纯同音排序 3 例不在本设计范围):

| 类别 | 例子 |
|---|---|
| 对调/邻键 | shaungpin、niaho、zhongugo、jisuanij、diannoa、jintina、keyu→可以 等 13 例 |
| 长句中间 | jintianwimenshiyong、bendiyuyanmoxung、gaoxung |
| 多打重复字母 | nihaao、jintiann、xianzaai、feichangg、diannaoo、chengxuyuann |
| 共用 n/g | chunuanhuakai、bujinchangjiangungunlai、xiniankuaile、jianankunku、naning、yunan |
| 纯同音排序(不在范围内) | jining、jinan、fujian |

## 目标

- 四类纠错都做:
  - ① 纠错候选按总分排位,包括输入末尾是残缺音节的情况;
  - ② 多打一个重复字母;
  - ③ 共用 n/g(前一音节的韵尾 n/g 兼作下一音节声母,只打了一次);
  - ④ 长句中间的单处错键。
- 护栏:
  - 78 例回归零变坏;
  - 用户 `user.txt` 留一法首位不降;
  - Chime dev 全集首位总数不低于 855。
- 学习记在纠正后的拼音下,`user.txt` 不出现错拼(语义同现行)。
- `fuzzy.txt` 的 `纠错` 行仍关闭全部纠错,默认开。

## 不做

- 纯同音字排序。
- 输入末尾残缺音节上的纠错。
- 用户短语参与纠错:纠错边只查词典,用户短语仍只按原拼写匹配。
- 一个音节内改两处。
- 不改托盘菜单。

## 设计

### 1. 纠错边生成(`typo.rs`)

新增 `pub fn typo_spellings(input: &str, pos: usize, cfg: &Config) -> Vec<TypoEdge>`。`TypoEdge { len, syllable, cost }` 的三个字段:

- `len`:吃掉 `input[pos..pos+len]`;
- `syllable`:纠正后的规范音节;
- `cost`:无量纲代价,换算到引擎分值时乘 `TYPO_SCALE`。

片段长 1–7,四类纠错:

| 类型 | 例子 | 代价(初值,参照 Chime `crates/phonetics/src/typo.rs`,只在 dev 上调) |
|---|---|---|
| 邻键替换 | keyu→keyi(u/i 相邻) | 0.85 + 0.45·d²,只收 d² ≤ 1.85 的键对 |
| 音节内两字母对调 | niaho→nihao、zhongugo→zhongguo、jintina→jintian | 0.85 |
| 多打一个重复字母 | jintiann、feichangg、nihaao | 1.10 |
| 共用 n/g | xinian→xin·nian、chunuan→chun·nuan | `SHARED_COST`,初值 2.0,必须高于其余三类和任一模糊音 |

各类的细节:

- **邻键替换的坐标**沿用 Chime:q=(0,0)… 第二排右移 0.25,第三排右移 0.75。
- **多打重复字母**:片段内某字母与前一字母相同,删掉后成音节。片段本身已是合法音节或模糊拼写时不生成这一类。
- **共用 n/g**:音节以 n 结尾(含 ng 的 g),并且 `input[pos+len]` 正是这个字母。这条边只吃到该字母之前,下一条边从该字母起。
- **生成方式**:替换、对调、重复三类,对片段做一处编辑后查音节表(含模糊变体,`fuzzy::variants`)。共用 n/g 对片段加尾字母后查音节表。
- **去重**:同一 `(len, syllable)` 只留代价最低的一条。

### 2. 接入切分格(`engine.rs`)

- `grow()` 在 `spellings_at × variants` 之外,遍历 `typo_spellings` 的边,同样做词典前缀检查。
- `Acc` 增加纠错处数 `typos` 和累计代价 `typo_cost`;得分扣 `TYPO_SCALE × typo_cost`。
- 每条路径的纠错处数不超过 `TYPO_EDITS_MAX`=2。这是新常量,与现行"插入候选个数"的 `TYPO_MAX` 不是一回事。
- 整句 `sentence_paths` 使用同一词表(词边由 `grow` 产生),所以整句天然包含纠错边,长句中间的错键(④)不另做处理。
- `grow_partial()` 不加纠错边,但前面已完成音节上的纠错照常参与。
- `cfg.typo` 关闭时不生成任何纠错边。

### 3. 排位与护栏

- 候选按总分排位,不再固定插第 2 或最前。
- 精确读法优先:带纠错的候选不排到"吃满同样长度、无纠错、无模糊的整段词"之前。
- 共用 n/g 另受 `SHARED_COST` 约束:它高于其余各类,保证在同等条件下排在精确读法之后。

### 4. 学习与日志

- 带纠错边的候选,`Candidate.fixed` = 原输入中被纠错片段换成纠正后音节、其余原样后的拼音,例如 `xinian`→`xinnian`、`niaho`→`nihao`。
- `session.rs` 按 `fixed` 学习、`inputlog` 记 `fixed`,这两处不改。
- `Source::Typo` 保留,标记"含纠错边"的整段词或整句。

### 5. 删除

- 删除 `typo.rs` 的 `edits`。
- 删除 `engine.rs` 的 `typo()`、`typo_unsegmented()` 及其专用常量:`TYPO_PENALTY`、`TYPO_MAX`、`TYPO_MIN_LEN`、`TYPO_MAX_LEN`、`TYPO_UNSEGMENTED_MAX_LEN`、`TYPO_UNSEGMENTED_MIN_PER_CHAR`。
- 现有纠错单测改为在新机制下断言行为:推荐、中文支持 仍能纠出,但不再断言固定名次。

### 6. 性能

- 改动前后各测本机 release 每键耗时 p95,输入分两类:长句(≥20 键)和常见短输入。
- 上限:不超过改动前的 2 倍,且每键 ≤15 ms。
- 超限时收紧纠错边(只保留词典前缀能接上的、每位置保留代价最低的若干条),不放宽上限。

## 评估

- 调参集:Chime dev `motor_typos` 75 例(基线 44/56/15)。只在这一组上调 `TYPO_SCALE`、`SHARED_COST` 等,不按个别用例打补丁。
- 留出集:
  - 实现前先测基线:`test_holdout.tsv` 的 `qwerty_motor_typos` 40 例,加 `test_holdout_10k.tsv` 的 `motor_typos` 360 例;
  - 调参结束后只跑一次,首位、前 3 不低于基线。
- 护栏:
  - Chime dev 全集首位 ≥855;
  - 回归 78 例逐例对照(`PYIME_RANKS_BASE`)零变坏;
  - 留一法 `tests/loo_bench.rs` 首位不降。留一法需要用户 `user.txt`,取用前另行征得用户同意,只在本机使用、不打印内容。
- 性能:见设计第 6 节。
