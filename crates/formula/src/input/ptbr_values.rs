//! Brazilian Portuguese constant entry (`1.234,56`, `23/12/2026`, `VERDADEIRO`), converted to
//! the canonical syntax the engine reads, and back for the cell editor.

/// The canonical text for a pt-BR constant, or `None` to leave the entry as typed.
/// An impossible day/month date gets an apostrophe so it is never re-read as month/day.
pub fn ptbr_entry(text: &str) -> Option<String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("VERDADEIRO") {
        return Some("TRUE".into());
    }
    if t.eq_ignore_ascii_case("FALSO") {
        return Some("FALSE".into());
    }
    grouped_number(t).or_else(|| date(t))
}

/// Editor text of a constant number or date cell, in pt-BR.
pub fn ptbr_edit_text(text: &str) -> String {
    let (head, time) = text.split_once(' ').map_or((text, None), |(a, b)| (a, Some(b)));
    let parts: Vec<&str> = head.split('/').collect();
    if let [m, d, y] = parts[..] {
        let date = format!("{d}/{m}/{y}");
        return time.map_or(date.clone(), |t| format!("{date} {t}"));
    }
    text.replace('.', ",")
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// `-1.234.567,89%` -> `-1234567.89%`. Only numbers with `.` grouping; `1234,5` is already handled.
fn grouped_number(t: &str) -> Option<String> {
    let (body, percent) = t.strip_suffix('%').map_or((t, ""), |b| (b, "%"));
    let (sign, body) = match body.as_bytes().first() {
        Some(b'+' | b'-') => body.split_at(1),
        _ => ("", body),
    };
    let (int, frac) = body.split_once(',').map_or((body, None), |(a, b)| (a, Some(b)));
    let mut groups = int.split('.');
    let first = groups.next()?;
    let rest: Vec<&str> = groups.collect();
    let grouped = digits(first)
        && first.len() <= 3
        && !first.starts_with('0')
        && !rest.is_empty()
        && rest.iter().all(|g| g.len() == 3 && digits(g));
    if !grouped || !frac.is_none_or(digits) {
        return None;
    }
    let frac = frac.map(|f| format!(".{f}")).unwrap_or_default();
    Some(format!("{sign}{first}{}{frac}{percent}", rest.concat()))
}

/// `d/m`, `d/m/yy` or `d/m/yyyy` -> `yyyy-mm-dd`.
fn date(t: &str) -> Option<String> {
    let parts: Vec<&str> = t.split('/').collect();
    let (d, m, y) = match parts[..] {
        [d, m] => (d, m, None),
        [d, m, y] => (d, m, Some(y)),
        _ => return None,
    };
    if !(digits(d) && d.len() <= 2 && digits(m) && m.len() <= 2) {
        return None;
    }
    let year: i64 = match y {
        None => gridcraft_core::parse::current_year(),
        Some(y) if digits(y) && y.len() == 4 => y.parse().ok()?,
        Some(y) if digits(y) && y.len() == 2 => {
            let short: i64 = y.parse().ok()?;
            short + if short < 30 { 2000 } else { 1900 }
        }
        Some(_) => return None,
    };
    let (day, month): (u32, u32) = (d.parse().ok()?, m.parse().ok()?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u32::from(leap),
        _ => 0,
    };
    if day == 0 || day > last || !(1900..=9999).contains(&year) {
        return Some(format!("'{	}".replace('\t', t)));
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}
