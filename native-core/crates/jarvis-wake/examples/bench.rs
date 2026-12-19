//! Сколько стоит каждая модель слова на шаг 80 мс.
use std::path::Path;
use std::time::Instant;
use jarvis_wake::*;
fn main() {
    let dir = Path::new("models/openwakeword");
    let m = WakeModels::load(dir, &dir.join("djarvis_v2.onnx")).unwrap();
    let (mel, emb, clf) = m.bench(200).unwrap();
    println!("на шаг 80 мс: mel {mel:.2} мс, эмбеддинг {emb:.2} мс, классификатор {clf:.2} мс; всего {:.2} мс = RTF {:.3}", mel+emb+clf, (mel+emb+clf)/80.0);
    let _ = Instant::now();
}
