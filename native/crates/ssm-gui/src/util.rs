//! 표기 도우미 (옛 앱 main.ts 의 formatTokens·timeAgo·리셋 표기와 같은 규칙)

use chrono::{DateTime, Local, TimeZone};

/// 1.23M / 4.5k / 123
pub fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// 1,234
pub fn with_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn parse_time(s: &str) -> Option<DateTime<Local>> {
    if s.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Local)).or_else(|| {
        s.parse::<i64>().ok().and_then(|ms| Local.timestamp_millis_opt(ms).single())
    })
}

/// 방금 전 / N분 전 / N시간 전 / N일 전 / 2026. 11. 3.
pub fn time_ago(s: &str) -> String {
    let Some(t) = parse_time(s) else { return String::new() };
    let secs = (Local::now() - t).num_seconds().max(0);
    match secs {
        0..=59 => "방금 전".into(),
        60..=3599 => format!("{}분 전", secs / 60),
        3600..=86399 => format!("{}시간 전", secs / 3600),
        86400..=2_591_999 => format!("{}일 전", secs / 86400),
        _ => t.format("%Y. %-m. %-d.").to_string(),
    }
}

/// 리셋됨 / N분 후 리셋 / Nh Mm 후 리셋 / Nd Hh 후 리셋
pub fn reset_countdown(iso: Option<&str>) -> String {
    let Some(t) = iso.and_then(parse_time) else { return String::new() };
    let mins = (t - Local::now()).num_minutes();
    if mins <= 0 {
        return "리셋됨".into();
    }
    if mins < 60 {
        return format!("{mins}분 후 리셋");
    }
    let h = mins / 60;
    if h < 24 {
        return format!("{h}h {}m 후 리셋", mins % 60);
    }
    format!("{}d {}h 후 리셋", h / 24, h % 24)
}

/// HH:MM / 내일 HH:MM / M/D HH:MM
pub fn reset_clock(iso: Option<&str>) -> String {
    let Some(t) = iso.and_then(parse_time) else { return String::new() };
    let today = Local::now().date_naive();
    let d = t.date_naive();
    if d == today {
        t.format("%H:%M").to_string()
    } else if Some(d) == today.succ_opt() {
        format!("내일 {}", t.format("%H:%M"))
    } else {
        t.format("%-m/%-d %H:%M").to_string()
    }
}

pub fn clock(iso: Option<&str>) -> String {
    iso.and_then(parse_time).map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

/// 경로 마지막 조각
pub fn last_segment(path: &str) -> String {
    path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// 글자 수로 자르기
pub fn take_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// 한국어 가나다순 비교 (옛 앱 localeCompare(.., "ko") 근사).
/// ko 정렬은 기호 < 숫자 < 한글 < 한자 < 라틴 순 (CLDR ko: reorder Hang Hani), 같은 묶음 안은 대소문자 무시.
pub fn ko_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn class(c: char) -> u8 {
        match c {
            '0'..='9' => 1,
            '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' => 2,
            '\u{4E00}'..='\u{9FFF}' => 3,
            c if c.is_alphabetic() => 4,
            _ => 0,
        }
    }
    let key = |s: &str| -> Vec<(u8, char)> { s.chars().flat_map(|c| c.to_lowercase()).map(|c| (class(c), c)).collect() };
    key(a).cmp(&key(b)).then_with(|| a.cmp(b))
}

/// 첫 프롬프트에서 `<local-command-caveat>…</…>` 같은 태그 블록을 빼고 한 줄로
pub fn clean_prompt(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let name: String = after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
        if name.is_empty() {
            out.push('<');
            rest = after;
            continue;
        }
        let close = format!("</{name}>");
        rest = match after.find(&close) {
            Some(end) => &after[end + close.len()..],
            None => after.find('>').map(|i| &after[i + 1..]).unwrap_or(""),
        };
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 세션 표시 제목: 직접 붙인 제목 > 정리한 첫 프롬프트 > (내용 없음)
pub fn session_title(s: &ssm_core::SessionInfo) -> String {
    if !s.custom_title.is_empty() {
        return s.custom_title.clone();
    }
    if !s.ai_title.is_empty() {
        return s.ai_title.clone();
    }
    let c = clean_prompt(&s.first_prompt);
    if !c.is_empty() {
        return c;
    }
    let raw = s.first_prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if raw.is_empty() { "(내용 없음)".into() } else { raw }
}

/// 복사 토스트 문구: "12자 복사됨" / "3줄 · 120자 복사됨" (글자 수는 코드포인트 기준, 옛 앱과 같음)
pub fn copied_label(text: &str) -> String {
    let chars = text.chars().count();
    let lines = text.split('\n').count();
    if lines > 1 {
        format!("{lines}줄 · {chars}자 복사됨")
    } else {
        format!("{chars}자 복사됨")
    }
}

pub fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens() {
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(1500), "1.5k");
        assert_eq!(format_tokens(2_345_678), "2.35M");
        assert_eq!(with_commas(1234567), "1,234,567");
    }

    #[test]
    fn usage_errors() {
        assert_eq!(short_usage_error(r#"API 429 Too Many Requests: {"error":{"type":"rate_limit_error"}}"#), "조회 제한 · 잠시 후 다시");
        assert_eq!(short_usage_error("API 401: unauthorized"), "로그인 필요");
        assert_eq!(short_usage_error("뭔가 이상함"), "조회 실패");
    }

    #[test]
    fn prompt_cleaning() {
        assert_eq!(clean_prompt("<local-command-caveat>x y</local-command-caveat>  hello\nworld"), "hello world");
        assert_eq!(clean_prompt("a < b"), "a < b");
        assert_eq!(clean_prompt("<command-name>/clear</command-name>"), "");
    }

    #[test]
    fn segments() {
        assert_eq!(last_segment(r"C:\workspace\keencho"), "keencho");
        assert_eq!(last_segment("C:/a/b/"), "b");
    }

    #[test]
    fn ko_order() {
        let mut v = vec!["하", "가", "B", "a", "1x"];
        v.sort_by(|a, b| ko_cmp(a, b));
        assert_eq!(v, vec!["1x", "가", "하", "a", "B"]);
    }
}

/// 사용량 조회 오류를 한 줄로 (원문 JSON 대신)
pub fn short_usage_error(e: &str) -> String {
    if e.contains("429") || e.contains("rate_limit") {
        "조회 제한 · 잠시 후 다시".into()
    } else if e.contains("401") || e.contains("403") || e.contains("토큰") || e.to_lowercase().contains("token") {
        "로그인 필요".into()
    } else if e.contains("timed out") || e.contains("timeout") {
        "응답 없음".into()
    } else {
        "조회 실패".into()
    }
}
