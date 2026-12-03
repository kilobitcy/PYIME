//! 托盘输入法模式图标(PIME 的 `windows-mode-icon`)及其右键菜单的 JSON 与命令 id。
use pyime_engine::fuzzy::FuzzyConfig;
use serde_json::{json, Value};

/// PIME 把这个 id 的按钮放到 Win8+ 托盘的输入法模式图标位置(`PIMELangBarButton.cpp`)。
pub const MODE_ICON: &str = "windows-mode-icon";
/// 左键单击模式图标时 onCommand 的 id。
pub const CMD_MODE_ICON: u64 = 1;
/// 菜单项 id(须 ≥1:id 为 0 且无文字的项被当成分隔线,选中返回 0 也不回调)。
pub const CMD_VERSION: u64 = 10;
pub const CMD_EDIT_USER: u64 = 11;
pub const CMD_RELOAD_USER: u64 = 12;
pub const CMD_OPEN_DIR: u64 = 13;
/// 菜单"本程序默认中文"。
pub const CMD_CHINESE_APP: u64 = 14;
/// 菜单"按键纠错"(勾选即开)。
pub const CMD_TYPO: u64 = 15;
/// 菜单"斜杠命令临时英文"(勾选即开)。
pub const CMD_SLASH: u64 = 16;
/// 菜单"本程序斜杠临时英文"(勾选即写 slash-apps.txt)。
pub const CMD_SLASH_APP: u64 = 17;
/// 模糊音子菜单:第 i 对规则的 id 为 `CMD_FUZZY + i`(i < 10,下标同 `FuzzyConfig::rule_names`)。
pub const CMD_FUZZY: u64 = 20;
/// 每页候选数子菜单:选 n 个的 id 为 `CMD_PAGE + n`。
pub const CMD_PAGE: u64 = 40;
/// onCommand 的 type(libIME2 `TextService::CommandType`)。
pub const COMMAND_LEFT_CLICK: u64 = 0;
pub const COMMAND_MENU: u64 = 2;

/// 图标随安装包放在 `server.exe` 同目录的 `icons\`。
fn icon(english: bool) -> String {
    let name = if english { "eng_full_capsoff.ico" } else { "chi_full_capsoff.ico" };
    std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.join("icons").join(name)))
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

fn tooltip(english: bool) -> &'static str {
    if english { "PYIME 英文(单击 Shift 切换)" } else { "PYIME 中文(单击 Shift 切换)" }
}

/// `addButton` 用的模式图标按钮。
pub fn mode_button(english: bool) -> Value {
    json!({ "id": MODE_ICON, "icon": icon(english), "commandId": CMD_MODE_ICON, "tooltip": tooltip(english), "type": "button" })
}

/// `changeButton` 用:中英切换后换图标与提示。
pub fn mode_change(english: bool) -> Value {
    json!({ "id": MODE_ICON, "icon": icon(english), "tooltip": tooltip(english) })
}

/// 右键菜单;`user_changed` 为真(user.txt 被外部修改、尚未重载)时重载项带提示;`fuzzy` 决定模糊音子菜单与按键纠错的勾选;
/// `exe` 为宿主程序名(空则"本程序默认中文"置灰),`chinese_app` 为它是否在默认中文列表里;`page_size` 为当前每页候选数;`slash_on` 为斜杠临时英文开关,`slash_app` 为宿主程序是否在斜杠名单里。
pub fn menu(user_changed: bool, fuzzy: &FuzzyConfig, exe: &str, chinese_app: bool, page_size: usize, slash_on: bool, slash_app: bool) -> Value {
    let reload = if user_changed { "重新加载用户词库(文件已修改)" } else { "重新加载用户词库" };
    let rules: Vec<Value> = FuzzyConfig::rule_names()
        .into_iter()
        .enumerate()
        .map(|(i, n)| json!({ "text": n, "id": CMD_FUZZY + i as u64, "checked": fuzzy.is_on(i) }))
        .collect();
    let pages: Vec<Value> = crate::ime::PAGE_SIZES.map(|n| json!({ "text": n.to_string(), "id": CMD_PAGE + n as u64, "checked": n == page_size })).collect();
    let app = if exe.is_empty() {
        json!({ "text": "本程序默认中文", "id": CMD_CHINESE_APP, "enabled": false })
    } else {
        json!({ "text": format!("本程序默认中文({exe})"), "id": CMD_CHINESE_APP, "checked": chinese_app })
    };
    let slash_item = if exe.is_empty() {
        json!({ "text": "本程序斜杠临时英文", "id": CMD_SLASH_APP, "enabled": false })
    } else {
        json!({ "text": format!("本程序斜杠临时英文({exe})"), "id": CMD_SLASH_APP, "checked": slash_app })
    };
    json!([
        { "text": format!("PYIME {}", env!("CARGO_PKG_VERSION")), "id": CMD_VERSION, "enabled": false },
        {},
        { "text": "模糊音", "submenu": rules },
        { "text": "按键纠错", "id": CMD_TYPO, "checked": fuzzy.typo },
        { "text": "斜杠命令临时英文", "id": CMD_SLASH, "checked": slash_on },
        { "text": "每页候选数", "submenu": pages },
        app,
        slash_item,
        {},
        { "text": "编辑用户词库…", "id": CMD_EDIT_USER },
        { "text": reload, "id": CMD_RELOAD_USER },
        {},
        { "text": "打开数据目录", "id": CMD_OPEN_DIR },
    ])
}
