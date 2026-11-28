//! 本機語音的文字前處理：數字轉中文、斷句、查詞典轉成注音代號。

use anyhow::{Result, bail};
use std::collections::HashMap;
use zhconv::{Variant, zhconv};

/// 詞典詞條最長字數。
const MAX_WORD: usize = 10;

/// 詞典沒有收錄、或台灣讀音不同的詞。
const OVERRIDES: [(&str, &str); 3] = [("和", "ㄏ ㄢ ˋ"), ("垃圾", "ㄌ ㄜ ˋ ㄙ ㄜ ˋ"), ("喔", "ㄛ ˙")];

/// 英文字母的注音近似讀法（模型沒有英文發音）。
const LETTERS: [&str; 26] = [
    "ㄟ ˉ",
    "ㄅ ㄧ ˋ",
    "ㄒ ㄧ ˉ",
    "ㄉ ㄧ ˋ",
    "ㄧ ˋ",
    "ㄝ ˊ ㄈ ㄨ ˙",
    "ㄐ ㄧ ˋ",
    "ㄟ ˉ ㄑ ㄩ ˙",
    "ㄞ ˋ",
    "ㄐ ㄟ ˋ",
    "ㄎ ㄟ ˋ",
    "ㄝ ˊ ㄌ ㄛ ˙",
    "ㄝ ˊ ㄇ ㄨ ˙",
    "ㄣ ˉ",
    "ㄡ ˉ",
    "ㄆ ㄧ ˉ",
    "ㄎ ㄧ ㄡ ˉ",
    "ㄚ ˋ",
    "ㄝ ˊ ㄙ ˙",
    "ㄊ ㄧ ˋ",
    "ㄧ ㄡ ˉ",
    "ㄨ ㄟ ˉ",
    "ㄉ ㄚ ˋ ㄅ ㄨ ˋ ㄌ ㄧ ㄡ ˇ",
    "ㄝ ˋ ㄎ ㄜ ˋ ㄙ ˙",
    "ㄨ ㄞ ˋ",
    "ㄗ ㄟ ˋ",
];

const DIGITS: [char; 10] = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];

pub(super) struct Lexicon {
    words: HashMap<String, Vec<i64>>,
    tokens: HashMap<String, i64>,
}

/// 一行文字的各個句子，每句是模型輸入代號。
pub(super) type Line = Vec<Vec<i64>>;

impl Lexicon {
    pub fn new(lexicon: &str, tokens: &str) -> Result<Self> {
        let tokens: HashMap<String, i64> = tokens
            .lines()
            .filter_map(|l| {
                let (token, id) = l.rsplit_once(' ')?;
                // 空白本身也是一個代號。
                Some((if token.is_empty() { " " } else { token }.to_string(), id.trim().parse().ok()?))
            })
            .collect();
        let ids = |phones: &str| phones.split_whitespace().map(|p| tokens.get(p).copied()).collect::<Option<Vec<i64>>>();
        let mut words: HashMap<String, Vec<i64>> = lexicon
            .lines()
            .filter_map(|l| {
                let (word, phones) = l.split_once(' ')?;
                Some((word.to_string(), ids(phones)?))
            })
            .collect();
        for (word, phones) in OVERRIDES {
            if let Some(v) = ids(phones) {
                words.insert(word.into(), v);
            }
        }
        if words.len() < 10 || !tokens.contains_key("。") {
            bail!("語音詞典格式不符，請刪除模型目錄中的 breeze2 檔案後重試");
        }
        Ok(Self { words, tokens })
    }

    /// 轉成逐行、逐句的代號序列；沒有可朗讀內容的句子略過。
    pub fn encode(&self, text: &str) -> Vec<Line> {
        text.lines()
            .map(|line| {
                sentences(&spell_numbers(line)).iter().filter_map(|s| self.sentence(s)).collect::<Line>()
            })
            .filter(|line| !line.is_empty())
            .collect()
    }

