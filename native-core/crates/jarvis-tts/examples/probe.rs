use std::time::Instant;
use tract_onnx::prelude::*;
fn main() -> TractResult<()> {
    // декодер: z_p [1,192,T], y_mask [1,1,T], T — символ
    let t = Instant::now();
    let mut m = tract_onnx::onnx().model_for_path("models/tts/piper_dec.onnx")?;
    let s = m.symbols.sym("T");
    m.set_input_fact(0, InferenceFact::dt_shape(f32::datum_type(), &[TDim::from(1), TDim::from(192), TDim::from(s.clone())]))?;
    m.set_input_fact(1, InferenceFact::dt_shape(f32::datum_type(), &[TDim::from(1), TDim::from(1), TDim::from(s)]))?;
    for i in 0..m.output_outlets()?.len() { m.set_output_fact(i, InferenceFact::default())?; }
    let dec = m.into_optimized()?.into_runnable()?;
    println!("декодер: {} мс", t.elapsed().as_millis());
    let tlen = 100;
    let t = Instant::now();
    let out = dec.run(tvec!(Tensor::zero::<f32>(&[1, 192, tlen])?.into(), tract_ndarray::Array3::<f32>::ones((1, 1, tlen)).into_tensor().into()))?;
    println!("декодер на {tlen} кадров ({:.2} с звука): {} мс, выход {:?}", tlen as f64 * 256.0 / 22050.0, t.elapsed().as_millis(), out[0].shape());
    // энкодер: символ P
    let t = Instant::now();
    let mut m = tract_onnx::onnx().model_for_path("models/tts/piper_enc.onnx")?;
    let p = std::env::var("P").ok().and_then(|v| v.parse::<usize>().ok());
    let pd: TDim = match p { Some(v) => v.into(), None => m.symbols.sym("P").into() };
    m.set_input_fact(0, InferenceFact::dt_shape(i64::datum_type(), &[TDim::from(1), pd]))?;
    m.set_input_fact(1, InferenceFact::dt_shape(i64::datum_type(), &[1]))?;
    m.set_input_fact(2, InferenceFact::dt_shape(f32::datum_type(), &[3]))?;
    for i in 0..m.output_outlets()?.len() { m.set_output_fact(i, InferenceFact::default())?; }
    let enc = m.into_optimized()?.into_runnable()?;
    println!("энкодер: {} мс", t.elapsed().as_millis());
    let _ = enc;
    Ok(())
}
