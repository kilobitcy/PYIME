//! Chime 外部评测集(tyrchen/chime 提交 9972eed 的 benchmarks/dev_suite.tsv,MIT OR Apache-2.0,不进仓库)。
//! git clone https://github.com/tyrchen/chime /tmp/chime && git -C /tmp/chime checkout 9972eed
//! CHIME_TSV=/tmp/chime/benchmarks/dev_suite.tsv PYIME_DICT=$PWD/installer/pyime.dict [PYIME_GRAM=$PWD/installer/pyime.gram] \
//!   cargo test -q -p pyime-engine --release --test chime_bench -- --ignored --nocapture
//! `PYIME_RANKS_OUT=文件` 存逐例名次,`PYIME_RANKS_BASE=文件` 与之比对;键为 (类别, 上文, 拼音, 期望)。
//! 只作诊断与前后对照,不按个别用例给词库、符号表打补丁。
//! `PYIME_CANDS_OUT=文件` 导出每例吃满输入的 N-best 候选长表(语言模型重排原型用);
//! 再设 `PYIME_CANDS_PREFIXES=1` 时改为导出每例拼音的各个前缀(cat=prefix,测每键延迟用)。
//! `PYIME_TYPO_EVAL=1` 做按键纠错评估:逐前缀统计首位为纠错候选的中间前缀(不含整串)数(`PYIME_TYPO_TOP_OUT=文件` 导出清单)、
//! `*motor_typos` 中 ≤16 键的用例按原串切分情况分桶的首位/前 3/未召回、逐前缀每键耗时 p95 与 13–16 键可切开前缀的最大耗时;
//! `PYIME_TYPO_EVAL=bucket` 只做分桶(留出集用例多,跳过逐前缀)。
mod common;

use std::collections::BTreeMap;

use pyime_engine::dict::Dict;
use pyime_engine::engine::Engine;
use pyime_engine::fuzzy::FuzzyConfig;

/// 一条用例:类别、上文、拼音、期望(`|` 分隔的备选,命中任一即算对)。
struct Case {
    cat: String,
    ctx: String,
    keys: String,
    want: Vec<String>,
}

/// 解析 TSV:`category scheme app left_ctx keys expected [备注]`,`#` 开头为注释,只取 scheme == full。
fn parse(tsv: &str) -> Vec<Case> {
    tsv.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 6 && f[1] == "full").then(|| Case {
                cat: f[0].to_string(),
                ctx: f[3].to_string(),
                keys: f[4].to_string(),
                want: f[5].split('|').map(str::to_string).collect(),
            })
        })
        .collect()
}

#[test]
fn 解析只取全拼并拆备选() {
    let t = "# category\tscheme\tapp\tleft_ctx\tkeys\texpected\n\
             a\tfull\tapp\t\tzuozhe\t作者|坐着\n\
             b\txiaohe\tapp\t\tzz\t作者\n\
             c\tfull\tapp\t我们\tzou\t走\t备注\n";
    let v = parse(t);
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].want, ["作者", "坐着"]);
    assert_eq!((v[1].cat.as_str(), v[1].ctx.as_str(), v[1].keys.as_str()), ("c", "我们", "zou"));
}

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

/// 逐条列出未进首位用例的类别。
const DETAIL: &[&str] = &["fuzzy_pinyin", "motor_typos", "hiatus_segmentation"];

