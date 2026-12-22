//! 候选生成:切分格 + 模糊展开 + 词典查询 + 整句 Viterbi,精确匹配优先、模糊匹配降权。
use crate::dict::Dict;
use crate::english::{English, Hit, TIER_CUSTOM};
use crate::gram::Gram;
use crate::fuzzy::{partial, spellings_at, variants, FuzzyConfig};
use crate::pinyin::{is_syllable, steals};
use crate::symbol::Symbols;
use crate::typo::{edits, shared_n};
use crate::user::UserModel;

/// 多字词每次模糊替换的惩罚(自然对数域,约等于词频缩小 e^2.5 ≈ 12 倍)。
pub const FUZZY_PENALTY: f64 = 2.5;
/// 单字词模糊惩罚的额外部分:单字里"了""是"等虚词词频极高,需更高惩罚(默认合计 3.0)。
const SINGLE_CHAR_FUZZY_EXTRA: f64 = 0.5;
/// 整句里每多一个词的代价,使"长词"优于"拆成单字"。
/// 末尾残缺音节(只打了开头)的惩罚,使同长度时完整音节的词优先。
const PARTIAL_PENALTY: f64 = 3.0;
/// 每处"抢音"切分(xi|an、da|n,见 `pinyin::steals`)的惩罚。
const SPLIT_PENALTY: f64 = 8.0;
/// 词典外的用户短语(整句选过的)基础得分,再加学习加分。
const USER_PHRASE_BASE: f64 = 7.0;
/// 单字词频(rime-ice 里按字累计)量级高于词,折扣后再与词比较。
const SINGLE_CHAR_DISCOUNT: f64 = 3.0;
const WORD_COST: f64 = 18.0;
/// 同一拼音键最多取前几个词条。
const PER_KEY: usize = 8;
/// 一个词最多包含的音节数。
const MAX_SYLLABLES: usize = 10;
/// 返回候选数上限。
/// 整句候选最多几条。
const SENTENCES: usize = 3;
/// 整句排序时精确整句的领先分:模糊整句得分须高出这么多才排到它前面。
const SENTENCE_EXACT_MARGIN: f64 = 1.5;
/// 整句中单字词的个人学习加分上限(自然对数域)。
const SENTENCE_CHAR_BONUS_CAP: f64 = 4.0;
/// 整句中多字词的个人学习加分上限:学过的词在句中不应无条件压过词库里更贴切的词(经理 压 尽力)。
const SENTENCE_WORD_BONUS_CAP: f64 = 8.0;
/// 束宽:整句搜索每个位置保留的路径数。
const BEAM: usize = 12;
/// 模糊/残缺路径的束宽。
const LOOSE_BEAM: usize = 8;
/// 语法模型搭配加分的权重(模型值是 ln 次数,单字词频偏高,需放大才能纠正)。
pub const GRAM_THRESHOLD: f64 = 0.0;
pub const GRAM_WEIGHT: f64 = 0.6;
const MAX_CANDIDATES: usize = 60;
/// 英文候选落位:残缺通时完全匹配、档位 0 补全各至多几条(拼音不通时不限)。
const EN_PARTIAL_EXACT: usize = 2;
const EN_PARTIAL_COMPLETE: usize = 2;
/// 英文插入位置的下标(第 3 位)。
const EN_SLOT: usize = 2;
/// 精确通时英文完全匹配至少几个字母才出(档位 0 不限)。
const EN_EXACT_MIN: usize = 4;
/// 每个宿主候选后至多附加几个符号。
const SYMBOLS_PER_WORD: usize = 2;
/// 按键纠错:纠错词在整段词口径得分上的额外惩罚;须高于现有最佳整段词与最佳整句才出。
const TYPO_PENALTY: f64 = 5.0;
/// 纠错候选至多几个。
const TYPO_MAX: usize = 2;
/// 触发纠错的输入长度范围(字节)。
const TYPO_MIN_LEN: usize = 4;
const TYPO_MAX_LEN: usize = 16;
/// 原串切不成音节时纠错的输入长度上限(字节):只有能切开的变体才算候选,开销可控。
const TYPO_UNSEGMENTED_MAX_LEN: usize = 24;
/// 原串切不成音节时,纠错候选每字平均得分须不低于此值。真实词典上:中文支持 -2.9、推荐 -2.4、推荐可 -4.0;
/// 拼凑:mullion→目里弄 -4.3、pyime→一门 -4.5、hello→合拢 -5.8。
const TYPO_UNSEGMENTED_MIN_PER_CHAR: f64 = -4.2;

/// 选中整句时顺带学习的一项:(拼音片段, 词, 上文)。
pub type Lesson = (String, String, String);

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub text: String,
    /// 消耗了输入的多少字节(其余留作下一段)。
    pub consumed: usize,
    /// 模糊替换总次数,0 表示完全精确。
    pub fuzzy: u8,
    /// 用到的模糊规则位掩码(声母 0–4,韵母 5–9),供选中后学习个人偏好。
    pub pairs: u16,
    /// 消耗的输入里音节边界的字节位置(不含 0 与 `consumed`),供组字串显示 `de'dao`。
    /// 词典外的用户短语没有切分,为空。
    pub cuts: Vec<usize>,
    /// 整句中经模糊匹配得到的完整词:(起, 止, 句中字位置, 词),起止为输入中的字节位置,
    /// 句中字位置为该词之前的字数。只有整句候选填写,供选中后逐词学习。
    pub parts: Vec<(usize, usize, usize, String)>,
    /// 候选来源,供评测按来源分桶。
    pub source: Source,
    /// 按键纠错候选纠正后的拼音(选中时按它学习);其余来源为 `None`。
    pub fixed: Option<String>,
}

/// 候选来源:整段词(词典或用户短语吃满输入)、整句(Viterbi 拼装)、前缀词(只吃前一段)、英文(文字全为 ASCII)、符号(附在精确整段词后)、纠错(输入改一处后的整段词)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Whole,
    Sentence,
    Prefix,
    English,
    Symbol,
    Typo,
}

/// 仅供评测(语言模型重排原型):吃满输入的候选及引擎得分。
/// `score` 为排序分(整句含句中语法模型分),`plain` 为扣掉句中模型分的分;整段词两者相同,均为 `词分 - WORD_COST`。
#[derive(Debug, Clone)]
pub struct Scored {
    pub cand: Candidate,
    pub score: f64,
    pub plain: f64,
}

impl Candidate {
    /// 选中本候选时顺带学习的模糊词。`typed` 为本候选消耗的拼音(`input[..consumed]`),
    /// 上文取 `context` 加句中该词之前文字的末尾 3 个字。
    pub fn lessons(&self, typed: &str, context: &str) -> Vec<Lesson> {
        self.parts
            .iter()
            .map(|(s, e, at, w)| {
                let before: String = self.text.chars().take(*at).collect();
                (typed[*s..*e].to_string(), w.clone(), tail(&format!("{context}{before}")))
            })
            .collect()
    }
}

#[derive(Debug, Clone)]
struct Word {
    start: usize,
    end: usize,
    text: String,
    score: f64,
    fuzzy: u8,
    pairs: u16,
    /// 词内部音节边界的字节位置(不含起止)。
    cuts: Vec<usize>,
    /// 末尾残缺音节凑出来的词,不算"精确"。
    partial: bool,
    /// 最后一个音节的起点(用户短语无切分,取 `end`),供判断与下一词之间是否抢音。
    last: usize,
    /// 用户曾为这段拼音直接选过该词:模糊得来也按精确参与整句分档。
    learned: bool,
    /// 得分中个人学习的加分;整句里本词与前一词抢音时扣回,免得学过的单字(e → 饿)抵消抢音惩罚。
    bonus: f64,
}

impl Word {
    /// 整句分档时是否算"不精确":未学过的模糊词,或残缺音节凑出的词。
    fn loose(&self) -> bool {
        (self.fuzzy > 0 && !self.learned) || self.partial
    }
}

/// 沿切分格累积的状态:模糊次数、个人偏好折扣、用到的规则位、抢音处数,以及上一音节起点。
#[derive(Clone, Copy, Default)]
struct Acc {
    fuzzy: u8,
    discount: f64,
    pairs: u16,
    /// 词内抢音切分的处数。
    splits: u8,
    /// 词内上一音节的起点(尚无音节时为词首)。
    prev: usize,
}

/// 中文候选吃满输入的情况,决定英文候选落位。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cover {
    /// 没有吃满输入的中文。
    None,
    /// 吃满输入的路径都含残缺音节词。
    Partial,
    /// 有不含残缺音节词的路径吃满输入(模糊词允许)。
    Exact,
}

/// 沿词的起止做可达性:只走完整词能到末尾为精确通,走上残缺词才到为残缺通。
fn cover(words: &[Word], len: usize) -> Cover {
    let (mut exact, mut any) = (vec![false; len + 1], vec![false; len + 1]);
    exact[0] = true;
    any[0] = true;
    // 英文文字的词(选过的英文用户短语)不算拼音覆盖
    let mut ws: Vec<&Word> = words.iter().filter(|w| w.end <= len && !w.text.is_ascii()).collect();
    ws.sort_by_key(|w| w.start);
    for w in ws {
        if any[w.start] {
            any[w.end] = true;
        }
        if exact[w.start] && !w.partial {
            exact[w.end] = true;
        }
    }
    if exact[len] { Cover::Exact } else if any[len] { Cover::Partial } else { Cover::None }
}

pub struct Engine {
    dict: Dict,
    fuzzy_penalty: f64,
    cfg: FuzzyConfig,
    user: UserModel,
    gram: Option<Gram>,
    gram_weight: f64,
    gram_threshold: f64,
    english: Option<English>,
    symbols: Symbols,
}

impl Engine {
    pub fn new(dict: Dict, cfg: FuzzyConfig) -> Engine {
        Engine { dict, fuzzy_penalty: FUZZY_PENALTY, cfg, user: UserModel::default(), gram: None, gram_weight: GRAM_WEIGHT, gram_threshold: GRAM_THRESHOLD, english: None, symbols: Symbols::default() }
    }

    pub fn set_gram(&mut self, gram: Gram) {
        self.gram = Some(gram);
    }

    pub fn set_gram_weight(&mut self, w: f64) {
        self.gram_weight = w;
    }

    pub fn set_gram_threshold(&mut self, t: f64) {
        self.gram_threshold = t;
    }

    fn gram_bonus(&self, ctx: &str, w: &str) -> f64 {
        self.model_bonus(ctx, w) + self.user.collocation(ctx, w)
    }

