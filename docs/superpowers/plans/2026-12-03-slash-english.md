# 斜杠命令临时英文 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 名单内程序里,中文状态未组字时按 `/` 进入"临时英文",空格/Tab/回车/Esc/退格/超时等结束后回中文。

**Architecture:** 全部在 Rust 后端。`apps.rs` 的名单类型通用化,`Ime` 持有 `slash-apps.txt` 名单与开关;`Session` 新增 `slash: Option<Instant>`,`wants_key`/`punct_for` 同英文模式放行,`handle` 按键分支里先收尾再判触发。设计:`docs/superpowers/specs/2026-12-03-slash-english-design.md`。

**Tech Stack:** Rust(crates/pyime-backend)。测试 `cargo test -p pyime-backend`。

## Global Constraints

- 回复、commit、注释一律简体中文;commit 末尾加 `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`。
- 不改 `tsf/`(DLL 侧)、不改 `punct.rs`、不改 `wants_key` 对 `/` 的放行;不动 `english` 字段语义。
- 缺省名单:`claude.exe`、`WindowsTerminal.exe`、`Code.exe`;结束键:Space、Tab(含任意修饰键)、Return、Esc、Backspace;空闲超时 10 秒;`fuzzy.txt` 关闭行:`斜杠英文`。
- 不记键入内容到日志。每步改动后 `cargo test -p pyime-backend` 全绿再提交;先跑 `cargo test -p pyime-backend` 记录基线通过数。

## 文件

- Modify `crates/pyime-backend/src/apps.rs`:`ChineseApps`→`AppList`,缺省名单由参数传入。
- Modify `crates/pyime-backend/src/ime.rs`:泛化 `read_apps`;新增 `slash_apps`、`slash_on`、`is_slash_app`、`slash_enabled`、`toggle_slash`;`write_config` 保留 `斜杠英文`。
- Modify `crates/pyime-backend/src/session.rs`:状态机。
- Modify `crates/pyime-backend/src/tray.rs`:菜单项 `CMD_SLASH`。
- Test `crates/pyime-backend/src/session/tests.rs`;`apps.rs` 内单测。
- Modify `test-kit/tsf.txt`、`CLAUDE.md`:实机验证节与项目记录。

---

### Task 1: 名单类型通用化与 Ime 侧配置

**Files:** Modify `apps.rs`、`ime.rs`;Test `apps.rs` 内、`session/tests.rs`

**Interfaces:**
- Produces: `AppList::from_defaults(&[&str]) -> AppList`、`apps::SLASH_DEFAULTS: [&str; 3]`;`Ime::is_slash_app(&self, &str) -> bool`、`Ime::slash_enabled(&self) -> bool`、`Ime::toggle_slash(&self)`。

- [ ] **Step 1: 改 apps.rs 测试**:把测试里的 `ChineseApps` 全部改为 `AppList`,`defaults()` 用例改为:

```rust
    #[test]
    fn 初始列表含微信与wps三件套() {
        let a = AppList::from_defaults(&DEFAULTS);
        assert_eq!(a.export(), "Weixin.exe\nWeChat.exe\nwps.exe\net.exe\nwpp.exe\n");
    }

    #[test]
    fn 斜杠缺省名单() {
        let a = AppList::from_defaults(&SLASH_DEFAULTS);
        assert!(a.contains("CLAUDE.EXE"));
        assert!(a.contains("WindowsTerminal.exe"));
        assert!(a.contains("code.exe"));
        assert!(!a.contains("notepad.exe"));
    }
```

- [ ] **Step 2: 运行确认失败**:`cargo test -p pyime-backend apps::` 期望编译失败(`AppList` 未定义)。

- [ ] **Step 3: 改 apps.rs 实现**:文件头注释改为"程序名单(`chinese-apps.txt`、`slash-apps.txt`):每行一个 exe 文件名,不区分大小写"。

