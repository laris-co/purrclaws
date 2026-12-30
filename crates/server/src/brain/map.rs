//! The map of a brain, from its word index: the nearest passages of each one (the edges), a place in space for each (near
//! ones close together), and the topics they form.

use std::sync::atomic::{AtomicBool, Ordering};

use super::index::{Index, threads};

/// links kept for each passage, and how many more the layout and the topics look at
pub const LINKS: usize = 4;
const NEAR: usize = 10;
/// a passage is compared by its most telling words
const TELLING: usize = 32;

/// The nearest passages of each one with their likeness (cosine of the weighted words), best first; at most [`NEAR`].
pub type Near = Vec<Vec<(u32, f32)>>;

pub fn near(x: &Index, stop: &AtomicBool) -> anyhow::Result<Near> {
    let n = x.passages();
    // the words of each passage, from the passages of each word
    let mut rows: Vec<Vec<(u32, f32)>> = vec![Vec::new(); n];
    let mut size = vec![0f32; n];
    for w in 0..x.word_count() {
        let weight = x.weight(x.spread(w));
        for (d, times) in x.postings(w) {
            let v = weight * x.share(d, times);
            size[d as usize] += v * v;
            rows[d as usize].push((w as u32, v));
        }
    }
    size.iter_mut().for_each(|s| *s = s.sqrt().max(f32::EPSILON));
    // a word half the brain uses links nothing, and it is what would make this slow
    let common = (n / 20).max(50);
    let size = &size;
    let mut out: Near = Vec::with_capacity(n);
    let each = n.div_ceil(threads()).max(32);
    std::thread::scope(|s| {
        let work: Vec<_> = rows
            .chunks_mut(each)
            .enumerate()
            .map(|(part, rows)| {
                s.spawn(move || {
                    let (mut sum, mut touched) = (vec![0f32; n], Vec::new());
                    let mut found = Vec::with_capacity(rows.len());
                    for (i, row) in rows.iter_mut().enumerate() {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let me = (part * each + i) as u32;
                        row.retain(|(w, _)| (2..=common).contains(&x.spread(*w as usize)));
                        row.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
                        for (w, mine) in row.iter().take(TELLING) {
                            let weight = x.weight(x.spread(*w as usize));
                            for (d, times) in x.postings(*w as usize) {
                                let o = &mut sum[d as usize];
                                if *o == 0.0 {
                                    touched.push(d);
                                }
                                *o += mine * weight * x.share(d, times);
                            }
                        }
                        let mut best: Vec<(u32, f32)> = touched
                            .drain(..)
                            .map(|d| (d, std::mem::take(&mut sum[d as usize]) / (size[me as usize] * size[d as usize])))
                            .filter(|(d, _)| *d != me)
                            .collect();
                        let order = |a: &(u32, f32), b: &(u32, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
                        if best.len() > NEAR {
                            best.select_nth_unstable_by(NEAR, order);
                            best.truncate(NEAR);
                        }
                        best.sort_unstable_by(order);
                        // a new list, not `best`: that one keeps the room of the thousands it had, for every passage
                        found.push(best.iter().map(|(d, like)| (*d, like.min(1.0))).collect());
                    }
                    found
                })
            })
            .collect();
        for w in work {
            out.extend(w.join().unwrap_or_default());
        }
    });
    super::go_on(stop)?;
    anyhow::ensure!(out.len() == n, "finding the nearest passages failed");
    Ok(out)
}

/// Small, fast and the same every time: the map of the same notes is the same map.
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// 0..1
    fn part(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// A place for each passage, about ±100: linked ones pull each other, others push (the idea of UMAP, on our own links).
/// Passages of one room start side by side.
pub fn places(near: &Near, room: &[u32], rooms: usize, stop: &AtomicBool) -> anyhow::Result<Vec<[f32; 3]>> {
    let n = near.len();
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let mut at: Vec<[f32; 3]> = room
        .iter()
        .map(|r| {
            // the rooms' middles, spread evenly over a ball
            let (i, all) = (*r as f32 + 0.5, rooms.max(1) as f32);
            let (y, turn) = (1.0 - 2.0 * i / all, i * 2.399_963);
            let flat = (1.0 - y * y).max(0.0).sqrt();
            [turn.cos() * flat, y, turn.sin() * flat].map(|c| c * 8.0 + (dice.part() - 0.5) * 6.0)
        })
        .collect();
    let rounds = if n < 2_000 { 300 } else { (600_000 / n).clamp(40, 200) };
    for round in 0..rounds {
        super::go_on(stop)?;
        let step = 1.0 - round as f32 / rounds as f32;
        for a in 0..n {
            let best = near[a].first().map_or(1.0, |b| b.1).max(f32::EPSILON);
            for (b, like) in &near[a] {
                if dice.part() > like / best {
                    continue;
                }
                let b = *b as usize;
                let (d, far) = apart(&at[a], &at[b]);
                let pull = -2.0 / (1.0 + far);
                for c in 0..3 {
                    let m = (pull * d[c]).clamp(-4.0, 4.0) * step;
                    at[a][c] += m;
                    at[b][c] -= m;
                }
                for _ in 0..4 {
                    let o = dice.below(n);
                    if o != a {
                        let (d, far) = apart(&at[a], &at[o]);
                        let push = 2.0 / ((0.01 + far) * (1.0 + far));
                        for c in 0..3 {
                            at[a][c] += (push * d[c]).clamp(-4.0, 4.0) * step;
                        }
                    }
                }
            }
        }
    }
    for c in 0..3 {
        let middle = at.iter().map(|p| p[c]).sum::<f32>() / n.max(1) as f32;
        at.iter_mut().for_each(|p| p[c] -= middle);
    }
    // a few that fly far out must not press the rest into a dot
    let mut reach: Vec<f32> = at.iter().map(|p| p.iter().fold(0f32, |m, c| m.max(c.abs()))).collect();
    reach.sort_unstable_by(f32::total_cmp);
    let edge = reach.get((n * 98 / 100).min(n.saturating_sub(1))).copied().unwrap_or(1.0).max(f32::EPSILON);
    at.iter_mut().for_each(|p| p.iter_mut().for_each(|c| *c = (*c * 100.0 / edge).clamp(-100.0, 100.0)));
    Ok(at)
}

fn apart(a: &[f32; 3], b: &[f32; 3]) -> ([f32; 3], f32) {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d, d.iter().map(|c| c * c).sum())
}

pub struct Topic {
    pub words: Vec<String>,
    pub passages: usize,
}

pub struct Topics {
    /// the biggest ones, the biggest first
    pub top: Vec<Topic>,
    pub count: usize,
    /// passages in no topic
    pub alone: usize,
}

/// Groups of passages that link mostly to each other.
pub fn topics(x: &Index, near: &Near) -> Topics {
    let n = near.len();
    let mut both: Near = vec![Vec::new(); n];
    for (a, list) in near.iter().enumerate() {
        // the links that are drawn, the strong ones much more than the weak: else one weak chain makes one group of all
        for (b, like) in list.iter().take(LINKS) {
            both[a].push((*b, like * like));
            both[*b as usize].push((a as u32, like * like));
        }
    }
    // each passage takes the group most of its neighbours have, a few times over
    let mut group: Vec<u32> = (0..n as u32).collect();
    for _ in 0..15 {
        let mut moved = 0;
        for a in 0..n {
            let mut votes: std::collections::BTreeMap<u32, f32> = Default::default();
            for (b, like) in &both[a] {
                *votes.entry(group[*b as usize]).or_default() += like;
            }
            let own = votes.get(&group[a]).copied().unwrap_or(0.0);
            if let Some((g, v)) = votes.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
                && v > own
            {
                group[a] = g;
                moved += 1;
            }
        }
        if moved * 200 < n {
            break;
        }
    }
    let mut sizes = vec![0usize; n];
    group.iter().for_each(|g| sizes[*g as usize] += 1);
    let least = (n / 80).clamp(3, 25);
    let mut order: Vec<usize> = (0..n).filter(|g| sizes[*g] >= least).collect();
    order.sort_by_key(|g| (std::cmp::Reverse(sizes[*g]), *g));
    let count = order.len();
    let alone = n - order.iter().map(|g| sizes[*g]).sum::<usize>();
    order.truncate(40);
    let mut slot = vec![usize::MAX; n];
    order.iter().enumerate().for_each(|(i, g)| slot[*g] = i);

    // the words of a topic: often in it, seldom outside
    let mut score: Vec<Vec<(f32, u32)>> = vec![Vec::new(); order.len()];
    let mut inside = vec![0u32; order.len()];
    for w in 0..x.word_count() {
        // numbers and ids (30m, ch19) name nothing
        if x.word(w).bytes().any(|b| b.is_ascii_digit()) {
            continue;
        }
        inside.fill(0);
        for (d, _) in x.postings(w) {
            if let Some(o) = inside.get_mut(slot[group[d as usize] as usize]) {
                *o += 1;
            }
        }
        for (t, k) in inside.iter().enumerate().filter(|(_, k)| **k >= 2) {
            score[t].push((*k as f32 / sizes[order[t]] as f32 * x.weight(x.spread(w)), w as u32));
        }
    }
    let named = score.into_iter().zip(&order).map(|(mut s, g)| {
        s.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        Topic { words: s.iter().take(10).map(|(_, w)| x.word(*w as usize).to_string()).collect(), passages: sizes[*g] }
    });
    Topics { top: named.filter(|t| !t.words.is_empty()).collect(), count, alone }
}

#[cfg(test)]
mod tests {
    use super::super::index::Doc;
    use super::*;

    #[test]
    fn two_subjects_are_two_groups_apart() {
        let mut texts = Vec::new();
        for i in 0..12 {
            texts.push(format!("bread dough oven flour bake loaf number{i}"));
            texts.push(format!("server deploy rollback release branch commit step{i}"));
        }
        let docs: Vec<Doc> = texts.iter().map(|t| Doc { title: "".into(), text: t.as_str().into() }).collect();
        let stop = AtomicBool::new(false);
        let x = Index::build(&docs, &stop).unwrap();
        let near = near(&x, &stop).unwrap();
        assert!(near.iter().enumerate().all(|(a, l)| !l.is_empty() && l.iter().all(|(b, c)| *b as usize % 2 == a % 2 && *c > 0.0)));
        let p = places(&near, &[0; 24], 1, &stop).unwrap();
        let mean = |same: bool| {
            let d: Vec<f32> = (0..24usize)
                .flat_map(|a| (0..a).map(move |b| (a, b)))
                .filter(|(a, b)| (a % 2 == b % 2) == same)
                .map(|(a, b)| apart(&p[a], &p[b]).1.sqrt())
                .collect();
            d.iter().sum::<f32>() / d.len() as f32
        };
        assert!(mean(true) * 2.0 < mean(false), "{} {}", mean(true), mean(false));
        assert!(p.iter().flatten().all(|c| c.abs() <= 100.0));
        let t = topics(&x, &near);
        assert_eq!((t.top.len(), t.count, t.alone), (2, 2, 0));
        assert!(t.top.iter().any(|t| t.words.contains(&"oven".to_string())));
        stop.store(true, Ordering::Relaxed);
        assert!(places(&near, &[0; 24], 1, &stop).is_err(), "a stopped build ends");
    }
}
