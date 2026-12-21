//! Measures GIFs of raw pictures:
//! `cargo run --release --example gif -- <file.rgb> <width> <height> <pictures a second> <out.gif> [megabytes]`
//! The file holds one picture after the other, three bytes per pixel, as `ffmpeg -pix_fmt rgb24` writes them.

use screenvault_core::animation::GifWriter;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (w, h, fps): (usize, usize, u64) = (args[1].parse()?, args[2].parse()?, args[3].parse()?);
    let raw = std::fs::read(&args[0])?;
    let pictures: Vec<Vec<u32>> = raw
        .chunks_exact(w * h * 3)
        .map(|p| p.as_chunks::<3>().0.iter().map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect())
        .collect();
    let t = Instant::now();
    let mut gif = GifWriter::create(args[4].as_ref(), w as u16, h as u16)?;
    for (n, p) in pictures.iter().enumerate() {
        gif.add(p, n as u64 * 1000 / fps)?;
    }
    gif.finish(pictures.len() as u64 * 1000 / fps)?;
    let ms = t.elapsed().as_secs_f32() * 1000.0 / pictures.len() as f32;
    println!("{:.2} MB, {ms:.0} ms per picture", std::fs::metadata(&args[4])?.len() as f32 / 1e6);
    if let Some(most) = args.get(5) {
        let t = Instant::now();
        screenvault_core::animation::fit(args[4].as_ref(), (most.parse::<f32>()? * 1e6) as u64, &|_| true)?;
        println!("  made to fit {most} MB: {:.2} MB in {:.1} s", std::fs::metadata(&args[4])?.len() as f32 / 1e6, t.elapsed().as_secs_f32());
    }
    Ok(())
}
