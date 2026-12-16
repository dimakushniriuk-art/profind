//! Short summary of a document: its most telling sentences, in their
//! original order. Works on the PC with no model and no internet: each
//! sentence is scored by how many of the document's frequent words it
//! holds (common words like "il", "the" do not count).

const STOP: &[&str] = &[
    // Italian
    "alla", "alle", "allo", "anche", "come", "con", "così", "cosa", "dalla", "dalle", "dallo", "degli", "della", "delle", "dello", "dentro", "dopo", "essere",
    "fino", "hanno", "loro", "molto", "nella", "nelle", "nello", "negli", "non", "nostro", "ogni", "oppure", "per", "perché", "però", "poi", "prima",
    "quale", "quali", "quando", "quanto", "quella", "quelle", "quello", "questa", "queste", "questo", "sono", "sopra", "sotto", "stato", "stata", "sulla",
    "sulle", "sullo", "suoi", "tutti", "tutto", "tutte", "una", "uno", "viene", "vengono", "essere", "aveva", "avere", "sia", "più", "già", "ancora",
    // English
    "about", "after", "also", "been", "before", "being", "between", "both", "could", "does", "each", "from", "have", "into", "just", "more", "most",
    "only", "other", "over", "same", "should", "some", "such", "than", "that", "their", "them", "then", "there", "these", "they", "this", "those",
    "through", "under", "very", "were", "what", "when", "where", "which", "while", "will", "with", "would", "your", "with",
];

fn words(s: &str) -> impl Iterator<Item = String> + '_ {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 3).map(|w| w.to_lowercase()).filter(|w| !STOP.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit()))
}

/// Sentences of `text`: split on . ! ? and blank lines; very short or very
/// long ones (tables) and lines without a full stop (titles) are left out.
fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>, at_stop: bool| {
        let s = cur.split_whitespace().collect::<Vec<_>>().join(" ");
        let n = s.split_whitespace().count();
        if (5..=60).contains(&n) && (at_stop || n >= 20) {
            out.push(s);
        }
        cur.clear();
    };
    let mut newlines = 0;
    for c in text.chars() {
        if c == '\n' {
            newlines += 1;
            if newlines >= 2 {
                flush(&mut cur, &mut out, false);
            } else {
                cur.push(' ');
            }
            continue;
        }
        newlines = 0;
        cur.push(c);
        if matches!(c, '.' | '!' | '?' | ';') {
            flush(&mut cur, &mut out, true);
        }
    }
    flush(&mut cur, &mut out, false);
    out
}

/// At most `n` sentences that best sum up `text`, in reading order.
pub fn summarize(text: &str, n: usize) -> Vec<String> {
    // Long documents: the first 200 000 characters are enough.
    let text: String = text.chars().take(200_000).collect();
    let sents = sentences(&text);
    if sents.len() <= n {
        return sents;
    }
    let mut freq: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
    for s in &sents {
        for w in words(s) {
            *freq.entry(w).or_default() += 1.0;
        }
    }
    let max = freq.values().cloned().fold(1.0, f32::max);
    let total = sents.len() as f32;
    let mut scored: Vec<(usize, f32)> = sents
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let ws: Vec<String> = words(s).collect();
            let sum: f32 = ws.iter().map(|w| freq.get(w).copied().unwrap_or(0.0) / max).sum();
            // Long sentences should not win just by being long; the start
            // of a document often says what it is about.
            let score = sum / (ws.len() as f32 + 4.0).sqrt() + if (i as f32) < total * 0.1 { 0.15 } else { 0.0 };
            (i, score)
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut pick: Vec<usize> = scored.into_iter().take(n).map(|(i, _)| i).collect();
    pick.sort_unstable();
    pick.into_iter().map(|i| sents[i].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_not_sentences() {
        let s = sentences("Relazione sul progetto della sede di Milano\n\nIl progetto è iniziato a marzo con buoni risultati.");
        assert_eq!(s, vec!["Il progetto è iniziato a marzo con buoni risultati."]);
    }

    #[test]
    fn keeps_the_sentences_about_the_main_topic() {
        let text = "Il contratto di affitto riguarda l'appartamento in via Roma. \
            Il canone del contratto di affitto è di 800 euro al mese. \
            Oggi il tempo è bello e c'è il sole. \
            Il contratto di affitto dura quattro anni e si rinnova. \
            Ho comprato il pane stamattina al mercato. \
            Le spese del contratto sono divise tra le parti.";
        let s = summarize(text, 3);
        assert_eq!(s.len(), 3);
        assert!(s.iter().all(|x| x.contains("contratto")), "{s:?}");
        // Reading order is kept.
        assert!(s[0].contains("via Roma"));
    }

    #[test]
    fn short_texts_come_back_whole() {
        assert_eq!(summarize("Una frase sola, ma abbastanza lunga da contare.", 5).len(), 1);
        assert!(summarize("", 5).is_empty());
    }
}