```rust
/// `slash-apps.txt` 文件不存在时写入的初始列表。
pub const SLASH_DEFAULTS: [&str; 3] = ["claude.exe", "WindowsTerminal.exe", "Code.exe"];

#[derive(Clone, Debug, PartialEq)]
pub struct AppList(Vec<String>);

impl AppList {
    pub fn from_defaults(defaults: &[&str]) -> AppList {
        AppList(defaults.iter().map(|s| s.to_string()).collect())
    }
```
删除原 `defaults()`;`parse`/`contains`/`toggle`/`export` 里的返回类型 `ChineseApps` 改为 `AppList`。

- [ ] **Step 4: 改 ime.rs 的 read_apps 与调用**:

`use crate::apps::ChineseApps;` 改为 `use crate::apps::{AppList, DEFAULTS, SLASH_DEFAULTS};`;`apps: RefCell<ChineseApps>` 改 `RefCell<AppList>`;`write_apps` 参数类型改 `&AppList`。`read_apps` 签名改为 `fn read_apps(path: Option<&Path>, defaults: &[&str]) -> (AppList, bool)`,函数体内 `ChineseApps::defaults()` 两处都改为 `AppList::from_defaults(defaults)`,`ChineseApps::parse` 改 `AppList::parse`。

`apps_path` 改为按文件名取:

```rust
fn apps_path(user: Option<&Path>, name: &str) -> Option<PathBuf> {
    user.map(|p| p.with_file_name(name))
}
```

`Ime` 结构体在 `apps_writable` 后加字段:

```rust
    /// 斜杠临时英文的程序名单(`slash-apps.txt`),只读;启动时读入。
    slash_apps: AppList,
    /// 斜杠临时英文开关;`fuzzy.txt` 含 `斜杠英文` 行即关。
    slash_on: Cell<bool>,
```

`build` 中:

```rust
        let apps_path = apps_path(user_path.as_deref(), "chinese-apps.txt");
        let (apps, apps_writable) = read_apps(apps_path.as_deref(), &DEFAULTS);
        let (slash_apps, _) = read_apps(self::apps_path(user_path.as_deref(), "slash-apps.txt").as_deref(), &SLASH_DEFAULTS);
        let fuzzy_text = fuzzy_path(user_path.as_deref()).and_then(|p| read_optional(&p));
        let slash_on = !fuzzy_text.as_deref().is_some_and(|t| line_in(t, SLASH_OFF));
```
(`page_size` 那行保持不变。若 `apps_path` 局部变量遮蔽了函数名导致 `self::apps_path` 不通,把局部变量改名 `chinese_path`。)同时把 `stash_off_in` 泛化:

```rust
const SLASH_OFF: &str = "斜杠英文";

fn line_in(text: &str, line: &str) -> bool {
    text.trim_start_matches('\u{feff}').lines().any(|l| l.trim() == line)
}

fn stash_off_in(text: &str) -> bool {
    line_in(text, STASH_OFF)
}
```
构造里补 `slash_apps, slash_on: Cell::new(slash_on),`。

在 `is_chinese_app` 后加:

```rust
    /// 程序 `exe` 是否在斜杠临时英文名单。
    pub fn is_slash_app(&self, exe: &str) -> bool {
        self.slash_apps.contains(exe)
    }

    pub fn slash_enabled(&self) -> bool {
        self.slash_on.get()
    }

    /// 菜单"斜杠命令临时英文":切换并写 `fuzzy.txt`。
    pub fn toggle_slash(&self) {
        self.slash_on.set(!self.slash_on.get());
        crate::log::line(&format!("菜单:斜杠命令临时英文 {}", if self.slash_on.get() { "开" } else { "关" }));
        self.write_config();
    }
```
`write_config` 末尾(页大小之后、`create_dir_all` 之前)加:

```rust
        if !self.slash_on.get() {
            text.push_str(SLASH_OFF);
            text.push('\n');
        }
```

- [ ] **Step 5: 加 Ime 测试**(`session/tests.rs` 末尾):

