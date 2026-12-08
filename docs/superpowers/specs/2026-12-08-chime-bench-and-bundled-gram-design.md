# Chime 外部评测集 + 完整语法模型默认随包

2026-12-08。借鉴 tyrchen/chime 调研后的第 1、2 项(全部顺序见文末)。已按独立复核意见修订。

## 背景
- 2026-10-28 精简语法模型实验(`2026-10-28-slim-gram-design.md`)放弃的是**精简版**;完整版因体积保持可选。当时完整版(398MB 旧文件)数据:回归 66→74/76;日志"难"类 40→74,但不用跨上屏上文时只有 43,即增益主要来自上文;"易"类 2190→2144、总首选 2230→2218,下降部分以曝光偏差解释,未证实。
- 用户已确认可接受安装包变大,完整版改为默认随包;精简版不再做。因"易"类下降未证实是偏差,随包同时提供关闭开关,并以真实日志回放作为发布门槛(见验收)。
- 现在 `ime.rs` 用 `std::fs::read` 整个读入 gram,随包后每个 worker 常驻约 380MB 私有内存,改为内存映射。
- 用户回归集只有 76 例本人用例;Chime 的 `benchmarks/dev_suite.tsv`(MIT OR Apache-2.0)含模糊音、错键、切分、上文同音等分类且带上文列,作外部基准。

## 第 1 项:Chime 评测集接入

新增 `crates/pyime-engine/tests/chime_bench.rs`,`#[ignore]`,手动运行:

```bash
git clone https://github.com/tyrchen/chime /tmp/chime && git -C /tmp/chime checkout 9972eed
CHIME_TSV=/tmp/chime/benchmarks/dev_suite.tsv PYIME_DICT=$PWD/installer/pyime.dict \
  [PYIME_GRAM=$PWD/installer/pyime.gram] \
  cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture
```

- TSV 列:`category scheme app left_ctx keys expected [备注]`,`#` 开头为注释。只取 `scheme == full`。
- 调 `engine.candidates_after(keys, left_ctx)`(`left_ctx` 空即等同 `candidates`),上文类用例因此也能量出 gram 的上文增益。不读 `app`。
- 期望含 `|`(如 `作者|坐着`)时命中任一即算对,名次取最靠前者。
- 名次分三档:首位、前 3、召回(在返回的候选里,最多 `MAX_CANDIDATES`=60 个);60 名外记为"未召回",不与"排得靠后"混同。
- 输出每类 `用例数 / 首位 / 前 3 / 未召回` 与合计;`fuzzy_pinyin`、`motor_typos`、`hiatus_segmentation` 逐条列出未进首位的用例(拼音、上文、期望、名次、实际首位)。
- `PYIME_GRAM` 可选。`PYIME_RANKS_OUT` / `PYIME_RANKS_BASE` 存取逐例名次并比对;比对键为 `(类别, 上文, 拼音, 期望)`,避免同一拼音在不同类别或上文下互相覆盖。`regression.rs` 的 `diff` 以 `(拼音, 期望)` 为键,不改它;本测试自带比对,只共用输出格式。
- 未设 `CHIME_TSV` 时 panic 提示需设置。
- 纪律:数据不进仓库,CLAUDE.md 只记来源、提交 `9972eed` 与命令;只作诊断与前后对照,不按个别用例给词库、符号表打补丁。
- 基线不写进 CLAUDE.md;实现后带/不带 gram 各跑一次,结果记入本文"实测"节。

## 第 2 项:完整语法模型默认随包

### 模型文件与获取
- 来源:amzxyz/rime-wanxiang-data(原 RIME-LMDG,已改名跳转),CC BY 4.0,原样不改:
  `https://github.com/amzxyz/rime-wanxiang-data/releases/download/LTS/wanxiang-lts-zh-hans.gram`,
  382,124,076 字节,`sha256:9f521bdb673cd6b75d48c720955b4fdccc0dcdf746bde605b810026e54448a2f`。
- 新增 `scripts/fetch-gram.sh`:先查本地缓存 `~/.cache/pyime/gram-<sha256 前 12 位>.gram`,哈希对则直接复制到 `installer/pyime.gram`;否则 `curl -L` 下载到临时文件、校验、存缓存再复制;不符则删临时文件并非零退出。
- `LTS` 是可变标签:上游换文件后,只要本机缓存在,打包照常;换用新文件须人工改脚本里的哈希并重跑回归与 `chime_bench`。
- `scripts/package.sh` 第一步就调 `fetch-gram.sh`(先于测试与交叉编译),失败立即中止。
- `.gitignore` 增 `installer/pyime.gram`。

