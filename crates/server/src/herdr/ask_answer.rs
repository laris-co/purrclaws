//! Answers the question a pane waits at ([`super::ask_menu`] reads it). Every step is seen on the screen before the next
//! one, and the key that decides is pressed only when the pane shows what the person chose: nobody says what they did not
//! choose.
//!
//! What the keys do was tried on the real programs. Claude Code 2.1.358: Space ticks a box, and in the line for words of
//! one's own it is a space; that box is ticked while words are in it; ctrl+u takes out one line of them as they are
//! wrapped, not all; a prompt that counts down does not hear an Enter that comes 100 ms after another key (200 ms is
//! enough). omp 19.9.0 does the same with Space and ctrl+u, sends a question with Enter from any of its lines, and hears no
//! Enter in the first 500 ms of an approval. thClaws 0.162.0 reads a line.

use std::time::Duration;

use async_trait::async_trait;

use super::ask_menu::{AskMenu, AskOption, Keys, same_ask, way_to};
use crate::http::Fail;

/// A pane, as far as an answer needs it.
#[async_trait]
pub trait AskPane: Send + Sync {
    /// the question it shows now
    async fn menu(&self) -> Option<AskMenu>;
    async fn press(&self, keys: &[&str]) -> Result<(), Fail>;
    /// type words, without Enter
    async fn words(&self, words: &str) -> Result<(), Fail>;
    /// type a line and press Enter, at once
    async fn line(&self, words: &str) -> Result<(), Fail>;
    /// Is a form still on the screen, though the keys are no longer with it?
    async fn has_form(&self) -> bool {
        false
    }
}

/// What a person chose.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    /// one choice. On a question with several answers: this one alone
    pub choose: Option<f64>,
    /// a question with several answers: all that shall be ticked when it is sent, and no others
    pub several: Option<Vec<f64>>,
    /// words for the choice that takes them
    pub text: Option<String>,
}

impl Answer {
    fn words(&self) -> Option<&str> {
        self.text.as_deref().map(str::trim).filter(|t| !t.is_empty())
    }
}

/// A pane gets this many looks to draw what a key did.
const LOOKS: usize = 12;
/// So many pauses lie between the last other key and Enter.
const REST: u32 = 3;
/// The same for omp's approval, counted from the moment we first saw it.
const REST_BOX: u32 = 5;
/// The ms between two looks at a real pane.
pub const PAUSE: Duration = Duration::from_millis(100);

fn gone(why: &str) -> Fail {
    Fail::conflict(why)
}

/// The numbers to pick on this question, in its order; refused (400) when the answer does not fit it.
pub fn picks_of(menu: &AskMenu, a: &Answer) -> Result<Vec<usize>, Fail> {
    let refuse = |why: String| Err(Fail::bad(why));
    let asked = match (&a.several, a.choose) {
        (Some(_), Some(_)) => return refuse("send choose or several, not both".into()),
        (Some(_), _) if !menu.sends => return refuse("this menu takes one answer: send choose".into()),
        (Some(s), _) => s.clone(),
        (None, c) => c.into_iter().collect(),
    };
    if asked.is_empty() {
        return refuse("no choice (none) on this menu".into());
    }
    let has = |n: usize| asked.contains(&(n as f64));
    if let Some(n) = asked.iter().find(|n| !menu.options.iter().any(|o| o.n as f64 == **n)) {
        return refuse(format!("no choice {n} on this menu"));
    }
    let own = menu.options.iter().find(|o| o.text);
    match (own, a.words()) {
        (None, Some(_)) => return refuse("no choice on this menu takes words".into()),
        (Some(o), Some(_)) if !has(o.n) => return refuse(format!("the words are for choice {}, which was not chosen", o.n)),
        (Some(o), None) if has(o.n) && o.on != Some(true) => return refuse(format!("choice {} takes words: send them as text", o.n)),
        _ => {}
    }
    Ok(menu.options.iter().map(|o| o.n).filter(|n| has(*n)).collect())
}

/// The keys that empty the line for words of one's own, wherever the cursor is in them.
fn wipe(words: &str) -> Vec<&'static str> {
    let lines = 2 + words.chars().count().div_ceil(20) + words.split('\n').count();
    [vec!["ctrl+k"; lines], vec!["ctrl+u"; lines]].concat()
}

type Fits<'a> = Box<dyn Fn(&AskMenu) -> bool + Send + Sync + 'a>;

