use super::*;
use pyime_engine::dict::DictBuilder;

fn engine() -> Engine {
    let mut b = DictBuilder::default();
    b.add("ni", "你", 9000);
    b.add("ni", "泥", 8000);
    Engine::new(Dict::from_bytes(b.build().unwrap()).unwrap(), FuzzyConfig::default())
}

#[test]
fn 文件不存在时照常写_自己写盘后再学习照常写回() {
    let p = temp_user_path("own");
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.learn("ni", "你", 0, "", &[]);
    ime.learn("ni", "泥", 0, "", &[]);
    ime.flush();
    let t = std::fs::read_to_string(&p).unwrap();
    assert!(t.contains("ni\t你\t1") && t.contains("ni\t泥\t1"), "{t}");
}

#[test]
fn 文件被外部修改后不覆盖() {
    let p = temp_user_path("external");
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.learn("ni", "你", 0, "", &[]);
    ime.flush();
    std::fs::write(&p, "ni\t泥\t9\nhao\t好\t3").unwrap();
    assert!(ime.user_file_changed());
    ime.learn("ni", "你", 0, "", &[]);
    ime.flush();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "ni\t泥\t9\nhao\t好\t3");
}

#[test]
fn 启动时读不出的文件不被覆盖() {
    let p = temp_user_path("badutf8");
    std::fs::write(&p, b"ni\t\xc4\xe3\t5").unwrap(); // GBK 编码的"你"
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.learn("ni", "你", 0, "", &[]);
    ime.flush();
    assert_eq!(std::fs::read(&p).unwrap(), b"ni\t\xc4\xe3\t5");
}

#[test]
fn 启动时读入带bom与crlf的文件() {
    let p = temp_user_path("bom");
    std::fs::write(&p, "\u{feff}ni\t泥\t9\r\nhao\t好\t3\r\n").unwrap();
    let ime = Ime::with_user_path(engine(), p.clone());
    let t = ime.user_export();
    assert!(t.contains("ni\t泥\t9") && t.contains("hao\t好\t3") && !t.contains('\u{feff}'), "{t}");
}

#[test]
fn 重新加载读入外部修改并恢复写回() {
    let p = temp_user_path("reload");
    let ime = Ime::with_user_path(engine(), p.clone());
    std::fs::write(&p, "\u{feff}ni\t泥\t9\r\nhao\t好\t3\r\n").unwrap();
    assert_eq!(ime.reload_user(), Ok(()));
    assert!(!ime.user_file_changed());
    assert_eq!(ime.generation(), 1);
    ime.learn("ni", "你", 0, "", &[]);
    ime.flush();
    let t = std::fs::read_to_string(&p).unwrap();
    assert!(t.contains("ni\t泥\t9") && t.contains("hao\t好\t3") && t.contains("ni\t你\t1") && !t.contains('\r'), "{t}");
}

#[test]
fn 重新加载遇非utf8不读入且继续保护() {
    let p = temp_user_path("reload-bad");
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.learn("ni", "你", 0, "", &[]);
    std::fs::write(&p, b"ni\t\xc4\xe3\t5").unwrap();
    assert!(ime.reload_user().is_err());
    assert_eq!(ime.generation(), 0);
    assert!(ime.user_export().contains("ni\t你\t1"));
    ime.learn("ni", "你", 0, "", &[]);
    ime.flush();
    assert_eq!(std::fs::read(&p).unwrap(), b"ni\t\xc4\xe3\t5");
}

#[test]
fn 编辑先写盘再备份再开记事本() {
    let p = temp_user_path("edit");
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.learn("ni", "你", 0, "", &[]);
    ime.edit_user();
    let bak = std::fs::read_to_string(p.with_extension("txt.bak")).unwrap();
    assert!(bak.contains("ni\t你\t1"), "{bak}");
    assert_eq!(ime.take_launched(), vec![format!("notepad.exe {}", p.display())]);
}

#[test]
fn 已被外部修改时再点编辑不冲掉用户的改动() {
    let p = temp_user_path("edit-twice");
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.learn("ni", "你", 0, "", &[]);
    std::fs::write(&p, "hao\t好\t3").unwrap();
    ime.edit_user();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "hao\t好\t3");
    assert_eq!(std::fs::read_to_string(p.with_extension("txt.bak")).unwrap(), "hao\t好\t3");
}

#[test]
fn 打开数据目录前先建目录() {
    let p = temp_user_path("opendir");
    let dir = p.parent().unwrap().to_path_buf();
    std::fs::remove_dir_all(&dir).unwrap();
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.open_data_dir();
    assert!(dir.is_dir());
    assert_eq!(ime.take_launched(), vec![format!("explorer.exe {}", dir.display())]);
}

#[test]
fn 原子写替换已有文件且不留临时文件() {
    let p = temp_user_path("atomic");
    std::fs::write(&p, "旧内容").unwrap();
    write_atomic(&p, "新内容".as_bytes()).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "新内容");
    assert!(!p.with_extension("tmp").exists());
}

#[test]
fn 原子写可新建文件() {
    let p = temp_user_path("atomic-new");
    write_atomic(&p, b"ni\t\xe4\xbd\xa0\t1").unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "ni\t你\t1");
}