### 引擎 `gram.rs`
- 存储改为内部枚举 `Owned(Vec<u8>)` / `Mapped(memmap2::Mmap)`,`fn bytes(&self) -> &[u8]` 一次 match;不用 `dyn`,热路径无虚调用。查询逻辑不变。
- 保留 `Gram::from_bytes(Vec<u8>)`;新增 `Gram::open(path)`:只读打开、`Mmap::map`、再走与 `from_bytes` 相同的头部与长度校验。
- 新依赖 `memmap2`(用户已确认),加在 `pyime-engine`;须确认 `x86_64-pc-windows-gnu` 交叉编译通过且不引入 mingw 运行库。
- unsafe 仅 `open` 内一处,注释写准前提:文件在映射期间不被截断或改写;安装器先停服务端再覆盖;开发目录下手动替换文件须先停输入法。`units` 只在映射时校验一次、不构成兜底:Windows 禁止截断映射中的文件但可原地改写(读到脏数据),Linux 上截断会 SIGBUS。

### 服务端 `ime.rs`
- `load()` 改用 `Gram::open`;失败写日志后不用模型,行为同文件缺失。
- 映射成功后起一个后台线程按 4KB 步长顺序读一遍映射(预热),使首批按键不在随机缺页上等磁盘;预热只读,不改私有内存。`tsf/` 的 RPC 超时为 2s(`PIMEClient.cpp` `kRpcTimeoutMs`),超时会断线放键,故冷缺页必须实测(见验收)。
- 关闭开关:`fuzzy.txt` 含一行 `语法模型` 表示不载入 gram(沿用该文件"每行一个关闭项"的约定,改后重启输入法生效);不加托盘菜单。