    /// 搭配加分中来自语法模型的部分(不含个人搭配)。
    fn model_bonus(&self, ctx: &str, w: &str) -> f64 {
        self.gram.as_ref().map_or(0.0, |g| self.gram_weight * (g.bonus(ctx, w) - self.gram_threshold).max(0.0))
    }

    /// 设多字词每次模糊替换的惩罚;单字词另加 `SINGLE_CHAR_FUZZY_EXTRA`(0.5)。
    pub fn set_fuzzy_penalty(&mut self, p: f64) {
        self.fuzzy_penalty = p;
    }

    /// 换一套模糊音开关(托盘菜单逐对开关)。
    pub fn set_fuzzy(&mut self, cfg: FuzzyConfig) {
        self.cfg = cfg;
    }

    pub fn fuzzy(&self) -> &FuzzyConfig {
        &self.cfg
    }

    /// 一次模糊替换的惩罚;单字词另加 `SINGLE_CHAR_FUZZY_EXTRA`。
    fn penalty(&self, single: bool) -> f64 {
        self.fuzzy_penalty + if single { SINGLE_CHAR_FUZZY_EXTRA } else { 0.0 }
    }

    pub fn set_user(&mut self, user: UserModel) {
        self.user = user;
    }

    pub fn user(&self) -> &UserModel {
        &self.user
    }

    pub fn user_mut(&mut self) -> &mut UserModel {
        &mut self.user
    }

    /// 用户上屏了 `text`(对应键入的 `typed`),记下以便下次提权。
    pub fn learn(&mut self, typed: &str, text: &str) {
        self.user.learn(typed, text);
    }

    /// 撤销一次选择产生的全部学习(`learn` / `learn_fuzzy` / `learn_next`)。
    pub fn unlearn(&mut self, typed: &str, text: &str, pairs: u16, prev: &str) {
        self.user.unlearn(typed, text);
        self.user.unlearn_fuzzy(pairs);
        if !prev.is_empty() {
            self.user.unlearn_next(prev, text);
        }
    }

    /// 删除词 `text` 的全部个人学习(含回车学会的英文串;词库不受影响)。
    pub fn forget(&mut self, text: &str) {
        self.user.forget(text);
        if let Some(en) = &mut self.english {
            en.forget(text);
        }
    }

    /// 载入符号表:精确整段词候选后附加对应符号。
    pub fn set_symbols(&mut self, symbols: Symbols) {
        self.symbols = symbols;
    }

    pub fn set_english(&mut self, english: English) {
        self.english = Some(english);
    }

    pub fn english(&self) -> Option<&English> {
        self.english.as_ref()
    }

    /// 回车原样上屏了 `input`:全小写字母、≥ 4 个且拼音非精确通时记一次;返回是否记了。
    pub fn learn_raw(&mut self, input: &str) -> bool {
        if input.len() < EN_EXACT_MIN || !input.bytes().all(|b| b.is_ascii_lowercase()) || cover(&self.words(input, ""), input.len()) == Cover::Exact {
            return false;
        }
        self.english.get_or_insert_with(English::default).learn_raw(input);
        true
    }

    /// 在上文 `prev` 之后上屏了 `text`,记下个人搭配。
    pub fn learn_next(&mut self, prev: &str, text: &str) {
        self.user.learn_next(prev, text);
    }

    /// 选中的候选用到了这些模糊规则,记下以便降低这几对的惩罚。
    pub fn learn_fuzzy(&mut self, pairs: u16) {
        self.user.learn_fuzzy(pairs);
    }

    /// 学一组整句拆出的模糊词(各记一次选词与搭配)。
    pub fn learn_lessons(&mut self, lessons: &[Lesson]) {
        for (t, w, p) in lessons {
            self.user.learn(t, w);
            self.user.learn_next(p, w);
        }
    }

    /// 撤销 `learn_lessons`。
    pub fn unlearn_lessons(&mut self, lessons: &[Lesson]) {
        for (t, w, p) in lessons {
            self.unlearn(t, w, 0, p);
        }
    }

    /// 同一键取词频前 `PER_KEY` 个,再补上更靠后但用户学过的词(否则截断会让学习加分落空)。
    /// `all` 为真时不截断(精确吃满整段输入的键,翻页要能找到生僻字)。
    fn top_entries(&self, key: &str, all: bool) -> Vec<crate::dict::Entry> {
        self.dict.get(key).into_iter().enumerate().filter(|(i, e)| all || *i < PER_KEY || self.user.knows(&e.word)).map(|(_, e)| e).collect()
    }

    /// 再走一个音节:累加模糊次数、规则位,以及这些规则的个人偏好折扣。
    fn step(&self, acc: Acc, count: u8, pairs: u16) -> Acc {
        Acc { fuzzy: acc.fuzzy + count, discount: acc.discount + self.user.fuzzy_discount(pairs), pairs: acc.pairs | pairs, ..acc }
    }

    /// 末尾没打完的字母按音节开头匹配,词在输入末尾结束。
    fn grow_partial(&self, input: &str, start: usize, pos: usize, key: &str, acc: Acc, cuts: &[usize], out: &mut Vec<Word>) {
        if pos >= input.len() {
            return;
        }
        let rest = &input[pos..];
        // 本身就是完整音节时,它(及其模糊写法)已由 grow 按完整音节处理,不再当残缺重复一遍
        let complete: Vec<String> = if is_syllable(rest) { variants(rest, &self.cfg).into_iter().map(|v| v.0).collect() } else { Vec::new() };
        for (syl, c, m) in partial(rest, &self.cfg) {
            if complete.iter().any(|k| k == syl) {
                continue;
            }
            let next = if key.is_empty() { syl.to_string() } else { format!("{key} {syl}") };
            let mut a = self.step(acc, c, m);
            a.splits += u8::from(!key.is_empty() && steals(input, acc.prev, pos, true));
            for e in self.top_entries(&next, false) {
                let bonus = self.user.bonus(&input[start..], &e.word);
                let score = f64::from(e.weight.max(1)).ln() - self.penalty(key.is_empty()) * f64::from(a.fuzzy) + a.discount - SPLIT_PENALTY * f64::from(a.splits) - PARTIAL_PENALTY + bonus - if key.is_empty() { SINGLE_CHAR_DISCOUNT } else { 0.0 };
                out.push(Word { start, end: input.len(), text: e.word, score, fuzzy: a.fuzzy, pairs: a.pairs, cuts: cuts.to_vec(), partial: true, learned: false, last: pos, bonus });
            }
        }
    }

    /// 收集从 `pos` 出发的所有词(沿切分格深搜,词典前缀不存在即剪枝)。
    /// `tail` 为 `Some` 时只收吃满输入的完整词(按键纠错用):`tail[i]` 表示 `input[i..]` 能切成完整音节,切不下去的分支不走,中途不读词条。
    fn grow(&self, input: &str, start: usize, pos: usize, key: &str, acc: Acc, depth: usize, cuts: &mut Vec<usize>, tail: Option<&[bool]>, out: &mut Vec<Word>) {
        if tail.is_none() {
            self.grow_partial(input, start, pos, key, acc, cuts, out);
        }
        for syl in spellings_at(input, pos, &self.cfg) {
            let end = pos + syl.len();
            if tail.is_some_and(|t| !t[end]) {
                continue;
            }
            for (v, c, m) in variants(syl, &self.cfg) {
                // 只有模糊后才合法的写法(zhon),原样不是音节,只走模糊变体
                if c == 0 && !is_syllable(&v) {
                    continue;
                }
                let next = if key.is_empty() { v } else { format!("{key} {v}") };
                if !self.dict.has_prefix(&next) {
                    continue;
                }
                let mut a = self.step(acc, c, m);
                a.splits += u8::from(depth > 0 && steals(input, acc.prev, pos, false));
                let entries = if tail.is_some() && end < input.len() { Vec::new() } else { self.top_entries(&next, tail.is_none() && start == 0 && end == input.len() && a.fuzzy == 0) };
                for e in entries {
                    let bonus = self.user.bonus(&input[start..end], &e.word);
                    let learned = a.fuzzy > 0 && self.user.chose(&input[start..end], &e.word);
                    let score = f64::from(e.weight.max(1)).ln() - self.penalty(depth == 0) * f64::from(a.fuzzy) + a.discount - SPLIT_PENALTY * f64::from(a.splits) + bonus - if depth == 0 { SINGLE_CHAR_DISCOUNT } else { 0.0 };
                    out.push(Word { start, end, text: e.word, score, fuzzy: a.fuzzy, pairs: a.pairs, cuts: cuts.clone(), partial: false, learned, last: pos, bonus });
                }
                if depth + 1 < MAX_SYLLABLES {
                    cuts.push(end);
                    self.grow(input, start, end, &next, Acc { prev: pos, ..a }, depth + 1, cuts, tail, out);
                    cuts.pop();
                }
            }
        }
    }

    /// 以 `input`(小写拼音)生成候选:整句最优、整段词、再是较短前缀的词。
    pub fn candidates(&self, input: &str) -> Vec<Candidate> {
        self.candidates_after(input, "")
    }

    /// 同 `candidates`,`context` 是光标前已上屏的文字,用于首词的搭配加分。
    pub fn candidates_after(&self, input: &str, context: &str) -> Vec<Candidate> {
        let words = self.words(input, context);
        let (mut out, _, plain_sentence) = self.assemble(input, &words);
        if cover(&words, input.len()) == Cover::None {
            // 切不成音节(zhogn 打反了字母):纠正后的整句/整段词放最前;英文随后仍插在它前面
            for (i, c) in self.typo_unsegmented(input, context).into_iter().enumerate() {
                out.insert(i, c);
            }
        } else if !out.is_empty() {
            // 按键纠错候选插在第 2 位起;原本没有候选时不插,保持空格原样上屏字母
            let fixes = self.typo(input, &words, plain_sentence, &out);
            for (i, c) in fixes.into_iter().enumerate() {
                out.insert(1 + i, c);
            }
        }
        if let Some(en) = &self.english {
            place_english(en, input, cover(&words, input.len()), &mut out);
        }
        for c in out.iter_mut().filter(|c| c.text.is_ascii()) {
            c.source = Source::English;
        }
        place_symbols(&self.symbols, &words, input.len(), &mut out);
        out.truncate(MAX_CANDIDATES);
        out
    }