fn apps_file(p: &Path) -> PathBuf {
    p.with_file_name("chinese-apps.txt")
}

#[test]
fn 默认中文列表_文件不存在时写入初始列表() {
    let p = temp_user_path("apps-init");
    let ime = Ime::with_user_path(engine(), p.clone());
    assert_eq!(std::fs::read_to_string(apps_file(&p)).unwrap(), "Weixin.exe\nWeChat.exe\nwps.exe\net.exe\nwpp.exe\n");
    assert!(ime.is_chinese_app("weixin.exe"));
    assert!(!ime.is_chinese_app("notepad.exe"));
}

#[test]
fn 默认中文列表_空文件不重写() {
    let p = temp_user_path("apps-empty");
    std::fs::write(apps_file(&p), "").unwrap();
    let ime = Ime::with_user_path(engine(), p.clone());
    assert_eq!(std::fs::read_to_string(apps_file(&p)).unwrap(), "");
    assert!(!ime.is_chinese_app("Weixin.exe"));
}

#[test]
fn 默认中文列表_勾选加入与移除并写盘() {
    let p = temp_user_path("apps-toggle");
    std::fs::write(apps_file(&p), "Weixin.exe\r\n").unwrap();
    let ime = Ime::with_user_path(engine(), p.clone());
    assert!(ime.toggle_chinese_app("Notepad.exe"));
    assert_eq!(std::fs::read_to_string(apps_file(&p)).unwrap(), "Weixin.exe\nNotepad.exe\n");
    assert!(ime.is_chinese_app("notepad.exe"));
    assert!(!ime.toggle_chinese_app("notepad.exe"));
    assert_eq!(std::fs::read_to_string(apps_file(&p)).unwrap(), "Weixin.exe\n");
    assert!(!ime.toggle_chinese_app("")); // 空名不处理
    assert_eq!(std::fs::read_to_string(apps_file(&p)).unwrap(), "Weixin.exe\n");
}

#[test]
fn 默认中文列表_非utf8按空列表且不覆盖() {
    let p = temp_user_path("apps-badutf8");
    std::fs::write(apps_file(&p), b"Weixin.exe\n\xc4\xe3").unwrap();
    let ime = Ime::with_user_path(engine(), p.clone());
    assert!(!ime.is_chinese_app("Weixin.exe"));
    assert!(ime.toggle_chinese_app("notepad.exe")); // 只改内存
    assert!(ime.is_chinese_app("notepad.exe"));
    assert_eq!(std::fs::read(apps_file(&p)).unwrap(), b"Weixin.exe\n\xc4\xe3");
}

#[test]
fn 默认中文列表_无数据目录时用内存初始列表() {
    let ime = Ime::with_engine(engine());
    assert!(ime.is_chinese_app("WPS.EXE"));
    assert!(ime.toggle_chinese_app("notepad.exe"));
    assert!(ime.is_chinese_app("notepad.exe"));
}

#[test]
fn 无shift时只发方向键() {
    let ev = arrow_events(37, false, false);
    assert_eq!(ev, vec![KeyEv { vk: 37, scan: 0, up: false, extended: true }, KeyEv { vk: 37, scan: 0, up: true, extended: true }]);
}

#[test]
fn 按着左shift时先抬起再按回() {
    let ev = arrow_events(37, true, false);
    let lift = KeyEv { vk: 0xA0, scan: 0x2A, up: true, extended: false };
    let back = KeyEv { vk: 0xA0, scan: 0x2A, up: false, extended: false };
    assert_eq!(ev, vec![lift, KeyEv { vk: 37, scan: 0, up: false, extended: true }, KeyEv { vk: 37, scan: 0, up: true, extended: true }, back]);
}

#[test]
fn 左右shift都按着时都抬起_按回顺序相反() {
    let ev = arrow_events(39, true, true);
    let vks: Vec<(u16, bool)> = ev.iter().map(|e| (e.vk, e.up)).collect();
    assert_eq!(vks, vec![(0xA0, true), (0xA1, true), (39, false), (39, true), (0xA1, false), (0xA0, false)]);
    assert_eq!(ev[1].scan, 0x36);
}

#[test]
fn 学习只置脏_flush_才写盘() {
    let p = temp_user_path("dirty");
    let ime = Ime::with_user_path(engine(), p.clone());
    assert!(ime.dirty_since().is_none());
    ime.learn("ni", "你", 0, "", &[]);
    assert!(ime.dirty_since().is_some() && !p.exists());
    ime.flush();
    assert!(ime.dirty_since().is_none());
    let t = std::fs::read_to_string(&p).unwrap();
    assert!(t.contains(&format!("ni\t你\t1\t{}", now_day())), "{t}");
}

#[test]
fn 重新加载丢弃未写盘学习() {
    let p = temp_user_path("reload-dirty");
    std::fs::write(&p, "hao\t好\t3").unwrap();
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.learn("ni", "你", 0, "", &[]);
    assert_eq!(ime.reload_user(), Ok(()));
    assert!(ime.dirty_since().is_none());
    assert!(!ime.user_export().contains("ni\t你"));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "hao\t好\t3");
}

