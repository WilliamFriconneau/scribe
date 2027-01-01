// SPDX-License-Identifier: AGPL-3.0-only
//! Word search over notes, shared by `recall`, `list` with a query and `memory_search`.
//!
//! Case and accents are ignored. Filler words of a sentence are left out. Notes holding
//! every word come first, then notes that say the same with other words
//! (`locales/search_synonyms.txt`), then, when those are few, approximate ones with how
//! close they are, in percent. Only the notes the caller hands over are looked at: rights and filters are
//! applied before, and rarity is counted among those notes alone.

use std::collections::HashMap;
use std::sync::OnceLock;

use arcula_core::Note;

/// Most approximate matches added after the full ones.
const NEAR_MAX: usize = 5;
/// From this many words searched, a query is a sentence: see [`Query::rank`].
const SENTENCE_UNITS: usize = 3;
/// Past this many, repeating a word tells nothing more about a note.
const REPEAT_MAX: usize = 3;
/// Below this, a note is not close enough to be worth showing.
const FLOOR_PERCENT: u8 = 20;

/// Filler words of French and English sentences. Accents count in this list: with an accent
/// a short word may be a different, meaningful one.
const STOP_WORDS: &str = include_str!("locales/search_stop_words.txt");

const SYNONYMS: &str = include_str!("locales/search_synonyms.txt");

