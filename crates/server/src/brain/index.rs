//! The word index of a brain: which passages have a word, and how often. Ranking is BM25; a score is how much of what was
//! asked the passage answers, from 0 to 1, so weak ones can be left out whatever the size of the brain.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, ensure};

use super::words;

/// one more of a word in a passage says less each time (K1: low, so finding all that was asked beats one word often), and a
/// long passage has every word more often (B)
const K1: f32 = 0.7;
const B: f32 = 0.6;
/// A long message is not about all of its words: eight that are found are enough for a full score.
const ENOUGH: usize = 8;

#[derive(Debug, Default, PartialEq)]
pub struct Index {
    /// sorted
    words: Vec<Box<str>>,
    /// the postings of word w are `starts[w]..starts[w + 1]`
    starts: Vec<u32>,
    docs: Vec<u32>,
    times: Vec<u8>,
    /// words in each passage
    lens: Vec<u32>,
    mean: f32,
}

/// What a passage says, and what it is called (its note and heading): a word there counts one more.
pub struct Doc<'a> {
    pub title: Cow<'a>,
    pub text: Cow<'a>,
}
type Cow<'a> = std::borrow::Cow<'a, str>;

/// How many threads work on a brain: half of the machine, the turns need the rest.
pub fn threads() -> usize {
    (std::thread::available_parallelism().map_or(2, usize::from) / 2).clamp(1, 8)
}

/// The words of some passages: (the words met, for each passage its (word, times)).
type Part = (HashMap<Box<str>, u32>, Vec<Vec<(u32, u32)>>);

fn count(docs: &[Doc], stop: &AtomicBool) -> Part {
    let mut ids: HashMap<Box<str>, u32> = HashMap::new();
    let rows = docs
        .iter()
        .map(|d| {
            let mut row: HashMap<u32, u32> = HashMap::new();
            if !stop.load(Ordering::Relaxed) {
                for t in [&d.title, &d.text] {
                    words::each(t, &mut |w| {
                        let id = match ids.get(w) {
                            Some(id) => *id,
                            None => {
                                let id = ids.len() as u32;
                                ids.insert(w.into(), id);
                                id
                            }
                        };
                        *row.entry(id).or_default() += 1;
                    });
                }
            }
            row.into_iter().collect()
        })
        .collect();
    (ids, rows)
}

impl Index {
    pub fn build(docs: &[Doc], stop: &AtomicBool) -> anyhow::Result<Self> {
        let parts: Vec<Part> = std::thread::scope(|s| {
            let each = docs.len().div_ceil(threads()).max(64);
            let work: Vec<_> = docs.chunks(each).map(|part| s.spawn(move || count(part, stop))).collect();
            work.into_iter().map(|w| w.join().map_err(|_| anyhow::anyhow!("counting the words failed"))).collect::<Result<_, _>>()
        })?;
        super::go_on(stop)?;
        let words: Vec<Box<str>> = parts.iter().flat_map(|p| p.0.keys()).collect::<BTreeSet<_>>().into_iter().cloned().collect();
        let mut by_word: Vec<Vec<(u32, u8)>> = vec![Vec::new(); words.len()];
        let mut lens = Vec::with_capacity(docs.len());
        for (ids, rows) in &parts {
            let mut now = vec![0usize; ids.len()];
            for (w, id) in ids {
                now[*id as usize] = words.binary_search(w).unwrap_or(0); // every word of a part is in `words`
            }
            for row in rows {
                let doc = lens.len() as u32;
                for (w, n) in row {
                    by_word[now[*w as usize]].push((doc, (*n).min(255) as u8));
                }
                lens.push(row.iter().map(|r| r.1).sum());
            }
        }
        let mut x = Index { words, starts: vec![0], lens, ..Default::default() };
        for list in by_word {
            for (d, n) in list {
                x.docs.push(d);
                x.times.push(n);
            }
            x.starts.push(x.docs.len() as u32);
        }
        x.mean = x.lens.iter().map(|l| *l as f32).sum::<f32>() / x.lens.len().max(1) as f32;
        Ok(x)
    }

