//! Finding screenshots by what they show: keeps every picture's description in memory and compares
//! them all with the words searched for.

use crate::db::lock;
use crate::error::Result;
use crate::vision::{self, Eyes, Look, DIMENSIONS};
use rusqlite::Connection;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// Least agreement between words and picture. Measured on 420 photos and game screenshots: true
/// matches score 0.08 in the middle, and 99% of the others stay below 0.053.
const LEAST: f32 = 0.055;
/// Share of the best match's score that others must reach.
const NEAR_BEST: f32 = 0.6;
/// Made-up words agree a little with everything; a real match stands out from the rest of the library.
const ABOVE_REST: f32 = 0.05;
/// ... unless nearly the whole library shows the same thing.
const HIGHEST_REST: f32 = 0.03;

pub struct Pictures {
    pub eyes: Arc<Eyes>,
    enabled: AtomicBool,
    /// Searches are written in French: their words are put into English, which the model knows.
    french: AtomicBool,
    index: Mutex<Index>,
    /// Descriptions of the latest searches: typing goes back and forth, and paging repeats them.
    recent: Mutex<VecDeque<(String, Arc<Look>)>>,
}

#[derive(Default)]
struct Index {
    db_version: Option<u64>,
    last: i64,
    owners: Vec<i64>,
    lengths: Vec<f32>,
    looks: Vec<i8>,
}

impl Index {
    fn refresh(&mut self, c: &Connection, db_version: u64) -> Result<()> {
        if self.db_version == Some(db_version) {
            return Ok(());
        }
        self.append(c)?;
        let count: i64 = c.prepare_cached("SELECT count(*) FROM looks")?.query_row([], |r| r.get(0))?;
        if count as usize != self.owners.len() {
            *self = Self::default(); // something was deleted
            self.append(c)?;
        }
        self.db_version = Some(db_version);
        Ok(())
    }

    fn append(&mut self, c: &Connection) -> Result<()> {
        let mut stmt = c.prepare_cached("SELECT id, screenshot_id, vector FROM looks WHERE id > ?1 ORDER BY id")?;
        let mut rows = stmt.query([self.last])?;
        while let Some(r) = rows.next()? {
            self.last = r.get(0)?;
            let bytes = r.get_ref(2)?.as_blob().unwrap_or_default();
            let start = self.looks.len();
            self.looks.extend(bytes.iter().take(DIMENSIONS).map(|b| *b as i8));
            self.looks.resize(start + DIMENSIONS, 0); // a damaged row matches nothing
            self.lengths.push(vision::length(&self.looks[start..]).max(1.0));
            self.owners.push(r.get(1)?);
        }
        Ok(())
    }

    /// Screenshots that show what `words` describes, best first.
    fn find(&self, words: &Look) -> Vec<i64> {
        let length = vision::length(words).max(1.0);
        let scores: Vec<f32> = self
            .looks
            .as_chunks::<DIMENSIONS>()
            .0
            .iter()
            .zip(&self.lengths)
            .map(|(look, l)| vision::product(look, words) as f32 / (l * length))
            .collect();
        let Some(best) = scores.iter().copied().reduce(f32::max) else { return Vec::new() };
        let mut sorted = scores.clone();
        let quarter = sorted.len() / 4;
        let rest = *sorted.select_nth_unstable_by(quarter, f32::total_cmp).1;
        let least = LEAST.max(best * NEAR_BEST).max(rest.min(HIGHEST_REST) + ABOVE_REST);
        // Of a long picture, the part that fits best counts.
        let mut found: HashMap<i64, f32> = HashMap::new();
        for (score, owner) in scores.iter().zip(&self.owners).filter(|(s, _)| **s >= least) {
            let s = found.entry(*owner).or_insert(*score);
            *s = s.max(*score);
        }
        let mut found: Vec<(i64, f32)> = found.into_iter().collect();
        found.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
        found.into_iter().map(|f| f.0).collect()
    }
}

impl Pictures {
    pub fn new(eyes: Eyes) -> Self {
        Self {
            eyes: Arc::new(eyes),
            enabled: AtomicBool::new(true),
            french: AtomicBool::new(false),
            index: Mutex::default(),
            recent: Mutex::default(),
        }
    }

    /// Forgets what can be loaded again.
    pub fn rest(&self) {
        *lock(&self.index) = Index::default();
        lock(&self.recent).clear();
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Relaxed);
    }

    pub fn set_french(&self, on: bool) {
        self.french.store(on, Relaxed);
    }

    /// Switched on, and the model is there.
    pub fn is_active(&self) -> bool {
        self.enabled.load(Relaxed) && self.eyes.is_ready()
    }

    /// Best first. Empty if picture search is off; also if it fails, as the text search still works.
    pub fn find(&self, c: &Connection, db_version: u64, text: &str) -> Result<Vec<i64>> {
        if !self.is_active() {
            return Ok(Vec::new());
        }
        let key = text.trim().to_lowercase();
        let key = if self.french.load(Relaxed) { crate::french::to_english(&key) } else { key };
        // One letter describes nothing.
        if key.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
            return Ok(Vec::new());
        }
        let mut index = lock(&self.index);
        index.refresh(c, db_version)?;
        if index.owners.is_empty() {
            return Ok(Vec::new());
        }
        let known = lock(&self.recent).iter().find(|r| r.0 == key).map(|r| r.1.clone());
        let words = match known {
            Some(w) => w,
            None => match self.eyes.describe_words(&key) {
                Ok(look) => {
                    let look = Arc::new(look);
                    let mut recent = lock(&self.recent);
                    recent.push_front((key, look.clone()));
                    recent.truncate(32);
                    look
                }
                Err(e) => {
                    eprintln!("{e}");
                    return Ok(Vec::new());
                }
            },
        };
        Ok(index.find(&words))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A description pointing mostly along one axis.
    fn look(axis: usize, strength: i8) -> Look {
        let mut v: Look = (0..DIMENSIONS).map(|i| if i % 7 == 0 { 20 } else { -3 }).collect();
        v[axis] = strength;
        v
    }

    #[test]
    fn only_pictures_that_stand_out_are_found() {
        let mut index = Index::default();
        let mut add = |owner, v: &Look| {
            index.owners.push(owner);
            index.lengths.push(vision::length(v));
            index.looks.extend(v);
        };
        for owner in 1..=40 {
            let mut v = vec![0i8; DIMENSIONS];
            v[owner as usize] = 100;
            add(owner, &v);
        }
        // Screenshot 50 is long; only its second part shows it.
        add(50, &(0..DIMENSIONS).map(|i| if i == 60 { 100 } else { 0 }).collect());
        add(50, &look(500, 127));
        add(51, &look(500, 60));
        let words: Look = (0..DIMENSIONS).map(|i| if i == 500 { 127 } else { 0 }).collect();
        assert_eq!(index.find(&words), [50]);
        // Nothing agrees with this one.
        assert!(index.find(&(0..DIMENSIONS).map(|i| if i == 700 { 127 } else { 0 }).collect()).len() <= 2);
        assert!(Index::default().find(&words).is_empty());
    }
}
