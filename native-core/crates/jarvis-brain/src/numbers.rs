//! Числа в речи: «сорок пять», «двух», «полтора», «7», «7,5». Точные формы слов (не начала:
//! «пятница» — не 5).

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Unit,     // 0…9
    Teen,     // 10…19
    Ten,      // 20…90
    Hundred,  // 100…900
    Thousand, // ×1000
    Half,     // полтора/полторы = 1,5
}

fn lexicon() -> &'static HashMap<&'static str, (f64, Kind)> {
    static L: OnceLock<HashMap<&'static str, (f64, Kind)>> = OnceLock::new();
    L.get_or_init(|| {
        use Kind::*;
        let mut m = HashMap::new();
        let mut add = |forms: &'static str, v: f64, k: Kind| {
            for f in forms.split(' ') {
                m.insert(f, (v, k));
            }
        };
        add("ноль нуля нулю нолем нулем", 0.0, Unit);
        add("один одна одно одну одного одной одному одним одном раз", 1.0, Unit);
        add("два две двух двум двумя", 2.0, Unit);
        add("три трех трем тремя", 3.0, Unit);
        add("четыре четырех четырем четырьмя", 4.0, Unit);
        add("пять пяти пятью", 5.0, Unit);
        add("шесть шести шестью", 6.0, Unit);
        add("семь семи семью", 7.0, Unit);
        add("восемь восьми восемью", 8.0, Unit);
        add("девять девяти девятью", 9.0, Unit);
        add("десять десяти десятью", 10.0, Teen);
        add("одиннадцать одиннадцати", 11.0, Teen);
        add("двенадцать двенадцати", 12.0, Teen);
        add("тринадцать тринадцати", 13.0, Teen);
        add("четырнадцать четырнадцати", 14.0, Teen);
        add("пятнадцать пятнадцати", 15.0, Teen);
        add("шестнадцать шестнадцати", 16.0, Teen);
        add("семнадцать семнадцати", 17.0, Teen);
        add("восемнадцать восемнадцати", 18.0, Teen);
        add("девятнадцать девятнадцати", 19.0, Teen);
        add("двадцать двадцати", 20.0, Ten);
        add("тридцать тридцати", 30.0, Ten);
        add("сорок сорока", 40.0, Ten);
        add("пятьдесят пятидесяти", 50.0, Ten);
        add("шестьдесят шестидесяти", 60.0, Ten);
        add("семьдесят семидесяти", 70.0, Ten);
        add("восемьдесят восьмидесяти", 80.0, Ten);
        add("девяносто девяноста", 90.0, Ten);
        add("сто ста", 100.0, Hundred);
        add("двести двухсот", 200.0, Hundred);
        add("триста трехсот", 300.0, Hundred);
        add("четыреста четырехсот", 400.0, Hundred);
        add("пятьсот пятисот", 500.0, Hundred);
        add("шестьсот шестисот", 600.0, Hundred);
        add("семьсот семисот", 700.0, Hundred);
        add("восемьсот восьмисот", 800.0, Hundred);
        add("девятьсот девятисот", 900.0, Hundred);
        add("тысяча тысячи тысячу тысяч", 1000.0, Thousand);
        add("полтора полторы полутора", 1.5, Half);
        m
    })
}

/// Число, начинающееся со слова `i`: (значение, сколько слов занято). Цифры: «7», «7,5», «7.5», «40%».
pub fn parse_at(words: &[String], i: usize) -> Option<(f64, usize)> {
    let w = words.get(i)?;
    let digits = w.trim_end_matches('%');
    if !digits.is_empty() && digits.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        if let Ok(v) = digits.replace(',', ".").parse::<f64>() {
            return Some((v, 1));
        }
    }
    let lex = lexicon();
    let (v0, k0) = *lex.get(w.as_str())?;
    // «раз» — только как «раз, два, три»; само по себе это не число.
    if w == "раз" {
        return None;
    }
    if k0 == Kind::Half {
        return Some((v0, 1));
    }
    // Составное: [сотни] [десятки] [единицы] [тысяча …].
    let mut total = 0.0;
    let mut part = 0.0;
    let mut j = i;
    let mut last: Option<Kind> = None;
    while let Some(w) = words.get(j) {
        let Some(&(v, k)) = lex.get(w.as_str()) else { break };
        if w == "раз" || k == Kind::Half {
            break;
        }
        let ok = match (last, k) {
            (None, _) => true,
            (Some(Kind::Hundred), Kind::Ten | Kind::Teen | Kind::Unit) => true,
            (Some(Kind::Ten), Kind::Unit) => true,
            (Some(Kind::Unit | Kind::Teen | Kind::Ten | Kind::Hundred), Kind::Thousand) => true,
            (Some(Kind::Thousand), Kind::Hundred | Kind::Ten | Kind::Teen | Kind::Unit) => true,
            _ => false,
        };
        if !ok {
            break;
        }
        if k == Kind::Thousand {
            total += if part == 0.0 { 1.0 } else { part } * 1000.0;
            part = 0.0;
        } else {
            part += v;
        }
        last = Some(k);
        j += 1;
    }
    Some((total + part, j - i))
}

/// Первое число в словах: (позиция, значение, длина).
pub fn find(words: &[String]) -> Option<(usize, f64, usize)> {
    (0..words.len()).find_map(|i| parse_at(words, i).map(|(v, n)| (i, v, n)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::words;

    fn num(s: &str) -> Option<f64> {
        find(&words(s)).map(|(_, v, _)| v)
    }

    #[test]
    fn numbers() {
        assert_eq!(num("пять минут"), Some(5.0));
        assert_eq!(num("через две минуты"), Some(2.0));
        assert_eq!(num("сорок пять процентов"), Some(45.0));
        assert_eq!(num("сто двадцать три"), Some(123.0));
        assert_eq!(num("две тысячи двадцать шесть"), Some(2026.0));
        assert_eq!(num("полтора часа"), Some(1.5));
        assert_eq!(num("на 7,5 минут"), Some(7.5));
        assert_eq!(num("громкость 40%"), Some(40.0));
        assert_eq!(num("трех часов"), Some(3.0));
        assert_eq!(num("в пятницу"), None);
        assert_eq!(num("еще раз"), None);
        // «двадцать пятнадцать» — два числа, не 35.
        assert_eq!(find(&words("двадцать пятнадцать")).map(|(_, v, n)| (v, n)), Some((20.0, 1)));
    }
}
