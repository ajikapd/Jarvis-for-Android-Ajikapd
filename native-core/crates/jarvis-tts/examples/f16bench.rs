//! Декодер Piper в f32 и f16: время и расхождение (на одном и том же «латенте»).
use std::time::Instant;
use tract_onnx::prelude::*;
fn plan(t: usize, half: bool) -> TractResult<Arc<TypedRunnableModel>> {
    let mut m = tract_onnx::onnx().model_for_path("models/tts/piper_dec.onnx")?;
    m.set_input_fact(0, InferenceFact::dt_shape(f32::datum_type(), &[1, 192, t]))?;
    m.set_input_fact(1, InferenceFact::dt_shape(f32::datum_type(), &[1, 1, t]))?;
    for i in 0..m.output_outlets()?.len() { m.set_output_fact(i, InferenceFact::default())?; }
    let mut typed = m.into_typed()?.into_decluttered()?;
    if half { typed = tract_onnx::tract_core::transform::get_transform("f32_to_f16")?.unwrap().transform_into(typed)?; }
    typed.into_optimized()?.into_runnable()
}
fn main() -> TractResult<()> {
    let t = 224usize;
    let mut z = vec![0f32; 192 * t];
    for c in 0..192 { for k in 0..t { z[c * t + k] = ((k as f32) * (0.05 + c as f32 * 0.003)).sin() * 0.8; } }
    let zt = tract_ndarray::Array3::from_shape_vec((1, 192, t), z)?.into_tensor();
    let mt = tract_ndarray::Array3::<f32>::ones((1, 1, t)).into_tensor();
    let mut outs = vec![];
    for half in [false, true] {
        let p = plan(t, half)?;
        let (zi, mi) = if half { (zt.cast_to::<f16>()?.into_owned(), mt.cast_to::<f16>()?.into_owned()) } else { (zt.clone(), mt.clone()) };
        p.run(tvec!(zi.clone().into(), mi.clone().into()))?;
        let t0 = Instant::now();
        let mut o = None;
        for _ in 0..3 { o = Some(p.run(tvec!(zi.clone().into(), mi.clone().into()))?); }
        let ms = t0.elapsed().as_millis() / 3;
        let o = o.unwrap()[0].clone().into_tensor().cast_to::<f32>()?.into_owned();
        let v: Vec<f32> = o.to_plain_array_view::<f32>()?.iter().copied().collect();
        println!("{}: {ms} мс на {t} кадров ({:.2} с звука)", if half { "f16" } else { "f32" }, t as f64 * 256.0 / 22050.0);
        outs.push(v);
    }
    let e: f32 = outs[0].iter().zip(&outs[1]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    let rms = (outs[0].iter().map(|a| a * a).sum::<f32>() / outs[0].len() as f32).sqrt();
    let d = (outs[0].iter().zip(&outs[1]).map(|(a, b)| (a - b) * (a - b)).sum::<f32>() / outs[0].len() as f32).sqrt();
    println!("расхождение f16: макс {e:.4}, ошибка/сигнал {:.4}", d / rms);
    Ok(())
}
