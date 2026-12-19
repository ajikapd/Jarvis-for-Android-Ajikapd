//! Текст → (нормализованный текст, фонемы) построчно: проверка разбора фраз.
//!   echo "Сейчас 23:34, сэр." | cargo run --release -p jarvis-tts --example phonemize
use std::io::BufRead;
use std::path::Path;

use jarvis_tts::ru::normalize::normalize;
use jarvis_tts::ru::sentence::Phonemizer;
use jarvis_tts::ru::stress::Accentor;

fn main() {
    let acc = Accentor::load(Path::new("models/g2p/accentor.bin")).unwrap();
    let ph = Phonemizer { accentor: &acc };
    for line in std::io::stdin().lock().lines() {
        let t = line.unwrap();
        println!("{}\t{}", normalize(&t), ph.sentences(&t).join(" ‖ "));
    }
}
