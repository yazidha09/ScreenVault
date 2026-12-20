//! Measures writing GIFs of pictures full of movement: `cargo run --release --example gif [width height]`

use screenvault_core::animation::GifWriter;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let size: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let (w, h) = if let [w, h] = size[..] { (w, h) } else { (1280, 720) };
    let path = std::env::temp_dir().join("screenvault-bench.gif");
    for (name, noise) in [("smooth", 0u32), ("noisy", 0x0f0f0f)] {
        let mut random = 1u32;
        let mut picture = |n: usize| -> Vec<u32> {
            (0..w * h)
                .map(|i| {
                    let (x, y) = ((i % w + n * 20) as u32, (i / w + n * 7) as u32);
                    random ^= random << 13;
                    random ^= random >> 17;
                    random ^= random << 5;
                    let (r, g, b) = ((x * x / 2800 + y * y / 3600) & 255, (x / 3 + y / 5) & 255, ((x ^ y) & 255) / 2 + 60);
                    let c = r << 16 | g << 8 | b;
                    c.wrapping_add(random & noise) & 0xff_ffff
                })
                .collect()
        };
        let pictures: Vec<_> = (0..20).map(&mut picture).collect();
        let mut gif = GifWriter::create(&path, w as u16, h as u16)?;
        let t = Instant::now();
        for (n, p) in pictures.iter().enumerate() {
            gif.add(p, n as u64 * 66)?;
        }
        gif.finish(pictures.len() as u64 * 66)?;
        let ms = t.elapsed().as_secs_f32() * 1000.0 / pictures.len() as f32;
        println!("{name}: {ms:.0} ms per picture ({:.1} a second), {:.1} MB for {} pictures", 1000.0 / ms, std::fs::metadata(&path)?.len() as f32 / 1e6, pictures.len());
    }
    std::fs::remove_file(path)?;
    Ok(())
}