#[test]
fn 启动时淘汰过期一次性条目_写盘前备份原文件() {
    let p = temp_user_path("aged");
    let old = now_day() - 61;
    let orig = format!("ni\t泥\t1\t{old}\nhao\t好\t3\t{old}\n@ng\t我\t泥\t1\t{old}");
    std::fs::write(&p, &orig).unwrap();
    let ime = Ime::with_user_path(engine(), p.clone());
    assert!(ime.dirty_since().is_some());
    let t = ime.user_export();
    assert!(!t.contains('泥') && t.contains("hao\t好\t3"), "{t}");
    ime.flush();
    assert_eq!(std::fs::read_to_string(p.with_extension("txt.aged.bak")).unwrap(), orig);
    assert!(!std::fs::read_to_string(&p).unwrap().contains('泥'));
}

#[test]
fn 升级后首次写盘条目数不变() {
    let p = temp_user_path("upgrade");
    std::fs::write(&p, "ni\t泥\t1\nhao\t好\t3\n@ng\t我\t泥\t1\n").unwrap();
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.learn("ni", "你", 0, "", &[]);
    ime.flush();
    let t = std::fs::read_to_string(&p).unwrap();
    assert_eq!(t.lines().count(), 4, "{t}");
    assert!(t.contains("ni\t泥\t1\t") && t.contains("@ng\t我\t泥\t1\t") && t.contains("ni\t你\t1\t"), "{t}");
    assert!(!p.with_extension("txt.aged.bak").exists());
}

#[test]
fn 同一天只淘汰一次_force_照做() {
    let p = temp_user_path("age-once");
    let ime = Ime::with_user_path(engine(), p.clone());
    let today = now_day();
    let old = format!("ni\t泥\t1\t{}", today - 61);
    ime.engine.borrow_mut().set_user(UserModel::import(&old, today));
    assert_eq!(ime.age(today, false), (0, 0)); // 启动时已淘汰过今天
    assert_eq!(ime.age(today, true), (1, 0));
    ime.engine.borrow_mut().set_user(UserModel::import(&old, today + 1));
    assert_eq!(ime.age(today + 1, false), (1, 0));
}

#[test]
fn 编辑用户词库强制写盘并清掉置脏() {
    let p = temp_user_path("edit-flush");
    let ime = Ime::with_user_path(engine(), p.clone());
    ime.learn("ni", "你", 0, "", &[]);
    ime.edit_user();
    assert!(ime.dirty_since().is_none());
    assert!(std::fs::read_to_string(&p).unwrap().contains("ni\t你\t1\t"));
}

#[test]
fn 重新加载清掉待备份标志_不覆盖更早的淘汰备份() {
    let p = temp_user_path("reload-aged");
    let bak = p.with_extension("txt.aged.bak");
    std::fs::write(&bak, "旧备份").unwrap();
    let old = now_day() - 61;
    std::fs::write(&p, format!("ni\t泥\t1\t{old}\nhao\t好\t3\t{old}")).unwrap();
    let ime = Ime::with_user_path(engine(), p.clone());
    assert!(ime.dirty_since().is_some());
    std::fs::write(&p, "hao\t好\t3").unwrap(); // 外部修改:flush 被保护跳过,备份标志未消耗
    ime.flush();
    assert_eq!(ime.reload_user(), Ok(()));
    ime.learn("ni", "你", 0, "", &[]);
    ime.flush();
    assert!(std::fs::read_to_string(&p).unwrap().contains("ni\t你"));
    assert_eq!(std::fs::read_to_string(&bak).unwrap(), "旧备份");
}

/// 最小合法 gram:正确头部、单元数 0(0x24 处),长度恰为数组起点 0x2c。
fn tiny_gram(name: &str) -> PathBuf {
    let p = temp_user_path(name).with_file_name("pyime.gram");
    let mut b = b"Rime::Grammar/".to_vec();
    b.resize(0x2c, 0);
    std::fs::write(&p, &b).unwrap();
    p
}

#[test]
fn 语法模型_文件有效即载入() {
    assert!(load_gram(Some(tiny_gram("gram-ok")), None).is_some());
    assert!(load_gram(Some(tiny_gram("gram-other")), Some("r=l\n纠错\n")).is_some());
}

#[test]
fn 语法模型_fuzzy含语法模型行即不载入() {
    assert!(load_gram(Some(tiny_gram("gram-off")), Some("r=l\n语法模型\n")).is_none());
    assert!(load_gram(Some(tiny_gram("gram-off-bom")), Some("\u{feff}语法模型\r\n")).is_none());
}

#[test]
fn 语法模型_缺失或无效时不用模型() {
    assert!(load_gram(None, None).is_none());
    assert!(load_gram(Some(temp_user_path("gram-missing").with_file_name("pyime.gram")), None).is_none());
    let bad = temp_user_path("gram-bad").with_file_name("pyime.gram");
    std::fs::write(&bad, b"garbage").unwrap();
    assert!(load_gram(Some(bad), None).is_none());
}
