use std::time::Instant;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::infer::Factoid;
fn main() -> TractResult<()> {
    let t = Instant::now();
    let mut m = tract_onnx::onnx().model_for_path(std::env::var("ENC").unwrap_or("models/asr/encoder.int8.onnx".into()))?;
    println!("разбор ONNX: {} мс", t.elapsed().as_millis());
    for i in 0..m.input_outlets()?.len() {
        let f = m.input_fact(i)?.clone();
        let dims: Vec<usize> = f.shape.dims().map(|d| d.concretize().and_then(|d| d.to_i64().ok()).map(|v| v as usize).unwrap_or(1)).collect();
        let dt = f.datum_type.concretize().unwrap_or(f32::datum_type());
        m.set_input_fact(i, InferenceFact::dt_shape(dt, dims))?;
    }
    for i in 0..m.output_outlets()?.len() { m.set_output_fact(i, InferenceFact::default())?; }
    let t = Instant::now();
    let typed = m.into_typed()?;
    println!("вывод типов: {} мс", t.elapsed().as_millis());
    let t = Instant::now();
    let d = typed.into_decluttered()?;
    println!("упрощение: {} мс", t.elapsed().as_millis());
    let t = Instant::now();
    let o = d.into_optimized()?;
    println!("оптимизация: {} мс, узлов {}", t.elapsed().as_millis(), o.nodes.len());
    Ok(())
}
