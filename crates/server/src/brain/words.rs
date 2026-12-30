//! The words of a text, as the index counts them: lower case, without the words that say nothing, a plural as its
//! singular. Thai, Lao, Khmer, Burmese, Chinese and Japanese write no space between words, so a dictionary cuts them.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use icu_segmenter::WordSegmenter;

thread_local! {
    // it is not Sync; making one is cheap (the dictionaries are in the program)
    static CUTTER: WordSegmenter = WordSegmenter::new_dictionary();
}

const EN: &str = "a about again all also am an and any are as at be because been but by can could did do does doing done don each every for from get got \
    give go had has have he hello hey hi her here him his how i if in into is it its just know let like ll lot make may maybe me \
    might more most much must my need no not now of off ok okay on one only or other our out over please re really say she should \
    so some something still sure tell than thank thanks that the their them then there these they thing things this those to today \
    too up us use ve very want was way we well were what when where which while who why will with would yes yet you your yours";
const TH: &str = "กว่า กัน กับ การ กำลัง ก็ ก่อน ขอ ของ ขึ้น ครับ คะ ครับผม ค่ะ คือ คุณ ความ ค่อย งั้น จง จะ จัง จาก จึง จ้า จ๊ะ จ้ะ ฉัน \
    ช่วย ซึ่ง ด้วย ดัง ดู ต้อง ตาม ต่อ ถ้า ถึง ถูก ทั้ง ทำ ทำไม ที่ ที นะ นั่น นั้น นา นี่ นี้ น่ะ นะครับ นะคะ บ้าง บอก แบบ ประมาณ วัน เป็น ไป ผม ผ่าน \
    พวก พอ พี่ เพราะ เพื่อ มั้ย มัน มา มาก มี เมื่อ แม้ ยัง ยังไง ย่อม เรา แล้ว และ ละ ล่ะ เลย เล่า วันนี้ ว่า สวัสดี ส่วน สิ สำหรับ หน่อย หนู หรือ \
    หาก ให้ ใน ได้ ไง ไม่ ไหม ไหน อย่า อย่าง อย่างไร อยู่ อยาก อะ อะไร อัน อาจ อีก เอา โดย เช่น เดี๋ยว เดียว เนี่ย เท่า ใคร ไว้ ใช่ ใช้ แต่ แค่ แห่ง";

static SILENT: LazyLock<HashSet<&str>> = LazyLock::new(|| EN.split_whitespace().chain(TH.split_whitespace()).collect());

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// part of a word that ends at the next space or sign
    Spaced,
    /// a script without spaces
    Joined,
    Between,
}

fn is_ideograph(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

fn kind(c: char) -> Kind {
    match c {
        // ฿ ๆ ฯ and the old signs end a word
        '\u{0e3f}' | '\u{0e46}' | '\u{0e2f}' | '\u{0e4f}' | '\u{0e5a}' | '\u{0e5b}' => Kind::Between,
        '\u{0e01}'..='\u{0eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{3041}'..='\u{30ff}' => Kind::Joined,
        c if is_ideograph(c) => Kind::Joined,
        c if c.is_alphanumeric() || matches!(c, '\u{0300}'..='\u{036f}') => Kind::Spaced,
        _ => Kind::Between,
    }
}

/// Lower case, and what Thai keyboards write in two ways written in one: ํ+า is ำ, two เ are a แ, ๒ is 2.
fn tidy(text: &str) -> String {
    let mut t = text.to_lowercase();
    if t.contains('\u{0e4d}') {
        for tone in ["", "\u{0e48}", "\u{0e49}", "\u{0e4a}", "\u{0e4b}"] {
            t = t.replace(&format!("\u{0e4d}{tone}\u{0e32}"), &format!("{tone}\u{0e33}"));
        }
    }
    if t.contains("\u{0e40}\u{0e40}") {
        t = t.replace("\u{0e40}\u{0e40}", "\u{0e41}");
    }
    let digit = |c: char| ('\u{0e50}'..='\u{0e59}').contains(&c);
    if t.contains(digit) {
        t = t.chars().map(|c| if digit(c) { char::from(b'0' + (c as u32 - 0x0e50) as u8) } else { c }).collect();
    }
    t
}

fn singular(w: &str) -> Cow<'_, str> {
    if w.len() < 4 || !w.is_ascii() || !w.ends_with('s') || ["ss", "us", "is"].iter().any(|e| w.ends_with(e)) {
        return Cow::Borrowed(w);
    }
    if let Some(stem) = w.strip_suffix("ies").filter(|s| s.len() > 2) {
        return Cow::Owned(format!("{stem}y"));
    }
    let short = ["ches", "shes", "xes", "sses"].iter().any(|e| w.ends_with(e));
    Cow::Borrowed(&w[..w.len() - if short { 2 } else { 1 }])
}

/// Every word of the text that can say what it is about, in order.
pub fn each(text: &str, f: &mut dyn FnMut(&str)) {
    let text = tidy(text);
    let mut take = |kind: Kind, run: &str| match kind {
        Kind::Between => {}
        Kind::Spaced => {
            // one letter says nothing; a very long "word" is a key, a hash or an encoded file
            let n = run.chars().count();
            if (2..=40).contains(&n) && !SILENT.contains(run) {
                f(&singular(run));
            }
        }
        Kind::Joined => CUTTER.with(|c| {
            let mut from = 0;
            for to in c.segment_str(run).skip(1) {
                let w = &run[from..to];
                from = to;
                let n = w.chars().count();
                // a single Thai letter (ต, ต์) is a leftover of a word the dictionary does not know; a single 猫 is a word
                let letter = n == 1 || (n == 2 && w.ends_with('\u{0e4c}'));
                if n <= 40 && (!letter || w.chars().all(is_ideograph)) && !SILENT.contains(w) {
                    f(w);
                }
            }
        }),
    };
    let (mut start, mut now) = (0, Kind::Between);
    for (i, c) in text.char_indices() {
        let k = kind(c);
        if k != now {
            take(now, &text[start..i]);
            (start, now) = (i, k);
        }
    }
    take(now, &text[start..]);
}

pub fn list(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    each(text, &mut |w| out.push(w.to_string()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_and_thai_words() {
        assert_eq!(list("How do we roll back the Releases?"), ["roll", "back", "release"]);
        assert_eq!(list("memories, boxes, classes, status_page is v2"), ["memory", "box", "class", "status", "page", "v2"]);
        assert_eq!(list("แมวกินปลาที่ตลาดเช้า"), ["แมว", "กิน", "ปลา", "ตลาด", "เช้า"]);
        assert_eq!(list("ราคา ๑๒๐ บาท"), ["ราคา", "120", "บาท"]);
        assert_eq!(list("ใช้ purrclaws สำรองข้อมูลทุกวัน").first().map(String::as_str), Some("purrclaw"));
        assert_eq!((list("นํ้า"), list("น้ํา")), (list("น้ำ"), list("น้ำ")), "typed in three ways, one word");
        assert!(list("the of and ครับ ค่ะ").is_empty());
        assert!(list(&"x".repeat(300)).is_empty());
    }
}