```rust
#[test]
fn 斜杠开关写入并保留于fuzzy() {
    let p = crate::ime::temp_user_path("slash-off");
    let f = p.with_file_name("fuzzy.txt");
    let ime = Ime::with_user_path(engine(), p.clone());
    assert!(ime.slash_enabled());
    assert!(ime.is_slash_app("Claude.exe") && !ime.is_slash_app("notepad.exe"));
    ime.toggle_slash();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "斜杠英文\n");
    ime.toggle_typo(); // 托盘重写时保留
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "纠错\n斜杠英文\n");
    assert!(!Ime::with_user_path(engine(), p.clone()).slash_enabled()); // 重启后读回
    ime.toggle_slash();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "纠错\n");
}
```

- [ ] **Step 6: 运行**:`cargo test -p pyime-backend`,期望全绿(通过数 = 基线 + 2);`cargo clippy -p pyime-backend` 无新警告。

- [ ] **Step 7: 提交**:

```bash
git add crates/pyime-backend/src && git commit -m "后端:程序名单类型通用化,新增斜杠名单与开关(Ime 侧)

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

---

### Task 2: Session 状态机

**Files:** Modify `session.rs`;Test `session/tests.rs`

**Interfaces:**
- Consumes: Task 1 的 `Ime::is_slash_app`、`Ime::slash_enabled`。
- Produces: `Session.slash: Option<Instant>`、`Session.slash_idle: Duration`、`fn end_slash(&mut self, why: &str)`。

- [ ] **Step 1: 写失败测试**(追加到 `session/tests.rs`;`/` 键码 191):

```rust
const SLASH: i64 = 191;
const TAB: i64 = 9;

fn slash_session() -> Session {
    let mut s = Session::open(Ime::with_engine(engine()), "claude.exe");
    s.english = false; // 名单程序默认英文,用户已切到中文
    s
}

fn key_mod(s: &mut Session, method: &str, code: i64, ctrl: bool) -> Value {
    let mut st = vec![0u8; 256];
    if ctrl {
        st[17] = 0x80;
    }
    s.handle(&json!({"method": method, "seqNum": 7, "keyCode": code, "keyStates": st}))
}

#[test]
fn 斜杠后字母放行不组字_空格结束() {
    let mut s = slash_session();
    assert_eq!(key(&mut s, "filterKeyDown", SLASH)["return"], false);
    assert!(s.slash.is_some());
    assert_eq!(key(&mut s, "filterKeyDown", N)["return"], false);
    assert!(!s.composing());
    assert_eq!(key(&mut s, "filterKeyDown", VK_SPACE)["return"], false);
    assert!(s.slash.is_none());
    assert_eq!(key(&mut s, "filterKeyDown", N)["return"], true);
}

#[test]
fn 斜杠的重复filterKeyDown不影响() {
    let mut s = slash_session();
    key(&mut s, "filterKeyDown", SLASH);
    key(&mut s, "filterKeyDown", SLASH);
    assert!(s.slash.is_some());
    assert_eq!(key(&mut s, "filterKeyDown", N)["return"], false);
}

#[test]
fn tab_回车_esc_退格各自结束() {
    for code in [TAB, VK_RETURN, VK_ESCAPE, VK_BACK] {
        let mut s = slash_session();
        key(&mut s, "filterKeyDown", SLASH);
        key(&mut s, "filterKeyDown", code);
        assert!(s.slash.is_none(), "键 {code}");
        assert_eq!(key(&mut s, "filterKeyDown", N)["return"], true, "键 {code}");
    }
}

#[test]
fn ctrl_tab也结束_方向键不结束() {
    let mut s = slash_session();
    key(&mut s, "filterKeyDown", SLASH);
    key(&mut s, "filterKeyDown", VK_DOWN);
    key(&mut s, "filterKeyDown", VK_UP);
    assert!(s.slash.is_some());
    key_mod(&mut s, "filterKeyDown", TAB, true);
    assert!(s.slash.is_none());
}

