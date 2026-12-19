//! Совпадает ли синтез кусками (окно + контекст) с цельным? Сравнение по звуку.
use tract_onnx::prelude::*;
fn plan(t: usize) -> TractResult<Arc<TypedRunnableModel>> {
    let mut m = tract_onnx::onnx().model_for_path("models/tts/piper_dec.onnx")?;
    m.set_input_fact(0, InferenceFact::dt_shape(f32::datum_type(), &[1, 192, t]))?;
    m.set_input_fact(1, InferenceFact::dt_shape(f32::datum_type(), &[1, 1, t]))?;
    for i in 0..m.output_outlets()?.len() { m.set_output_fact(i, InferenceFact::default())?; }
    m.into_optimized()?.into_runnable()
}
fn main() -> TractResult<()> {
    let total = 300usize;
    // гладкий «латент»: синусы разных частот по каналам
    let mut z = vec![0f32; 192 * total];
    for c in 0..192 { for t in 0..total { z[c * total + t] = ((t as f32) * (0.05 + c as f32 * 0.003)).sin() * 0.8; } }
    let full = plan(total)?.run(tvec!(tract_ndarray::Array3::from_shape_vec((1,192,total), z.clone())?.into_tensor().into(), tract_ndarray::Array3::<f32>::ones((1,1,total)).into_tensor().into()))?;
    let full: Vec<f32> = full[0].to_plain_array_view::<f32>()?.iter().copied().collect();
    for ctx in [8usize, 16, 32, 48] {
        let step = 96;
        let win = step + 2 * ctx;
        let p = plan(win)?;
        let mut out = vec![0f32; total * 256];
        let mut s = 0;
        while s < total {
            let mut zz = vec![0f32; 192 * win];
            let mut mask = vec![0f32; win];
            for k in 0..win {
                let t = s as isize + k as isize - ctx as isize;
                if t >= 0 && (t as usize) < total { mask[k] = 1.0; for c in 0..192 { zz[c * win + k] = z[c * total + t as usize]; } }
            }
            let o = p.run(tvec!(tract_ndarray::Array3::from_shape_vec((1,192,win), zz)?.into_tensor().into(), tract_ndarray::Array3::from_shape_vec((1,1,win), mask)?.into_tensor().into()))?;
            let o: Vec<f32> = o[0].to_plain_array_view::<f32>()?.iter().copied().collect();
            let n = step.min(total - s);
            out[s * 256..(s + n) * 256].copy_from_slice(&o[ctx * 256..(ctx + n) * 256]);
            s += step;
        }
        let err: f32 = full.iter().zip(&out).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        let rms: f32 = (full.iter().map(|a| a * a).sum::<f32>() / full.len() as f32).sqrt();
        let diff: f32 = (full.iter().zip(&out).map(|(a, b)| (a - b) * (a - b)).sum::<f32>() / full.len() as f32).sqrt();
        println!("контекст {ctx:2} кадров: макс. расхождение {err:.4}, ошибка/сигнал {:.4}", diff / rms);
        let per: Vec<String> = (0..total / 25).map(|k| { let a = k * 25 * 256; let b = a + 25 * 256; let e: f32 = full[a..b].iter().zip(&out[a..b]).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max); format!("{e:.3}") }).collect();
        println!("   по 25 кадров: {}", per.join(" "));
    }
    Ok(())
}
