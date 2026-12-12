//! Bridge deals (PBN): each board's four hands laid out by compass.

use super::chess::tag_pair;
use super::text_of;
use crate::game::Src;
use crate::schema::{Body, Card, Doc};

/// One board: its tag pairs, in file order.
type Board = Vec<(String, String)>;

const SEATS: [&str; 4] = ["North", "East", "South", "West"];
const SUITS: [char; 4] = ['♠', '♥', '♦', '♣'];
const BOARD_CAP: usize = 2000;

/// The boards of a PBN text (a tag met twice opens the next one) — the
/// first [`BOARD_CAP`] kept, all counted.
fn boards(text: &str) -> (Vec<Board>, usize) {
    let (mut out, mut total, mut cur) = (Vec::new(), 0usize, Board::new());
    let mut close = |cur: &mut Board, out: &mut Vec<Board>| {
        if !cur.is_empty() {
            total += 1;
            let done = std::mem::take(cur);
            if out.len() < BOARD_CAP {
                out.push(done);
            }
        }
    };
    for line in text.lines().map(str::trim_start).filter(|l| !l.starts_with('%')) {
        if let Some((k, v)) = tag_pair(line) {
            if cur.iter().any(|(n, _)| *n == k) {
                close(&mut cur, &mut out);
            }
            cur.push((k, v));
        }
    }
    close(&mut cur, &mut out);
    (out, total)
}

fn tag<'a>(b: &'a Board, k: &str) -> &'a str {
    b.iter().find(|(n, v)| n == k && !v.is_empty() && v != "?" && v != "#").map_or("", |(_, v)| v)
}

/// A deal's hands by seat (North, East, South, West), each as its four
/// suits (spades first); a hand not given is `None`.
fn deal(v: &str) -> Option<[Option<[String; 4]>; 4]> {
    let (first, hands) = v.split_once(':')?;
    let first = "NESW".find(first.trim())?;
    let mut out = [None, None, None, None];
    for (i, hand) in hands.split_whitespace().take(4).enumerate() {
        if hand == "-" {
            continue;
        }
        let suits: Vec<&str> = hand.split('.').collect();
        let cards = |s: &str| s.chars().all(|c| "AKQJT98765432".contains(c.to_ascii_uppercase()));
        if suits.len() != 4 || !suits.iter().all(|s| cards(s)) {
            return None;
        }
        out[(first + i) % 4] = Some([0, 1, 2, 3].map(|s| suits[s].to_ascii_uppercase()));
    }
    Some(out)
}

/// A hand's four lines: `♠ AKQ`, a void as `—`.
fn lines(hand: &Option<[String; 4]>) -> Vec<String> {
    match hand {
        None => vec!["(not given)".to_string()],
        Some(suits) => {
            SUITS.iter().zip(suits).map(|(s, c)| format!("{s} {}", if c.is_empty() { "—" } else { c })).collect()
        }
    }
}

/// High-card points: ace 4, king 3, queen 2, jack 1.
fn points(hand: &[String; 4]) -> usize {
    hand.iter().flat_map(|s| s.chars()).map(|c| "JQKA".find(c).map_or(0, |i| i + 1)).sum()
}

/// The four hands as a diagram: North above, West and East beside the
/// table, South below.
fn diagram(hands: &[Option<[String; 4]>; 4]) -> String {
    let block = |seat: usize| {
        let mut l = vec![SEATS[seat].to_string()];
        l.extend(lines(&hands[seat]));
        l
    };
    let width = |l: &[String]| l.iter().map(|s| s.chars().count()).max().unwrap_or(0);
    let (north, east, south, west) = (block(0), block(1), block(2), block(3));
    let left = width(&west) + 4;
    let mid = width(&north).max(width(&south)) + 4;
    let mut out = String::new();
    let pad = |s: &str, n: usize| format!("{s}{}", " ".repeat(n.saturating_sub(s.chars().count())));
    for l in &north {
        out.push_str(&format!("{}{l}\n", " ".repeat(left)));
    }
    out.push('\n');
    for i in 0..west.len().max(east.len()) {
        let (w, e) = (west.get(i).map_or("", |s| s), east.get(i).map_or("", |s| s));
        out.push_str(format!("{}{e}", pad(w, left + mid)).trim_end());
        out.push('\n');
    }
    out.push('\n');
    for l in &south {
        out.push_str(&format!("{}{l}\n", " ".repeat(left)));
    }
    out
}

