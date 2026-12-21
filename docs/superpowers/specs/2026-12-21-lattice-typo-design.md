# 按键纠错分级与按分排位设计

日期:2026-12-21

状态:草案第 2 版,待用户复核。

- 第 1 版走"切分格内纠错",独立复核判为"需修改"。复核指出的问题:可达位置只靠合法音节推进;学习偏移在纠错改长度后错位;`cover` 与英文保护失效;`Word` 没有纠错标记;整句层无法限次。
- 用户改选"保留整串改一处"架构(2026-12-21)。文件名沿用第 1 版。

## 背景

路线图第 3 项:错键代价按键距分级、重复字母、共用 n、按分排位(不再固定第 2)。

### 现行纠错

依据 `2026-11-03-typo-correction-design.md`,以及 `typo.rs` 的 `edits`、`engine.rs` 的 `typo()` 与 `typo_unsegmented()`:

- **只改一处**:对整串生成变体,四类编辑——相邻键替换、删一个字母、相邻两字母互换、补 `aeiouhg` 之一。
- **能完整切开**(`Cover::Exact`):要求长 4–12、没有精确整段词。变体只收吃满、≥2 字的整段词,得分减 `TYPO_PENALTY`=5.0 后须高于现有最佳整段词与最佳整句,固定插在第 2 位。
- **切不开**(`Cover::None`):长 4–24。变体跑完整 `words`+`assemble`,结果放最前;每字均分门槛 `TYPO_UNSEGMENTED_MIN_PER_CHAR` 挡英文和乱串。
- **末尾残缺**(`Cover::Partial`):不纠。

### 基线与未进首位的例子

基线为 Chime dev `motor_typos` 75 例,当前 main 带 gram:首位 44、前 3 56、未召回 15。

未进首位的 31 例按原因核对(2026-12-21 用 `real_engine` 看了其中 8 例的候选):

| 原因 | 例子 |
|---|---|
| 末尾残缺,不纠 | `niaho`(出"你啊后")、`jintiann`、`xianzaai` 等 |
| 能切开但编辑集合缺"共用 n/g" | `xiniankuaile`(出"系年快乐")、`chunuanhuakai`(出"出暖花开")、`naning`、`yunan`、`jianankunku` |
| 能纠出但固定第 2 | 对调/邻键类中名次为 2 的 diannoa、pengyuo、jintina、mingtina、xiazia、nohaoshijie、shuruga,以及重复类的 nihaao |
| 长度超 12、且末尾残缺 | `jintianwimenshiyong`(19 键)、`bendiyuyanmoxung`(16 键,`xung` 残缺);短的 `gaoxung` 也是末尾残缺 |
| 纯同音排序(不在范围内) | jining、jinan、fujian |

## 目标

- **① 按分排位**:纠错候选按"变体得分 − 编辑代价"与现有最佳比分。分够高时排首位,否则第 2 位。末尾残缺的输入(`Cover::Partial`)也纠。
- **② 多打重复字母**:单独计价,比一般删字母便宜。
- **③ 共用 n/g**:新增编辑类型,代价最高,名次封顶第 2,永远排在原输入的精确读法之后。
- **④ 长句中间的单处错键**:本轮不做,理由见"不做"。
- **保留现行四类编辑**:删除、补漏字母来自用户 0.1.17 日志的真实错键。
- **保留英文和乱串门槛**。
- **学习仍记在纠正后的拼音下**:`fixed` 仍是吃满的整串变体。`session.rs`、`inputlog` 不改。
- **开关**:`fuzzy.txt` 的 `纠错` 行仍关闭全部纠错,默认开。

## 不做

- **④ 长句中间纠错**:能切开的长输入要拼整句,每个变体就得跑一遍 `words`+`assemble`。实测 `jintianwimenshiyong` 原串单次约 104 ms,19 键约 250 个变体,远超每键预算。另立项再议,例如只在切分"断点"附近生成变体。
- 纯同音排序。
- 一处以上编辑。
- 用户短语参与纠错:能切开路径的变体只查词典,同现行。
- 不改托盘菜单。

## 设计

### 1. 编辑带类型和代价(`typo.rs`)

`edits(input)` 改为返回 `Vec<Edit>`,`Edit { text: String, cost: f64 }`。同一变体文字由多种编辑得到时,只留代价最低的一条。

| 类型 | 例子 | 代价初值 |
|---|---|---|
| 邻键替换 | keyu→keyi | 0.85 + 0.45·d²(见下) |
| 相邻互换 | niaho→nihao、jintina→jintian | 0.85 |
| 删重复字母(该字母与前一字母相同) | jintiann、nihaao | 1.10 |
| 删其他字母 | thuijian | 1.40 |
| 补漏字母 `aeiouhg` | xiachenxu | 1.40 |
| 共用 n/g:在 n 或 g 后再补同一字母 | xinian→xinnian、chunuan→chunnuan | 2.00,另受第 3 节的名次封顶 |

