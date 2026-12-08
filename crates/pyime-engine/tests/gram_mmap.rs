//! 真实 gram 的映射载入与整读载入逐项等价,并比较查询耗时(忽略式):
//! PYIME_DICT=$PWD/installer/pyime.dict PYIME_GRAM=$PWD/installer/pyime.gram \
//!   [CHIME_TSV=/tmp/chime-src/chime/benchmarks/dev_suite.tsv] \
//!   cargo test -q -p pyime-engine --release --test gram_mmap -- --ignored --nocapture
//! 查询集:regression.rs 的全部拼音(无上文)+ CHIME_TSV 中全拼用例(带上文)。
use std::time::{Duration, Instant};

use pyime_engine::dict::Dict;
use pyime_engine::engine::Engine;
use pyime_engine::fuzzy::FuzzyConfig;
use pyime_engine::gram::Gram;

/// (上文, 拼音) 查询集。
fn queries() -> Vec<(String, String)> {
    // regression.rs 用例行形如 `("zongguo", "中国", 1),`:取第一个引号内的拼音
    let mut q: Vec<(String, String)> = include_str!("regression.rs")
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("(\"")?.split('"').next().map(|k| (String::new(), k.to_string())))
        .collect();
    if let Ok(p) = std::env::var("CHIME_TSV") {
        for l in std::fs::read_to_string(p).unwrap().lines().filter(|l| !l.starts_with('#')) {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() >= 6 && f[1] == "full" {
                q.push((f[3].to_string(), f[4].to_string()));
            }
        }
    }
    q
}

fn engine(dict: &[u8], gram: Gram) -> Engine {
    let mut e = Engine::new(Dict::from_bytes(dict.to_vec()).unwrap(), FuzzyConfig::default());
    e.set_gram(gram);
    e
}

fn run(e: &Engine, q: &[(String, String)]) -> (Vec<Vec<String>>, Duration) {
    let t = Instant::now();
    let out = q.iter().map(|(c, k)| e.candidates_after(k, c).into_iter().map(|x| x.text).collect()).collect();
    (out, t.elapsed())
}

#[test]
#[ignore]
fn 映射与整读逐项等价() {
    let dict = std::fs::read(std::env::var("PYIME_DICT").expect("需设置 PYIME_DICT")).unwrap();
    let path = std::env::var("PYIME_GRAM").expect("需设置 PYIME_GRAM");
    let (owned, mapped) = (Gram::from_bytes(std::fs::read(&path).unwrap()).unwrap(), Gram::open(path.as_ref()).unwrap());
    let q = queries();
    assert!(q.len() > 70, "查询集过小:{}", q.len());
    // 1) 直接比 bonus:每个查询的上文 × 其全部候选
    // 探查用引擎不载 gram,只为取候选词,省一份 382MB 内存
    let probe = Engine::new(Dict::from_bytes(dict.clone()).unwrap(), FuzzyConfig::default());
    let mut pairs = 0;
    for (c, k) in &q {
        for w in probe.candidates_after(k, c) {
            assert_eq!(owned.bonus(c, &w.text).to_bits(), mapped.bonus(c, &w.text).to_bits(), "{c}+{}", w.text);
            pairs += 1;
        }
    }
    drop(probe);
    // 2) 比整条候选序列(覆盖整句内部的相邻词查询)与耗时;先各空跑一遍预热
    let (eo, em) = (engine(&dict, owned), engine(&dict, mapped));
    run(&eo, &q);
    run(&em, &q);
    let ((ro, to), (rm, tm)) = (run(&eo, &q), run(&em, &q));
    assert_eq!(ro, rm, "候选序列不一致");
    println!("查询 {} 条,bonus 比对 {pairs} 对;整读 {to:?},映射 {tm:?}", q.len());
    assert!(tm.as_secs_f64() <= to.as_secs_f64() * 1.10, "映射版慢于整读版 10% 以上");
}
