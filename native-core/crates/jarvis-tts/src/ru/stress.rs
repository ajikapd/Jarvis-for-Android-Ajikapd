//! Ударения и «ё» в русских словах — перенос основной модели Silero Stress (MIT) на чистый Rust.
//!
//! Модель: мешок буквенных n-грамм (FastText: слово в `<…>`, n-граммы длиной 1…4, среднее их
//! векторов, иначе вектор UNK) → два маленьких классификатора (4 слоя с ReLU): номер ударной гласной
//! и номер «е», которая на деле «ё». Плюс словарь исключений. Веса — `models/g2p/accentor.bin`
//! (training/tools/export_accentor.py). Омографы («замок/замок») здесь не различаются — для них
//! отдельная модель (позже).

use std::collections::HashMap;
use std::path::Path;

use anyhow::{bail, Context, Result};

pub const VOWELS: &str = "аоуыэиеяёю";
/// Максимальная длина n-граммы в словаре модели (длиннее в словаре нет).
const MAX_NGRAM: usize = 4;

pub fn is_vowel(c: char) -> bool {
    VOWELS.contains(c)
}

struct Linear {
    out: usize,
    inp: usize,
    w: Vec<f32>,
    b: Vec<f32>,
}

struct Mlp(Vec<Linear>);

impl Mlp {
    fn forward(&self, x: &[f32]) -> Vec<f32> {
        let mut cur = x.to_vec();
        for (li, l) in self.0.iter().enumerate() {
            let mut y = l.b.clone();
            for (o, yo) in y.iter_mut().enumerate() {
                let row = &l.w[o * l.inp..(o + 1) * l.inp];
                *yo += row.iter().zip(&cur).map(|(a, b)| a * b).sum::<f32>();
            }
            if li + 1 < self.0.len() {
                y.iter_mut().for_each(|v| *v = v.max(0.0));
            }
            cur = y;
        }
        cur
    }
}

/// Решение модели для одного слова (позиции — номера символов в слове).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WordStress {
    /// Символ ударной гласной.
    pub stress: Option<usize>,
    /// Символ «е», которую надо читать как «ё».
    pub yo: Option<usize>,
}