/// Lower case, accents and ligatures removed: the form two texts are compared in.
pub(crate) fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        // Plain letters are copied run by run: this is read for every note of a search.
        let plain = rest.bytes().position(|byte| !byte.is_ascii()).unwrap_or(rest.len());
        let start = out.len();
        out.push_str(&rest[..plain]);
        out[start..].make_ascii_lowercase();
        rest = &rest[plain..];
        if let Some(c) = rest.chars().next() {
            for small in c.to_lowercase() {
                fold_char(small, &mut out);
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

fn fold_char(c: char, out: &mut String) {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => out.push('a'),
        'ç' | 'ć' | 'č' => out.push('c'),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' => out.push('e'),
        'ì' | 'í' | 'î' | 'ï' | 'ī' => out.push('i'),
        'ñ' | 'ń' => out.push('n'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => out.push('o'),
        'ù' | 'ú' | 'û' | 'ü' | 'ū' => out.push('u'),
        'ý' | 'ÿ' => out.push('y'),
        'š' | 'ś' => out.push('s'),
        'ž' | 'ź' | 'ż' => out.push('z'),
        'œ' => out.push_str("oe"),
        'æ' => out.push_str("ae"),
        'ß' => out.push_str("ss"),
        '’' | '‘' => out.push('\''),
        '\u{0300}'..='\u{036f}' => {}
        other => out.push(other),
    }
}

/// Lower case with accents kept, decomposed e-acute put back together.
fn lower(text: &str) -> String {
    text.to_lowercase()
        .replace("e\u{301}", "é")
        .replace('’', "'")
}

/// The runs of letters and digits, each between single spaces: " one two ".
fn spaced(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push(' ');
    for word in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        out.push_str(word);
        out.push(' ');
    }
    out
}

/// Times the words appear in a row as whole words, whatever stands between them. `plural`
/// accepts a final "s" on the last one, `number` wants a number after it.
fn whole<W: AsRef<str>>(text: &str, words: &[W], plural: bool, number: bool) -> usize {
    let Some((first, rest)) = words.split_first() else {
        return 0;
    };
    let first = first.as_ref();
    let edge = |next: Option<char>| !next.is_some_and(char::is_alphanumeric);
    let gap = |c: char| !c.is_alphanumeric();
    text.match_indices(first)
        .filter(|(at, _)| {
            if !edge(text[..*at].chars().next_back()) {
                return false;
            }
            let mut end = at + first.len();
            for word in rest {
                let after = text[end..].trim_start_matches(gap);
                if after.len() == text.len() - end || !after.starts_with(word.as_ref()) {
                    return false;
                }
                end = text.len() - after.len() + word.as_ref().len();
            }
            if plural && text[end..].starts_with('s') && edge(text[end + 1..].chars().next()) {
                end += 1;
            }
            edge(text[end..].chars().next())
                && (!number || text[end..].trim_start_matches(gap).starts_with(|c: char| c.is_ascii_digit()))
        })
        .count()
}

/// The ways an accented word is capitalised.
fn cases(word: &str) -> [String; 3] {
    let mut letters = word.chars();
    let capital = letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default();
    [word.to_string(), capital, word.to_uppercase()]
}

fn is_stop(word: &str) -> bool {
    STOP_WORDS.split_whitespace().any(|stop| stop == word)
}

/// A query word as typed: sentence punctuation and a leading elision (l', d', qu') removed.
fn trim_word(raw: &str) -> &str {
    let trim = |c: char| "?!.,;:«»\"'()[]{}…-–—".contains(c);
    let mut word = raw.trim_matches(trim);
    if let Some((before, after)) = word.split_once('\'') {
        if matches!(
            before,
            "l" | "d" | "j" | "m" | "t" | "s" | "n" | "c" | "qu" | "jusqu" | "lorsqu" | "puisqu"
        ) {
            word = after.trim_matches(trim);
        }
    }
    word
}

/// Words compared for the exact title rule.
fn title_words(text: &str) -> Vec<String> {
    lower(text)
        .split_whitespace()
        .map(|word| fold(word.trim_matches(|c: char| "?!.,;:«»\"()…".contains(c))))
        .filter(|word| !word.is_empty())
        .collect()
}

/// One way of writing a concept.
struct Form {
    /// Words with accents as listed, and without.
    accented: Vec<String>,
    folded: Vec<String>,
    /// The accents must match (`=né`).
    exact: bool,
    /// A number must follow (`ne le <n>`).
    number: bool,
    /// Means something else in the other language: read in a query, not in notes (`?car`).
    query_only: bool,
    /// Its plural is another word (`repo!`, "repos").
    singular: bool,
}

impl Form {
    fn parse(text: &str) -> Form {
        let text = text.trim();
        let (query_only, text) = match text.strip_prefix('?') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (singular, text) = match text.strip_suffix('!') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (exact, text) = match text.strip_prefix('=') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (number, text) = match text.strip_suffix("<n>") {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let words = |line: String| spaced(&line).split_whitespace().map(str::to_string).collect();
        Form {
            accented: words(lower(text)),
            folded: words(fold(text)),
            exact,
            number,
            query_only,
            singular,
        }
    }

    /// The words to find in `spaced` text.
    fn words(&self) -> &[String] {
        if self.exact {
            &self.accented
        } else {
            &self.folded
        }
    }

    /// Times the form appears in a note, given as typed and folded.
    fn count(&self, text: &str, folded: &str) -> usize {
        if self.query_only {
            return 0;
        }
        let plural = !self.singular && !self.number;
        if !self.exact {
            return whole(folded, &self.folded, plural, self.number);
        }
        // Accents must match: read in the note as typed, whatever the capitals.
        let typed: Vec<[String; 3]> = self.accented.iter().map(|word| cases(word)).collect();
        (0..3)
            .map(|case| {
                let words: Vec<&str> = typed.iter().map(|word| word[case].as_str()).collect();
                whole(text, &words, plural, self.number)
            })
            .sum()
    }
}

fn groups() -> &'static [Vec<Form>] {
    static GROUPS: OnceLock<Vec<Vec<Form>>> = OnceLock::new();
    GROUPS.get_or_init(|| {
        SYNONYMS
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| line.split('|').map(Form::parse).collect())
            .collect()
    })
}

/// How a literal word must appear for "this note holds every word".
#[derive(Clone, Copy)]
enum Mode {
    /// Anywhere, even inside a longer word.
    Inside,
    /// As a word of its own.
    Word,
    /// As a word of its own, accents included ("né").
    Accented,
}

