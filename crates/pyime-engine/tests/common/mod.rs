//! 评测共用:导出吃满输入的 N-best 候选长表,供语言模型重排原型(experiments/lm-rerank/README.md)。
use pyime_engine::engine::Scored;

/// 长表表头;每个 N-best 候选一行。
pub const CANDS_HEADER: &str = "id\tcat\tctx\tkeys\twant\tbase_top\ttext\tsource\tscore\tplain\n";

/// 一例的导出行。`base_top` 为现产品首位,`want` 为 `|` 分隔的备选;N-best 为空时写一行、后四列为空。
pub fn cands_lines(id: &str, cat: &str, ctx: &str, keys: &str, want: &str, base_top: &str, nbest: &[Scored]) -> String {
    let head = format!("{id}\t{cat}\t{ctx}\t{keys}\t{want}\t{base_top}");
    if nbest.is_empty() {
        return format!("{head}\t\t\t\t\n");
    }
    nbest.iter().map(|s| format!("{head}\t{}\t{:?}\t{:.4}\t{:.4}\n", s.cand.text, s.cand.source, s.score, s.plain)).collect()
}