#[test]
#[ignore]
fn chime评测集() {
    let tsv = std::env::var("CHIME_TSV").expect("需设置 CHIME_TSV=…/chime/benchmarks/dev_suite.tsv(见文件头注释)");
    let dict = std::env::var("PYIME_DICT").expect("需设置 PYIME_DICT");
    let mut engine = Engine::new(Dict::from_bytes(std::fs::read(dict).unwrap()).unwrap(), FuzzyConfig::default());
    if let Ok(g) = std::env::var("PYIME_GRAM") {
        engine.set_gram(pyime_engine::gram::Gram::from_bytes(std::fs::read(g).unwrap()).unwrap());
    }
    let cases = parse(&std::fs::read_to_string(tsv).unwrap());
    // 类别 → (用例数, 首位, 前 3, 未召回)
    let mut stats: BTreeMap<&str, (usize, usize, usize, usize)> = BTreeMap::new();
    let mut detail = Vec::new();
    let mut ranks = String::new();
    let cands_out = std::env::var("PYIME_CANDS_OUT").ok();
    let prefixes = std::env::var("PYIME_CANDS_PREFIXES").is_ok();
    let mut dump = String::from(common::CANDS_HEADER);
    for (id, c) in cases.iter().enumerate() {
        let cands = engine.candidates_after(&c.keys, &c.ctx);
        // 名次从 1 起,取备选中最靠前者;None 为未召回(不在返回的至多 60 个候选里)
        let rank = cands.iter().position(|x| c.want.contains(&x.text)).map(|i| i + 1);
        let s = stats.entry(&c.cat).or_default();
        s.0 += 1;
        s.1 += (rank == Some(1)) as usize;
        s.2 += rank.is_some_and(|r| r <= 3) as usize;
        s.3 += rank.is_none() as usize;
        if rank != Some(1) && DETAIL.contains(&c.cat.as_str()) {
            let top = cands.first().map_or("", |x| x.text.as_str());
            detail.push(format!("  [{}] {} 上文「{}」→ {}: 名次 {rank:?},首位 {top}", c.cat, c.keys, c.ctx, c.want.join("|")));
        }
        ranks += &format!("{}\t{}\t{}\t{}\t{}\n", c.cat, c.ctx, c.keys, c.want.join("|"), rank.unwrap_or(0));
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
    }
    let mut total = (0, 0, 0, 0);
    println!("类别                          用例  首位  前3  未召回");
    for (cat, s) in &stats {
        println!("{cat:<28} {:>5} {:>5} {:>5} {:>6}", s.0, s.1, s.2, s.3);
        total = (total.0 + s.0, total.1 + s.1, total.2 + s.2, total.3 + s.3);
    }
    println!("{:<28} {:>5} {:>5} {:>5} {:>6}", "合计", total.0, total.1, total.2, total.3);
    println!("未进首位(仅 {}):\n{}", DETAIL.join("、"), detail.join("\n"));
    if let Ok(base) = std::env::var("PYIME_RANKS_BASE") {
        diff(&std::fs::read_to_string(base).unwrap(), &ranks);
    }
    if let Ok(out) = std::env::var("PYIME_RANKS_OUT") {
        std::fs::write(out, &ranks).unwrap();
    }
    if let Some(p) = cands_out {
        std::fs::write(p, &dump).unwrap();
    }
    if let Ok(mode) = std::env::var("PYIME_TYPO_EVAL") {
        typo_eval(&engine, &cases, mode != "bucket");
    }
}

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

/// 逐例比对两次运行的名次,键为 (类别, 上文, 拼音, 期望);输出格式同 regression.rs。
fn diff(base: &str, now: &str) {
    let key = |l: &str| -> Option<((String, String, String, String), usize)> {
        let f: Vec<&str> = l.split('\t').collect();
        Some(((f.first()?.to_string(), f.get(1)?.to_string(), f.get(2)?.to_string(), f.get(3)?.to_string()), f.get(4)?.parse().ok()?))
    };
    let old: BTreeMap<_, _> = base.lines().filter_map(key).collect();
    let (mut saved, mut broken, mut moved) = (Vec::new(), Vec::new(), Vec::new());
    for (k, r) in now.lines().filter_map(key) {
        let Some(&o) = old.get(&k) else { continue };
        let line = format!("  [{}] {} 上文「{}」→ {}: {o} → {r}", k.0, k.2, k.1, k.3);
        match (o == 1, r == 1) {
            (false, true) => saved.push(line),
            (true, false) => broken.push(line),
            _ if o != r => moved.push(line),
            _ => {}
        }
    }
    println!("与基线比对(名次 0 = 未召回):救回首位 {},跌出首位 {},其余变化 {}", saved.len(), broken.len(), moved.len());
    for (title, v) in [("救回首位", &saved), ("跌出首位", &broken), ("其余变化", &moved)] {
        if !v.is_empty() {
            println!("{title}:\n{}", v.join("\n"));
        }
    }
}