fn vulnerable(v: &str) -> &str {
    match v {
        "None" | "Love" | "-" => "none",
        "NS" => "North–South",
        "EW" => "East–West",
        "All" | "Both" => "both sides",
        other => other,
    }
}

fn seat(v: &str) -> &str {
    "NESW".find(v).filter(|_| v.len() == 1).map_or(v, |i| SEATS[i])
}

/// `4S by South · 10 tricks`: what was played, as far as the tags say.
fn played(b: &Board) -> String {
    let mut out = Vec::new();
    match (tag(b, "Contract"), tag(b, "Declarer")) {
        ("", _) => {}
        ("Pass", _) => out.push("passed out".to_string()),
        (c, "") => out.push(c.to_string()),
        (c, d) => out.push(format!("{c} by {}", seat(d))),
    }
    if let Ok(n) = tag(b, "Result").parse::<u32>() {
        out.push(format!("{n} tricks"));
    }
    out.join(" · ")
}

/// A PBN file: one board as its diagram, many as cards.
pub(super) fn read(src: &Src) -> Result<Doc, String> {
    let (text, cut) = text_of(src);
    let (list, total) = boards(&text);
    let mut doc = src.doc("pbn");
    if cut {
        doc = doc.note("only the file's first 4 MB are read");
    }
    let name =
        |b: &Board| if tag(b, "Board").is_empty() { String::new() } else { format!("board {}", tag(b, "Board")) };
    match &list[..] {
        [] => Err("no board: no tag pairs".into()),
        [b] => {
            let hands = deal(tag(b, "Deal"));
            let summary: Vec<String> =
                ["Bridge deal".to_string(), name(b), played(b)].into_iter().filter(|s| !s.is_empty()).collect();
            doc = doc.summary(summary.join(" · "));
            for (k, tagname) in [("event", "Event"), ("site", "Site"), ("date", "Date"), ("board", "Board")] {
                if !tag(b, tagname).is_empty() {
                    doc = doc.meta(k, tag(b, tagname));
                }
            }
            for s in SEATS {
                if !tag(b, s).is_empty() {
                    doc = doc.meta(s.to_lowercase(), tag(b, s));
                }
            }
            if !tag(b, "Dealer").is_empty() {
                doc = doc.meta("dealer", seat(tag(b, "Dealer")));
            }
            if !tag(b, "Vulnerable").is_empty() {
                doc = doc.meta("vulnerable", vulnerable(tag(b, "Vulnerable")));
            }
            if !played(b).is_empty() {
                doc = doc.meta("played", played(b));
            }
            if !tag(b, "Scoring").is_empty() {
                doc = doc.meta("scoring", tag(b, "Scoring"));
            }
            let Some(hands) = hands else {
                return Ok(doc.note("the board has no deal that can be read"));
            };
            let hcp: Vec<String> = SEATS
                .iter()
                .zip(&hands)
                .filter_map(|(s, h)| h.as_ref().map(|h| format!("{s} {}", points(h))))
                .collect();
            let text = diagram(&hands);
            let lines = text.lines().count();
            Ok(doc.meta("high-card points", hcp.join(" · ")).body(Body::Text { text, lang: None, mono: true, lines }))
        }
        many => {
            if total > many.len() {
                doc = doc.note(format!("the first {} of {total} boards are shown", many.len()));
            }
            let cards = many
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let mut l = Vec::new();
                    let lead: Vec<String> = [
                        Some(tag(b, "Dealer")).filter(|d| !d.is_empty()).map(|d| format!("dealer {}", seat(d))),
                        Some(tag(b, "Vulnerable"))
                            .filter(|v| !v.is_empty())
                            .map(|v| format!("vulnerable: {}", vulnerable(v))),
                    ]
                    .into_iter()
                    .flatten()
                    .collect();
                    if !lead.is_empty() {
                        l.push(lead.join(" · "));
                    }
                    if let Some(hands) = deal(tag(b, "Deal")) {
                        for (s, h) in SEATS.iter().zip(&hands) {
                            l.push(format!("{s}: {}", lines(h).join("  ")));
                        }
                    }
                    let title = match (name(b), played(b)) {
                        (n, p) if n.is_empty() && p.is_empty() => tag(b, "Event").to_string(),
                        (n, p) => [n, p].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "),
                    };
                    Card { kind: format!("deal {}", i + 1), title, lines: l }
                })
                .collect();
            Ok(doc
                .summary(format!("Bridge deals · {total}"))
                .meta("boards", total.to_string())
                .body(Body::Cards { cards }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::probe::{meta, view};

    /// A made-up deal: 13 cards a hand, West void in spades.
    const ONE: &str = "% PBN 2.1\n[Event \"Club pairs\"]\n[Board \"3\"]\n[Dealer \"S\"]\n[Vulnerable \"EW\"]\n\
        [Deal \"S:AKQ32.A54.K2.QJ4 .KQJ9.QJT98.T987 JT9.T32.A43.AK32 87654.876.765.65\"]\n\
        [Declarer \"S\"]\n[Contract \"4S\"]\n[Result \"11\"]\n";

    #[test]
    fn a_deal_is_laid_out_by_compass() {
        let (id, doc) = view("one.pbn", ONE.as_bytes());
        assert_eq!(id, "pbn");
        assert_eq!(doc.summary, "Bridge deal · board 3 · 4S by South · 11 tricks");
        assert_eq!(meta(&doc, "dealer"), "South");
        assert_eq!(meta(&doc, "vulnerable"), "East–West");
        assert_eq!(meta(&doc, "high-card points"), "North 12 · East 0 · South 19 · West 9");
        let Body::Text { text, mono: true, .. } = &doc.body else { panic!("{:?}", doc.body) };
        let l: Vec<&str> = text.lines().collect();
        // North on top, South (the first hand given) at the bottom, West
        // left of East, a void as a dash.
        assert_eq!((l[0].trim(), l[1].trim()), ("North", "♠ JT9"));
        assert!(l[6].starts_with("West") && l[6].ends_with("East"), "{text}");
        assert!(l[7].starts_with("♠ —") && l[7].ends_with("♠ 87654"), "{text}");
        assert_eq!((l[12].trim(), l[13].trim(), l[16].trim()), ("South", "♠ AKQ32", "♣ QJ4"));
    }

    #[test]
    fn many_boards_are_cards() {
        let two = format!(
            "{ONE}\n[Event \"Club pairs\"]\n[Board \"4\"]\n[Deal \"N:- - - AKQJT98765432...\"]\n[Contract \"Pass\"]\n"
        );
        let (id, doc) = view("two.pbn", two.as_bytes());
        assert_eq!((id, doc.summary.as_str()), ("pbn", "Bridge deals · 2"));
        let Body::Cards { cards } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(cards[0].title, "board 3 · 4S by South · 11 tricks");
        assert_eq!(cards[1].title, "board 4 · passed out");
        assert_eq!(cards[1].lines[3], "West: ♠ AKQJT98765432  ♥ —  ♦ —  ♣ —");
        assert_eq!(cards[1].lines[0], "North: (not given)");
        // A deal that is no deal is said, not drawn; cuts never panic.
        let (_, doc) = view("bad.pbn", b"[Event \"x\"]\n[Deal \"N:hello\"]\n");
        assert_eq!(doc.notes, ["the board has no deal that can be read"]);
        (0..two.len()).filter(|i| two.is_char_boundary(*i)).for_each(|i| _ = boards(&two[..i]));
    }
}