/// Press the answer into the pane; the numbers that were picked. `menu` is what the pane showed a moment ago, `pause` the
/// time between two looks at it.
pub async fn answer(pane: &dyn AskPane, menu: &AskMenu, a: &Answer, pause: Duration) -> Result<Vec<usize>, Fail> {
    let picks = picks_of(menu, a)?;
    let one = Answering { pane, menu, words: a.words(), picks: &picks, pause };
    match &menu.keys {
        Keys::Line { words, .. } => {
            // the question that stands there this very moment, and nothing typed before it
            one.seen(&|_| true).await?;
            pane.press(&["ctrl+u"]).await?;
            // a line break would end the answer in the middle
            let said = match one.words {
                Some(w) => w.split_whitespace().collect::<Vec<_>>().join(" "),
                None => picks.first().and_then(|n| words.get(n - 1)).copied().unwrap_or_default().to_string(),
            };
            pane.line(&said).await?;
        }
        keys => {
            let chosen = if menu.sends { one.tick().await? } else { one.pick().await? };
            let there = if menu.sends { menu.options.len() + 1 } else { picks[0] };
            let rest = match keys {
                Keys::Box { .. } => REST_BOX,
                _ if one.words.is_some() || menu.cursor != there => REST,
                _ => 0,
            };
            tokio::time::sleep(pause * rest).await;
            one.seen(&chosen).await?;
            pane.press(&["Enter"]).await?;
        }
    }
    // it is sent when the pane does not ask it any more; so nobody who looks next sees a question that has its answer
    for _ in 0..LOOKS {
        tokio::time::sleep(pause).await;
        if pane.menu().await.is_none_or(|now| !same_ask(menu, &now)) {
            return Ok(picks);
        }
    }
    Err(gone("the pane still asks the same"))
}

/// Say no to the question, or leave it.
pub async fn cancel(pane: &dyn AskPane, menu: &AskMenu, pause: Duration) -> Result<(), Fail> {
    if let Keys::Line { no, .. } = &menu.keys {
        if pane.menu().await.is_none_or(|now| !same_ask(menu, &now)) {
            return Err(gone("the pane asks something else by now: nothing was sent"));
        }
        pane.press(&["ctrl+u"]).await?;
        return pane.line(no).await;
    }
    pane.press(&["esc"]).await?;
    // omp's form: the first Esc only takes the keys to the line below it, the second one ends the form
    tokio::time::sleep(pause * REST).await;
    if pane.has_form().await && pane.menu().await.is_none() {
        pane.press(&["esc"]).await?;
    }
    Ok(())
}

struct Answering<'a> {
    pane: &'a dyn AskPane,
    menu: &'a AskMenu,
    words: Option<&'a str>,
    picks: &'a [usize],
    pause: Duration,
}

impl<'a> Answering<'a> {
    /// The question as it stands, once it is as it should be.
    async fn seen(&self, fits: &(dyn Fn(&AskMenu) -> bool + Send + Sync)) -> Result<AskMenu, Fail> {
        for i in 0..LOOKS {
            if i > 0 {
                tokio::time::sleep(self.pause).await;
            }
            let Some(now) = self.pane.menu().await else { continue };
            if !same_ask(self.menu, &now) {
                return Err(gone("the pane asks something else by now: nothing was sent"));
            }
            if fits(&now) {
                return Ok(now);
            }
        }
        Err(gone("the pane does not show the answer: nothing was sent"))
    }

    /// The cursor on line n; the line that sends is one after the last choice.
    async fn go(&self, from: &AskMenu, n: usize) -> Result<AskMenu, Fail> {
        let row = |m: &AskMenu, n: usize| match &m.keys {
            Keys::Box { rows } => n.checked_sub(1).and_then(|i| rows.get(i)).copied().unwrap_or(n),
            _ => n,
        };
        if from.cursor != n {
            self.pane.press(&way_to(row(from, from.cursor), row(from, n))).await?;
        }
        self.seen(&|m| m.cursor == n).await
    }

    /// The words into the line the cursor is on. Out again when they do not show: in a small pane they can push the
    /// question off it.
    async fn say(&self, words: &str, fits: &(dyn Fn(&AskMenu) -> bool + Send + Sync)) -> Result<AskMenu, Fail> {
        self.pane.words(words).await?;
        match self.seen(fits).await {
            Err(e) => {
                self.pane.press(&wipe(words)).await?;
                Err(e)
            }
            ok => ok,
        }
    }