    /// 仅供评测:吃满整段输入的整段词与束内全部整句路径(不受 3+2+1 名额限制),按文字去重留高分,
    /// 按 `score` 从高到低。不含英文、符号、纠错与前缀词;不影响 `candidates*`。
    pub fn nbest(&self, input: &str, context: &str) -> Vec<Scored> {
        let len = input.len();
        let words = self.words(input, context);
        let mut out: Vec<Scored> = words
            .iter()
            .filter(|w| w.start == 0 && w.end == len)
            .map(|w| {
                let s = w.score - WORD_COST;
                let cand = Candidate { text: w.text.clone(), consumed: len, fuzzy: w.fuzzy, pairs: w.pairs, cuts: w.cuts.clone(), parts: Vec::new(), source: Source::Whole, fixed: None };
                Scored { cand, score: s, plain: s }
            })
            .collect();
        if words.iter().any(|w| w.end == len) {
            let bigram = |ctx: &str, w: &str| self.gram_bonus(ctx, w);
            let model = |ctx: &str, w: &str| self.model_bonus(ctx, w);
            for (cand, score, _, plain, _) in sentence_paths(input, &words, len, &bigram, &model, usize::MAX) {
                out.push(Scored { cand, score, plain });
            }
        }
        out.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut seen = std::collections::HashSet::new();
        out.retain(|s| seen.insert(s.cand.text.clone()));
        out
    }

    /// 仅供评测:输入的切分情况("None" / "Partial" / "Exact",同私有的 `cover`)。
    pub fn cover_name(&self, input: &str, context: &str) -> &'static str {
        match cover(&self.words(input, context), input.len()) {
            Cover::None => "None",
            Cover::Partial => "Partial",
            Cover::Exact => "Exact",
        }
    }

    /// 收集从各可达位置出发的词与匹配的用户短语;有上文时首词加搭配分。
    fn words(&self, input: &str, context: &str) -> Vec<Word> {
        let mut words = Vec::new();
        let mut reach = vec![false; input.len() + 1];
        reach[0] = true;
        for a in 0..input.len() {
            if !reach[a] {
                continue;
            }
            for s in spellings_at(input, a, &self.cfg) {
                reach[a + s.len()] = true;
            }
            self.grow(input, a, a, "", Acc { prev: a, ..Acc::default() }, 0, &mut Vec::new(), None, &mut words);
        }
        // 用户短语(含词库外的,如单独学过的 落盘)从每个可达位置起都可匹配,供整句拼用;
        // 句中只取多字短语:单字学习多是简拼/模糊(s→上、n→了),按精确词插进句中会拼出噪声
        let dict_count = words.len();
        for a in (0..input.len()).filter(|&a| reach[a]) {
            for (typed, text, bonus) in self.user.matching(&input[a..]).into_iter().filter(|p| a == 0 || p.1.chars().count() > 1) {
                let end = a + typed.len();
                // 没吃满输入、而词库在同一起点按另一长度给出同一个词时,学到的键是残缺/简拼变体
                // (只打 jiesu 时选过 解锁),不当精确词切进句中(yijiesuo 拼出 已解锁哦)
                if end < input.len() && words[..dict_count].iter().any(|w| w.start == a && w.end != end && w.text == text) {
                    continue;
                }
                if !words.iter().any(|w| w.start == a && w.end == end && w.text == text) {
                    words.push(Word { start: a, end, text: text.to_string(), score: USER_PHRASE_BASE + bonus, fuzzy: 0, pairs: 0, cuts: Vec::new(), partial: false, learned: false, last: end, bonus });
                }
            }
        }
        if !context.is_empty() {
            // 用户在这个上文后选过其中某个首词时,只按个人搭配排,不计语法模型:
            // 模型里查不到的搭配按 0 分,常用字(如"在")白拿近 10 分,个人搭配追不上
            let mine = words.iter().any(|w| w.start == 0 && self.user.collocation(context, &w.text) > 0.0);
            for w in words.iter_mut().filter(|w| w.start == 0) {
                w.score += if mine { self.user.collocation(context, &w.text) } else { self.gram_bonus(context, &w.text) };
            }
        }
        words
    }

    fn assemble(&self, input: &str, words: &[Word]) -> (Vec<Candidate>, Option<f64>, Option<f64>) {
        let Some(far) = words.iter().map(|w| w.end).max() else { return (Vec::new(), None, None) };
        let bigram = |ctx: &str, w: &str| self.gram_bonus(ctx, w);
        let model = |ctx: &str, w: &str| self.model_bonus(ctx, w);
        let scored = sentences(input, words, far, &bigram, &model);
        // 与整段词、纠错比分一律用不含语法模型分的得分(.3):整段词没有句内搭配可加,
        // 带模型分比会让整句凭每个词边界白拿的搭配分压过整段词与纠错(shenmr 的 什么 被 什么人 挤掉)
        // 供按键纠错比分:所有整句里的最高分
        let best_sentence = scored.iter().map(|s| s.3).reduce(f64::max);
        // 整段纠错的门槛另扣个人加分:纠错词按词典口径得分,单独学过的字凭个人加分抬高整句会把它挡掉
        let plain_sentence = scored.iter().map(|s| s.3 - s.4).reduce(f64::max);
        // 学过的模糊词只影响整句之间的分档(.2);置前只看第一条真正无模糊的精确整句的得分,
        // 免得学过模糊词的整句占首位后,精确整句不再参与判断、低频整段模糊词反被顶到第一
        let top_sentence = scored.iter().find(|s| s.2 && s.0.fuzzy == 0).map(|s| s.3);
        let top_exact = top_sentence.is_some();
        let sents: Vec<Candidate> = scored.into_iter().map(|s| s.0).collect();
        let mut firsts: Vec<&Word> = words.iter().filter(|w| w.start == 0).collect();
        firsts.sort_by(|a, b| b.end.cmp(&a.end).then(b.score.total_cmp(&a.score)));
        let as_cand = |w: &&Word| Candidate {
            text: w.text.clone(), consumed: w.end, fuzzy: w.fuzzy, pairs: w.pairs, cuts: w.cuts.clone(), parts: Vec::new(),
            source: if w.end == far { Source::Whole } else { Source::Prefix }, fixed: None,
        };
        let (whole, rest): (Vec<&Word>, Vec<&Word>) = firsts.into_iter().partition(|w| w.end == far);
        // 没有精确的整段词、整句完全精确且得分高于最佳整段词时,整句排最前;否则整句紧跟整段词
        let exact_whole = whole.iter().any(|w| w.fuzzy == 0);
        let best_whole = whole.iter().map(|w| w.score - WORD_COST).fold(f64::MIN, f64::max);
        let front = !exact_whole && top_exact && top_sentence.is_some_and(|t| t > best_whole);
        let groups: [Vec<Candidate>; 3] = if front {
            [sents, whole.iter().map(as_cand).collect(), rest.iter().map(as_cand).collect()]
        } else {
            [whole.iter().map(as_cand).collect(), sents, rest.iter().map(as_cand).collect()]
        };
        let mut out: Vec<Candidate> = Vec::new();
        for c in groups.into_iter().flatten() {
            if out.len() < MAX_CANDIDATES && !out.iter().any(|o| o.text == c.text) {
                out.push(c);
            }
        }
        (out, best_sentence, plain_sentence)
    }

    /// 按键纠错:输入没有精确整段词、末尾不是残缺音节、长度在范围内时,对"只改一处"或共用 n 的变体收吃满整段的完整词;
    /// 得分(整段词口径再减 `TYPO_PENALTY`)须高于现有最佳整段词与最佳整句(两者都不计个人加分),至多 `TYPO_MAX` 个,跳过已在 `existing` 中的。
    fn typo(&self, input: &str, words: &[Word], plain_sentence: Option<f64>, existing: &[Candidate]) -> Vec<Candidate> {
        let len = input.len();
        // 只纠能完整切成音节的输入:残缺(tuij)和切不全的串(mark、fable 这类英文)都不纠
        if !self.cfg.typo || !(TYPO_MIN_LEN..=TYPO_MAX_LEN).contains(&len) || cover(words, len) != Cover::Exact {
            return Vec::new();
        }
        let whole: Vec<&Word> = words.iter().filter(|w| w.start == 0 && w.end == len && !w.partial).collect();
        if whole.iter().any(|w| w.fuzzy == 0) {
            return Vec::new();
        }
        let bar = whole.iter().map(|w| w.score - w.bonus - WORD_COST).chain(plain_sentence).fold(f64::MIN, f64::max);
        let mut found: Vec<(f64, Word, String)> = Vec::new();
        // 只改一处的变体之外,再试共用 n(xinian→xinnian);两者不会重复(edits 不补 n),同文字由下方去重
        for fixed in edits(input).into_iter().chain(shared_n(input)) {
            // 切不成完整音节的变体直接跳过;其余只沿能切到末尾的分支收吃满整段的词
            let tail = self.tails(&fixed);
            if !tail[0] {
                continue;
            }
            let mut ws = Vec::new();
            self.grow(&fixed, 0, 0, "", Acc::default(), 0, &mut Vec::new(), Some(&tail), &mut ws);
            for w in ws.into_iter().filter(|w| w.text.chars().count() >= 2) {
                let score = w.score - WORD_COST - TYPO_PENALTY;
                if score > bar {
                    found.push((score, w, fixed.clone()));
                }
            }
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<Candidate> = Vec::new();
        for (_, w, fixed) in found {
            if out.len() == TYPO_MAX {
                break;
            }
            if out.iter().chain(existing).any(|c| c.text == w.text) {
                continue;
            }
            out.push(Candidate { text: w.text, consumed: len, fuzzy: w.fuzzy, pairs: w.pairs, cuts: Vec::new(), parts: Vec::new(), source: Source::Typo, fixed: Some(fixed) });
        }
        out
    }

    /// 按键纠错(原串切不成音节时):对"只改一处"、能切成音节(末尾可残缺)的变体各取首个吃满的候选,
    /// 按变体的最佳得分(整段词口径或整句)取至多 `TYPO_MAX` 个;每字平均分低于 `TYPO_UNSEGMENTED_MIN_PER_CHAR` 的
    /// (英文串、拼凑出的生僻组合)不出。
    fn typo_unsegmented(&self, input: &str, context: &str) -> Vec<Candidate> {
        let len = input.len();
        if !self.cfg.typo || !(TYPO_MIN_LEN..=TYPO_UNSEGMENTED_MAX_LEN).contains(&len) {
            return Vec::new();
        }
        let mut found: Vec<(f64, Candidate)> = Vec::new();
        for fixed in edits(input) {
            if !self.tails_loose(&fixed)[0] {
                continue;
            }
            let words = self.words(&fixed, context);
            let (cands, best_sentence, _) = self.assemble(&fixed, &words);
            let Some(top) = cands.into_iter().find(|c| c.consumed == fixed.len()) else { continue };
            let whole = words.iter().filter(|w| w.start == 0 && w.end == fixed.len()).map(|w| w.score - WORD_COST);
            let score = whole.chain(best_sentence).fold(f64::MIN, f64::max);
            if score / (top.text.chars().count() as f64) < TYPO_UNSEGMENTED_MIN_PER_CHAR {
                continue;
            }
            found.push((score, Candidate { consumed: len, cuts: Vec::new(), parts: Vec::new(), source: Source::Typo, fixed: Some(fixed), ..top }));
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<Candidate> = Vec::new();
        for (_, c) in found {
            if out.len() < TYPO_MAX && !out.iter().any(|o| o.text == c.text) {
                out.push(c);
            }
        }
        out
    }

    /// 同 `tails`,但末尾允许残缺音节(某音节的开头)。
    fn tails_loose(&self, input: &str) -> Vec<bool> {
        let mut tail = vec![false; input.len() + 1];
        tail[input.len()] = true;
        for a in (0..input.len()).rev() {
            tail[a] = spellings_at(input, a, &self.cfg).iter().any(|s| tail[a + s.len()]) || !partial(&input[a..], &self.cfg).is_empty();
        }
        tail
    }

    /// 第 i 项:`input[i..]` 能否切成完整音节(含模糊后才合法的写法,与 `grow` 一致);末项为真。
    fn tails(&self, input: &str) -> Vec<bool> {
        let mut tail = vec![false; input.len() + 1];
        tail[input.len()] = true;
        for a in (0..input.len()).rev() {
            tail[a] = spellings_at(input, a, &self.cfg).iter().any(|s| tail[a + s.len()]);
        }
        tail
    }
}

/// 在精确整段词候选后插入符号表里的符号(取表内前几个,已在列表中的跳过);
/// 符号沿用宿主切分。模糊、残缺音节补全、前缀词、只靠整句拼出的候选不挂。
fn place_symbols(symbols: &Symbols, words: &[Word], len: usize, out: &mut Vec<Candidate>) {
    let exact: Vec<&str> = words.iter().filter(|w| w.start == 0 && w.end == len && w.fuzzy == 0 && !w.partial).map(|w| w.text.as_str()).collect();
    let mut i = 0;
    while i < out.len() {
        let c = &out[i];
        i += 1;
        if c.consumed != len || c.source == Source::Symbol || !exact.contains(&c.text.as_str()) {
            continue;
        }
        let cuts = c.cuts.clone();
        let add: Vec<String> = symbols.get(&c.text).iter().take(SYMBOLS_PER_WORD).filter(|s| !out.iter().any(|o| o.text == **s)).cloned().collect();
        for text in add {
            out.insert(i, Candidate { text, consumed: len, fuzzy: 0, pairs: 0, cuts: cuts.clone(), parts: Vec::new(), source: Source::Symbol, fixed: None });
            i += 1;
        }
    }
}

/// 按拼音三态把英文候选插进 `out`;`input` 须全为小写字母。
fn place_english(en: &English, input: &str, cover: Cover, out: &mut Vec<Candidate>) {
    if input.is_empty() || !input.bytes().all(|b| b.is_ascii_lowercase()) {
        return;
    }
    let (exact, more) = en.lookup(input);
    match cover {
        Cover::None => {
            // 选过的英文(用户短语)留在最前;补全档位 0 在前,其余档位不分档按词长排;
            // 系列成员(Windows 11…)紧跟其头词。
            let mut more = more;
            more.sort_by_key(|h| (h.tier != TIER_CUSTOM, h.word.len()));
            let at = out.iter().take_while(|c| c.text.is_ascii()).count();
            insert_english(out, at, input, en.follow_series(exact.iter().chain(&more).collect()).into_iter(), usize::MAX);
        }
        Cover::Partial => {
            // 档位 0 的完全匹配排前部;其他档位的完全匹配与档位 0 补全一起放第 3 位起。
            let k = insert_english(out, 0, input, exact.iter().filter(|h| h.tier == TIER_CUSTOM), EN_PARTIAL_EXACT);
            let rest = exact.iter().filter(|h| h.tier != TIER_CUSTOM).chain(more.iter().filter(|h| h.tier == TIER_CUSTOM));
            // 前部已插 k 条时,英文补全前至少留 1 条中文。
            insert_english(out, EN_SLOT.max(k + 1), input, rest, EN_PARTIAL_COMPLETE);
        }
        Cover::Exact => {
            let hits = exact.iter().filter(|h| input.len() >= EN_EXACT_MIN || h.tier == TIER_CUSTOM);
            insert_english(out, EN_SLOT, input, hits, 1);
        }
    }
}

/// 从下标 `at`(超出则接末尾)起依次插入至多 `max` 条英文候选,已有同文字的跳过且不计数;返回实际插入条数。
fn insert_english<'a>(out: &mut Vec<Candidate>, at: usize, input: &str, hits: impl Iterator<Item = &'a Hit<'a>>, max: usize) -> usize {
    let mut i = at.min(out.len());
    let mut n = 0;
    for h in hits {
        if n >= max {
            break;
        }
        if out.iter().any(|c| c.text == h.word) {
            continue;
        }
        out.insert(i, Candidate { text: h.word.to_string(), consumed: input.len(), fuzzy: 0, pairs: 0, cuts: Vec::new(), parts: Vec::new(), source: Source::English, fixed: None });
        i += 1;
        n += 1;
    }
    n
}

