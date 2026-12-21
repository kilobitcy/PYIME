# 按键纠错按分排位与共用 n 设计

日期:2026-12-21

状态:草案第 3 版,待用户复核。

- 第 1 版(切分格内纠错)经复核需修改,用户改选"保留整串改一处"。
- 第 2 版(分级代价 + Partial 通用纠错)第二次复核仍需修改,问题如下:
  - 末尾重复字母会被前缀词去重挡掉;
  - 共用 g 与补漏字母重合;
  - 参数多于数据;
  - 留出集与范围不符。
- 第 3 版按复核的"更简单方案"收窄。文件名沿用第 1 版。

## 背景

路线图第 3 项:错键代价按键距分级、重复字母、共用 n、按分排位(不再固定第 2)。

现行纠错(`2026-11-03-typo-correction-design.md`,`typo.rs` `edits`,`engine.rs` `typo()`/`typo_unsegmented()`):

- 对整串只改一处:相邻键替换、删一个字母、相邻互换、补 `aeiouhg` 之一。
- 能完整切开(`Cover::Exact`)时:
  - 条件:长 4–12、没有精确整段词;
  - 收法:变体只收吃满、≥2 字的整段词;
  - 门槛:得分减 `TYPO_PENALTY`=5.0 后须高于现有最佳整段词与最佳整句;
  - 位置:固定插第 2 位。
- 切不开(`Cover::None`)时放最前。
- 末尾残缺(`Cover::Partial`)时不纠。

Chime dev `motor_typos` 75 例基线(当前 main 带 gram):首位 44、前 3 56、未召回 15。

2026-12-21 用 `real_engine` 看了 18 个未进首位的例子,当前候选与原因归类如下:

| 原因 | 例子(当前首位 → 期望) |
|---|---|
| 纠错已出、固定第 2 | diannoa(点咯啊~ → 电脑)、pengyuo、jintina、mingtina、xiazia、nohaoshijie、shuruga、nihaao、xianzaai |
| 缺"共用 n"编辑 | xiniankuaile(系年快乐)、naning、jianankunku、chunuanhuakai(13 键,超长度上限) |
| 末尾残缺、末两键互换 | niaho(你啊后 → 你好) |
| 末尾多打重复字母 | jintiann(今天能)、feichangg(非常贵)、chengxuyuann(程序员那)、diannaoo(电脑哦) |
| 有精确整段词,不纠 | yunan(遇难)、xinian(昔年) |
| 长句中间错键 | jintianwimenshiyong、bendiyuyanmoxung、gaoxung |
| 纯同音排序 | jining、jinan、fujian |

## 目标

- **① 按分排位**:能完整切开时,纠错候选分数足够高就排首位,否则仍排第 2。只新增一个参数 `TYPO_FIRST_MARGIN`,`TYPO_PENALTY` 不变。
- **③ 共用 n**:新增一种编辑"在 n 后再补一个 n"(xinian→xinnian),名次封顶第 2。能完整切开时的长度上限 `TYPO_MAX_LEN` 由 12 放宽到 16。
- **末尾残缺时只纠一种形态**:只取"末两键互换"(niaho→nihao)的变体,规则同 ①。
- **学习与开关不变**:
  - 学习按 `fixed` 记,`session.rs`、`inputlog` 不改;
  - `fuzzy.txt` 的 `纠错` 行仍关闭全部纠错。

## 不做(及理由)

- **按键距分级**:按 Chime 键位坐标核对,d² ≤ 1.85 的键对与现行手写邻接表完全相同。分级只能把代价分成 1.30、1.33、1.55 三档,差别小于其他噪声,却要多调参数。本轮不做;路线图此项以本节为结论。
- **末尾多打重复字母**(jintiann、feichangg 等):
  - 逐键输入时,`jintiann` 与"正要打 jintiannian"在这一刻没法区分,现在给出的"今天能""非常贵"是合理的中间态;
  - 删末字母后的变体就是前缀词,已在列表里(复核 2.1)。
  - 本轮不做。句中多打的重复字母(nihaao)本来就由"删一个字母"覆盖,随 ① 受益。
- **共用 g**:g 后补 g 与补漏字母 `g` 重合(复核 2.3)。dev 里的共用 g 例多已由 en=eng 等模糊音覆盖,不加。
- **有精确整段词时纠错**(yunan、xinian 单独输入):保持现行规则不纠,精确读法优先。
- **④ 长句中间纠错**:要对每个变体重算整句。`jintianwimenshiyong` 原串算一次约 104 ms,19 键约 250 个变体,另立项。
- 纯同音排序;一处以上编辑;用户短语参与纠错;托盘菜单。

