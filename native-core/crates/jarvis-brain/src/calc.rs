//! Счёт без интернета: «двести тридцать умножить на семь», «15 процентов от 2000», «12 в квадрате».
//! Срабатывает только когда вся фраза — выражение (числа и действия), иначе фраза идёт дальше.

use crate::numbers::parse_at;
use crate::text::words;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    Square,
    PercentOf,
}

const LEAD: &[&str] = &[
    "посчитай", "подсчитай", "вычисли", "сосчитай", "реши", "скажи", "сколько", "будет", "это", "а", "пожалуйста", "джарвис",
];

/// Значение выражения или `None`, если фраза — не вычисление.
pub fn evaluate(text: &str) -> Option<f64> {
    // Знаки, которые нормализация текста выбросила бы: «7*8», «12 / 4», «5+5».
    let mut t = String::with_capacity(text.len() + 16);
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '+' => t.push_str(" плюс "),
            '*' | '×' => t.push_str(" умножить на "),
            '/' | '÷' => t.push_str(" разделить на "),
            '−' => t.push_str(" минус "),
            '-' if i > 0 && chars[..i].iter().rev().find(|c| !c.is_whitespace()).is_some_and(|p| p.is_ascii_digit()) => t.push_str(" минус "),
            _ => t.push(c),
        }
    }
    let ws = words(&t);
    let mut i = 0;
    while i < ws.len() && LEAD.contains(&ws[i].as_str()) {
        i += 1;
    }
    let ws: Vec<String> = ws[i..].iter().filter(|w| !matches!(w.as_str(), "равно" | "будет" | "сэр" | "пожалуйста")).cloned().collect();
    let toks = tokenize(&ws)?;
    if !toks.iter().any(|t| !matches!(t, Tok::Num(_))) {
        return None;
    }
    let v = compute(&toks)?;
    v.is_finite().then_some(v)
}

/// Ответ голосом: «Получается 1610, сэр.»
pub fn answer(text: &str) -> Option<String> {
    evaluate(text).map(|v| format!("Получается {}, сэр.", format_num(v)))
}

fn tokenize(ws: &[String]) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < ws.len() {
        let w = ws[i].as_str();
        let next = ws.get(i + 1).map(String::as_str);
        let (tok, used) = match w {
            "плюс" | "прибавить" | "сложить" => (Tok::Op('+'), 1),
            "минус" | "отнять" | "вычесть" => (Tok::Op('-'), 1),
            "умножить" | "умножь" | "помножить" | "умноженное" | "умножено" => (Tok::Op('*'), if next == Some("на") { 2 } else { 1 }),
            "разделить" | "раздели" | "поделить" | "подели" | "делить" | "деленное" | "разделенное" => {
                (Tok::Op('/'), if next == Some("на") { 2 } else { 1 })
            }
            "x" | "х" if matches!(out.last(), Some(Tok::Num(_))) => (Tok::Op('*'), 1),
            "в" if next == Some("квадрате") => (Tok::Square, 2),
            "процентов" | "процента" | "процент" if next == Some("от") => (Tok::PercentOf, 2),
            _ => {
                let (v, n) = parse_at(ws, i)?;
                // «2 тысячи» цифрой и словом
                let (v, n) = match ws.get(i + n).map(String::as_str) {
                    Some("тысяча" | "тысячи" | "тысяч" | "тысячу") if n == 1 && w.chars().next().is_some_and(|c| c.is_ascii_digit()) => (v * 1000.0, n + 1),
                    Some("миллион" | "миллиона" | "миллионов") => (v * 1_000_000.0, n + 1),
                    _ => (v, n),
                };
                (Tok::Num(v), n)
            }
        };
        out.push(tok);
        i += used;
    }
    Some(out)
}

fn compute(toks: &[Tok]) -> Option<f64> {
    // Постфиксы и «X процентов от Y».
    let mut flat: Vec<Tok> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        match toks[i] {
            Tok::Square => match flat.pop()? {
                Tok::Num(v) => flat.push(Tok::Num(v * v)),
                _ => return None,
            },
            Tok::PercentOf => {
                let Tok::Num(p) = flat.pop()? else { return None };
                let Tok::Num(base) = *toks.get(i + 1)? else { return None };
                flat.push(Tok::Num(base * p / 100.0));
                i += 1;
            }
            t => flat.push(t),
        }
        i += 1;
    }
    if flat.len() % 2 == 0 {
        return None;
    }
    // Сначала × ÷, потом + −.
    let mut terms: Vec<Tok> = vec![flat[0]];
    let mut j = 1;
    while j < flat.len() {
        let (Tok::Op(op), Tok::Num(rhs)) = (flat[j], flat[j + 1]) else { return None };
        if op == '*' || op == '/' {
            let Some(Tok::Num(lhs)) = terms.pop() else { return None };
            if op == '/' && rhs == 0.0 {
                return None;
            }
            terms.push(Tok::Num(if op == '*' { lhs * rhs } else { lhs / rhs }));
        } else {
            terms.push(flat[j]);
            terms.push(flat[j + 1]);
        }
        j += 2;
    }
    let Tok::Num(mut acc) = terms[0] else { return None };
    let mut k = 1;
    while k < terms.len() {
        let (Tok::Op(op), Tok::Num(rhs)) = (terms[k], terms[k + 1]) else { return None };
        acc = if op == '+' { acc + rhs } else { acc - rhs };
        k += 2;
    }
    Some(acc)
}

fn format_num(v: f64) -> String {
    let r = (v * 10_000.0).round() / 10_000.0;
    if r.fract() == 0.0 && r.abs() < 1e15 {
        format!("{}", r as i64)
    } else {
        format!("{r}").replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_digits() {
        assert_eq!(evaluate("посчитай двести тридцать умножить на семь"), Some(1610.0));
        assert_eq!(evaluate("два плюс три умножить на четыре"), Some(14.0));
        assert_eq!(evaluate("сколько будет пятнадцать процентов от двух тысяч"), Some(300.0));
        assert_eq!(evaluate("двенадцать в квадрате"), Some(144.0));
        assert_eq!(evaluate("7*8"), Some(56.0));
        assert_eq!(evaluate("12,5 разделить на 4"), Some(3.125));
        assert_eq!(evaluate("100 - 25"), Some(75.0));
        assert_eq!(answer("12,5 разделить на 4").as_deref(), Some("Получается 3,125, сэр."));
    }

    #[test]
    fn not_math() {
        for t in ["включи громкость на пять", "сколько времени", "поставь таймер на пять минут", "минус", "пять", "пять разделить на ноль", "громкость на сорок процентов"] {
            assert_eq!(evaluate(t), None, "{t}");
        }
    }
}
