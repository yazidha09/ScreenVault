//! Prints the text recognised in an image: `cargo run --example ocr -- file.png [language]`
fn main() -> screenvault_core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (lang, files) = match args.split_last() {
        Some((l, f)) if !f.is_empty() && !l.contains('.') => (l.as_str(), f),
        _ => ("", &args[..]),
    };
    let engine = screenvault_core::ocr::open(lang)?;
    for f in files {
        let img = screenvault_core::imaging::decode(f.as_ref())?;
        let t = std::time::Instant::now();
        let text = engine.recognize(&img)?;
        println!("--- {f} ({:?})\n{text}", t.elapsed());
    }
    Ok(())
}