/// 在 [0, far] 上做束搜索 Viterbi,返回至多 `SENTENCES` 条拆成 ≥2 个词的整句(得分从高到低)。
/// `bigram(上文, 词)` 给相邻词的搭配加分,`model` 是其中来自语法模型的部分;
/// 返回 (候选, 得分, 是否精确, 扣掉句中语法模型分后的得分, 其中的个人加分:封顶后的学习加分与个人搭配)。
/// 相邻两词之间若是抢音切分(见 `pinyin::steals`),另扣 `SPLIT_PENALTY` 及后一词的个人学习加分。
fn sentences(input: &str, words: &[Word], far: usize, bigram: &dyn Fn(&str, &str) -> f64, model: &dyn Fn(&str, &str) -> f64) -> Vec<(Candidate, f64, bool, f64, f64)> {
    let out = sentence_paths(input, words, far, bigram, model, BEAM);
    // 三档:精确 / 仅模糊 / 含残缺音节;各档按得分,取 3+2+1 条,免得被前一档的噪声挤掉
    let class = |s: &(Candidate, f64, bool, f64, f64)| if s.2 { 0 } else if s.0.fuzzy > 0 { 1 } else { 2 };
    let mut picked = Vec::new();
    for (c, quota) in [(0, SENTENCES), (1, 2), (2, 1)] {
        picked.extend(out.iter().filter(|s| class(s) == c).take(quota).cloned());
    }
    // 名额分完后,精确与模糊整句按得分合排(精确另加 SENTENCE_EXACT_MARGIN),残缺档仍垫底:
    // 模糊惩罚已计入得分,再按档整体置后会让 亲是靠 这类精确拼凑压过 请思考
    let key = |s: &(Candidate, f64, bool, f64, f64)| s.1 + if class(s) == 0 { SENTENCE_EXACT_MARGIN } else { 0.0 };
    picked.sort_by(|a, b| (class(a) == 2).cmp(&(class(b) == 2)).then(key(b).total_cmp(&key(a))));
    picked
}

/// 束搜索到达 `far` 的整句路径:拆成 ≥2 个词、按文字去重、得分从高到低,至多 `limit` 条。
/// 返回值各项同 `sentences`。
fn sentence_paths(input: &str, words: &[Word], far: usize, bigram: &dyn Fn(&str, &str) -> f64, model: &dyn Fn(&str, &str) -> f64, limit: usize) -> Vec<(Candidate, f64, bool, f64, f64)> {
    // best[pos] = 到达 pos 的前 BEAM 条路径:(得分, 词下标, 前驱位置上的名次, 路径末尾几个字)
    let mut best: Vec<Vec<(f64, usize, usize, String, bool)>> = vec![Vec::new(); far + 1];
    let mut order: Vec<usize> = (0..words.len()).filter(|&i| words[i].end <= far).collect();
    order.sort_by_key(|&i| words[i].start);
    for &i in &order {
        let w = &words[i];
        let mut next = Vec::new();
        // 个人学习加分在句中封顶:单独选过的字/词不应凭学习分压过别的读法
        let cap = if w.text.chars().count() == 1 { SENTENCE_CHAR_BONUS_CAP } else { SENTENCE_WORD_BONUS_CAP };
        let excess = (w.bonus - cap).max(0.0);
        if w.start == 0 {
            next.push((w.score - excess - WORD_COST, i, 0, tail(&w.text), w.loose()));
        } else {
            for (r, p) in best[w.start].iter().enumerate() {
                let split = steals(input, words[p.1].last, w.start, w.partial && w.cuts.is_empty());
                let total = p.0 + w.score - WORD_COST + bigram(&p.3, &w.text) - if split { SPLIT_PENALTY + w.bonus } else { excess };
                next.push((total, i, r, tail(&format!("{}{}", p.3, w.text)), p.4 || w.loose()));
            }
        }
        best[w.end].extend(next);
        best[w.end].sort_by(|a, b| b.0.total_cmp(&a.0));
        // 精确路径与模糊/残缺路径分开留束,避免模糊路径被大量精确噪声挤出
        let (mut exact, loose): (Vec<_>, Vec<_>) = std::mem::take(&mut best[w.end]).into_iter().partition(|p| !p.4);
        exact.truncate(BEAM);
        exact.extend(loose.into_iter().take(LOOSE_BEAM));
        exact.sort_by(|a, b| b.0.total_cmp(&a.0));
        best[w.end] = exact;
    }
    let mut out: Vec<(Candidate, f64, bool, f64, f64)> = Vec::new();
    for r in 0..best[far].len() {
        let (mut pos, mut rank) = (far, r);
        let (mut path, mut fuzzy, mut pairs, mut cuts) = (Vec::new(), 0u8, 0u16, Vec::new());
        while pos > 0 {
            let (_, wi, prev_rank, _, _) = &best[pos][rank];
            let w = &words[*wi];
            path.push(w);
            fuzzy = fuzzy.saturating_add(w.fuzzy);
            pairs |= w.pairs;
            cuts.extend(w.cuts.iter().copied());
            if w.start > 0 {
                cuts.push(w.start);
            }
            (pos, rank) = (w.start, *prev_rank);
        }
        path.reverse();
        let text: String = path.iter().map(|w| w.text.as_str()).collect();
        if path.len() >= 2 && out.len() < limit && !out.iter().any(|c| c.0.text == text) {
            // 沿路径按搜索时同样的上文(前文末 3 字)重算语法模型分
            let mut ctx = tail(&path[0].text);
            let mut gram = 0.0;
            // 个人加分按搜索时同样的口径:学习加分封顶,抢音切分的后一词不计;搭配分扣掉模型部分即个人搭配
            let capped = |w: &Word| w.bonus.min(if w.text.chars().count() == 1 { SENTENCE_CHAR_BONUS_CAP } else { SENTENCE_WORD_BONUS_CAP });
            let mut own = capped(path[0]);
            for (k, w) in path.iter().enumerate().skip(1) {
                let m = model(&ctx, &w.text);
                gram += m;
                own += bigram(&ctx, &w.text) - m;
                if !steals(input, path[k - 1].last, w.start, w.partial && w.cuts.is_empty()) {
                    own += capped(w);
                }
                ctx = tail(&format!("{ctx}{}", w.text));
            }
            out.push(({
                cuts.sort_unstable();
                Candidate { text, consumed: far, fuzzy, pairs, cuts, parts: fuzzy_parts(&path), source: Source::Sentence, fixed: None }
            }, best[far][r].0, !best[far][r].4, best[far][r].0 - gram, own));
        }
    }
    out
}

