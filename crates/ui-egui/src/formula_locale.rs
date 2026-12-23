//! UI formula syntax boundary. Engine commands, control/API callers and XLSX keep English.
use crate::i18n::Language;
use gridcraft_engine::formula::{self, FormulaLocale, ParseError};
use gridcraft_engine::model::Workbook;

pub(crate) fn canonical(
    text: &str,
    locale: FormulaLocale,
    wb: &Workbook,
    sheet: usize,
    cell: gridcraft_engine::core::CellRef,
) -> Result<String, ParseError> {
    if let Some(stored) = wb.sheet(sheet).and_then(|sh| sh.cell(cell)).filter(|c| c.formula.is_some()).map(|c| c.input_text())
        && has_udf_prefix(&stored)
        && text == display(&stored, locale, wb, sheet)
    {
        return Ok(stored);
    }
    if locale == FormulaLocale::En || wb.sheet(sheet).is_some_and(|sh| wb.styles.get(sh.style_id(cell)).num_fmt.as_str() == "@") {
        return Ok(text.to_string());
    }
    if locale == FormulaLocale::Pt
        && let Some(value) = formula::ptbr_entry(text)
    {
        return Ok(value);
    }
    let body = text;
    let normalized = body.trim().replace(locale.decimal_separator(), ".");
    let number = normalized.strip_suffix('%').unwrap_or(&normalized);
    let is_number = number.parse::<f64>().is_ok_and(f64::is_finite);
    if !body.starts_with('=') && !is_number && gridcraft_engine::core::parse::starts_formula(body) {
        return Ok(canonical(&format!("={body}"), locale, wb, sheet, cell).unwrap_or_else(|_| format!("'{body}")));
    }
    if body.starts_with('=') {
        let known = |name: &str| wb.name(name, sheet).is_some() || wb.table(name).is_some();
        let expr = formula::parse_closing_parens(body, |text| formula::parse_input(text, locale, known));
        return Ok(format!("={}", formula::print(&expr?)));
    }
    if is_number {
        return Ok(normalized);
    }
    Ok(text.to_string())
}

pub(crate) fn entry_error(text: &str, error: &ParseError, locale: FormulaLocale, language: Language) -> String {
    if locale == FormulaLocale::En {
        return error.to_string();
    }
    let body = text.strip_prefix('=').unwrap_or(text);
    let pos = error.pos.min(body.len());
    let separator_position = unexpected_function_argument_start(body, pos, error, locale);
    let display_pos = separator_position.unwrap_or(pos);
    let prefix_chars = body.get(..display_pos).map_or(0, |prefix| prefix.chars().count());
    let equals = if text.starts_with('=') { 1 } else { 0 };
    let char_position = prefix_chars + equals + 1;
    let position = char_position.to_string();
    let template = if separator_position.is_some() && !text.contains(locale.list_separator()) {
        "There's a problem with this formula: “{formula}”. At character {position}, use “{separator}” between function arguments."
    } else {
        "There's a problem with this formula: “{formula}”. Check the formula near character {position}."
    };
    let separator = locale.list_separator().to_string();
    language.tr_fill(template, &[("formula", text), ("position", &position), ("separator", &separator)])
}

fn unexpected_function_argument_start(body: &str, pos: usize, error: &ParseError, locale: FormulaLocale) -> Option<usize> {
    if locale.decimal_separator() == locale.list_separator() {
        return None;
    }
    let found = error.msg.strip_prefix("expected `,` or `)`, found ")?;
    let tokens = formula::lexer::tokenize_locale(body, locale).ok()?;
    let current = tokens.iter().position(|token| token.start == pos)?;
    let offending = tokens[..current].iter().rev().find(|token| !matches!(token.tok, formula::lexer::Tok::Space))?;
    (matches!(offending.tok, formula::lexer::Tok::Number(_))
        && format!("{:?}", offending.tok) == found
        && body.get(offending.start..offending.end).is_some_and(|source| source.starts_with(locale.decimal_separator())))
    .then_some(offending.start)
}