pub struct Accentor {
    ngrams: HashMap<String, u32>,
    unk: u32,
    dim: usize,
    emb: Vec<f32>,
    stress_clf: Mlp,
    yo_clf: Mlp,
    exceptions: HashMap<String, (u16, i16)>,
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.p + n > self.b.len() {
            bail!("accentor.bin обрезан");
        }
        let s = &self.b[self.p..self.p + n];
        self.p += n;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }
    fn i16(&mut self) -> Result<i16> {
        Ok(i16::from_le_bytes(self.take(2)?.try_into()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn str(&mut self) -> Result<String> {
        let n = self.u16()? as usize;
        Ok(std::str::from_utf8(self.take(n)?)?.to_owned())
    }
    fn f32s(&mut self, n: usize) -> Result<Vec<f32>> {
        Ok(self.take(n * 4)?.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect())
    }
}

fn f16_to_f32(h: u16) -> f32 {
    let s = ((h >> 15) as u32) << 31;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x3ff) as u32;
    let bits = match (e, m) {
        (0, 0) => s,
        (0, _) => {
            // Денормализованное: нормализуем.
            let mut e = 127 - 15 + 1;
            let mut m = m;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            s | (e << 23) | ((m & 0x3ff) << 13)
        }
        (31, _) => s | 0x7f80_0000 | (m << 13),
        _ => s | ((e + 127 - 15) << 23) | (m << 13),
    };
    f32::from_bits(bits)
}

impl Accentor {
    pub fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).with_context(|| format!("{}", path.display()))?;
        Self::from_bytes(&data)
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        let mut r = Reader { b: data, p: 0 };
        if r.take(5)? != b"JACC1" {
            bail!("не accentor.bin");
        }
        let n = r.u32()? as usize;
        let dim = r.u32()? as usize;
        let mut ngrams = HashMap::with_capacity(n);
        for i in 0..n {
            ngrams.insert(r.str()?, i as u32);
        }
        let emb = r.take(n * dim * 2)?.chunks_exact(2).map(|c| f16_to_f32(u16::from_le_bytes([c[0], c[1]]))).collect();
        let mut clf = || -> Result<Mlp> {
            let layers = r.u32()? as usize;
            let mut v = Vec::with_capacity(layers);
            for _ in 0..layers {
                let out = r.u32()? as usize;
                let inp = r.u32()? as usize;
                let w = r.f32s(out * inp)?;
                let b = r.f32s(out)?;
                v.push(Linear { out, inp, w, b });
            }
            Ok(Mlp(v))
        };
        let stress_clf = clf()?;
        let yo_clf = clf()?;
        let ne = r.u32()? as usize;
        let mut exceptions = HashMap::with_capacity(ne);
        for _ in 0..ne {
            let w = r.str()?;
            let st = r.u16()?;
            let yo = r.i16()?;
            exceptions.insert(w, (st, yo));
        }
        let unk = *ngrams.get("UNK").context("нет UNK")?;
        let _ = stress_clf.0.last().map(|l| l.out);
        Ok(Self { ngrams, unk, dim, emb, stress_clf, yo_clf, exceptions })
    }

    fn embed(&self, word: &[char]) -> Vec<f32> {
        let mut wrapped = Vec::with_capacity(word.len() + 2);
        wrapped.push('<');
        wrapped.extend_from_slice(word);
        wrapped.push('>');
        let mut acc = vec![0f32; self.dim];
        let mut count = 0usize;
        let mut buf = String::new();
        for n in 1..=MAX_NGRAM.min(wrapped.len()) {
            for win in wrapped.windows(n) {
                buf.clear();
                buf.extend(win.iter());
                if let Some(&id) = self.ngrams.get(&buf) {
                    self.add(&mut acc, id);
                    count += 1;
                }
            }
        }
        if count == 0 {
            self.add(&mut acc, self.unk);
            count = 1;
        }
        acc.iter_mut().for_each(|v| *v /= count as f32);
        acc
    }

    fn add(&self, acc: &mut [f32], id: u32) {
        let row = &self.emb[id as usize * self.dim..(id as usize + 1) * self.dim];
        acc.iter_mut().zip(row).for_each(|(a, b)| *a += b);
    }

    /// Ударение и «ё» для слова (только строчные русские буквы, как после очистки).
    pub fn word(&self, word: &str) -> WordStress {
        let chars: Vec<char> = word.chars().collect();
        let vowel_pos: Vec<usize> = chars.iter().enumerate().filter(|(_, c)| is_vowel(**c)).map(|(i, _)| i).collect();
        if vowel_pos.is_empty() {
            return WordStress { stress: None, yo: None };
        }
        // «ё» уже написана — ударение на неё (на первую, если их несколько).
        if let Some(i) = chars.iter().position(|&c| c == 'ё') {
            return WordStress { stress: Some(i), yo: None };
        }
        if let Some(&(st, yo)) = self.exceptions.get(word) {
            // В словаре — позиция вставки «+» (то есть символ ударной гласной).
            return WordStress { stress: Some(st as usize), yo: (yo >= 0).then_some(yo as usize) };
        }
        let e = self.embed(&chars);
        let (si, sp) = argmax_softmax(&self.stress_clf.forward(&e));
        let (yi, yp) = argmax_softmax(&self.yo_clf.forward(&e));
        let predicted = vowel_pos.get(si).copied();
        let ye_pos: Vec<usize> = chars.iter().enumerate().filter(|(_, c)| **c == 'е').map(|(i, _)| i).collect();
        // «ё» ставим, только если она совпала с предсказанной ударной гласной (как в Silero:
        // сравнение — с позицией по argmax, без порога уверенности).
        let yo = (yp > 0.5 && yi > 0).then(|| ye_pos.get(yi - 1).copied()).flatten().filter(|p| Some(*p) == predicted);
        // В односложных словах ударение всегда на единственную гласную.
        let stress = if vowel_pos.len() == 1 { Some(vowel_pos[0]) } else { predicted.filter(|_| sp > 0.5) };
        WordStress { stress, yo }
    }

    /// Предложение → то же предложение с «+» перед ударными гласными и восстановленной «ё».
    /// Слова с уже поставленным «+» не трогаются.
    pub fn accentuate(&self, sentence: &str) -> String {
        let mut out = String::with_capacity(sentence.len() + 16);
        let mut word = String::new();
        let flush = |word: &mut String, out: &mut String| {
            if word.is_empty() {
                return;
            }
            out.push_str(&self.accentuate_word(word));
            word.clear();
        };
        for c in sentence.chars() {
            if c.is_alphabetic() || c == '+' {
                word.push(c);
            } else {
                flush(&mut word, &mut out);
                out.push(c);
            }
        }
        flush(&mut word, &mut out);
        out
    }

    fn accentuate_word(&self, raw: &str) -> String {
        if raw.contains('+') {
            return raw.to_owned();
        }
        let lower: String = raw.to_lowercase();
        // Только кириллица (латиницу, цифры не трогаем).
        if !lower.chars().all(|c| ('а'..='я').contains(&c) || c == 'ё') {
            return raw.to_owned();
        }
        let ws = self.word(&lower);
        let mut res = String::with_capacity(raw.len() + 2);
        for (i, c) in raw.chars().enumerate() {
            if Some(i) == ws.stress {
                res.push('+');
            }
            if Some(i) == ws.yo {
                res.push(if c.is_uppercase() { 'Ё' } else { 'ё' });
            } else {
                res.push(c);
            }
        }
        res
    }
}

fn argmax_softmax(logits: &[f32]) -> (usize, f32) {
    let max = logits.iter().cloned().fold(f32::MIN, f32::max);
    let sum: f32 = logits.iter().map(|v| (v - max).exp()).sum();
    let (i, v) = logits.iter().enumerate().fold((0, f32::MIN), |a, (i, &v)| if v > a.1 { (i, v) } else { a });
    (i, (v - max).exp() / sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Option<Accentor> {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/g2p/accentor.bin");
        p.exists().then(|| Accentor::load(&p).unwrap())
    }

    #[test]
    fn f16() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert!((f16_to_f32(0x3555) - 0.33325).abs() < 1e-4);
    }

    #[test]
    fn matches_python_reference() {
        let Some(m) = model() else { return };
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/g2p/accentor.bin.check.tsv");
        let Ok(check) = std::fs::read_to_string(p) else { return };
        let (mut ok, mut all) = (0, 0);
        let mut bad = Vec::new();
        for line in check.lines() {
            let Some((w, want)) = line.split_once('\t') else { continue };
            all += 1;
            let got = m.accentuate(w);
            if got == want {
                ok += 1;
            } else if bad.len() < 10 {
                bad.push(format!("{w}: {got} ≠ {want}"));
            }
        }
        assert!(ok == all, "{ok}/{all}: {bad:?}");
    }

    #[test]
    fn sentence() {
        let Some(m) = model() else { return };
        assert_eq!(m.accentuate("Добрый вечер, сэр."), "Д+обрый в+ечер, с+эр.");
        assert_eq!(m.accentuate("Всё уже готово"), "Вс+ё уж+е гот+ово");
    }
}