    fn sentence(&self, sentence: &str) -> Option<Vec<i64>> {
        let chars: Vec<char> = sentence.chars().collect();
        let mut ids = Vec::new();
        let mut spoken = false;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c.is_ascii_alphabetic() {
                let phones = LETTERS[(c.to_ascii_uppercase() as u8 - b'A') as usize];
                ids.extend(phones.split(' ').filter_map(|p| self.tokens.get(p)));
                spoken = true;
                i += 1;
                // 連續字母之間稍作分隔，避免黏在一起。
                if chars.get(i).is_some_and(char::is_ascii_alphabetic) {
                    ids.extend(self.tokens.get(" "));
                }
                continue;
            }
            if let Some(p) = punctuation(c) {
                ids.extend(self.tokens.get(p));
                i += 1;
                continue;
            }
            // 由長到短比對詞典，讓多音字依詞取音。
            let found = (1..=MAX_WORD.min(chars.len() - i)).rev().find_map(|n| {
                let word: String = chars[i..i + n].iter().collect();
                self.words.get(&word).map(|v| (n, v))
            });
            match found {
                Some((n, v)) => {
                    ids.extend(v);
                    spoken = true;
                    i += n;
                }
                None => {
                    // 詞典缺少的繁體字改查簡體。
                    let simple = zhconv(&c.to_string(), Variant::ZhCN);
                    if let Some(v) = self.words.get(&simple) {
                        ids.extend(v);
                        spoken = true;
                    }
                    i += 1;
                }
            }
        }
        if !spoken {
            return None;
        }
        // 模型訓練時在每個代號之間插入空白代號 0。
        let mut spaced = Vec::with_capacity(ids.len() * 2 + 1);
        spaced.push(0);
        for id in ids {
            spaced.extend([id, 0]);
        }
        Some(spaced)
    }
}

/// 模型認得的標點。
fn punctuation(c: char) -> Option<&'static str> {
    Some(match c {
        '，' | ',' | '、' | '；' | ';' | '：' | ':' => "，",
        '。' | '.' => "。",
        '！' | '!' => "！",
        '？' | '?' => "？",
        '—' | '－' => "—",
        '…' => "…",
        _ => return None,
    })
}

/// 依句末標點切句，標點留在句尾。
fn sentences(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        current.push(c);
        let end = "。！？!?".contains(c) && !chars.peek().is_some_and(|&n| "。！？!?」』".contains(n));
        if end {
            out.push(std::mem::take(&mut current));
        }
    }
    out.push(current);
    out.retain(|s| !s.trim().is_empty());
    out
}

/// 整數的中文讀法。
fn integer(n: u64) -> String {
    if n == 0 {
        return "零".into();
    }
    let units = ["", "十", "百", "千"];
    let groups = ["", "萬", "億", "兆"];
    let mut parts = Vec::new();
    let mut rest = n;
    while rest > 0 {
        parts.push(rest % 10_000);
        rest /= 10_000;
    }
    let mut out = String::new();
    let mut gap = false;
    for (g, &value) in parts.iter().enumerate().rev() {
        if value == 0 {
            gap = true;
            continue;
        }
        if !out.is_empty() && (gap || value < 1000) {
            out.push('零');
        }
        gap = false;
        let mut zero = false;
        let mut started = false;
        for p in (0..4).rev() {
            let digit = (value / 10u64.pow(p)) % 10;
            if digit == 0 {
                zero = started;
                continue;
            }
            if zero {
                out.push('零');
                zero = false;
            }
            // 十到十九開頭不讀「一」。
            if !(digit == 1 && p == 1 && out.is_empty()) {
                // 兩百、兩千。
                out.push(if digit == 2 && p >= 2 { '兩' } else { DIGITS[digit as usize] });
            }
            out.push_str(units[p as usize]);
            started = true;
        }
        out.push_str(groups[g]);
    }
    out
}

fn digit_by_digit(s: &str) -> String {
    s.chars().filter_map(|c| c.to_digit(10)).map(|d| DIGITS[d as usize]).collect()
}