## 设计

### 1. 编辑(`typo.rs`)

- `edits(input)` 返回值由 `Vec<String>` 改为 `Vec<Edit>`,`Edit { text: String, shared_n: bool }`。
- 新增一种编辑:在每个 `n` 后插入一个 `n`,`shared_n: true`。
- 现行四类编辑的 `shared_n` 为 `false`。
- 同一变体文字由多种编辑得到时合并为一条,只要有任一种来源不是共用 n,`shared_n` 就为 `false`。现行 `INSERTS` 不含 `n`,实际不会重合。
- 新增 `pub fn swap_last(input: &str) -> Option<String>`:末两个字母不同时返回互换后的串。

### 2. 能完整切开(`Cover::Exact`)时的排位(`engine.rs` `typo()`)

触发条件、变体收法、`bar` 与门槛都同现行,只是 `TYPO_MAX_LEN` 改为 16。设 `t` = 变体整段词得分 − `WORD_COST` − `TYPO_PENALTY`:

1. `t ≤ bar`:不出(同现行)。
2. 取所有过线的候选,按 `t` 降序,去掉与现有候选同文字的,至多 `TYPO_MAX`=2 个。
3. 如果首个纠错候选 `t > bar + TYPO_FIRST_MARGIN`,并且不是共用 n,插在首位,其余纠错候选从第 2 位起。否则全部从第 2 位起插。
4. `TYPO_FIRST_MARGIN` 初值 2.0,只在 dev 上调。

### 3. 末尾残缺(`Cover::Partial`)时(新增)

- 只试 `swap_last(input)` 这一个变体。它须能完整切开、长 4–16;原输入不能有精确整段词。
- 收法同第 2 节。
- `bar` 取原输入现有吃满全长的候选的最高分:整段词(含残缺补全的,减 `WORD_COST`)与整句。
- 名次规则同第 2 节。
- 只有一个变体,每键开销约一次 `grow`。

### 4. 切不开(`Cover::None`)时

不改。共用 n 编辑也会进入这条路径的变体集合,但这里按现行规则放最前,不受第 2 位封顶约束。理由:原输入没有任何读法可排在它前面。

### 5. 单测

- 现有纠错单测更新断言。推荐(`tuojian`)、中文支持 仍须纠出,名次按新规则断言,不为通过测试放宽。
- 新增断言:
  - xiniankuaile 出 新年快乐,且不在首位;
  - niaho 出 你好;
  - 共用 n 候选永不在首位;
  - `纠错` 关闭时三种情况都不出纠错。

## 评估

- **调参集**:Chime dev `motor_typos` 75 例,基线 44/56/15,只调 `TYPO_FIRST_MARGIN`。
- **留出集**:`test_holdout.tsv` 与 `test_holdout_10k.tsv` 中 `motor_typos`/`qwerty_motor_typos` 里 ≤16 键的例子,共 21 + 107 = 128 例。长句占多数的其余例子属于"不做 ④",不计。实现前先测基线;调参结束后只跑一次,首位、前 3 都不低于基线。
- **护栏**(均为改动前后逐例对照):
  - Chime dev 全集非 `motor_typos` 类别逐例零跌出首位(`PYIME_RANKS_BASE`)。
  - 回归 78 例带 `PYIME_EN` 和 `PYIME_GRAM`,逐例零变坏(现基线 76/78,两例既有失败不计)。`kailv`、`tuojian` 的期望名次 2 若变为 1,不算变坏。
  - **中间态**:`chime_bench` 前缀导出加一列候选 `Source`。对 Chime dev 全集逐前缀统计"首位为纠错候选"与"第 2 位为纠错候选"的前缀数,两者都要和改动前对比。首位数增加的,逐条列出交用户判断。
  - **留一法**:`tests/loo_bench.rs` 首位不降。这是唯一带个人数据的护栏:变体整段词的个人加分不封顶,进首位后可能抢掉学过词附近的正常输入。须用用户 `user.txt`,取用前另行征得用户同意,只在本机使用、不打印内容。
- **性能**:改动前后各测本机 release 每键 p95(Chime dev 全集各前缀),不超过改动前的 1.2 倍。