    /// The cursor on the choice, with its words; how that looks.
    async fn pick(&self) -> Result<Fits<'a>, Fail> {
        let (n, menu, typed) = (self.picks[0], self.menu, self.words.is_some());
        let said = move |m: &AskMenu| !typed || label(m, n) != label(menu, n);
        self.go(menu, n).await?;
        if let Some(w) = self.words {
            self.say(w, &said).await?;
        }
        Ok(Box::new(move |m| m.cursor == n && said(m)))
    }

    /// The boxes as the person wants them, and the cursor where Enter sends them; how that looks.
    async fn tick(&self) -> Result<Fits<'a>, Fail> {
        let (menu, picks) = (self.menu, self.picks);
        let last = menu.options.len(); // the line for words of one's own
        let is_on = move |m: &AskMenu| m.options.get(last - 1).is_some_and(|o| o.on == Some(true));
        let wrong = move |o: &AskOption| o.n != last && o.on != Some(picks.contains(&o.n));
        let right = move |m: &AskMenu| !m.options.iter().any(wrong);
        let mut at = menu.clone();
        let mut keys = vec![];
        let mut cursor = menu.cursor;
        for o in menu.options.iter().filter(|o| wrong(o)) {
            keys.extend(way_to(cursor, o.n));
            keys.push("Space");
            cursor = o.n;
        }
        if !keys.is_empty() {
            self.pane.press(&keys).await?;
            at = self.seen(&|m| m.cursor == cursor && right(m)).await?;
        }
        let own = picks.contains(&last);
        if self.words.is_some() || (is_on(&at) && !own) {
            at = self.go(&at, last).await?;
            if is_on(&at) {
                self.pane.press(&wipe(label(&at, last))).await?;
                at = self.seen(&|m| !is_on(m)).await?;
            }
            if let Some(w) = self.words {
                at = self.say(w, &is_on).await?;
            }
        }
        // omp sends its form from wherever the cursor is
        let to = if menu.keys == Keys::Form { at.cursor } else { last + 1 };
        self.go(&at, to).await?;
        Ok(Box::new(move |m| m.cursor == to && right(m) && is_on(m) == own))
    }
}