/// 把阿拉伯數字改寫成中文讀法。
fn spell_numbers(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if !c.is_ascii_digit() {
            let previous = i > 0 && digit(i - 1);
            match c {
                '-' | '~' | '～' if previous && digit(i + 1) => out.push('到'),
                '-' if digit(i + 1) && !chars[..i].last().is_some_and(char::is_ascii_alphabetic) => out.push('負'),
                ':' | '：' if previous && digit(i + 1) => out.push('點'),
                other => out.push(other),
            }
            i += 1;
            continue;
        }
        // 整數部分，允許千分位逗號。
        let mut whole = String::new();
        while digit(i) || (chars.get(i) == Some(&',') && digit(i + 1) && digit(i + 2) && digit(i + 3)) {
            if chars[i] != ',' {
                whole.push(chars[i]);
            }
            i += 1;
        }
        let mut fraction = String::new();
        if chars.get(i) == Some(&'.') && digit(i + 1) {
            i += 1;
            while digit(i) {
                fraction.push(chars[i]);
                i += 1;
            }
        }
        let next = chars.get(i).copied();
        // 年份、電話號碼、過長的號碼逐字讀。
        let one_by_one = (whole.len() == 4 && next == Some('年'))
            || (whole.len() > 1 && whole.starts_with('0'))
            || whole.len() > 12;
        let mut spoken = match whole.parse::<u64>() {
            Ok(n) if !one_by_one => integer(n),
            _ => digit_by_digit(&whole),
        };
        if spoken == "二" && fraction.is_empty() && next.is_some_and(|n| "個次天位張件種部支條台臺本杯點".contains(n)) {
            spoken = "兩".into();
        }
        if !fraction.is_empty() {
            spoken.push('點');
            spoken.push_str(&digit_by_digit(&fraction));
        }
        if matches!(next, Some('%' | '％')) {
            out.push_str("百分之");
            i += 1;
        }
        out.push_str(&spoken);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_integers() {
        for (n, s) in [
            (0, "零"),
            (10, "十"),
            (15, "十五"),
            (110, "一百一十"),
            (1005, "一千零五"),
            (1299, "一千兩百九十九"),
            (10_010, "一萬零一十"),
            (100_000_000, "一億"),
            (120_000, "十二萬"),
        ] {
            assert_eq!(integer(n), s, "{n}");
        }
    }

    #[test]
    fn rewrites_numbers_in_text() {
        for (input, expected) in [
            ("售價 1,299 元", "售價 一千兩百九十九 元"),
            ("2026年成長 3.5%", "二零二六年成長 百分之三點五"),
            ("電話 0912", "電話 零九一二"),
            ("2個人等 3-5 天", "兩個人等 三到五 天"),
            ("氣溫 -2 度", "氣溫 負二 度"),
        ] {
            assert_eq!(spell_numbers(input), expected);
        }
    }

    #[test]
    fn encodes_words_letters_and_sentences() {
        let lexicon = "銀行 ㄧ ˊ ㄏ ㄤ ˊ\n行 ㄒ ㄧ ㄥ ˊ\n一 ㄧ ˉ\n二 ㄦ ˋ\n三 ㄙ ㄢ ˉ\n四 ㄙ ˋ\n五 ㄨ ˇ\n六 ㄌ ˋ\n七 ㄑ ˉ\n八 ㄅ ˉ\n";
        let tokens: String = "_ ， 。 ！ ？ ㄅ ㄈ ㄉ ㄌ ㄎ ㄏ ㄐ ㄑ ㄒ ㄙ ㄚ ㄛ ㄜ ㄝ ㄞ ㄟ ㄡ ㄢ ㄣ ㄤ ㄥ ㄦ ㄧ ㄨ ㄩ ˉ ˊ ˇ ˋ ˙"
            .split(' ')
            .enumerate()
            .map(|(i, t)| format!("{t} {i}\n"))
            .collect();
        let lexicon = Lexicon::new(lexicon, &tokens).unwrap();
        let lines = lexicon.encode("銀行。行！\n\n！！\nA");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].len(), 2);
        // 「銀行」整詞比對：ㄧˊㄏㄤˊ 加句號，每個代號之間夾 0。
        assert_eq!(lines[0][0].len(), 6 * 2 + 1);
        assert!(lines[0][0].iter().step_by(2).all(|&id| id == 0));
        assert_eq!(lines[1][0].len(), 2 * 2 + 1);
    }
}
