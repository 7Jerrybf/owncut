//! SRT 字幕讀寫。

use anyhow::{Result, bail};

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

fn parse_time(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let mut parts = s.split(':').rev();
    let sec: f64 = parts.next()?.parse().ok()?;
    let min: f64 = parts.next()?.parse().ok()?;
    let hour: f64 = parts.next().map_or(Some(0.0), |h| h.parse().ok())?;
    Some(hour * 3600.0 + min * 60.0 + sec)
}

fn format_time(t: f64) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

pub fn parse(input: &str) -> Result<Vec<Segment>> {
    let input = input.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut out = Vec::new();
    let mut lines = input.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((a, b)) = line.split_once("-->") else { continue };
        // 結束時間後方可能帶有定位資訊。
        let b = b.split_whitespace().next().unwrap_or("");
        let (Some(start), Some(end)) = (parse_time(a), parse_time(b)) else {
            bail!("無法解析時間：{line}");
        };
        let mut text = Vec::new();
        while let Some(l) = lines.peek() {
            if l.trim().is_empty() {
                break;
            }
            text.push(l.trim().to_string());
            lines.next();
        }
        let text = text.join("\n");
        if !text.is_empty() && end > start {
            out.push(Segment { start, end, text });
        }
    }
    Ok(out)
}

pub fn write(segments: &[Segment]) -> String {
    segments
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}\n{} --> {}\n{}\n\n", i + 1, format_time(s.start), format_time(s.end), s.text))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let segs = vec![
            Segment { start: 0.5, end: 2.0, text: "你好".into() },
            Segment { start: 3661.25, end: 3662.0, text: "兩行\n字幕".into() },
        ];
        assert_eq!(parse(&write(&segs)).unwrap(), segs);
    }

    #[test]
    fn tolerates_bom_and_crlf() {
        let s = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,000 X1:0\r\nhi\r\n";
        assert_eq!(parse(s).unwrap()[0].text, "hi");
    }
}