fn label(m: &AskMenu, n: usize) -> &str {
    m.options.get(n.wrapping_sub(1)).map(|o| o.label.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, VecDeque};
    use std::sync::Mutex;
    use std::time::Instant;

    use super::super::ask_menu::ask_at;
    use super::*;

    /// A question in a pane, as far as answering it goes: it draws what the real program draws (`test/fixtures/ask-menu`)
    /// and does with a key what the real one was seen to do.
    #[derive(Clone, Default)]
    struct Q {
        text: &'static str,
        options: Vec<&'static str>,
        several: bool,
        ticked: Vec<usize>,
        own: &'static str,
        cursor: usize,
    }
    fn fruit() -> Q {
        Q { text: "Which fruits do you like?", options: vec!["Apple", "Mango", "Durian"], several: true, cursor: 1, ..Default::default() }
    }
    fn colour() -> Q {
        Q { text: "Which colour do you like?", options: vec!["Red", "Green", "Blue"], cursor: 1, ..Default::default() }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Look {
        Claude,
        Omp,
    }
    type OnKey = Box<dyn FnMut(&mut State, &str) -> bool + Send>;
    struct State {
        look: Look,
        questions: Vec<Q>,
        at: usize,
        cursor: usize,
        on: BTreeSet<usize>,
        own: String,
        answers: Vec<String>,
        keys: Vec<String>,
        drawn: VecDeque<String>,
        lag: usize,
        deaf: Duration,
        pressed: Instant,
        /// the menu is pushed off the pane by such words
        too_long: Option<&'static str>,
    }
    struct Fake {
        s: Mutex<State>,
        on_key: Mutex<Option<OnKey>>,
    }
    impl State {
        fn open(&mut self, i: usize) {
            let q = self.questions.get(i).cloned().unwrap_or_default();
            (self.at, self.cursor, self.on, self.own) = (i, q.cursor.max(1), q.ticked.iter().copied().collect(), q.own.into());
        }
        fn toggle(&mut self, n: usize) {
            if !self.on.remove(&n) {
                self.on.insert(n);
            }
        }
        fn done(&mut self, a: String) {
            self.answers.push(a);
            self.open(self.at + 1);
        }
        fn all(&self, q: &Q) -> String {
            let own = Some(self.own.clone()).filter(|o| !o.is_empty());
            self.on.iter().map(|n| q.options[n - 1].to_string()).chain(own).collect::<Vec<_>>().join(", ")
        }
        fn draw(&self) -> String {
            let rule = "─".repeat(80);
            let Some(q) = self.questions.get(self.at) else { return format!("⏺ thank you\n{rule}\n❯\n{rule}\n  ? for shortcuts") };
            let last = q.options.len() + 1;
            let mark = |n: usize| if self.cursor == n { "❯ " } else { "  " };
            let mut rows = vec![];
            if self.look == Look::Omp {
                let glyph = |on: bool| if q.several { if on { "☑" } else { "☐" } } else { "○" };
                rows.extend(q.options.iter().zip(1..).map(|(o, n)| format!("│ {}{} {o}    │", mark(n), glyph(self.on.contains(&n)))));
                let own = if self.own.is_empty() { "type your own".into() } else { self.own.replace('\n', " ") };
                rows.push(format!("│ {}{} Other: {own}   │", mark(last), glyph(!self.own.is_empty())));
                return format!(
                    "╭─ Ask ───╮\n│ {}  │\n{}\n│         │\n│   Submit     │\n╰─────────╯\n ❓ 9s > x\n╰─",
                    q.text,
                    rows.join("\n")
                );
            }
            if self.too_long.is_some_and(|w| self.own.contains(w)) {
                return format!("  ❯ 4. [✔] ... {}\n       Submit\n", self.own);
            }
            let tick = |on: bool| {
                if !q.several {
                    ""
                } else if on {
                    "[✔] "
                } else {
                    "[ ] "
                }
            };
            let more = if q.several { "    " } else { "" };
            for (o, n) in q.options.iter().zip(1..) {
                rows.push(format!("  {}{n}. {}{o}\n       {more}about {o}", mark(n), tick(self.on.contains(&n))));
            }
            let own = if self.own.is_empty() { "Type something else".into() } else { self.own.replace('\n', &format!("\n       {more}")) };
            rows.push(format!("  {}{last}. {}{own}", mark(last), tick(!self.own.is_empty())));
            if q.several {
                rows.push(format!("  {}   Submit", mark(last + 1)));
            }
            let keys = if q.several && self.cursor < last {
                "space to toggle"
            } else if self.cursor == last {
                "enter to submit"
            } else {
                "enter to select"
            };
            format!("❯ ask me\n{rule}\n  Ask · Test\n\n  {}\n{}\n\n  ↑/↓ to navigate · {keys} · esc to cancel", q.text, rows.join("\n"))
        }
        fn key(&mut self, k: &str) {
            let Some(q) = self.questions.get(self.at).cloned() else { return };
            let last = q.options.len() + 1;
            let end = if q.several { last + 1 } else { last };
            match k {
                "Down" => self.cursor = end.min(self.cursor + 1),
                "Up" => self.cursor = if self.cursor == 1 { last } else { self.cursor - 1 },
                "esc" => self.done("declined".into()),
                "ctrl+u" if self.cursor == last => self.own.truncate(self.own.rfind('\n').unwrap_or(0)),
                "Space" if self.cursor == last => self.own.push(' '),
                "Enter" if self.look == Look::Omp && q.several => self.done(self.all(&q)),
                "Space" | "Enter" if q.several && self.cursor < last => self.toggle(self.cursor),
                "Enter" if !q.several && self.cursor < last => self.done(q.options[self.cursor - 1].into()),
                "Enter" if !q.several && !self.own.is_empty() => self.done(self.own.clone()),
                "Enter" if q.several && self.cursor == last && !self.own.is_empty() => self.cursor = end,
                "Enter" if q.several && self.cursor == end => self.done(self.all(&q)),
                _ => {}
            }
        }
    }
    impl Fake {
        fn new(look: Look, questions: Vec<Q>) -> Self {
            let mut s = State {
                look,
                questions,
                at: 0,
                cursor: 1,
                on: BTreeSet::new(),
                own: String::new(),
                answers: vec![],
                keys: vec![],
                drawn: VecDeque::new(),
                lag: 0,
                deaf: Duration::ZERO,
                pressed: Instant::now(),
                too_long: None,
            };
            s.open(0);
            Self { s: Mutex::new(s), on_key: Mutex::new(None) }
        }
        fn s(&self) -> std::sync::MutexGuard<'_, State> {
            self.s.lock().unwrap()
        }
        /// called before each key; false: the key is lost
        fn on_key(self, f: impl FnMut(&mut State, &str) -> bool + Send + 'static) -> Self {
            *self.on_key.lock().unwrap() = Some(Box::new(f));
            self
        }
        fn answers(&self) -> Vec<String> {
            self.s().answers.clone()
        }
        async fn answer(&self, a: Answer) -> Result<Vec<usize>, Fail> {
            self.with_pause(a, 1).await
        }
        async fn with_pause(&self, a: Answer, ms: u64) -> Result<Vec<usize>, Fail> {
            let menu = self.menu().await.unwrap();
            answer(self, &menu, &a, Duration::from_millis(ms)).await
        }
    }
    #[async_trait]
    impl AskPane for Fake {
        async fn menu(&self) -> Option<AskMenu> {
            let mut s = self.s();
            let now = s.draw();
            s.drawn.push_front(now);
            let seen = s.drawn.get(s.lag).or(s.drawn.back())?.clone();
            ask_at(if s.look == Look::Omp { "omp" } else { "" }, "blocked", &seen)
        }
        async fn press(&self, keys: &[&str]) -> Result<(), Fail> {
            for k in keys {
                let mut s = self.s();
                s.keys.push(k.to_string());
                if *k == "Enter" && s.pressed.elapsed() < s.deaf {
                    continue;
                }
                s.pressed = Instant::now();
                if self.on_key.lock().unwrap().as_mut().is_none_or(|f| f(&mut s, k)) {
                    s.key(k);
                }
            }
            Ok(())
        }
        async fn words(&self, words: &str) -> Result<(), Fail> {
            let mut s = self.s();
            s.keys.push(format!("\"{words}\""));
            if s.questions.get(s.at).is_some_and(|q| s.cursor == q.options.len() + 1) {
                s.own.push_str(words);
            }
            Ok(())
        }
        async fn line(&self, _: &str) -> Result<(), Fail> {
            panic!("no line is typed into a menu")
        }
    }

    fn several(n: &[usize]) -> Answer {
        Answer { several: Some(n.iter().map(|n| *n as f64).collect()), ..Default::default() }
    }
    fn choose(n: usize) -> Answer {
        Answer { choose: Some(n as f64), ..Default::default() }
    }
    fn saying(a: Answer, text: &str) -> Answer {
        Answer { text: Some(text.into()), ..a }
    }
    const LOOKS_LIKE: [Look; 2] = [Look::Claude, Look::Omp];

    #[tokio::test]
    async fn several_answers() {
        for look in LOOKS_LIKE {
            let pane = Fake::new(look, vec![fruit()]);
            assert_eq!(pane.answer(several(&[3, 1])).await.unwrap(), [1, 3]);
            assert_eq!(pane.answers(), ["Apple, Durian"]);
            // what was ticked before and is not wanted goes, wherever the cursor stood
            for cursor in [1, 3, 4] {
                let pane = Fake::new(look, vec![Q { ticked: vec![1, 2], cursor, ..fruit() }]);
                pane.answer(several(&[2, 3])).await.unwrap();
                assert_eq!(pane.answers(), ["Mango, Durian"]);
            }
            // one choice alone, from a client that knows no boxes
            let pane = Fake::new(look, vec![Q { ticked: vec![1], ..fruit() }]);
            pane.answer(choose(2)).await.unwrap();
            assert_eq!(pane.answers(), ["Mango"]);
            // only the question that was shown is answered
            let pane = Fake::new(look, vec![fruit(), colour()]);
            pane.answer(several(&[1])).await.unwrap();
            assert_eq!(pane.answers(), ["Apple"]);
            assert_eq!(pane.menu().await.unwrap().question.last().unwrap(), "Which colour do you like?");
        }
    }

    #[tokio::test]
    async fn words_of_ones_own() {
        for look in LOOKS_LIKE {
            let run = async |q: Q, a: Answer| {
                let pane = Fake::new(look, vec![q]);
                pane.answer(a).await.unwrap();
                pane.answers().join("|")
            };
            assert_eq!(run(fruit(), saying(several(&[1, 4]), " Rambutan\nand more ")).await, "Apple, Rambutan\nand more");
            // instead of the ones that stood there; kept when their box is wanted, taken out when it is not
            assert_eq!(run(Q { own: "an old\nline or two", cursor: 4, ..fruit() }, saying(several(&[4]), "Rambutan")).await, "Rambutan");
            assert_eq!(run(Q { own: "Rambutan", ..fruit() }, several(&[2, 4])).await, "Mango, Rambutan");
            assert_eq!(run(Q { own: "Rambutan", ..fruit() }, several(&[2])).await, "Mango");
            for cursor in [1, 2, 3] {
                assert_eq!(run(Q { cursor, ..colour() }, choose(2)).await, "Green");
            }
            assert_eq!(run(colour(), saying(choose(4), "teal")).await, "teal");
        }
    }

    #[tokio::test]
    async fn an_answer_that_does_not_fit() {
        let boxes = Fake::new(Look::Claude, vec![fruit()]).menu().await.unwrap();
        let one = Fake::new(Look::Claude, vec![colour()]).menu().await.unwrap();
        let why = |m: &AskMenu, a: Answer| {
            let e = picks_of(m, &a).unwrap_err();
            assert_eq!(e.status.as_u16(), 400);
            e.message
        };
        assert_eq!(why(&boxes, Answer::default()), "no choice (none) on this menu");
        assert_eq!(why(&boxes, several(&[1, 9])), "no choice 9 on this menu");
        assert_eq!(why(&boxes, several(&[5])), "no choice 5 on this menu", "Submit is no choice");
        assert_eq!(why(&boxes, Answer { choose: Some(1.5), ..Default::default() }), "no choice 1.5 on this menu");
        assert_eq!(why(&boxes, Answer { choose: Some(1.0), ..several(&[1]) }), "send choose or several, not both");
        assert_eq!(why(&boxes, several(&[1, 4])), "choice 4 takes words: send them as text");
        assert_eq!(why(&boxes, saying(several(&[1]), "x")), "the words are for choice 4, which was not chosen");
        assert_eq!(why(&one, several(&[1])), "this menu takes one answer: send choose");
        assert_eq!(why(&one, choose(4)), "choice 4 takes words: send them as text");
        let short = AskMenu { options: one.options[..2].to_vec(), ..one };
        assert_eq!(why(&short, saying(choose(1), "teal")), "no choice on this menu takes words");
    }

    #[tokio::test]
    async fn when_the_pane_changes_on_the_way() {
        const ELSE: &str = "the pane asks something else by now: nothing was sent";
        const UNSEEN: &str = "the pane does not show the answer: nothing was sent";
        for look in LOOKS_LIKE {
            for a in [several(&[1, 3]), saying(several(&[2, 4]), "Rambutan")] {
                let pane = Fake::new(look, vec![fruit(), colour()]).on_key(|s, k| {
                    if k == "Space" {
                        s.open(1);
                    }
                    k != "Space"
                });
                let e = pane.answer(a).await.unwrap_err();
                assert_eq!((e.status.as_u16(), e.message.as_str()), (409, ELSE));
                assert!(pane.answers().is_empty() && !pane.s().keys.contains(&"Enter".into()));
            }
            // somebody at the terminal ticks another box meanwhile
            let mut ticked = false;
            let pane = Fake::new(look, vec![fruit()]).on_key(move |s, k| {
                if k == "Down" && !std::mem::replace(&mut ticked, true) {
                    s.toggle(2);
                }
                true
            });
            assert_eq!(pane.answer(several(&[1, 3])).await.unwrap_err().message, UNSEEN);
            assert!(pane.answers().is_empty());
        }
        // the words push the menu off a small pane: they are taken out again
        let pane = Fake::new(Look::Claude, vec![fruit()]);
        pane.s().too_long = Some("much too long");
        assert_eq!(pane.answer(saying(several(&[4]), "much too long")).await.unwrap_err().message, UNSEEN);
        let m = pane.menu().await.unwrap();
        assert!(pane.answers().is_empty() && m.options[3].label == "Type something else");
    }

    #[tokio::test]
    async fn whichever_key_is_lost() {
        let cases = [
            (Q { ticked: vec![2], ..fruit() }, several(&[1, 3]), "Apple, Durian"),
            (Q { own: "old", cursor: 4, ..fruit() }, saying(several(&[2, 4]), "Rambutan"), "Mango, Rambutan"),
            (colour(), choose(3), "Blue"),
            (colour(), saying(choose(4), "teal"), "teal"),
        ];
        for look in LOOKS_LIKE {
            for (q, a, right) in &cases {
                let whole = Fake::new(look, vec![q.clone()]);
                whole.answer(a.clone()).await.unwrap();
                assert_eq!(whole.answers(), [*right]);
                let pressed = whole.s().keys.iter().filter(|k| !k.starts_with('"')).count();
                for lost in 0..pressed {
                    let mut i = 0;
                    let pane = Fake::new(look, vec![q.clone()]).on_key(move |_, _| {
                        i += 1;
                        i != lost + 1
                    });
                    // a key more than needed may be lost (the line for words is emptied with some to spare); never a
                    // neighbour of what was chosen, and never said to be sent
                    match pane.answer(a.clone()).await {
                        Ok(_) => assert_eq!(pane.answers(), [*right], "key {lost} of {pressed}"),
                        Err(e) => assert!(e.status == 409 && pane.answers().is_empty(), "key {lost}: {:?}", pane.answers()),
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn a_pane_that_is_slow() {
        let pane = Fake::new(Look::Claude, vec![colour()]);
        pane.s().deaf = Duration::from_millis(20);
        pane.with_pause(choose(2), 10).await.unwrap();
        assert_eq!(pane.answers(), ["Green"]);
        let pane = Fake::new(Look::Claude, vec![fruit()]);
        pane.s().lag = 3;
        pane.answer(saying(several(&[1, 2, 4]), "Rambutan")).await.unwrap();
        assert_eq!(pane.answers(), ["Apple, Mango, Rambutan"]);
    }

    /// thClaws: its screen, and what a line does.
    struct Lines {
        screen: Mutex<String>,
        typed: Mutex<Vec<String>>,
        /// somebody else answered in between, and this is what it asks now
        then: Option<&'static str>,
    }
    const ONE: &str = "[approval] Bash input={\"command\":\"ls\"}\n  ⠙ Bash (ls)  5s\n";
    #[async_trait]
    impl AskPane for Lines {
        async fn menu(&self) -> Option<AskMenu> {
            ask_at("thclaws", "blocked", &self.screen.lock().unwrap())
        }
        async fn press(&self, keys: &[&str]) -> Result<(), Fail> {
            self.typed.lock().unwrap().push(keys.join(" "));
            Ok(())
        }
        async fn words(&self, _: &str) -> Result<(), Fail> {
            unreachable!()
        }
        async fn line(&self, w: &str) -> Result<(), Fail> {
            self.typed.lock().unwrap().push(format!("{w}⏎"));
            self.screen.lock().unwrap().push_str(&format!("{w}\n  ✓ Bash (ls)  6s\n{ONE}"));
            Ok(())
        }
    }
    #[tokio::test]
    async fn thclaws_reads_a_line() {
        let run = async |screen: &str, a: Option<Answer>, then: Option<&'static str>| {
            let pane = Lines { screen: Mutex::new(screen.into()), typed: Mutex::default(), then };
            let menu = pane.menu().await.unwrap();
            if let Some(t) = pane.then {
                pane.screen.lock().unwrap().push_str(t);
            }
            let r = match a {
                Some(a) => answer(&pane, &menu, &a, Duration::from_millis(1)).await.map(drop),
                None => cancel(&pane, &menu, Duration::from_millis(1)).await,
            };
            (r.map_err(|e| e.message), pane.typed.into_inner().unwrap())
        };
        // the same command is asked for again right after it: that is another question, so the first one is answered
        assert_eq!(run(ONE, Some(choose(1)), None).await, (Ok(()), vec!["ctrl+u".into(), "y⏎".into()]));
        assert_eq!(run(ONE, Some(choose(3)), None).await.1[1], "yolo⏎");
        assert_eq!(run(ONE, None, None).await, (Ok(()), vec!["ctrl+u".into(), "n⏎".into()]));
        let asks = "[agent asks]: Which?\n  ⠙ AskUserQuestion  5s\n";
        assert_eq!(run(asks, Some(saying(choose(1), "man\ngo")), None).await.1[1], "man go⏎");
        // answered at the terminal in between, and the next one stands there: our yes is not for that one
        let next = Some("y\n  ✓ Bash (ls)  6s\n[approval] Bash input={\"command\":\"rm -r x\"}\n  ⠙ Bash  1s\n");
        for a in [Some(choose(1)), None] {
            let (r, typed) = run(ONE, a, next).await;
            assert_eq!((r.unwrap_err().as_str(), typed.len()), ("the pane asks something else by now: nothing was sent", 0));
        }
    }
}
