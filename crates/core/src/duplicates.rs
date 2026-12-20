//! Finding identical and similar images. Only reports them: deleting is always the user's decision.

use crate::db::Db;
use crate::error::Result;
use crate::library::Item;
use serde::Serialize;
use std::collections::HashMap;

/// Largest hash distance the search below can find exhaustively.
pub const MAX_DISTANCE: u32 = 7;
const MAX_GROUPS: usize = 500;

#[derive(Debug, Serialize)]
pub struct Group {
    /// True if the files are byte-for-byte identical.
    pub exact: bool,
    pub items: Vec<Item>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub groups: Vec<Group>,
    pub total_groups: usize,
    /// Space freed by keeping one image of each exact group.
    pub reclaimable_bytes: i64,
}

pub fn exact(db: &Db) -> Result<Report> {
    let (groups, reclaimable) = db.read(|c| {
        let mut stmt = c.prepare(
            "SELECT s.sha256, s.id, s.file_size FROM screenshots s
             WHERE s.sha256 IN (SELECT sha256 FROM screenshots GROUP BY sha256 HAVING count(*) > 1)
             ORDER BY s.sha256, s.captured_at, s.id",
        )?;
        let mut rows = stmt.query([])?;
        let mut groups: Vec<([u8; 32], Vec<i64>)> = Vec::new();
        let mut reclaimable = 0;
        while let Some(r) = rows.next()? {
            let sha: [u8; 32] = r.get(0)?;
            match groups.last_mut() {
                Some((last, ids)) if *last == sha => {
                    ids.push(r.get(1)?);
                    reclaimable += r.get::<_, i64>(2)?;
                }
                _ => groups.push((sha, vec![r.get(1)?])),
            }
        }
        Ok((groups.into_iter().map(|g| g.1).collect(), reclaimable))
    })?;
    report(db, groups, true, reclaimable)
}

struct Shot {
    id: i64,
    dct: u64,
    grad: u64,
    width: u32,
    height: u32,
    sha: [u8; 32],
}