#[test]
fn 不触发的情形() {
    // 名单外
    let mut s = Session::open(Ime::with_engine(engine()), "notepad.exe");
    s.english = false;
    key(&mut s, "filterKeyDown", SLASH);
    assert!(s.slash.is_none());
    // 英文模式
    let mut s = Session::open(Ime::with_engine(engine()), "claude.exe");
    key(&mut s, "filterKeyDown", SLASH);
    assert!(s.slash.is_none());
    // 组字中
    let mut s = slash_session();
    press(&mut s, &[N, I]);
    key(&mut s, "filterKeyDown", SLASH);
    assert!(s.slash.is_none());
    // Shift+/ 即 ?
    let mut s = slash_session();
    let mut st = vec![0u8; 256];
    st[16] = 0x80;
    s.handle(&json!({"method": "filterKeyDown", "seqNum": 7, "keyCode": SLASH, "keyStates": st}));
    assert!(s.slash.is_none());
    // Ctrl+/
    let mut s = slash_session();
    key_mod(&mut s, "filterKeyDown", SLASH, true);
    assert!(s.slash.is_none());
}

#[test]
fn 空闲超时后下一键按中文处理() {
    let mut s = slash_session();
    s.slash_idle = Duration::from_millis(30);
    key(&mut s, "filterKeyDown", SLASH);
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(key(&mut s, "filterKeyDown", N)["return"], true);
    assert!(s.slash.is_none());
}

#[test]
fn 按键刷新空闲计时() {
    let mut s = slash_session();
    s.slash_idle = Duration::from_millis(80);
    key(&mut s, "filterKeyDown", SLASH);
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(key(&mut s, "filterKeyDown", N)["return"], false);
    }
}

#[test]
fn 单击shift结束临时英文而不切到英文() {
    let mut s = slash_session();
    key(&mut s, "filterKeyDown", SLASH);
    let r = shift_click(&mut s);
    assert!(s.slash.is_none());
    assert!(!s.english);
    assert_eq!(r["showMessage"]["message"], "中");
    assert_eq!(key(&mut s, "filterKeyDown", N)["return"], true);
}

#[test]
fn shift补切换路径也只结束临时英文() {
    let mut s = slash_session();
    key(&mut s, "filterKeyDown", SLASH);
    key(&mut s, "filterKeyDown", 16);
    key(&mut s, "filterKeyUp", 16); // 宿主不调 onKeyUp:toggle_on_up 留到下次按下
    key(&mut s, "filterKeyDown", N);
    assert!(s.slash.is_none());
    assert!(!s.english);
}

#[test]
fn 托盘切换与失活结束() {
    let mut s = slash_session();
    key(&mut s, "filterKeyDown", SLASH);
    left_click(&mut s);
    assert!(s.slash.is_none());
    let mut s = slash_session(); // 非 Win8:onDeactivate 也要结束
    key(&mut s, "filterKeyDown", SLASH);
    s.handle(&json!({"method": "onDeactivate", "seqNum": 3}));
    assert!(s.slash.is_none());
}
```

- [ ] **Step 2: 运行确认失败**:`cargo test -p pyime-backend 斜杠 ` 期望编译失败(`slash`、`slash_idle` 未定义)。

- [ ] **Step 3: 实现**(`session.rs`)。

常量(`SHIFT_GUARD` 后):
```rust
/// 斜杠临时英文:距上次按键这么久,下一次按键前先结束(兜底鼠标切焦点等输入法看不到的操作)。
const SLASH_IDLE: Duration = Duration::from_secs(10);
```
`Session` 结构体(`exe` 字段后)加字段;`new()` 里初始化 `slash: None, slash_idle: SLASH_IDLE`:
```rust
    /// 斜杠临时英文:`/` 之后到结束键之前,所有键放行;值为最近一次按键时刻。不改 `english`。
    slash: Option<Instant>,
    slash_idle: Duration,