### 安装器 `installer/pyime.nsi`
- `StopServer` 在放文件前已停掉服务端;但其他用户会话里的实例只靠 `taskkill /F` 异步结束,可能仍映射着 gram,故 gram 与 exe/DLL 一样改名替换(`SwapFile`;升级包离线补装与卸载段用 `RetireFile`,先清 `.old-*`)。(2026-12-08 终审后修订;原写"用普通 `File`、无需改名",且原 `File` 位于 `SetOutPath "$INSTDIR\icons"` 之后,会把 gram 装进 `icons\`。)
- 当前未设 `SetCompressor`,用默认 zlib;gram 几乎不可压缩,安装包约增 360–380MB,低于 NSIS 2GB 与 GitHub Release 单文件上限。不改压缩方式。
- 打包形态(用户已确认):每版出两个包,`pyime.nsi` 以 `!ifdef WITH_GRAM` 区分。
  - 完整包 `PYIME-<版本>-setup.exe`(`-DWITH_GRAM`):含 gram,首次安装用。
  - 升级包 `PYIME-<版本>-upgrade-setup.exe`:不含 gram,不删、不改已装的 `pyime.gram`;装完若 `$INSTDIR\pyime.gram` 不存在,`MessageBox` 提示"未装语法模型,候选准确度会下降,请下载完整安装包"(静默安装 `/SD IDOK` 跳过),安装照常完成。
  - 保留现有"安装程序旁边有 `pyime.gram` 就复制"逻辑,仅在升级包中生效,供离线补装。
  - `package.sh` 依次 makensis 两次;release 说明写明两者区别。`.gitignore` 的 `installer/*-setup.exe` 已覆盖两种文件名。
- `.github/workflows/release.yml` 已过时(仍拷旧名 `server.exe`)且 CI 不可用,本项不改,另行处理。

### 文档
- `installer/NOTICE.md`:`pyime.gram` 改为"随包",写下载 URL、CC BY 4.0 许可证链接 `https://creativecommons.org/licenses/by/4.0/` 与"未修改";`package.sh` 把 CC BY 4.0 全文放进 `installer/licenses/CC-BY-4.0.txt`(文本随仓库存于 `installer/`)。
- CLAUDE.md:gram 随包、`fetch-gram.sh`、关闭开关;回归命令改用 `installer/pyime.gram`;第 1 项运行命令。

## 错误处理
- 映射或校验失败:日志一行,无模型继续运行。
- 预热线程出错只写日志,不影响查询。
- 打包时取不到正确哈希的文件:`package.sh` 在第一步中止。

## 测试与验收
Linux:
- 单测:`open` 不存在的路径、空文件、头部错误的文件均返回 Err。仓库没有 Darts 构建器,不造小 gram。
- 忽略式测试(设 `PYIME_GRAM`):对真实文件 `open` 与 `from_bytes` 两种载入,在回归用例与 `chime_bench` 的全部 (上文, 词) 查询上 `bonus` 逐项相等,覆盖 382MB 真文件的映射路径。
- 回归带 gram:记录通过数(旧文件为 74/76);低于 74 则逐例查明原因后再继续。
- `chime_bench` 带/不带 gram,记入本文。
- `regression.rs` 带 gram 总耗时改前后对比,映射版不慢于整读版 10% 以上。
- `cargo test`、`cargo clippy`、交叉编译与 `objdump` 依赖验收通过。

发布门槛(合入 main 不受此限,发版前须满足):
- 用户提供新日志后,`pyime-replay … --gram installer/pyime.gram` 回放(剔除撤回),总首选不低于不载模型;否则不默认开启,改为默认写入 `语法模型` 关闭行并重新评估。

Windows 实机(写入 `test-kit/tsf.txt` 新一节):
- 改前(整读)改后(映射)worker 的私有字节与工作集,启动后与连续打字几分钟后各记一次。
- 冷启动(重启电脑后)立刻输入长句:日志中每键服务端耗时最大值 < 500ms,无断线放键;机械盘机器如有则加测。
- `fuzzy.txt` 加 `语法模型` 行重启后,日志显示未载入模型。
- 输入法运行中覆盖安装完整包,安装成功、输入正常。
- 已装完整包的机器上覆盖安装升级包:`pyime.gram` 保留、无提示;在未装 gram 的机器上装升级包:弹出提示,安装完成且无模型可用。

## 不做
- 精简版 gram;gram 权重与阈值调参(留给第 6 项)。
- 简拼、双拼(`chime_bench` 对应类别只报告)。

## 实测(2026-12-08)
数据均来自本机运行输出,Windows 实机项见末条。

### chime_bench(1186 例,dev_suite.tsv @ 9972eed;首位 / 前 3 / 未召回)
| 类别 | 用例 | 不带 gram | 带 gram |
|---|---|---|---|
| code_switching | 75 | 0 / 0 / 75 | 0 / 0 / 75 |
| context_homophones | 110 | 69 / 107 / 0 | 92 / 109 / 0 |
| copula_classifier | 100 | 60 / 78 / 22 | 77 / 88 / 10 |
| daily_spoken | 120 | 82 / 94 / 26 | 94 / 107 / 12 |
| dangling_trap_adversarial | 80 | 55 / 64 / 16 | 58 / 70 / 8 |
| de_di_de_zai | 100 | 58 / 81 / 19 | 66 / 83 / 16 |
| fuzzy_pinyin | 74 | 63 / 69 / 0 | 62 / 70 / 0 |
| hiatus_segmentation | 81 | 76 / 77 / 3 | 76 / 80 / 0 |
| idioms_proverbs_poetry | 90 | 87 / 88 / 2 | 89 / 89 / 1 |
| motor_typos | 75 | 43 / 56 / 14 | 35 / 51 / 20 |
| polyphones_heteronyms | 90 | 63 / 81 / 9 | 66 / 74 / 14 |
| skeleton_abbr | 11 | 0 / 0 / 11 | 0 / 0 / 11 |
| tech_prose_writing | 90 | 49 / 57 / 32 | 58 / 68 / 20 |
| verbal_complements | 90 | 58 / 75 / 15 | 70 / 80 / 10 |
| 合计 | 1186 | 763 / 927 / 244 | 843 / 969 / 197 |

带 gram 相对不带:救回首位 162,跌出首位 82,其余变化 68。跌出的 82 例分布在 de_di_de_zai 15、polyphones_heteronyms 11、tech_prose_writing 10、daily_spoken 10、motor_typos 9、verbal_complements 8、dangling_trap_adversarial 8、copula_classifier 7、fuzzy_pinyin 3、context_homophones 1;其中 42 例是第 1 掉到第 2,26 例变为未召回,其余掉到第 3–7。

### 回归(68 例)
不带 gram 通过 58/68;带 gram 通过 66/68。逐例比对:救回首位 7(请确认、请思考、流程中、我不干预、口语差、从项目、能减少),跌出首位 2(过程中、我希望,均 1→2),其余变化 6。仍未过:分钟(第 2)、今天星期几(第 7)。

### gram_mmap
查询 1264 条,bonus 比对 40595 对,整读与映射结果一致;整读 14.38 s,映射 14.13 s。

### 安装包体积(0.1.27-gramtest)
完整包 352,200,190 字节;升级包 13,847,615 字节。

### 待实机
Windows 实机项(私有字节、冷启动每键耗时、安装行为)待 `test-kit/tsf.txt` 第十四节。

## 后续(已与用户确认的顺序)
1. Chime 评测集接入(本文) 2. 完整 gram 随包(本文) 3. 错键代价按键距分级、重复字母、共用 n、按分排位 4. 负反馈学习 5. 按程序词亲和 6. 融合权重离线拟合 7. Chime 神经模型 Windows CPU 可行性验证。各项单独出设计。