/// One thing the query asks for: a word, or a concept with its other forms.
struct Unit {
    /// The typed word (folded), when it is not one of a group.
    word: Option<String>,
    group: Option<usize>,
}

impl Unit {
    /// Long enough, or a concept, to tell one note from another.
    fn telling(&self) -> bool {
        self.group.is_some() || self.word.as_ref().is_some_and(|word| word.chars().count() >= 3)
    }
}

/// A short plain word only counts as a whole word: "ip" is not in "script".
fn short(word: &str) -> bool {
    word.chars().count() <= 3 && word.chars().all(char::is_alphanumeric)
}

/// The singular of a longer word typed in the plural.
fn stem(word: &str) -> Option<&str> {
    (word.chars().count() >= 5)
        .then(|| word.strip_suffix('s').or_else(|| word.strip_suffix('x')))
        .flatten()
}

pub(crate) struct Query {
    units: Vec<Unit>,
    literal: Vec<(String, Mode)>,
    title: Vec<String>,
}

/// What one note holds of a query.
pub(crate) struct Hit {
    /// 2: every word as typed. 1: everything, some of it in other words. 0: a part only.
    tier: u8,
    /// Which units were found.
    found: Vec<bool>,
    /// How often each unit was found.
    counts: Vec<usize>,
    exact_title: bool,
    in_title: usize,
}

/// Where a result stands. Greater is better.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Score {
    exact_title: bool,
    tier: u8,
    /// 100 for a full match; how close an approximate one is.
    percent: u8,
    in_title: usize,
    /// For key words, how often they appear; for a sentence, how densely the note holds them.
    weight: u64,
}

impl Score {
    /// How close a note that does not hold the whole query is, from 1 to 99. It ranks the
    /// results against the query; it says nothing of whether the note is right.
    pub(crate) fn approximate(&self) -> Option<u8> {
        (self.tier == 0).then_some(self.percent)
    }

    /// The order between a note holding every word, one using other words and an
    /// approximate one, for lists that are otherwise ordered by date.
    pub(crate) fn group(&self) -> (u8, u8) {
        (self.tier, self.percent)
    }
}

/// How alike two words are when they are not the same: a typing slip or a shared root.
/// Numbers are never alike: another year is another fact.
fn likeness(wanted: &str, word: &str) -> f32 {
    let (long, short) = (wanted.chars().count(), word.chars().count());
    if long < 4 || short < 4 || wanted.chars().chain(word.chars()).any(|c| c.is_ascii_digit()) {
        return 0.0;
    }
    let common = wanted.chars().zip(word.chars()).take_while(|(a, b)| a == b).count();
    let shortest = long.min(short);
    let mut best: f32 = if common >= 4 && common * 10 >= shortest * 7 {
        0.4 + 0.4 * common as f32 / long.max(short) as f32
    } else {
        0.0
    };
    if long.abs_diff(short) <= 2 {
        match crate::dedup::distance(wanted, word) {
            1 => best = best.max(0.8),
            2 if shortest >= 7 => best = best.max(0.6),
            _ => {}
        }
    }
    best
}

