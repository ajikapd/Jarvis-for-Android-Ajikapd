use std::time::Instant;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::infer::Factoid;
fn main() -> TractResult<()> {
    for f in ["decoder.onnx", "joiner.int8.onnx", "encoder.int8.onnx"] {
        let t = Instant::now();
        let mut m = tract_onnx::onnx().model_for_path(format!("models/asr/{f}"))?;
        for i in 0..m.input_outlets()?.len() {
            let fact = m.input_fact(i)?.clone();
            let dims: Vec<usize> = fact
                .shape
                .dims()
                .map(|d| d.concretize().and_then(|d| d.to_i64().ok()).map(|v| v as usize).unwrap_or(1))
                .collect();
            let dt = fact.datum_type.concretize().unwrap_or(f32::datum_type());
            m.set_input_fact(i, InferenceFact::dt_shape(dt, dims))?;
        }
        for i in 0..m.output_outlets()?.len() {
            m.set_output_fact(i, InferenceFact::default())?;
        }
        let p = m.into_optimized()?.into_runnable()?;
        println!("{f}: ok за {} мс, входов {}", t.elapsed().as_millis(), p.model().inputs.len());
    }
    Ok(())
}