```
`wants_key` 与 `punct_for` 的 `if self.english` 改为 `if self.english || self.slash.is_some()`(`punct_for` 为 `if self.english || self.slash.is_some() || down(17) ...`)。

`toggle_english` 函数第一行加 `self.end_slash("切换中英");`。

新增方法(`toggle_english` 前):
```rust
    fn end_slash(&mut self, why: &str) {
        if self.slash.take().is_some() {
            crate::log::line(&format!("斜杠临时英文结束:{why}"));
        }
    }

    /// 按键到达时先收尾(超时、结束键)或刷新计时,再判断本键是否触发进入。结束键本身照常放行。
    fn slash_step(&mut self, req: &Value, key: i64) {
        if let Some(t) = self.slash {
            if t.elapsed() >= self.slash_idle {
                self.end_slash("超时");
            } else if let Some(why) = match key {
                VK_SPACE => Some("空格"),
                9 => Some("Tab"),
                VK_RETURN => Some("回车"),
                VK_ESCAPE => Some("Esc"),
                VK_BACK => Some("退格"),
                _ => None,
            } {
                self.end_slash(why);
            } else {
                self.slash = Some(Instant::now());
            }
        }
        let down = |i: usize| req["keyStates"][i].as_u64().unwrap_or(0) & 0x80 != 0;
        if !self.english && !self.composing() && !down(17) && !down(18) && self.ime.slash_enabled()
            && self.ime.is_slash_app(&self.exe) && punct::typed_char(req) == Some('/')
        {
            if self.slash.is_none() {
                crate::log::line(&format!("斜杠临时英文开始:{}", self.exe));
            }
            self.slash = Some(Instant::now());
        }
    }
```
`handle` 的按键分支:现有 `if std::mem::take(&mut self.toggle_on_up) && !self.composing() { self.toggle_english(&mut resp); }` 改为:
```rust
                if std::mem::take(&mut self.toggle_on_up) && !self.composing() {
                    if self.slash.is_some() {
                        self.end_slash("Shift");
                    } else {
                        self.toggle_english(&mut resp);
                    }
                }
                self.slash_step(req, key);
```
`onKeyUp` 的 Shift 分支(`else if is_shift && std::mem::take(&mut self.toggle_on_up)`)里,把 `self.toggle_english(&mut resp);` 改为 `if self.slash.is_some() { self.end_slash("Shift"); } else { self.toggle_english(&mut resp); }`(其后的 `showMessage` 已按 `self.english` 取字,英文假即"中",保持不变)。

`onDeactivate`:`"onDeactivate" if self.win8 => resp["removeButton"] = json!([tray::MODE_ICON]),` 改为:
```rust
            "onDeactivate" => {
                self.end_slash("失活");
                if self.win8 {
                    resp["removeButton"] = json!([tray::MODE_ICON]);
                }
            }
```

- [ ] **Step 4: 运行**:`cargo test -p pyime-backend`,期望全绿;`cargo clippy -p pyime-backend` 无新警告。

- [ ] **Step 5: 提交**:

```bash
git add crates/pyime-backend/src && git commit -m "后端:斜杠临时英文状态机(进入/结束/超时/Shift/失活)

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

---

### Task 3: 托盘开关、实机清单与记录

**Files:** Modify `tray.rs`、`session.rs`;Test `session/tests.rs`;Modify `test-kit/tsf.txt`、`CLAUDE.md`

**Interfaces:** Consumes Task 1/2。Produces `tray::CMD_SLASH = 16`;`tray::menu` 末尾参数 `slash_on: bool`。

- [ ] **Step 1: 写失败测试**:

```rust
#[test]
fn 托盘斜杠开关即时生效并写盘() {
    let p = crate::ime::temp_user_path("slash-menu");
    let mut s = Session::open(Ime::with_user_path(engine(), p.clone()), "claude.exe");
    s.handle(&json!({"method": "init", "seqNum": 1, "isWindows8Above": true}));
    s.english = false;
    let r = s.handle(&json!({"method": "onMenu", "seqNum": 5, "id": "windows-mode-icon"}));
    let item = r["return"].as_array().unwrap().iter().find(|i| i["id"] == tray::CMD_SLASH).unwrap().clone();
    assert_eq!(item["text"], "斜杠命令临时英文");
    assert_eq!(item["checked"], true);
    key(&mut s, "filterKeyDown", SLASH);
    assert!(s.slash.is_some());
    assert_eq!(menu_cmd(&mut s, tray::CMD_SLASH)["return"], true);
    assert!(s.slash.is_none()); // 关闭时一并结束
    key(&mut s, "filterKeyDown", SLASH);
    assert!(s.slash.is_none());
    assert_eq!(std::fs::read_to_string(p.with_file_name("fuzzy.txt")).unwrap(), "斜杠英文\n");
}
```

