//! 留一法整句评测(忽略):对 user.txt 里每条"拼音 ≥8 字母、词 ≥3 字"的选择,
//! 先忘掉这个词(保留其余学习),再看它在该拼音候选里的名次。衡量"没学过整句时能否给出用户要的句子"。
//! PYIME_DICT=… PYIME_USER=user.txt [PYIME_GRAM=pyime.gram] cargo test -q -p pyime-engine --release --test loo_bench -- --ignored --nocapture
//! 加 `PYIME_RANKS_OUT=a.tsv` 存逐例名次,`PYIME_RANKS_BASE=a.tsv` 与之逐例比对。
//! 加 `PYIME_CANDS_OUT=文件` 导出每例(忘掉该词后)的 N-best 候选长表(cat=loo)。
mod common;

use pyime_engine::dict::Dict;
use pyime_engine::engine::Engine;
use pyime_engine::fuzzy::FuzzyConfig;
use pyime_engine::user::UserModel;
use std::collections::BTreeMap;

#[test]
#[ignore]
fn 留一法整句名次() {
    let dict = std::env::var("PYIME_DICT").expect("需设置 PYIME_DICT");
    let text = std::fs::read_to_string(std::env::var("PYIME_USER").expect("需设置 PYIME_USER")).unwrap();
    let mut engine = Engine::new(Dict::from_bytes(std::fs::read(dict).unwrap()).unwrap(), FuzzyConfig::default());
    // 可选 `PYIME_GRAM=pyime.gram`:带语法模型对照(用 Gram::open 映射,与服务端一致)
    if let Ok(g) = std::env::var("PYIME_GRAM") {
        engine.set_gram(pyime_engine::gram::Gram::open(std::path::Path::new(&g)).unwrap());
    }
    let samples: Vec<(String, String)> = text
        .lines()
        .filter(|l| !l.starts_with('@'))
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some((f.next()?.to_string(), f.next()?.to_string()))
        })
        .filter(|(t, w)| t.len() >= 8 && w.chars().count() >= 3)
        .collect();
    let mut ranks: BTreeMap<String, usize> = BTreeMap::new();
    let (mut h1, mut h3, mut h6) = (0, 0, 0);
    let cands_out = std::env::var("PYIME_CANDS_OUT").ok();
    let mut dump = String::from(common::CANDS_HEADER);
    for (n, (typed, word)) in samples.iter().enumerate() {
        engine.set_user(UserModel::import(&text, 0));
        engine.forget(word);
        let cands = engine.candidates(typed);
        let rank = cands.iter().position(|c| &c.text == word).map_or(0, |i| i + 1);
        if cands_out.is_some() {
            let top = cands.first().map_or("", |c| c.text.as_str());
            dump += &common::cands_lines(&n.to_string(), "loo", "", typed, word, top, &engine.nbest(typed, ""));
        }
        h1 += usize::from(rank == 1);
        h3 += usize::from((1..=3).contains(&rank));
        h6 += usize::from((1..=6).contains(&rank));
        ranks.insert(format!("{typed}\t{word}"), rank);
    }
    println!("样本 {}:首位 {h1},前 3 {h3},首页(6) {h6}", samples.len());
    if let Some(p) = cands_out {
        std::fs::write(p, &dump).unwrap();
    }
    if let Ok(p) = std::env::var("PYIME_RANKS_OUT") {
        std::fs::write(p, ranks.iter().map(|(k, r)| format!("{k}\t{r}\n")).collect::<String>()).unwrap();
    }
    if let Ok(p) = std::env::var("PYIME_RANKS_BASE") {
        let (mut better, mut worse) = (Vec::new(), Vec::new());
        for l in std::fs::read_to_string(p).unwrap().lines() {
            let f: Vec<&str> = l.split('\t').collect();
            let (k, old) = (format!("{}\t{}", f[0], f[1]), f[2].parse::<usize>().unwrap());
            let new = ranks.get(&k).copied().unwrap_or(0);
            let key = |r: usize| if r == 0 { usize::MAX } else { r };
            if key(new) < key(old) {
                better.push(format!("{k} {old}→{new}"));
            } else if key(new) > key(old) {
                worse.push(format!("{k} {old}→{new}"));
            }
        }
        println!("变好 {}:\n  {}\n变差 {}:\n  {}", better.len(), better.join("\n  "), worse.len(), worse.join("\n  "));
    }
}