- **代价来源**:替换、互换、重复三类参照 Chime `crates/phonetics/src/typo.rs`(提交 9972eed);其余为本设计初值。所有代价只在 dev 上调。
- **键距 d**:沿用 Chime 键位坐标。第一排 q=(0,0)、w=(1,0)……;第二排整体右移 0.25,a=(0.25,1);第三排右移 0.75,z=(0.75,2)。只收 d² ≤ 1.85 的键对,取代现行手写邻接表。

### 2. 得分

变体得分 `s` 的口径同现行:能切开路径取整段词得分 − `WORD_COST`;切不开路径取整段词与整句中的较高者。纠错得分如下,`TYPO_SCALE` 初值 5.0(代价 1.0 时与现行 `TYPO_PENALTY` 相当):

    t = s − TYPO_SCALE × cost

### 3. 排位

`bar` 是原输入现有最佳整段词与最佳整句得分(同现行)。

- **Exact**(能完整切开,且没有精确整段词;有精确整段词时仍不纠,同现行):
  - `t > bar + TYPO_FIRST_MARGIN` 时插在首位;
  - `bar < t ≤ bar + TYPO_FIRST_MARGIN` 时插在第 2 位;
  - `t ≤ bar` 时不出;
  - 至多 `TYPO_MAX`=2 个,按 `t` 排序。
  - `TYPO_FIRST_MARGIN` 初值 2.0。
- **Partial**(末尾残缺,新增):
  - 只收能完整切开(不带残缺)的变体,长度范围同 Exact;
  - 门槛与名次规则同 Exact;
  - 另受第 5 节的"中间态护栏"约束。
- **None**(切不开):同现行,放最前;多个候选按 `t` 排序;保留每字均分门槛。
- **共用 n/g 的名次封顶**:无论 `t` 多高,都不排首位。

### 4. 删除与常量

- 删除手写的 `neighbors` 表。
- 用 `TYPO_SCALE` 取代 `TYPO_PENALTY`。
- 新增常量 `TYPO_FIRST_MARGIN`。
- 其余常量不变:`TYPO_MAX`、`TYPO_MIN_LEN`、`TYPO_MAX_LEN`、`TYPO_UNSEGMENTED_*`。
- 现有纠错单测按新规则更新断言。推荐(`tuojian`)、中文支持 仍须纠出;名次按新规则断言,不为通过测试放宽。

### 5. 中间态护栏(Partial 纠错的风险)

**风险**:逐键输入时,"多打重复字母"与"下一音节刚打了首字母"分不开。例如打 `zhongguo` 到 `zhongg` 时,删重复 g 会得到"中"。

**缓解**:现行"≥2 字"限制已挡住这一例,但其他交界处(n-n、a-a)仍可能闪出纠错候选。

**度量**:对回归用例与 Chime dev 全集的非错键类,逐个前缀重放(`chime_bench` 已有 `PYIME_CANDS_PREFIXES`),统计"首位变成纠错候选"的前缀数。

- 改动前先测基线;改后不得增加。
- 如果超出,Partial 情况下改为名次封顶第 2。

### 6. 性能

- Partial 新增了纠错计算,`edits` 的变体数基本不变。
- 改动前后各测本机 release 每键 p95。输入取 Chime dev 全集各前缀,另含 Partial 情况。
- 上限:不超过改动前的 1.5 倍,且每键 ≤15 ms。

## 评估

- **调参集**:Chime dev `motor_typos` 75 例,基线 44/56/15。只在这一组上调代价、`TYPO_SCALE`、`TYPO_FIRST_MARGIN`,不按个别用例打补丁。
- **留出集**:`test_holdout.tsv` 的 `qwerty_motor_typos` 40 例,加 `test_holdout_10k.tsv` 的 `motor_typos` 360 例。
  - 实现前先测基线;
  - 调参结束后只跑一次,首位、前 3 都不低于基线。
- **护栏**,均为改动前后逐例对照:
  - Chime dev 全集中非 `motor_typos` 类别逐例零跌出首位(`PYIME_RANKS_BASE`);
  - 回归 78 例带 `PYIME_EN` 和 `PYIME_GRAM` 跑,逐例零变坏(现基线 76/78,两例既有失败不计);
  - 中间态护栏见设计第 5 节;
  - 留一法 `tests/loo_bench.rs` 首位不降。需要用户 `user.txt`,取用前另行征得用户同意,只在本机使用、不打印内容。
- **性能**:见设计第 6 节。