impl Query {
    /// `None` when the query holds no word.
    pub(crate) fn parse(query: &str) -> Option<Query> {
        let typed = lower(query);
        let raw: Vec<&str> = typed.split_whitespace().collect();
        let words: Vec<&str> = raw.iter().map(|word| trim_word(word)).collect();
        // Every run of letters and digits with the typed word it comes from.
        let parts: Vec<(&str, String, usize)> = raw
            .iter()
            .enumerate()
            .flat_map(|(index, word)| {
                word.split(|c: char| !c.is_alphanumeric())
                    .filter(|part| !part.is_empty())
                    .map(move |part| (part, fold(part), index))
            })
            .collect();

        // Concepts first, the longest form winning.
        let mut taken: Vec<Option<usize>> = vec![None; raw.len()];
        let mut at = 0;
        while at < parts.len() {
            let mut best: Option<(usize, usize)> = None;
            for (group, forms) in groups().iter().enumerate() {
                for form in forms {
                    let length = form.folded.len();
                    if at + length > parts.len() || best.is_some_and(|(_, longest)| longest >= length) {
                        continue;
                    }
                    let same = form.words().iter().enumerate().all(|(i, wanted)| {
                        let (accented, folded, _) = &parts[at + i];
                        let got = if form.exact { accented } else { folded.as_str() };
                        got == wanted
                            || (!form.singular && i + 1 == length && got.strip_suffix('s') == Some(wanted))
                    });
                    let numbered = !form.number
                        || parts
                            .get(at + length)
                            .is_some_and(|(next, ..)| next.starts_with(|c: char| c.is_ascii_digit()));
                    if same && numbered {
                        best = Some((group, length));
                    }
                }
            }
            match best {
                Some((group, length)) => {
                    for (.., index) in &parts[at..at + length] {
                        taken[*index] = Some(group);
                    }
                    at += length;
                }
                None => at += 1,
            }
        }

        let mut units: Vec<Unit> = Vec::new();
        let mut literal = Vec::new();
        for (index, word) in words.iter().enumerate() {
            let filler = word.is_empty()
                || is_stop(word)
                || (word.contains('-') && word.split('-').all(is_stop));
            if filler {
                continue;
            }
            let folded = fold(word);
            match taken[index] {
                Some(group) => {
                    if !units.iter().any(|unit| unit.group == Some(group)) {
                        units.push(Unit { word: None, group: Some(group) });
                    }
                }
                None => units.push(Unit { word: Some(folded.clone()), group: None }),
            }
            literal.push(if is_stop(&folded) {
                (word.to_string(), Mode::Accented)
            } else if taken[index].is_some() {
                (folded, Mode::Word)
            } else {
                (folded, Mode::Inside)
            });
        }
        // A query made of filler words only is searched as typed.
        if units.is_empty() {
            for word in words.iter().filter(|word| !word.is_empty()) {
                units.push(Unit { word: Some(fold(word)), group: None });
                literal.push((fold(word), Mode::Inside));
            }
        }
        // Punctuation alone is searched as typed too.
        if units.is_empty() {
            for word in &raw {
                units.push(Unit { word: Some(fold(word)), group: None });
                literal.push((fold(word), Mode::Inside));
            }
        }
        (!units.is_empty()).then(|| Query {
            units,
            literal,
            title: title_words(query),
        })
    }

    /// What a note holds of the query; `None` when it holds nothing of it.
    pub(crate) fn probe(&self, title: &str, text: &str) -> Option<Hit> {
        let folded = fold(text);
        let alone = |word: &str, plural: bool| whole(&folded, &[word], plural, false);

        let counts: Vec<usize> = self
            .units
            .iter()
            .map(|unit| {
                let mut count = 0;
                if let Some(word) = &unit.word {
                    if short(word) {
                        count += alone(word, false);
                    } else {
                        count += folded.matches(word.as_str()).count();
                    }
                    if count == 0 {
                        if let Some(stem) = stem(word) {
                            count += alone(stem, false);
                        }
                    }
                }
                if let Some(group) = unit.group {
                    for form in &groups()[group] {
                        count += form.count(text, &folded);
                    }
                }
                count
            })
            .collect();
        let found: Vec<bool> = counts.iter().map(|count| *count > 0).collect();

        let every_word = !self.literal.is_empty()
            && self.literal.iter().all(|(word, mode)| match mode {
                Mode::Inside => folded.contains(word.as_str()),
                Mode::Word => alone(word, true) > 0,
                Mode::Accented => cases(word).iter().any(|word| whole(text, &[word], false, false) > 0),
            });
        let all = found.iter().all(|found| *found);
        if !every_word && !found.iter().any(|found| *found) {
            return None;
        }
        // Titles are read only where they can change the order.
        let tier = if every_word { 2 } else { u8::from(all) };
        let in_title = if tier > 0 {
            0
        } else {
            let heading = fold(title);
            self.units
                .iter()
                .filter(|unit| unit.word.as_ref().is_some_and(|word| heading.contains(word.as_str())))
                .count()
        };
        Some(Hit {
            tier,
            found,
            counts,
            exact_title: every_word && !self.title.is_empty() && title_words(title) == self.title,
            in_title,
        })
    }