/// 取末尾 3 个字作为下一词的上文。
fn tail(s: &str) -> String {
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(3)).collect()
}

/// 整句路径(按出现顺序)中模糊且完整的词:(起, 止, 句中字位置, 词)。
fn fuzzy_parts(path: &[&Word]) -> Vec<(usize, usize, usize, String)> {
    let mut at = 0;
    let mut out = Vec::new();
    for w in path {
        if w.fuzzy > 0 && !w.partial {
            out.push((w.start, w.end, at, w.text.clone()));
        }
        at += w.text.chars().count();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dict::DictBuilder;

    fn engine(entries: &[(&str, &str, u32)]) -> Engine {
        let mut b = DictBuilder::default();
        for &(k, w, n) in entries {
            b.add(k, w, n);
        }
        Engine::new(Dict::from_bytes(b.build().unwrap()).unwrap(), FuzzyConfig::default())
    }

    fn texts(e: &Engine, input: &str) -> Vec<String> {
        e.candidates(input).into_iter().map(|c| c.text).collect()
    }

    #[test]
    fn 精确优先于同频的模糊() {
        let e = engine(&[("si", "四", 1000), ("shi", "是", 1000)]);
        assert_eq!(texts(&e, "si"), ["四", "是"]);
        assert_eq!(texts(&e, "shi"), ["是", "四"]);
    }

    #[test]
    fn 模糊词频足够高时可以胜出() {
        // 单字惩罚 3.0 约 20 倍:高频模糊词压过极低频的精确词,但不会压过同量级的精确词
        let e = engine(&[("si", "死", 10), ("shi", "是", 100_000), ("shi", "时", 2_000)]);
        assert_eq!(texts(&e, "si")[0], "是");
        let e = engine(&[("si", "四", 5_000), ("shi", "是", 100_000)]);
        assert_eq!(texts(&e, "si")[0], "四");
    }

    #[test]
    fn 切分歧义两种都能查到() {
        let e = engine(&[("xian", "先", 500), ("xi an", "西安", 500)]);
        let t = texts(&e, "xian");
        assert!(t.contains(&"先".to_string()) && t.contains(&"西安".to_string()));
    }

    #[test]
    fn 整句由词拼成并标出消耗长度() {
        let e = engine(&[("wo", "我", 5000), ("ai", "爱", 5000), ("ni", "你", 5000), ("wo ai", "我爱", 3000)]);
        let c = e.candidates("woaini");
        assert_eq!((c[0].text.as_str(), c[0].consumed), ("我爱你", 6));
        assert!(c.iter().any(|c| c.text == "我爱" && c.consumed == 4));
    }

    #[test]
    fn 整句另给不含语法模型分的得分() {
        // 语法模型分只用于整句之间排序;与整段词、纠错比分时须扣掉,两边才同一口径
        let e = engine(&[("wo", "我", 5000), ("ai", "爱", 5000), ("ni", "你", 5000)]);
        let words = e.words("woaini", "");
        let none = |_: &str, _: &str| 0.0;
        let model = |_: &str, w: &str| if w == "爱" { 7.0 } else { 0.0 };
        let base = sentences("woaini", &words, 6, &none, &none);
        let with = sentences("woaini", &words, 6, &model, &model);
        let (b, w) = (base.iter().find(|s| s.0.text == "我爱你").unwrap(), with.iter().find(|s| s.0.text == "我爱你").unwrap());
        assert!((w.1 - b.1 - 7.0).abs() < 1e-9);
        assert!((w.3 - b.3).abs() < 1e-9 && (b.3 - b.1).abs() < 1e-9);
    }

    #[test]
    fn 末尾不完整音节留作剩余() {
        let e = engine(&[("ni", "你", 5000)]);
        let c = e.candidates("nih");
        assert_eq!((c[0].text.as_str(), c[0].consumed), ("你", 2));
    }

    #[test]
    fn 整段有词时不拼整句() {
        let e = engine(&[("shi shi", "事实", 100), ("shi", "是", 1_000_000)]);
        assert_eq!(texts(&e, "shishi")[0], "事实");
    }

    #[test]
    fn 模糊整句得分明显更高时排在精确整句前() {
        // 用户真实例子 qinshikao:精确的 亲是靠 不应压过模糊的 请思考
        let e = engine(&[("qin", "亲", 100), ("qing", "请", 1_000_000), ("kai shi", "开始", 50_000)]);
        assert_eq!(texts(&e, "qinkaishi")[0], "请开始");
        // 模糊整句只略高于精确整句(不足 SENTENCE_EXACT_MARGIN)时,精确整句仍在前
        let e = engine(&[("qin", "亲", 1000), ("qing", "请", 30_000), ("kai shi", "开始", 50_000)]);
        assert_eq!(texts(&e, "qinkaishi")[..2], ["亲开始", "请开始"]);
    }

    #[test]
    fn 选过的模糊词下次排第一() {
        let mut e = engine(&[("zhong guo", "中国", 500_000), ("zong guo", "总过", 800_000)]);
        assert_eq!(texts(&e, "zongguo")[0], "总过");
        e.learn("zongguo", "中国");
        assert_eq!(texts(&e, "zongguo")[0], "中国");
        assert_eq!(texts(&e, "zhongguo")[0], "中国");
    }

    #[test]
    fn 无匹配返回空() {
        assert!(engine(&[("ni", "你", 1)]).candidates("vv").is_empty());
    }

    #[test]
    fn 末尾残缺音节命中长词且覆盖全部输入优先() {
        let e = engine(&[
            ("jing hong yi pie", "惊鸿一瞥", 4000),
            ("jin hong yi", "金宏义", 90_000),
            ("jin hong", "金红", 90_000),
        ]);
        let c = e.candidates("jinhongyip");
        assert_eq!((c[0].text.as_str(), c[0].consumed), ("惊鸿一瞥", 10));
        assert!(c.iter().any(|c| c.text == "金宏义" && c.consumed == 9));
    }

    #[test]
    fn 完整音节优先于同位置的残缺音节() {
        let e = engine(&[("ni", "你", 1000), ("nian", "年", 1500)]);
        assert_eq!(texts(&e, "ni")[0], "你");
    }

    #[test]
    fn 整句选过后成为短语并排第一() {
        let mut e = engine(&[
            ("zai", "在", 900_000), ("zai", "再", 130_000), ("zhui jia", "追加", 60_000),
            ("zhui", "追", 50_000), ("jia", "加", 70_000),
        ]);
        let t = texts(&e, "zaizhuijia");
        assert_eq!(t[0], "在追加");
        assert!(t.contains(&"再追加".to_string()));
        e.learn("zaizhuijia", "再追加");
        assert_eq!(texts(&e, "zaizhuijia")[0], "再追加");
    }

    #[test]
    fn 词库外的用户短语在句中也能用() {
        // "落盘" 不在词库,只单独打 luopan 学过;xianluopan 应能拼出 先落盘
        let mut e = engine(&[
            ("xian", "先", 50_000), ("luo", "罗", 30_000), ("pan", "盘", 30_000), ("luo pan", "罗盘", 20_000),
        ]);
        assert!(!texts(&e, "xianluopan").contains(&"先落盘".to_string()));
        for _ in 0..3 {
            e.learn("luopan", "落盘");
        }
        assert!(texts(&e, "xianluopan").contains(&"先落盘".to_string()));
    }

    #[test]
    fn 残缺键学过的短语不截断词库里更长的同词() {
        // 只打 jiesu 时选过 解锁;再打 yijiesuo 不应切成 已|解锁(jiesu)|哦(o)
        let mut e = engine(&[
            ("yi", "已", 50_000), ("jie suo", "解锁", 20_000), ("jie", "解", 30_000),
            ("suo", "锁", 20_000), ("su", "苏", 20_000), ("o", "哦", 20_000),
        ]);
        e.learn("jiesu", "解锁");
        for _ in 0..11 {
            e.learn("o", "哦");
        }
        assert_eq!(texts(&e, "yijiesuo")[0], "已解锁");
        assert_eq!(texts(&e, "jiesuo")[0], "解锁");
        assert!(!texts(&e, "jiesuo").contains(&"解锁哦".to_string()));
        // 仍按残缺键吃满输入时照常用
        assert_eq!(texts(&e, "jiesu")[0], "解锁");
    }

    #[test]
    fn 词频靠后的学过词在句中也能进候选() {
        // "shi" 下有 10 个词,学过的 "氏" 词频排第 10,超出 PER_KEY
        let mut ents = vec![("ni", "你", 5000)];
        let words = ["是", "时", "事", "市", "十", "石", "室", "世", "食", "氏"];
        let mut v: Vec<(&str, &str, u32)> = ents.drain(..).collect();
        for (i, w) in words.iter().enumerate() {
            v.push(("shi", w, 5000 - i as u32 * 10));
        }
        let mut e = engine(&v);
        assert_eq!(texts(&e, "nishi")[0], "你是");
        e.learn("shi", "氏");
        assert_eq!(texts(&e, "nishi")[0], "你氏");
    }

    #[test]
    fn 精确吃满输入的键不截断() {
        // "yuan" 下 10 个字,"苑" 排第 10,超出 PER_KEY;单独打 yuan 时翻页应能找到
        let words = ["原", "远", "员", "元", "院", "愿", "园", "源", "圆", "苑"];
        let v: Vec<(&str, &str, u32)> = words.iter().enumerate().map(|(i, w)| ("yuan", *w, 5000 - i as u32 * 10)).collect();
        let e = engine(&v);
        assert!(texts(&e, "yuan").contains(&"苑".to_string()));
    }

    #[test]
    fn 个人模糊偏好降低该规则惩罚() {
        // 之 的词频是 字 的 20 倍(≈ e^3),单字惩罚 3.0 时输给精确的 字;接受两次 z=zh 后折扣约 1.1,反超
        let mut e = engine(&[("zi", "字", 1000), ("zhi", "之", 20_000)]);
        assert_eq!(texts(&e, "zi")[0], "字");
        let c = e.candidates("zi").into_iter().find(|c| c.text == "之").unwrap();
        assert_eq!(c.pairs, 1);
        e.learn_fuzzy(c.pairs);
        e.learn_fuzzy(c.pairs);
        assert_eq!(texts(&e, "zi")[0], "之");
    }

    #[test]
    fn 惩罚可调() {
        let mut e = engine(&[("zi", "字", 1000), ("zhi", "之", 20_000)]);
        e.set_fuzzy_penalty(2.0);
        assert_eq!(texts(&e, "zi")[0], "之");
    }

    #[test]
    fn 个人搭配只在对应上文下提权() {
        let mut e = engine(&[("shi", "是", 5000), ("shi", "市", 4900)]);
        assert_eq!(e.candidates_after("shi", "我")[0].text, "是");
        e.learn_next("上海", "市");
        e.learn_next("上海", "市");
        assert_eq!(e.candidates_after("shi", "上海")[0].text, "市");
        assert_eq!(e.candidates_after("shi", "我")[0].text, "是");
        assert_eq!(e.candidates("shi")[0].text, "是");
    }

    #[test]
    fn 候选带音节边界() {
        let e = engine(&[("xian", "先", 500), ("xi an", "西安", 500), ("wo", "我", 5000), ("ai", "爱", 5000), ("ni", "你", 5000)]);
        let c = e.candidates("xian");
        assert_eq!(c.iter().find(|c| c.text == "先").unwrap().cuts, Vec::<usize>::new());
        assert_eq!(c.iter().find(|c| c.text == "西安").unwrap().cuts, [2]);
        let s = e.candidates("woaini");
        assert_eq!((s[0].text.as_str(), s[0].cuts.as_slice()), ("我爱你", [2usize, 4].as_slice()));
    }

    #[test]
    fn 残缺音节前的边界() {
        let e = engine(&[("ni hao", "你好", 5000), ("ni", "你", 5000)]);
        let c = e.candidates("nih");
        let w = c.iter().find(|c| c.text == "你好").unwrap();
        assert_eq!((w.consumed, w.cuts.as_slice()), (3, [2usize].as_slice()));
    }

    #[test]
    fn lue_与_lve_等价_残缺前缀也能召回() {
        let e = engine(&[("ce lve", "策略", 1000), ("ce", "测", 500), ("lu", "路", 500)]);
        assert_eq!(texts(&e, "celue")[0], "策略");
        assert!(texts(&e, "chelue").contains(&"策略".to_string()));
        assert!(texts(&e, "celu").contains(&"策略".to_string()));
    }

    #[test]
    fn forget_后恢复词库排序() {
        let mut e = engine(&[("ni", "你", 1000), ("ni", "泥", 10)]);
        e.learn("ni", "泥");
        assert_eq!(texts(&e, "ni")[0], "泥");
        e.forget("泥");
        assert_eq!(texts(&e, "ni"), ["你", "泥"]);
    }

    fn cand(e: &Engine, input: &str, text: &str) -> Candidate {
        e.candidates(input).into_iter().find(|c| c.text == text).unwrap()
    }

    #[test]
    fn 整句候选只带出模糊完整词() {
        let e = engine(&[("qin", "亲", 50_000), ("qing", "请", 20_000), ("si kao", "思考", 10_000)]);
        assert_eq!(cand(&e, "qinsikao", "请思考").parts, [(0, 3, 0, "请".to_string())]);
        assert!(cand(&e, "qinsikao", "亲思考").parts.is_empty());
        assert!(cand(&e, "qinsikao", "请").parts.is_empty());
    }

    #[test]
    fn 句末残缺词不进_parts() {
        let e = engine(&[("qing", "请", 20_000), ("zhi", "之", 10_000)]);
        assert_eq!(cand(&e, "qinz", "请之").lessons("qinz", ""), [("qin".to_string(), "请".to_string(), String::new())]);
    }

    #[test]
    fn lessons_上文含前文与句中前面的词() {
        let e = engine(&[("wo", "我", 5000), ("xi wang", "希望", 5000)]);
        let c = cand(&e, "woxiwan", "我希望");
        assert_eq!(c.parts, [(2, 7, 1, "希望".to_string())]);
        assert_eq!(c.lessons("woxiwan", "说"), [("xiwan".to_string(), "希望".to_string(), "说我".to_string())]);
    }

    #[test]
    fn 全精确整句没有_lessons() {
        let e = engine(&[("wo", "我", 5000), ("kan dao", "看到", 5000), ("ta", "他", 9000), ("ta", "她", 5000), ("le", "了", 5000)]);
        assert!(cand(&e, "wokandaotale", "我看到她了").lessons("wokandaotale", "").is_empty());
    }

    #[test]
    fn learn_lessons_与_unlearn_lessons_对称() {
        let mut e = engine(&[("qin", "亲", 50_000)]);
        let ls = vec![("qin".to_string(), "请".to_string(), "说".to_string())];
        e.learn_lessons(&ls);
        let x = e.user().export();
        assert!(x.contains("qin\t请\t1") && x.contains("@ng\t说\t请\t1"), "{x}");
        e.unlearn_lessons(&ls);
        assert_eq!(e.user().export(), "");
    }

    #[test]
    fn 整句学过的模糊词推广到新句子() {
        let mut e = engine(&[("qin", "亲", 50_000), ("qing", "请", 20_000), ("si kao", "思考", 10_000), ("jian cha", "检查", 10_000)]);
        assert_ne!(texts(&e, "qinjiancha")[0], "请检查");
        let ls = cand(&e, "qinsikao", "请思考").lessons("qinsikao", "");
        e.learn_lessons(&ls);
        assert_eq!(texts(&e, "qinjiancha")[0], "请检查");
    }

    #[test]
    fn 学过的模糊单字不使整句压过整段模糊词() {
        let mut e = engine(&[
            ("qin", "亲", 50_000), ("qing", "请", 20_000), ("qing kuang xia", "情况下", 10_000),
            ("kuan", "款", 10_000_000), ("xia", "下", 10_000_000),
        ]);
        assert_eq!(texts(&e, "qinkuanxia")[0], "情况下");
        e.learn("qin", "请");
        assert_eq!(texts(&e, "qinkuanxia")[0], "情况下");
    }

    #[test]
    fn 学过模糊词不使低频整段模糊词反超精确整句() {
        let mut e = engine(&[
            ("qin", "亲", 50_000), ("qing", "请", 20_000), ("qing kuang xia", "情况下", 20),
            ("kuan", "款", 10_000_000), ("xia", "下", 10_000_000),
        ]);
        assert_ne!(texts(&e, "qinkuanxia")[0], "情况下");
        e.learn("qin", "请");
        assert_ne!(texts(&e, "qinkuanxia")[0], "情况下");
    }

    #[test]
    fn 多字词模糊惩罚低于单字() {
        // 模糊词词频为精确词 16 倍(ln16 ≈ 2.77):多字词惩罚 2.5,模糊词胜出;单字惩罚 3.0,精确字仍居首
        let e = engine(&[("zi lei", "子类", 1000), ("zhi lei", "之类", 16_000)]);
        assert_eq!(texts(&e, "zilei")[0], "之类");
        let e = engine(&[("si", "四", 1000), ("shi", "是", 16_000)]);
        assert_eq!(texts(&e, "si")[0], "四");
    }

    #[test]
    fn 抢音切分降权_完整音节优先() {
        // 词内(li|ang → 立案)、词间(da + 句末残缺 n → 大脑的"脑")都扣抢音惩罚
        let e = engine(&[("liang", "两", 1000), ("li an", "立案", 20_000)]);
        assert_eq!(texts(&e, "liang")[0], "两");
        let e = engine(&[("dan", "但", 1000), ("da nao", "大脑", 20_000), ("da", "大", 1_000_000), ("nao", "脑", 1_000_000)]);
        assert_eq!(texts(&e, "dan")[0], "但");
        // 不抢音的元音开头切分(fang|an)不受影响
        let e = engine(&[("fang an", "方案", 1000), ("fan gan", "反感", 900)]);
        assert_eq!(texts(&e, "fangan")[0], "方案");
    }

    #[test]
    fn 抢音切分处的学过单字不抵消惩罚() {
        // 学过 e → 饿 后,shi|lie 抢音拼出的 实力饿 不应压过模糊整段词 四列(s=sh)
        let mut e = engine(&[("si lie", "四列", 10), ("shi li", "实力", 1_000_000), ("e", "饿", 1000)]);
        assert_eq!(texts(&e, "shilie")[0], "四列");
        e.learn("e", "饿");
        assert_eq!(texts(&e, "shilie")[0], "四列");
        // 单独键入 e 时学习照常生效
        assert_eq!(texts(&e, "e")[0], "饿");
    }

    #[test]
    fn 学过的单字不使拼凑整句压过整段模糊词() {
        // 日志实例:常单选 已 后,zhuangyi 的首选由 转移(uan=uang)变成 装已
        let mut e = engine(&[("zhuan", "转", 50_000), ("zhuang", "装", 30_000), ("yi", "一", 1_000_000), ("yi", "已", 200_000), ("zhuan yi", "转移", 30_000)]);
        assert_eq!(texts(&e, "zhuangyi")[0], "转移");
        for _ in 0..17 {
            e.learn("yi", "已");
        }
        assert_eq!(texts(&e, "zhuangyi")[0], "转移");
        // 单独键入 yi 时学习照常生效
        assert_eq!(texts(&e, "yi")[0], "已");
    }

    #[test]
    fn 只有模糊后才合法的音节也能拼整句() {
        // 实例:用户打 yongzhonwendafu(zhon 经 on=ong 为 zhong),此前切分在 zhon 处断开,只剩 用
        let e = engine(&[("yong", "用", 50_000), ("zhong", "中", 50_000), ("wen", "文", 30_000), ("zhong wen", "中文", 20_000), ("da fu", "答复", 10_000)]);
        assert_eq!(texts(&e, "yongzhonwendafu")[0], "用中文答复");
    }

    #[test]
    fn 候选标注来源() {
        let e = engine(&[("ni hao", "你好", 5000), ("ni", "你", 5000), ("hao", "好", 5000), ("ma", "吗", 5000)]);
        assert_eq!(cand(&e, "nihao", "你好").source, Source::Whole);
        assert_eq!(cand(&e, "nihaoma", "你好吗").source, Source::Sentence);
        assert_eq!(cand(&e, "nihaoma", "你好").source, Source::Prefix);
    }

    fn with_english(entries: &[(&str, &str, u32)], en: &[(&str, &str, u8)]) -> Engine {
        let mut e = engine(entries);
        e.set_english(English::new(en.iter().map(|&(k, w, t)| (k.to_string(), w.to_string(), t)).collect()));
        e
    }

    fn with_symbols(entries: &[(&str, &str, u32)], table: &str) -> Engine {
        let mut e = engine(entries);
        e.set_symbols(Symbols::parse(table));
        e
    }

    fn has(t: &[String], s: &str) -> bool {
        t.iter().any(|x| x == s)
    }

    #[test]
    fn 符号紧跟精确整段词() {
        let e = with_symbols(&[("shang", "上", 1000), ("shang", "尚", 500)], "上\t↑\n");
        assert_eq!(texts(&e, "shang"), ["上", "↑", "尚"]);
        assert_eq!(cand(&e, "shang", "↑").source, Source::Symbol);
    }

    #[test]
    fn 每词最多两个符号_按表序() {
        let e = with_symbols(&[("er", "二", 1000), ("er", "而", 500)], "二\t② Ⅱ ⑵\n");
        assert_eq!(texts(&e, "er"), ["二", "②", "Ⅱ", "而"]);
    }

    #[test]
    fn 前缀词不挂符号() {
        let e = with_symbols(&[("shang", "上", 1000), ("ban", "班", 1000), ("shang ban", "上班", 800)], "上\t↑\n");
        let t = texts(&e, "shangban");
        assert!(has(&t, "上") && !has(&t, "↑"), "{t:?}");
    }

    #[test]
    fn 模糊与残缺音节补全的宿主不挂() {
        let e = with_symbols(&[("san", "三", 1000), ("shang", "上", 1000)], "三\t③\n上\t↑\n");
        let t = texts(&e, "san");
        assert!(has(&t, "上") && has(&t, "③") && !has(&t, "↑"), "{t:?}");
        let t = texts(&e, "sh");
        assert!(has(&t, "上") && !has(&t, "↑"), "{t:?}");
    }

    #[test]
    fn 已在列表中的符号不重复() {
        let e = with_symbols(&[("shang", "上", 1000), ("shang", "↑", 500)], "上\t↑\n");
        assert_eq!(texts(&e, "shang").iter().filter(|t| *t == "↑").count(), 1);
    }

    #[test]
    fn 符号沿用宿主切分_ascii_符号仍为符号来源() {
        let e = with_symbols(&[("er shi", "二十", 1000), ("bai fen hao", "百分号", 1000)], "二十\t⑳\n百分号\t%\n");
        assert_eq!(cand(&e, "ershi", "⑳").cuts, cand(&e, "ershi", "二十").cuts);
        assert_eq!(cand(&e, "baifenhao", "%").source, Source::Symbol);
    }

    #[test]
    fn 拼音不通时英文排最前_全部列出() {
        let en = [("playwright", "Playwright", 0), ("playwright", "playwright", 2), ("playwrights", "playwrights", 2), ("playwriting", "playwriting", 2)];
        let e = with_english(&[("pa", "怕", 100)], &en);
        let c = e.candidates("playw");
        assert_eq!(c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), vec!["Playwright", "playwright", "playwrights", "playwriting"]);
        assert!(c.iter().all(|c| c.source == Source::English && c.consumed == 5 && c.cuts.is_empty()));
    }

    #[test]
    fn 拼音不通时系列前2条紧跟头词_其余照旧按长度() {
        let en = [("windows", "Windows", 0), ("windows", "Windows 7", 1), ("windows", "Windows 10", 1), ("windows", "Windows 11", 1), ("windmill", "windmill", 2), ("window", "window", 2)];
        let mut e = with_english(&[("pa", "怕", 100)], &en);
        let en = English::new(en.iter().map(|&(k, w, t)| (k.to_string(), w.to_string(), t)).collect());
        e.set_english(en.with_series(vec![("Windows".to_string(), vec!["Windows 11".to_string(), "Windows 10".to_string()])]));
        assert_eq!(texts(&e, "wind"), ["Windows", "Windows 11", "Windows 10", "window", "windmill", "Windows 7"]);
    }

    #[test]
    fn 拼音不通时完全匹配在前_档位0补全次之_其余补全不分档按长度() {
        let en = [("playstation", "PlayStation", 1), ("player", "player", 2), ("plays", "plays", 2), ("play", "play", 2), ("playwright", "Playwright", 0)];
        let e = with_english(&[("pa", "怕", 100)], &en);
        assert_eq!(texts(&e, "play"), ["play", "Playwright", "plays", "player", "PlayStation"]);
    }

    #[test]
    fn 拼音不通时选过的英文排最前_其余照常全部列出() {
        let en = [("player", "player", 2), ("plays", "plays", 2), ("play", "play", 2), ("playwright", "Playwright", 0)];
        let mut e = with_english(&[("pa", "怕", 100)], &en);
        e.learn("play", "player");
        assert_eq!(texts(&e, "play"), ["player", "play", "Playwright", "plays"]);
    }

    #[test]
    fn 残缺通时完全匹配的英文排第一() {
        let e = with_english(&[("su", "苏", 100), ("ba", "把", 100), ("gen", "跟", 100), ("ta", "他", 100)], &[("subagent", "subagent", 0)]);
        let t = texts(&e, "subagent");
        assert_eq!(t[0], "subagent");
        assert!(t.len() > 1, "中文候选仍在");
    }

    #[test]
    fn 残缺通时只补全档位0_插在第3位() {
        let e = with_english(&[("ku", "苦", 100), ("bei", "被", 100)], &[("kubernetes", "Kubernetes", 0), ("kubectl", "kubectl", 2)]);
        let t = texts(&e, "kube");
        assert_eq!(t[2], "Kubernetes");
        assert!(!t[..2].iter().any(|s| s.is_ascii()));
        assert!(!t.contains(&"kubectl".to_string()));
    }

    #[test]
    fn 精确通时完全匹配的英文插第3位_不补全() {
        let dict = [("chang e", "嫦娥", 1000), ("chang ge", "唱歌", 900), ("chang", "长", 800), ("e", "鹅", 500)];
        let e = with_english(&dict, &[("change", "change", 2), ("changes", "changes", 2)]);
        let t = texts(&e, "change");
        assert_eq!(t[0], "嫦娥");
        assert_eq!(t[2], "change");
        assert!(!t.contains(&"changes".to_string()));
    }

    #[test]
    fn 精确通时不足4字母只出档位0() {
        let e = with_english(&[("a", "啊", 100), ("pi", "皮", 100), ("me", "么", 100)], &[("api", "API", 0), ("me", "me", 2)]);
        assert_eq!(texts(&e, "api").iter().position(|t| t == "API"), Some(2));
        assert!(!texts(&e, "me").contains(&"me".to_string()));
    }

    #[test]
    fn 学过的英文由用户短语排首位且不重复() {
        let mut e = with_english(&[("ku", "苦", 100), ("bei", "被", 100)], &[("kubernetes", "Kubernetes", 0)]);
        e.learn("kube", "Kubernetes");
        let c = e.candidates("kube");
        assert_eq!(c[0].text, "Kubernetes");
        assert_eq!(c[0].source, Source::English);
        assert_eq!(c.iter().filter(|c| c.text == "Kubernetes").count(), 1);
    }

    #[test]
    fn 未注入或空英文词表时候选不变() {
        let dict = [("ni", "你", 100), ("hao", "好", 90), ("ni hao", "你好", 80)];
        let plain = engine(&dict);
        let mut with = engine(&dict);
        with.set_english(English::default());
        for input in ["nihao", "ni", "nih"] {
            assert_eq!(plain.candidates(input), with.candidates(input));
        }
    }

    #[test]
    fn 回车学习_不通或残缺通且满4字母才记_满2次出现_forget后消失() {
        let mut e = with_english(&[("zhe", "这", 100), ("chang e", "嫦娥", 100)], &[]);
        assert!(!e.learn_raw("change"), "精确通不学");
        assert!(!e.learn_raw("zhe"), "不足 4 字母不学");
        assert!(e.learn_raw("zhegnshi"));
        assert!(!texts(&e, "zhegnshi").contains(&"zhegnshi".to_string()));
        assert!(e.learn_raw("zhegnshi"));
        assert_eq!(texts(&e, "zhegnshi")[0], "zhegnshi");
        e.forget("zhegnshi");
        assert!(!texts(&e, "zhegnshi").contains(&"zhegnshi".to_string()));
    }

    #[test]
    fn 残缺通时非档位0的完全匹配不抢首位_落第3位() {
        let e = with_english(&[("ku", "苦", 100), ("bei", "被", 100)], &[("kube", "kube", 2)]);
        let t = texts(&e, "kube");
        assert_eq!(t[2], "kube");
        assert!(t[..2].iter().all(|s| !s.is_ascii()));
    }

    #[test]
    fn 残缺通时档位0完全匹配占2条_补全接在第一条中文之后() {
        let e = with_english(
            &[("ku", "苦", 100), ("bei", "被", 100)],
            &[("kube", "Kube", 0), ("kube", "KUBE", 0), ("kubernetes", "Kubernetes", 0)],
        );
        let t = texts(&e, "kube");
        assert_eq!(&t[..2], ["Kube", "KUBE"]);
        assert!(!t[2].is_ascii(), "下标 2 为中文");
        assert_eq!(t[3], "Kubernetes");
    }

    #[test]
    fn 不通时英文与已有候选同文字_仍出满3条() {
        // 词典里有文字为 Playwright 的前缀词;英文的同文字补全被跳过,不占 3 条名额。
        let en = [("pawxyz", "Playwright", 0), ("pawxy", "pawxy", 2), ("pawxyz", "pawxyz", 2), ("pawxys", "pawxys", 2)];
        let e = with_english(&[("pa", "Playwright", 100)], &en);
        let t = texts(&e, "pawxy");
        assert_eq!(t.iter().filter(|s| ["pawxy", "pawxyz", "pawxys"].contains(&s.as_str())).count(), 3, "{t:?}");
    }

    #[test]
    fn 学过整段短语后变精确通_补全不再出现() {
        // 有意行为:学过即按精确通处理,档位 0 补全不再出。
        let mut e = with_english(&[("ku", "苦", 100), ("bei", "被", 100)], &[("kubernetes", "Kubernetes", 0)]);
        assert!(texts(&e, "kube").contains(&"Kubernetes".to_string()));
        e.learn("kube", "苦被");
        assert!(!texts(&e, "kube").contains(&"Kubernetes".to_string()));
    }

    fn typo_engine(extra: &[(&str, &str, u32)]) -> Engine {
        let mut v = vec![("tuo", "拖", 8000), ("jian", "见", 8000), ("tui jian", "推荐", 50000)];
        v.extend_from_slice(extra);
        engine(&v)
    }

    fn has_typo(e: &Engine, input: &str) -> bool {
        e.candidates(input).iter().any(|c| c.source == Source::Typo)
    }

    #[test]
    fn 无精确整段词时纠错词排第二_带纠正后拼音() {
        let c = typo_engine(&[]).candidates("tuojian");
        assert_eq!(c[0].text, "拖见");
        assert_eq!((c[1].text.as_str(), c[1].source, c[1].fixed.as_deref()), ("推荐", Source::Typo, Some("tuijian")));
        assert_eq!(c[1].consumed, 7);
        assert!(c[1].cuts.is_empty() && c[1].parts.is_empty());
        assert!(c.iter().filter(|c| c.source != Source::Typo).all(|c| c.fixed.is_none()));
    }

    #[test]
    fn 模糊整段词不挡纠错() {
        let e = typo_engine(&[("tuo jiang", "脱缰", 2810)]);
        assert_eq!(texts(&e, "tuojian")[..2], ["脱缰", "推荐"]);
    }

    #[test]
    fn 模糊整段词得分更高时不纠() {
        // nuojian 经 n=l 有模糊整段词 落见;i 误按为 u 时 nuojuan 可得 诺卷。落见 分低时出纠错,分高时不出
        let base = [("nuo", "诺", 8000), ("jian", "见", 8000), ("nuo juan", "诺卷", 50000)];
        let with = |n| engine(&[base.as_slice(), &[("luo jian", "落见", n)]].concat());
        assert!(has_typo(&with(10), "nuojian"));
        assert!(!has_typo(&with(5_000_000), "nuojian"));
    }

    #[test]
    fn 切不成音节的输入纠错后出整句并排首位() {
        // zhogn 是 zhong 打反了 g、n:原串没有任何候选,纠正后的整句 中文支持 排第一
        let mut e = engine(&[("zhong wen", "中文", 500_000), ("zhi chi", "支持", 500_000), ("zhong", "中", 90_000), ("wen", "问", 90_000)]);
        let c = e.candidates("zhognwenzhichi");
        assert_eq!((c[0].text.as_str(), c[0].source, c[0].fixed.as_deref()), ("中文支持", Source::Typo, Some("zhongwenzhichi")));
        assert_eq!(c[0].consumed, 14);
        assert_eq!(e.candidates("zhognwen")[0].text, "中文");
        e.set_fuzzy(FuzzyConfig { typo: false, ..FuzzyConfig::default() });
        assert!(!has_typo(&e, "zhognwenzhichi"));
    }

    #[test]
    fn 有精确整段词时不纠() {
        assert!(!has_typo(&typo_engine(&[("tuo jian", "拖建", 10)]), "tuojian"));
    }

    #[test]
    fn 末尾残缺音节时不纠() {
        // 变体 tuji 能命中 突击,但 tuij 末尾残缺,不应闪出
        assert!(!has_typo(&typo_engine(&[("tu ji", "突击", 50000)]), "tuij"));
    }

    #[test]
    fn 开关关闭时不纠() {
        let mut e = typo_engine(&[]);
        e.set_fuzzy(FuzzyConfig { typo: false, ..FuzzyConfig::default() });
        assert!(!has_typo(&e, "tuojian"));
    }

    #[test]
    fn 现有整句得分更高时不纠() {
        let e = engine(&[("tuo", "拖", 1_000_000), ("jian", "见", 1_000_000), ("tui jian", "推荐", 1)]);
        assert!(!has_typo(&e, "tuojian"));
    }

    #[test]
    fn 原有候选为空时纠错放首位() {
        // thuijian 的 th 切不出音节,原本没有候选;删掉 h 得 推荐
        let c = engine(&[("tuo", "拖", 8000), ("jian", "见", 8000), ("tui jian", "推荐", 500_000)]).candidates("thuijian");
        assert_eq!((c[0].text.as_str(), c[0].source, c[0].fixed.as_deref()), ("推荐", Source::Typo, Some("tuijian")));
    }

    #[test]
    fn 切不成音节时低分拼凑不纠() {
        // hello 删一个 l 得 helo = 和 咯,两个低频单字拼凑,每字平均分过低,不出
        let e = engine(&[("he", "和", 10), ("lo", "咯", 10)]);
        assert!(!has_typo(&e, "hello"));
    }

    #[test]
    fn 不纠单字() {
        // zhuoang 能切成 zhuo ang;删掉 o 得 zhuang,命中单字 庄,不应出
        let e = engine(&[("zhuo", "桌", 8000), ("ang", "昂", 8000), ("zhuang", "庄", 900_000)]);
        assert!(!texts(&e, "zhuoang").contains(&"庄".to_string()));
    }

    #[test]
    fn 切不全的输入纠错放首位() {
        // tuijain 切不成完整音节,对调 ai 得 tuijian
        let c = engine(&[("tui", "推", 8000), ("tui jian", "推荐", 500_000)]).candidates("tuijain");
        assert_eq!((c[0].text.as_str(), c[0].fixed.as_deref()), ("推荐", Some("tuijian")));
    }

    #[test]
    fn cover_name按切分情况() {
        let e = typo_engine(&[]);
        assert_eq!(e.cover_name("tuojian", ""), "Exact");
        assert_eq!(e.cover_name("tuoj", ""), "Partial");
        assert_eq!(e.cover_name("vvv", ""), "None");
    }

    fn long_engine() -> Engine {
        typo_engine(&[
            ("ke", "科", 8000),
            ("ji", "技", 8000),
            ("ba", "吧", 8000),
            ("tui jian ke ji ba", "推荐科技吧", 50000),
            ("tui jian ke ji ba ke ji", "推荐科技吧科技", 50000),
        ])
    }

    #[test]
    fn 十三到十六键能纠() {
        let c = long_engine().candidates("tuojiankejiba"); // 13 个字母
        assert!(c.iter().any(|c| c.text == "推荐科技吧" && c.source == Source::Typo));
    }

    #[test]
    fn 超长输入不纠() {
        assert!(!has_typo(&long_engine(), "tuojiankejibakeji")); // 17 个字母 > TYPO_MAX_LEN
    }

    fn xinian_engine(extra: &[(&str, &str, u32)]) -> Engine {
        let mut v = vec![("xi", "系", 8000), ("nian", "年", 8000), ("xin nian", "新年", 5_000_000)];
        v.extend_from_slice(extra);
        engine(&v)
    }

    #[test]
    fn 共用n纠错排第二_带纠正后拼音() {
        let c = xinian_engine(&[]).candidates("xinian");
        assert_eq!(c[0].text, "系年");
        assert_eq!((c[1].text.as_str(), c[1].source, c[1].fixed.as_deref()), ("新年", Source::Typo, Some("xinnian")));
    }

    #[test]
    fn 共用n与普通纠错同按得分排在第二位起() {
        // 新年(共用 n)得分高于 续年(u/i 相邻替换),两者都在首位之后
        let c = xinian_engine(&[("xu nian", "续年", 500_000)]).candidates("xinian");
        assert_eq!(c[0].text, "系年");
        assert_eq!((c[1].text.as_str(), c[1].fixed.as_deref()), ("新年", Some("xinnian")));
        assert_eq!((c[2].text.as_str(), c[2].fixed.as_deref()), ("续年", Some("xunian")));
    }

    #[test]
    fn 单字学习抬高整句时纠错仍按词典口径比分() {
        // 新年 词频低,只比得过不带个人加分的整句;单独学过 系、年 后整句 系年 带个人加分,
        // 纠错门槛不计个人加分,新年 仍排第 2
        let mut e = engine(&[("xi", "系", 8000), ("nian", "年", 8000), ("xin nian", "新年", 300)]);
        for _ in 0..20 {
            e.learn("xi", "系");
            e.learn("nian", "年");
        }
        let c = e.candidates("xinian");
        assert_eq!(c[0].text, "系年");
        assert_eq!((c[1].text.as_str(), c[1].fixed.as_deref()), ("新年", Some("xinnian")));
    }

    #[test]
    fn 开关关闭时不出共用n() {
        let mut e = xinian_engine(&[]);
        e.set_fuzzy(FuzzyConfig { typo: false, ..FuzzyConfig::default() });
        assert!(!has_typo(&e, "xinian"));
    }

    #[test]
    fn nbest覆盖现有吃满候选且不受整句名额限制() {
        let e = engine(&[
            ("yi", "一", 50_000), ("yi", "以", 40_000), ("yi", "已", 30_000), ("yi", "意", 20_000),
            ("ge", "个", 50_000), ("ge", "各", 40_000), ("ge", "歌", 30_000), ("ge", "格", 20_000),
            ("yi ge", "一个", 60_000),
        ]);
        let all = e.nbest("yige", "");
        let texts: Vec<&str> = all.iter().map(|s| s.cand.text.as_str()).collect();
        for c in e.candidates("yige").iter().filter(|c| c.consumed == 4 && matches!(c.source, Source::Whole | Source::Sentence)) {
            assert!(texts.contains(&c.text.as_str()), "{} 不在 nbest", c.text);
        }
        // 4×4 种整句,现有候选只出 3+2+1 条整句;nbest 应给出束内全部(受束宽限:精确 12 + 其余 8)
        let sents = all.iter().filter(|s| s.cand.source == Source::Sentence).count();
        assert!(sents > SENTENCES + 3, "整句只有 {sents} 条");
        assert!(all.iter().all(|s| s.cand.consumed == 4), "混进了没吃满的候选");
        assert!(all.windows(2).all(|w| w[0].score >= w[1].score), "未按得分排序");
        let mut uniq = texts.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), texts.len(), "文字重复");
        let whole = all.iter().find(|s| s.cand.text == "一个").unwrap();
        assert_eq!(whole.score, whole.plain, "整段词的两种得分应相同");
    }
}