    pub fn passages(&self) -> usize {
        self.lens.len()
    }
    pub fn word(&self, w: usize) -> &str {
        &self.words[w]
    }
    pub fn word_count(&self) -> usize {
        self.words.len()
    }
    /// the passages that have word `w`, with how often
    pub fn postings(&self, w: usize) -> impl Iterator<Item = (u32, u8)> + '_ {
        let r = self.starts[w] as usize..self.starts[w + 1] as usize;
        self.docs[r.clone()].iter().copied().zip(self.times[r].iter().copied())
    }
    pub fn spread(&self, w: usize) -> usize {
        (self.starts[w + 1] - self.starts[w]) as usize
    }
    /// How much a word says that `df` passages have.
    pub fn weight(&self, df: usize) -> f32 {
        let (n, df) = (self.passages() as f32, df.max(1) as f32);
        (1.0 + (n - df + 0.5).max(0.0) / (df + 0.5)).ln()
    }
    /// How much of a word's weight a passage gets that has it `times` times: 1 for once in a passage of middle length.
    pub fn share(&self, doc: u32, times: u8) -> f32 {
        let t = f32::from(times);
        t * (K1 + 1.0) / (t + K1 * (1.0 - B + B * self.lens[doc as usize] as f32 / self.mean.max(1.0)))
    }

    /// The words of the brain that a word of the question means: itself, longer ones that start with it, and the ones it
    /// starts with (deploy, deployment; ย้อน, ย้อนกลับ), those for a part.
    fn meant(&self, word: &str) -> Vec<(usize, f32)> {
        let mut out = Vec::new();
        let at = self.words.partition_point(|w| &**w < word);
        if self.words.get(at).is_some_and(|w| &**w == word) {
            out.push((at, 1.0));
        }
        let n = word.chars().count();
        let least = if word.is_ascii() { 4 } else { 3 };
        if n < least || word.bytes().all(|b| b.is_ascii_digit()) {
            return out;
        }
        let part = |short: usize, long: usize| short as f32 / long as f32 * 0.9;
        for (i, w) in self.words[at..].iter().enumerate().take(300).take_while(|(_, w)| w.starts_with(word)) {
            let m = w.chars().count();
            if m > n && n * 2 >= m {
                out.push((at + i, part(n, m)));
            }
        }
        for (m, (cut, _)) in word.char_indices().enumerate().skip(least.max(n.div_ceil(2))) {
            if let Ok(w) = self.words.binary_search_by(|w| (**w).cmp(&word[..cut])) {
                out.push((w, part(m, n)));
            }
        }
        out
    }

    /// The passages that answer the question best, best first: (passage, score from 0 to 1).
    pub fn search(&self, question: &str, k: usize) -> Vec<(u32, f32)> {
        let mut asked = words::list(question);
        asked.sort_unstable();
        asked.dedup();
        if asked.is_empty() || self.passages() == 0 {
            return Vec::new();
        }
        let (mut got, mut one) = (vec![0f32; self.passages()], vec![0f32; self.passages()]);
        let mut touched: Vec<u32> = Vec::new();
        let mut whole = 0f32;
        for w in &asked {
            let meant = self.meant(w);
            touched.clear();
            for (id, part) in &meant {
                for (d, times) in self.postings(*id) {
                    let v = part * self.share(d, times);
                    let o = &mut one[d as usize];
                    if *o == 0.0 {
                        touched.push(d);
                    }
                    *o = o.max(v);
                }
            }
            // a word the brain does not have counts as a rare one: a question about something else stays unanswered
            let df = meant.first().filter(|m| m.1 == 1.0).map_or(touched.len(), |m| self.spread(m.0));
            let weight = self.weight(df);
            whole += weight;
            for d in &touched {
                got[*d as usize] += weight * std::mem::take(&mut one[*d as usize]);
            }
        }
        if asked.len() > ENOUGH {
            whole *= ENOUGH as f32 / asked.len() as f32;
        }
        let mut best: Vec<(u32, f32)> = got.iter().enumerate().filter(|(_, v)| **v > 0.0).map(|(d, v)| (d as u32, *v)).collect();
        let order = |a: &(u32, f32), b: &(u32, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
        if best.len() > k {
            best.select_nth_unstable_by(k, order);
            best.truncate(k);
        }
        best.sort_unstable_by(order);
        // 1.0 = every word once in a middle passage; the curve keeps more of them under 1
        best.into_iter().map(|(d, v)| (d, 1.0 - (-1.1 * v / whole.max(f32::EPSILON)).exp())).collect()
    }

    const MARK: &'static [u8; 8] = b"purrwd01";

    /// The index as a file; `stamp` says which build it belongs to.
    pub fn to_bytes(&self, stamp: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + self.docs.len() * 5 + self.words.len() * 16);
        out.extend_from_slice(Self::MARK);
        out.extend_from_slice(&stamp.to_le_bytes());
        for n in [self.words.len(), self.docs.len(), self.lens.len()] {
            out.extend_from_slice(&(n as u32).to_le_bytes());
        }
        for list in [&self.starts, &self.docs, &self.lens] {
            list.iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
        }
        out.extend_from_slice(&self.times);
        for w in &self.words {
            out.push(w.len().min(255) as u8); // never longer: a word has at most 40 letters
            out.extend_from_slice(&w.as_bytes()[..w.len().min(255)]);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8], stamp: u64) -> anyhow::Result<Self> {
        let mut rest = bytes;
        let mut take = |n: usize| -> anyhow::Result<&[u8]> {
            let (a, b) = rest.split_at_checked(n).context("the word index is cut off")?;
            rest = b;
            Ok(a)
        };
        ensure!(take(8)? == Self::MARK, "not a word index of this version");
        ensure!(take(8)? == stamp.to_le_bytes(), "the word index is from another build");
        let numbers = |b: &[u8]| b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect::<Vec<u32>>();
        let head = numbers(take(12)?);
        let (words, posts, docs) = (head[0] as usize, head[1] as usize, head[2] as usize);
        let starts = numbers(take((words + 1) * 4)?);
        let list = numbers(take(posts * 4)?);
        let lens = numbers(take(docs * 4)?);
        let times = take(posts)?.to_vec();
        let mut names = Vec::with_capacity(words.min(bytes.len()));
        for _ in 0..words {
            let n = take(1)?[0] as usize;
            names.push(std::str::from_utf8(take(n)?)?.into());
        }
        // a damaged file must be an error here, not a panic in a search
        ensure!(starts.windows(2).all(|w| w[0] <= w[1]) && starts.last() == Some(&(posts as u32)), "the word index is damaged");
        ensure!(list.iter().all(|d| (*d as usize) < docs), "the word index is damaged");
        let mean = lens.iter().map(|l| *l as f32).sum::<f32>() / docs.max(1) as f32;
        Ok(Self { words: names, starts, docs: list, times, lens, mean })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(texts: &[&str]) -> Index {
        let docs: Vec<Doc> = texts.iter().map(|t| Doc { title: "".into(), text: (*t).into() }).collect();
        Index::build(&docs, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn a_file_gives_the_same_index_and_a_broken_one_is_an_error() {
        let x = index(&["the cat sleeps on the roof", "แมวนอนบนหลังคา", "deployment on Friday"]);
        let b = x.to_bytes(7);
        assert_eq!(Index::from_bytes(&b, 7).unwrap(), x);
        assert!(Index::from_bytes(&b, 8).is_err());
        for cut in 0..b.len() {
            assert!(Index::from_bytes(&b[..cut], 7).is_err(), "cut at {cut}");
        }
        for i in 16..b.len() {
            let mut c = b.clone();
            c[i] ^= 0xff;
            if let Ok(x) = Index::from_bytes(&c, 7) {
                x.search("cat roof แมว deploy", 5); // no panic
            }
        }
    }

    #[test]
    fn near_words_count_for_a_part() {
        let x = index(&["the deployment is slow", "we deploy on friday", "a cat"]);
        let hits = x.search("deploy", 5);
        assert_eq!(hits.iter().map(|h| h.0).collect::<Vec<_>>(), [1, 0]);
        assert!(hits[0].1 > hits[1].1);
        assert!(x.search("dep", 5).is_empty() && x.search("", 5).is_empty());
        assert!(Index::default().search("cat", 5).is_empty());
    }

    #[test]
    fn a_question_about_something_else_scores_low() {
        let x = index(&["the shop opens at nine", "the bank card is in the drawer", "bread is baked at six", "the shop closes at five"]);
        assert!(x.search("when does the shop open", 1)[0].1 > 0.5);
        assert!(x.search("quantum chromodynamics lattice simulation of the shop", 1)[0].1 < 0.25);
    }
}