    /// The results among `notes`, which the caller has already limited to what the access
    /// may see, for a page of `page` results. Notes holding the whole query are all
    /// returned. When they do not fill the page, up to five approximate ones follow: with
    /// full matches, those holding at least half of the query (three words at most), one
    /// of them not common; without any, the closest ones, typing slips included.
    pub(crate) fn rank<'a>(&self, notes: impl Iterator<Item = &'a Note>, page: usize) -> Vec<(&'a Note, Score)> {
        let read = |note: &Note| format!("{} {} {} {}", note.title, note.body, note.tags.join(" "), note.space);
        let notes: Vec<&Note> = notes.collect();
        let hits: Vec<Option<Hit>> = notes.iter().map(|note| self.probe(&note.title, &read(note))).collect();

        let mut spread = vec![0usize; self.units.len()];
        for hit in hits.iter().flatten() {
            for (count, found) in spread.iter_mut().zip(&hit.found) {
                *count += usize::from(*found);
            }
        }
        // A word weighs from 1, everywhere, to 2, nowhere.
        let all = ((notes.len() + 1) as f32).ln().max(f32::EPSILON);
        let weight: Vec<f32> = spread
            .iter()
            .map(|count| 1.0 + ((notes.len() + 1) as f32 / (*count + 1) as f32).ln() / all)
            .collect();
        let total: f32 = weight.iter().sum();

        // A long text repeats every word of a sentence in passing: there, each word counts
        // little past a few times, and less the longer the note is against the others.
        let lengths: Vec<usize> = notes.iter().map(|note| note.title.len() + note.body.len()).collect();
        let mean = (lengths.iter().sum::<usize>() as f32 / notes.len().max(1) as f32).max(1.0);
        let standing = |hit: &Hit, length: usize| -> u64 {
            if self.units.len() < SENTENCE_UNITS {
                return hit.counts.iter().sum::<usize>() as u64;
            }
            let long = 1.2 * (0.25 + 0.75 * length as f32 / mean);
            let sum: f32 = hit
                .counts
                .iter()
                .zip(&weight)
                .map(|(count, weight)| {
                    let count = (*count).min(REPEAT_MAX) as f32;
                    weight * count / (count + long)
                })
                .sum();
            (sum * 1000.0).round() as u64
        };

        let none = !hits.iter().flatten().any(|hit| hit.tier > 0);
        let common = (notes.len() / 4).max(3);
        let need = self.units.len().div_ceil(2).min(3);
        let mut known = HashMap::new();
        let mut full = Vec::new();
        let mut near = Vec::new();
        for ((note, hit), length) in notes.into_iter().zip(hits).zip(lengths) {
            if let Some(hit) = hit.as_ref().filter(|hit| hit.tier > 0) {
                let score = Score {
                    exact_title: hit.exact_title,
                    tier: hit.tier,
                    percent: 100,
                    in_title: 0,
                    weight: standing(hit, length),
                };
                full.push((note, score));
                continue;
            }
            let mut held = vec![0.0f32; self.units.len()];
            if let Some(hit) = &hit {
                for (share, found) in held.iter_mut().zip(&hit.found) {
                    *share = f32::from(u8::from(*found));
                }
            }
            if none {
                self.alike(&fold(&read(note)), &mut held, &mut known);
            } else {
                let found = held.iter().filter(|share| **share > 0.0).count();
                let telling = (0..self.units.len())
                    .any(|i| held[i] > 0.0 && self.units[i].telling() && spread[i] <= common);
                if self.units.len() < 2 || found < need || !telling {
                    continue;
                }
            }
            let sum: f32 = held.iter().zip(&weight).map(|(share, weight)| share * weight).sum();
            let percent = (100.0 * sum / total).round().min(99.0) as u8;
            if percent < FLOOR_PERCENT {
                continue;
            }
            let score = Score {
                exact_title: false,
                tier: 0,
                percent,
                in_title: hit.as_ref().map_or(0, |hit| hit.in_title),
                weight: hit.as_ref().map_or(0, |hit| standing(hit, length)),
            };
            near.push((note, score));
        }
        let room = page.saturating_sub(full.len()).min(NEAR_MAX);
        near.sort_by(|(a, first), (b, second)| {
            second
                .cmp(first)
                .then(b.updated_at.cmp(&a.updated_at))
                .then(a.id.cmp(&b.id))
        });
        near.truncate(room);
        full.extend(near);
        full
    }

    /// Fills the units a note does not hold with its most alike word.
    fn alike(&self, folded: &str, held: &mut [f32], known: &mut HashMap<(usize, String), f32>) {
        for word in folded.split(|c: char| !c.is_alphanumeric()).filter(|word| word.len() >= 4) {
            for (index, unit) in self.units.iter().enumerate() {
                if held[index] >= 1.0 {
                    continue;
                }
                let share = *known.entry((index, word.to_string())).or_insert_with(|| {
                    if let Some(wanted) = &unit.word {
                        return likeness(wanted, word);
                    }
                    let forms = unit.group.into_iter().flat_map(|group| &groups()[group]);
                    forms
                        .filter(|form| !form.exact && !form.query_only && form.folded.len() == 1)
                        .map(|form| likeness(&form.folded[0], word))
                        .fold(0.0, f32::max)
                });
                held[index] = held[index].max(share);
            }
        }
    }

    /// Byte offset in `text` of the passage that holds the most of the query.
    pub(crate) fn passage(&self, text: &str, width: usize) -> usize {
        // Folded text, and the same reduced to words, each byte tied to its place in `text`.
        let (mut folded, mut places) = (String::new(), Vec::new());
        let (mut words, mut word_places) = (String::from(" "), vec![0]);
        for (at, c) in text.char_indices() {
            let start = folded.len();
            for small in c.to_lowercase() {
                fold_char(small, &mut folded);
            }
            places.resize(folded.len(), at);
            let added = &folded[start..];
            if added.chars().all(char::is_alphanumeric) {
                words.push_str(added);
            } else if !words.ends_with(' ') {
                words.push(' ');
            }
            word_places.resize(words.len(), at);
        }
        words.push(' ');
        word_places.push(text.len());

        let mut found: Vec<(usize, usize)> = Vec::new();
        for (index, unit) in self.units.iter().enumerate() {
            if let Some(word) = unit.word.as_deref() {
                let whole = |word: &str, found: &mut Vec<(usize, usize)>| {
                    for (at, _) in words.match_indices(&format!(" {word} ")) {
                        found.push((word_places[at + 1], index));
                    }
                };
                if short(word) {
                    whole(word, &mut found);
                } else if folded.contains(word) {
                    found.extend(folded.match_indices(word).map(|(at, _)| (places[at], index)));
                } else if let Some(stem) = stem(word) {
                    whole(stem, &mut found);
                }
            }
            if let Some(group) = unit.group {
                for form in groups()[group].iter().filter(|form| !form.query_only) {
                    let joined = form.folded.join(" ");
                    for end in [" ", "s "] {
                        for (at, _) in words.match_indices(&format!(" {joined}{end}")) {
                            found.push((word_places[at + 1], index));
                        }
                    }
                }
            }
        }
        found.sort_unstable();
        let mut best = (0, 0);
        for (i, (start, _)) in found.iter().enumerate() {
            let mut seen: Vec<usize> = found[i..]
                .iter()
                .take_while(|(at, _)| *at < start + width)
                .map(|(_, unit)| *unit)
                .collect();
            seen.sort_unstable();
            seen.dedup();
            if seen.len() > best.0 {
                best = (seen.len(), *start);
            }
        }
        best.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tier(query: &str, text: &str) -> Option<u8> {
        Query::parse(query)
            .unwrap()
            .probe(text, text)
            .map(|hit| hit.tier)
    }

    #[test]
    fn accents_and_case_are_ignored_both_ways() {
        assert_eq!(tier("reunion", "Réunion du lundi"), Some(2));
        assert_eq!(tier("RÉUNION", "reunion du lundi"), Some(2));
        assert_eq!(tier("réunion", "re\u{301}union"), Some(2));
    }

    #[test]
    fn a_sentence_drops_its_filler_words() {
        assert_eq!(tier("où est rangé le toner de l'imprimante ?", "Imprimante : toner rangé au fond"), Some(2));
        assert_eq!(tier("the toners", "Toner in stock"), Some(1));
    }

    #[test]
    fn birth_date_and_born_on_find_each_other() {
        for text in ["Alice, née le 3 mai", "Alice né le 3 mai", "Alice ne le 3 mai", "Alice, born on May 3", "Birthday of Alice: May 3", "Alice, né(e) le 3 mai"] {
            assert_eq!(tier("date de naissance d'Alice", text), Some(1), "{text}");
            assert_eq!(tier("Alice date of birth", text), Some(1), "{text}");
        }
        assert_eq!(tier("quand est née Alice", "Alice : date de naissance 3 mai"), Some(1));
        assert_eq!(tier("né", "Alice, né le 3 mai"), Some(2));
        // "ne le" as a negation is not a birth, and "née" is not part of "journée".
        assert_eq!(tier("date de naissance", "Il ne le fera pas, dit la journée"), None);
        assert_eq!(tier("né", "Il ne vient pas"), None);
    }

    #[test]
    fn every_group_of_the_list_is_usable() {
        assert!(groups().len() > 40);
        for forms in groups() {
            assert!(forms.len() > 1);
            for form in forms {
                assert!(!form.folded.is_empty());
                assert!(form.exact || form.folded.iter().all(|word| word.is_ascii()), "{:?}", form.accented);
            }
        }
    }

    #[test]
    fn every_form_of_a_group_finds_the_others() {
        for (query, text) in [
            ("printer", "imprimante"),
            ("mot de passe", "password"),
            ("numéro de téléphone", "phone: 00"),
            ("plaque d'immatriculation", "license plate"),
            ("my car", "La voiture"),
        ] {
            assert_eq!(tier(query, text), Some(1), "{query} / {text}");
        }
    }

    #[test]
    fn a_word_of_both_languages_does_not_stand_for_the_other_meaning() {
        assert_eq!(tier("voiture", "Il reste car il pleut"), None);
        assert_eq!(tier("fichier", "La file d'attente"), None);
        assert_eq!(tier("dépôt", "Deux jours de repos"), None);
        assert_eq!(tier("dépôt", "The repo is public"), Some(1));
        assert_eq!(tier("my car", "La voiture"), Some(1));
        assert_eq!(tier("car", "The car is blue"), Some(2));
    }

    #[test]
    fn unrelated_words_do_not_match() {
        assert_eq!(tier("date of birth", "a stubborn printer"), None);
        assert_eq!(tier("voiture", "a scarf"), None);
        assert_eq!(tier("toner", "stone"), None);
    }

    #[test]
    fn the_passage_points_at_the_folded_match() {
        let text = format!("{} la Réunion est déplacée", "blabla ".repeat(40));
        let at = Query::parse("reunion").unwrap().passage(&text, 60);
        assert!(text[at..].starts_with("Réunion"));
    }
}
