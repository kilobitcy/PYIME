# 斜杠命令临时英文设计

日期:2026-12-03 状态:已按独立复核意见修订(原稿误以为 `/` 会出 `、`);待用户审阅

## 背景

用户常在 Claude Code(终端)和 Claude Desktop 里输入斜杠命令,如 `/pr` 后按 Tab 补全。
中文状态下 `/` 本来就原样放行(出 `、` 的是反斜杠键 `\`,见 `punct.rs`、`tests.rs` 的"斜杠和英文状态保持原样"),
但 `/` 之后的字母会进入拼音组字,只能先单击 Shift 切英文,打完再切回中文。

## 目标

- 指定程序里,中文状态、没在组字时按 `/`:`/` 照旧放行,会话进入"临时英文"。
- 临时英文期间,所有键不经输入法(同英文模式)。
- 遇到结束键自动回到中文。
- 名单外的程序行为不变。
- 托盘菜单可关闭,默认开。

## 不做

- 不读光标前的文字,不区分句中 `/` 与行首 `/`(`和/或`、`12/03` 之后的拼音也会原样进程序,靠结束键或超时恢复)。
- 不统计 `/` 后键入了几个字,不跟踪退格数:退格一律结束。代价是 `/pr` 打错、退格后要重打 `/`。
- 不拦截 `/` 键(不改 `wants_key`、`punct`),不改托盘图标,不弹提示。
- 不处理 `/` 本身漏键(切焦点后的首键不经输入法,见风险)。

## 程序名单

- 文件 `%LOCALAPPDATA%\PYIME\slash-apps.txt`,格式同 `chinese-apps.txt`。不存在时写入缺省:`claude.exe`、`WindowsTerminal.exe`、`Code.exe`。
- 缺省名单是 `apps.rs` 的第二个实例:`ChineseApps` 改名为通用的 `AppList`,缺省名单由调用方传入;`ime.rs` 的 `read_apps`/`write_apps` 与 `Ime` 字段同步泛化。
- 只在 worker 启动时读;手改后重启输入法生效。托盘不提供按程序勾选。
- 这三个程序默认不在 `chinese-apps.txt`,会话默认英文。本功能只在用户手动切到中文后才有意义;想进终端就是中文,把它们加进 `chinese-apps.txt`。

## 触发(全部满足)

1. 开关开启,且会话 `exe` 在 `slash-apps.txt`。
2. `english == false`,未组字。
3. `filterKeyDown`/`onKeyDown` 的 `punct::typed_char` 为 `/`(Shift+`/` 即 `?` 不触发),无 Ctrl/Alt。

触发在 `handle` 的按键分支里、`/` 放行之后设置 `slash = Some(Instant::now())`。同一次按键会两次 `filterKeyDown`(`OnTestKeyDown`、`OnKeyDown`),置位是幂等的,无需去重。

## 临时英文期间

- 新字段 `slash: Option<Instant>`(最近一次按键时间),不改 `english`,托盘图标、`english` 回复、重连 `init` 都不受影响。
- `wants_key`、`punct_for` 在 `slash.is_some()` 时同英文模式,一律不接管。
- 任意 `filterKeyDown`/`onKeyDown`(含方向键、修饰键)先检查超时,再刷新时间。上下键在菜单里挑命令不会超时。

## 结束(任一)

| 事件 | 处理 |
|---|---|
| Space、Tab(含 Ctrl/Alt 组合)、Return、Esc、Backspace | 键照常放行,结束。Tab 补全后程序自己插入的空格输入法收不到,靠 Tab 本身结束;Ctrl+Tab 切标签、Alt+Tab 切窗口也结束 |
| 距上次按键超过 10 秒 | 下一次按键到来时先结束,再按中文处理该键,兜底鼠标切焦点/换输入框 |
| 单击 Shift | 两条切换路径(`onKeyUp` 里切、下次按下补切)都改为:若 `slash` 有值则结束并不切 `english`;前一路径提示"中" |
| 托盘切中英、`onDeactivate` | 结束。`onDeactivate` 的清除不受 `win8` 守卫限制 |

方向键、Home/End、其他 Ctrl 组合不结束。不经退格的删除(Ctrl+退格、选中删除)不感知,靠超时兜底。

## 托盘开关

- 菜单新增勾选项"斜杠命令临时英文",勾选即开,即时生效。
- `Ime` 增内存状态(`Cell<bool>`),启动时读 `fuzzy.txt`;关闭时 `write_config` 写一行 `斜杠英文`,开启时不写,重写时按此状态输出。
- 降级到旧版后,旧版 `write_config` 会丢这一行(开关恢复为开),同首键暂存之外的新行。

## 日志

进入记 exe;结束记原因(空格/Tab/回车/Esc/退格/Shift/超时/托盘/失活)。不记键入内容。

## 测试(`session/tests.rs` 现有风格)

- 名单内:`/` 回 false 且进入;随后字母回 false 不组字;Space/Tab/Return/Esc/Backspace 各结束,其后字母进组字。
- `/` 两次 `filterKeyDown` 到达,状态仍进入一次。
- 名单外、英文模式、组字中、`?`(Shift+`/`)、Ctrl+`/`:均不进入。
- 超时:超时值做成字段(仿 `shift_guard`),超时后字母进组字。
- 方向键刷新时间不结束;Ctrl+Tab 结束。
- 单击 Shift 两条路径:结束且 `english` 仍为 false。
- `onDeactivate` 在 `win8` 为假时也结束。
- 开关关闭后不进入;`fuzzy.txt` 写入/保留 `斜杠英文`。
- `apps.rs`:`AppList` 解析与按缺省名单初始化。

实机验证在 `test-kit/tsf.txt` 加一节:Windows Terminal 与 Claude Desktop 中试 `/pr`+Tab、`/help`+回车、`/` 后退格、`/` 后停 10 秒再打字、`/` 后 Ctrl+Tab;名单外的记事本不受影响;并确认 Claude Desktop 的进程名。

## 风险

- 首键漏键:切到终端后立刻打 `/pr`,窗口刚取得焦点时 TSF 可能不接键;`/` 不在漏键补发表(`MissedKeyWatch.h` `keyForChar`)中,服务端看不到,`pr` 会进组字。此版不处理,实机若常见再把 `/` 加入补发表。
- DLL 侧仍认为是中文,Chromium 系程序(`claude.exe`、`Code.exe`)的首键暂存可能延迟补发临时英文期间的字母;实机验证。
- 临时英文无可见提示,靠结束键与 10 秒超时兜底。
- 同进程内切焦点只能靠 10 秒兜底。