/// Groups images within `distance` differing hash bits (0..=7) of each group's first image.
pub fn similar(db: &Db, distance: u32) -> Result<Report> {
    let shots: Vec<Shot> = db.read(|c| {
        let mut stmt = c.prepare(
            "SELECT id, perceptual_hash, difference_hash, width, height, sha256 FROM screenshots
             WHERE perceptual_hash IS NOT NULL ORDER BY captured_at, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Shot {
                id: r.get(0)?,
                dct: r.get::<_, i64>(1)? as u64,
                grad: r.get::<_, i64>(2)? as u64,
                width: r.get(3)?,
                height: r.get(4)?,
                sha: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    let groups = group_similar(&shots, distance.min(MAX_DISTANCE))
        .into_iter()
        // Groups made only of identical files already appear under exact duplicates.
        .filter(|g| g.iter().any(|&i| shots[i].sha != shots[g[0]].sha))
        .map(|g| g.into_iter().map(|i| shots[i].id).collect())
        .collect();
    report(db, groups, false, 0)
}

/// Hashes sorted by one of their 16-bit quarters. Flat arrays rather than a hash map: the search makes
/// tens of millions of lookups in a large library, and memory locality decides its speed.
struct Buckets {
    shift: usize,
    /// `entries[starts[k]..starts[k + 1]]` have quarter `k`.
    starts: Vec<u32>,
    entries: Vec<(u64, u32)>,
}

impl Buckets {
    fn new(distinct: &[(u64, Vec<usize>)], quarter: usize) -> Self {
        let shift = 16 * quarter;
        let key = |h: u64| (h >> shift) as u16 as usize;
        let mut entries: Vec<(u64, u32)> = distinct.iter().enumerate().map(|(i, d)| (d.0, i as u32)).collect();
        entries.sort_unstable_by_key(|e| (key(e.0), e.1));
        let mut starts = vec![0u32; (1 << 16) + 1];
        for e in &entries {
            starts[key(e.0) + 1] += 1;
        }
        for k in 1..starts.len() {
            starts[k] += starts[k - 1];
        }
        Self { shift, starts, entries }
    }
    fn key(&self, hash: u64) -> u16 {
        (hash >> self.shift) as u16
    }
    fn get(&self, key: u16) -> &[(u64, u32)] {
        &self.entries[self.starts[key as usize] as usize..self.starts[key as usize + 1] as usize]
    }
}

/// If two 64-bit hashes differ in at most 7 bits, then at least one of their four 16-bit quarters
/// differs in at most 1. Looking up each quarter and its 16 one-bit neighbours therefore finds
/// every match without comparing all pairs.
fn group_similar(shots: &[Shot], distance: u32) -> Vec<Vec<usize>> {
    // Work on distinct hashes so that thousands of blank images cost one comparison.
    let mut distinct: Vec<(u64, Vec<usize>)> = Vec::new();
    let mut seen: HashMap<u64, usize> = HashMap::new();
    for (i, s) in shots.iter().enumerate() {
        let slot = *seen.entry(s.dct).or_insert_with(|| {
            distinct.push((s.dct, Vec::new()));
            distinct.len() - 1
        });
        distinct[slot].1.push(i);
    }
    let buckets: Vec<Buckets> = (0..4).map(|q| Buckets::new(&distinct, q)).collect();
    let mut taken = vec![false; shots.len()];
    let mut groups = Vec::new();
    let mut near: Vec<u32> = Vec::new();
    for leader in 0..shots.len() {
        if taken[leader] {
            continue;
        }
        let a = &shots[leader];
        near.clear();
        for b in &buckets {
            let key = b.key(a.dct);
            for probe in std::iter::once(key).chain((0..16).map(|bit| key ^ (1 << bit))) {
                near.extend(b.get(probe).iter().filter(|e| (e.0 ^ a.dct).count_ones() <= distance).map(|e| e.1));
            }
        }
        near.sort_unstable();
        near.dedup();
        let mut group: Vec<usize> = near
            .iter()
            .flat_map(|&j| &distinct[j as usize].1)
            .copied()
            .filter(|&i| !taken[i] && alike(a, &shots[i], distance))
            .collect();
        if group.len() > 1 {
            group.sort_unstable();
            group.iter().for_each(|&i| taken[i] = true);
            groups.push(group);
        }
    }
    groups
}

fn alike(a: &Shot, b: &Shot, distance: u32) -> bool {
    let ratio = |s: &Shot| s.width as f32 / s.height.max(1) as f32;
    let (ra, rb) = (ratio(a), ratio(b));
    (ra - rb).abs() <= 0.05 * ra.max(rb) && (a.grad ^ b.grad).count_ones() <= distance * 2
}

fn report(db: &Db, mut groups: Vec<Vec<i64>>, exact: bool, reclaimable_bytes: i64) -> Result<Report> {
    groups.sort_by_key(|g| std::cmp::Reverse(g.iter().max().copied()));
    let total_groups = groups.len();
    groups.truncate(MAX_GROUPS);
    let groups = groups
        .into_iter()
        .map(|ids| Ok(Group { exact, items: crate::library::items(db, &ids)? }))
        .collect::<Result<_>>()?;
    Ok(Report { groups, total_groups, reclaimable_bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_search_agrees_with_comparing_every_pair() {
        let mut rng = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut shots = Vec::new();
        for n in 0..300i64 {
            let base = next();
            for copy in 0..3 {
                let mut dct = base;
                for _ in 0..copy * 4 {
                    dct ^= 1 << (next() % 64);
                }
                shots.push(Shot { id: n * 3 + copy, dct, grad: 0, width: 16, height: 9, sha: [0; 32] });
            }
        }
        for d in [0, 3, 5, 7] {
            let mut taken = vec![false; shots.len()];
            let mut want = Vec::new();
            for i in 0..shots.len() {
                if taken[i] {
                    continue;
                }
                let g: Vec<usize> = (0..shots.len())
                    .filter(|&j| !taken[j] && (shots[i].dct ^ shots[j].dct).count_ones() <= d)
                    .collect();
                if g.len() > 1 {
                    g.iter().for_each(|&j| taken[j] = true);
                    want.push(g);
                }
            }
            assert_eq!(group_similar(&shots, d), want, "distance {d}");
        }
    }
}