pub(crate) fn display(text: &str, locale: FormulaLocale, wb: &Workbook, sheet: usize) -> String {
    if locale == FormulaLocale::En {
        return hide_udf_prefix(text, locale);
    }
    let Some(body) = text.strip_prefix('=') else { return text.to_string() };
    let shown = formula::parse(body)
        .and_then(|expr| formula::print_input(&expr, locale, |name| wb.name(name, sheet).is_some() || wb.table(name).is_some()))
        .map(|body| format!("={body}"))
        .unwrap_or_else(|_| text.to_string());
    hide_udf_prefix(&shown, locale)
}

/// What the editor starts from for a cell without a formula: pt-BR shows numbers and dates the
/// way it reads them back, so editing a date never swaps its day and month.
pub(crate) fn edit_text(wb: &Workbook, sheet: &gridcraft_engine::model::Sheet, at: gridcraft_engine::core::CellRef, locale: FormulaLocale) -> String {
    let text = gridcraft_engine::display::edit_text(wb, sheet, at);
    let is_number = sheet.cell(at).is_some_and(|c| matches!(c.value, gridcraft_engine::core::Value::Number(_)));
    if locale == FormulaLocale::Pt && is_number { formula::ptbr_edit_text(&text) } else { text }
}

const UDF_PREFIX: &str = "_xludf.";

fn has_udf_prefix(text: &str) -> bool {
    text.to_ascii_lowercase().contains(UDF_PREFIX)
}

fn hide_udf_prefix(text: &str, locale: FormulaLocale) -> String {
    let Some(body) = text.strip_prefix('=').filter(|b| has_udf_prefix(b)) else { return text.to_string() };
    let Ok(tokens) = formula::lexer::tokenize_locale(body, locale) else { return text.to_string() };
    let mut out = String::from("=");
    let mut from = 0;
    for t in tokens {
        if matches!(t.tok, formula::lexer::Tok::Func(_))
            && body.get(t.start..t.start + UDF_PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(UDF_PREFIX))
        {
            out.push_str(body.get(from..t.start).unwrap_or(""));
            from = t.start + UDF_PREFIX.len();
        }
    }
    out.push_str(body.get(from..).unwrap_or(""));
    out
}

pub(crate) fn signature(name: &str, locale: FormulaLocale, language: Language) -> Option<String> {
    let english = crate::formula_bar::function_signature(locale.canonical_name(name))?;
    let Some((head, args)) = split_signature(&english) else { return Some(english) };
    let separator = format!("{} ", locale.list_separator());
    let args = match args.iter().map(|arg| translate_argument(arg, language)).collect::<Option<Vec<_>>>() {
        Some(translated) => translated.join(&separator),
        None => args.join(&separator),
    };
    Some(format!("{}({args})", locale.function_name(head)))
}

pub(crate) fn description(name: &str, locale: FormulaLocale, language: Language) -> Option<String> {
    let english = crate::formula_bar::function_description(locale.canonical_name(name))?;
    Some(language.function_description(&english).map_or(english, str::to_string))
}

fn split_signature(signature: &str) -> Option<(&str, Vec<&str>)> {
    let (head, rest) = signature.split_once('(')?;
    let inner = rest.strip_suffix(')')?;
    Some((head, if inner.is_empty() { Vec::new() } else { inner.split(", ").collect() }))
}

fn argument_name(arg: &str) -> &str {
    let arg = arg.strip_prefix('[').unwrap_or(arg);
    let arg = arg.strip_suffix(']').unwrap_or(arg);
    arg.trim_end_matches(|c: char| c.is_ascii_digit())
}

fn translate_argument(arg: &str, language: Language) -> Option<String> {
    let name = argument_name(arg);
    if name == "..." {
        return Some(arg.to_string());
    }
    Some(arg.replacen(name, language.function_argument(name)?, 1))
}

pub(crate) fn completion_name<'a>(name: &'a str, locale: FormulaLocale, wb: &Workbook, sheet: usize) -> &'a str {
    let alias = locale.function_name(name);
    if wb.name(alias, sheet).is_some() || wb.table(alias).is_some() { name } else { alias }
}

pub(crate) fn display_template(text: &str, locale: FormulaLocale, wb: &Workbook, sheet: usize) -> String {
    if let Some(name) = text.strip_prefix('=').and_then(|s| s.strip_suffix('('))
        && !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
    {
        return format!("={}(", completion_name(name, locale, wb, sheet));
    }
    display(text, locale, wb, sheet)
}
