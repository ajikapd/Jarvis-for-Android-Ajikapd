use std::time::Instant;
use tract_onnx::prelude::*;
fn run(fixed: Option<usize>, tlen: usize) -> TractResult<()> {
    let mut m = tract_onnx::onnx().model_for_path("models/tts/piper_dec.onnx")?;
    let t: TDim = match fixed { Some(v) => v.into(), None => m.symbols.sym("T").into() };
    m.set_input_fact(0, InferenceFact::dt_shape(f32::datum_type(), vec![1.into(), 192.into(), t.clone()]))?;
    m.set_input_fact(1, InferenceFact::dt_shape(f32::datum_type(), vec![1.into(), 1.into(), t]))?;
    for i in 0..m.output_outlets()?.len() { m.set_output_fact(i, InferenceFact::default())?; }
    let t0 = Instant::now();
    let p = m.into_optimized()?.into_runnable()?;
    let comp = t0.elapsed().as_millis();
    let z = Tensor::zero::<f32>(&[1, 192, tlen])?;
    let mask = tract_ndarray::Array3::<f32>::ones((1, 1, tlen)).into_tensor();
    p.run(tvec!(z.clone().into(), mask.clone().into()))?;
    let t0 = Instant::now();
    for _ in 0..3 { p.run(tvec!(z.clone().into(), mask.clone().into()))?; }
    println!("{:?}: сборка {comp} мс, прогон {} мс на {tlen} кадров", fixed, t0.elapsed().as_millis() / 3);
    Ok(())
}
fn main() -> TractResult<()> {
    let n: usize = std::env::var("THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    if n > 1 { tract_linalg::multithread::set_default_executor(tract_linalg::multithread::Executor::multithread(n)); }
    println!("потоков: {n}");
    run(None, 210)?;
    run(Some(210), 210)?;
    run(Some(256), 256)?;
    Ok(())
}