- [ ] **Step 2: 运行确认失败**:`cargo test -p pyime-backend 托盘斜杠` 期望编译失败(`CMD_SLASH` 未定义)。

- [ ] **Step 3: 实现**。`tray.rs`:`CMD_TYPO` 后加
```rust
/// 菜单"斜杠命令临时英文"(勾选即开)。
pub const CMD_SLASH: u64 = 16;
```
`menu` 签名末尾加 `slash_on: bool`,文档注释补"`slash_on` 为斜杠临时英文开关";在"按键纠错"项后加:
```rust
        { "text": "斜杠命令临时英文", "id": CMD_SLASH, "checked": slash_on },
```
`session.rs`:`onMenu` 调用 `tray::menu(...)` 末尾加 `, self.ime.slash_enabled()`;`on_command` 在 `CMD_TYPO` 分支后加:
```rust
            (tray::CMD_SLASH, tray::COMMAND_MENU) => {
                self.ime.toggle_slash();
                self.end_slash("开关");
                true
            }
```
`grep -rn "tray::menu(" crates` 确认无其他调用方需同步。

- [ ] **Step 4: 运行**:`cargo test -p pyime-backend`,期望全绿;`cargo clippy -p pyime-backend` 无新警告;`cargo build --release --target x86_64-pc-windows-gnu -p pyime-backend` 编译通过。

- [ ] **Step 5: 文档**。`test-kit/tsf.txt` 末尾追加一节(沿用该文件现有编号/格式,先 `tail -30 test-kit/tsf.txt` 看格式),内容:
  1. Windows Terminal 里的 Claude Code,切中文后敲 `/pr`+Tab:`/pr` 为英文,Tab 补全后再打字母进拼音。
  2. `/help`+回车后恢复中文。
  3. `/` 后退格,再打字母进拼音。
  4. `/` 后停 10 秒再打字母进拼音。
  5. `/` 后 Ctrl+Tab 切标签,新标签可打中文。
  6. `/` 后单击 Shift:提示"中",字母进拼音。
  7. Claude Desktop 同 1;任务管理器确认进程名是否 `claude.exe`,不符则改 `slash-apps.txt` 并重启输入法。
  8. 记事本(名单外)`/` 后字母仍进拼音。
  9. 托盘"斜杠命令临时英文"取消勾选后 `/` 不再触发。
  10. 切到终端后立刻打 `/pr`,记录是否漏键(已知限制)。
`CLAUDE.md`:Project Layout 的 `fuzzy.txt` 说明里补"含一行 `斜杠英文` 表示关闭斜杠临时英文",并列出同目录 `slash-apps.txt`(缺省 claude.exe/WindowsTerminal.exe/Code.exe);待办末尾加一条"斜杠命令临时英文(2026-12-03,分支 slash-english,设计/计划见 docs/superpowers/):待按 test-kit/tsf.txt 新增节实机验证"。托盘菜单段补"斜杠命令临时英文(勾选即开,写 fuzzy.txt)"。

- [ ] **Step 6: 提交**:

```bash
git add crates test-kit CLAUDE.md && git commit -m "托盘:斜杠命令临时英文开关;补实机验证清单与项目记录

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>"
```

---

## Self-Review 记录

- 规格覆盖:名单/缺省(T1)、触发条件含 Shift+/ 与 Ctrl+/(T2)、结束表全部(T2)、Shift 两条路径(T2)、onDeactivate 无 win8 守卫(T2)、托盘开关与 `fuzzy.txt`(T1/T3)、日志(T2)、测试清单(T1–T3)、实机清单(T3)。
- "单击 Shift 提示 中"仅走 `onKeyUp` 路径(补切换路径无会话,不提示),与规格一致。
- 类型一致:`slash: Option<Instant>`、`slash_idle: Duration`、`end_slash(&str)`、`AppList::from_defaults(&[&str])` 贯穿一致。
