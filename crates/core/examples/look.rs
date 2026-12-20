//! Measures picture search: how often the right photo is among the first five for its caption, how
//! many of the first twelve pictures for a game's name show that game, and how long it takes.
//!
//! `cargo run --release --example look <runtime folder> <model folder> <test set with meta.json>`

use screenvault_core::vision::{length, product, Eyes, Look};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let eyes = Arc::new(Eyes::new(args[0].clone(), args[1].clone()));
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(args[2].join("meta.json"))?)?;
    let (photos, games) = (meta["coco"].as_array().unwrap(), meta["games"].as_array().unwrap());
    let t = Instant::now();
    eyes.prepare()?;
    println!("picture part loads in {:?}", t.elapsed());
    let (mut looks, mut time): (Vec<Vec<Look>>, _) = (Vec::new(), Duration::ZERO);
    for entry in photos.iter().chain(games) {
        let img = screenvault_core::imaging::decode(&args[2].join(entry["file"].as_str().unwrap()))?;
        let t = Instant::now();
        looks.push(eyes.describe(&img)?);
        time += t.elapsed();
    }
    println!("{:?} per picture on one core", time / looks.len() as u32);
    let t = Instant::now();
    eyes.warm_up();
    println!("word part loads in {:?}", t.elapsed());
    let t = Instant::now();
    let rank = |text: &str| -> Vec<usize> {
        let words = eyes.describe_words(text).unwrap();
        let score = |l: &Vec<Look>| l.iter().map(|l| product(l, &words) as f32 / length(l)).fold(f32::MIN, f32::max);
        let mut order: Vec<(f32, usize)> = looks.iter().map(score).zip(0..).collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        order.into_iter().map(|o| o.1).collect()
    };
    let place = |i: usize| rank(photos[i]["captions"][0].as_str().unwrap()).iter().position(|x| *x == i).unwrap();
    let places: Vec<usize> = (0..photos.len()).map(place).collect();
    let share = |n: usize| places.iter().filter(|p| **p < n).count() as f32 / places.len() as f32;
    println!("{:?} per search; right photo first: {:.3}, in first five: {:.3}", t.elapsed() / places.len() as u32, share(1), share(5));
    let mut names: Vec<&str> = games.iter().map(|g| g["game"].as_str().unwrap()).collect();
    names.dedup();
    names.sort();
    names.dedup();
    let right = |name: &&str| rank(name).iter().take(12).filter(|i| **i >= photos.len() && games[**i - photos.len()]["game"] == **name).count();
    println!("right game in first twelve: {:.3}", names.iter().map(right).sum::<usize>() as f32 / (12 * names.len()) as f32);
    Ok(())
}
