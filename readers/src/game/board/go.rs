//! SGF game records: a Go game played through to its final board
//! (captures taken), any other game as its root properties.

use super::draw::{Canvas, Rgb};
use super::text_of;
use crate::game::{Src, table};
use crate::schema::{Body, Card, Doc};
use crate::util;

/// One node of a game tree: its properties, each with its values.
type Node = Vec<(String, Vec<String>)>;

/// The games and nodes kept: a record past them is cut, and said so.
const GAME_CAP: usize = 2000;
const NODE_CAP: usize = 200_000;

/// The main line of every game in an SGF collection (the first
/// variation at each branch), and whether the caps cut it.
fn main_lines(text: &str) -> (Vec<Vec<Node>>, bool) {
    let b = text.as_bytes();
    let (mut games, mut cur, mut nodes, mut cut) = (Vec::<Vec<Node>>::new(), None::<Vec<Node>>, 0usize, false);
    // Past the first `)` the main line is whole: the rest of the game
    // is other variations.
    let (mut depth, mut done, mut i) = (0usize, false, 0usize);
    while i < b.len() {
        match b[i] {
            b'(' => {
                if depth == 0 {
                    if games.len() >= GAME_CAP {
                        cut = true;
                        break;
                    }
                    (cur, done) = (Some(Vec::new()), false);
                }
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                done = true;
                if depth == 0 {
                    games.extend(cur.take());
                }
                i += 1;
            }
            b';' => {
                i += 1;
                if !done && let Some(g) = &mut cur {
                    if nodes >= NODE_CAP {
                        cut = true;
                        done = true;
                    } else {
                        nodes += 1;
                        g.push(Node::new());
                    }
                }
            }
            b'A'..=b'Z' | b'a'..=b'z' => {
                // FF[3] wrote `GaMe`: the capitals are the identifier.
                let start = i;
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let id: String =
                    b[start..i].iter().filter(|c| c.is_ascii_uppercase()).map(|c| char::from(*c)).collect();
                let mut values = Vec::new();
                loop {
                    let mut j = i;
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if b.get(j) != Some(&b'[') {
                        break;
                    }
                    let (value, end) = value(b, j + 1);
                    values.push(value);
                    i = end;
                }
                if !done
                    && !values.is_empty()
                    && let Some(node) = cur.as_mut().and_then(|g| g.last_mut())
                {
                    node.push((id, values));
                }
            }
            b'[' => i = value(b, i + 1).1,
            _ => i += 1,
        }
    }
    games.extend(cur);
    (games, cut)
}

/// A property value from `at` (just past its `[`) to its `]`, escapes
/// undone, and where the scan goes on.
fn value(b: &[u8], mut at: usize) -> (String, usize) {
    let mut out = Vec::new();
    while at < b.len() && b[at] != b']' {
        if b[at] == b'\\' {
            at += 1;
            // An escaped line break is no break at all.
            if matches!(b.get(at), Some(b'\n' | b'\r')) {
                at += 1;
                continue;
            }
        }
        out.extend(b.get(at));
        at += 1;
    }
    (String::from_utf8_lossy(&out).into_owned(), (at + 1).min(b.len()))
}

/// A Go board: 0 empty, 1 black, 2 white; row 0 is the top.
struct Goban {
    cols: usize,
    rows: usize,
    at: Vec<u8>,
    /// Stones taken by black, by white.
    taken: [usize; 2],
    last: Option<usize>,
}

/// `a`–`z` then `A`–`Z`: an SGF coordinate.
fn coord(c: u8) -> Option<usize> {
    match c {
        b'a'..=b'z' => Some(usize::from(c - b'a')),
        b'A'..=b'Z' => Some(usize::from(c - b'A') + 26),
        _ => None,
    }
}

impl Goban {
    fn point(&self, s: &[u8]) -> Option<usize> {
        let (x, y) = (coord(*s.first()?)?, coord(*s.get(1)?)?);
        (x < self.cols && y < self.rows).then_some(y * self.cols + x)
    }

    /// The points a setup value names: one, or a rectangle `aa:cc`.
    fn points(&self, v: &str) -> Vec<usize> {
        let b = v.as_bytes();
        match (self.point(b), b.get(2), self.point(b.get(3..).unwrap_or(&[]))) {
            (Some(a), Some(b':'), Some(z)) => {
                let (x0, y0, x1, y1) = (a % self.cols, a / self.cols, z % self.cols, z / self.cols);
                (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).map(|(x, y)| y * self.cols + x).collect()
            }
            (Some(a), _, _) => vec![a],
            _ => Vec::new(),
        }
    }

    fn neighbours(&self, p: usize) -> impl Iterator<Item = usize> {
        let (x, y, c, r) = (p % self.cols, p / self.cols, self.cols, self.rows);
        [(x > 0).then(|| p - 1), (x + 1 < c).then(|| p + 1), (y > 0).then(|| p - c), (y + 1 < r).then(|| p + c)]
            .into_iter()
            .flatten()
    }

    /// The group of the stone on `p`, and whether it has a liberty.
    fn group(&self, p: usize) -> (Vec<usize>, bool) {
        let (color, mut seen, mut stack, mut group, mut free) =
            (self.at[p], vec![false; self.at.len()], vec![p], Vec::new(), false);
        seen[p] = true;
        while let Some(q) = stack.pop() {
            group.push(q);
            for n in self.neighbours(q) {
                free |= self.at[n] == 0;
                if self.at[n] == color && !seen[n] {
                    seen[n] = true;
                    stack.push(n);
                }
            }
        }
        (group, free)
    }

    /// A stone played on `p`: the other side's groups left without a
    /// liberty are taken, then the stone's own (a suicide is removed).
    fn play(&mut self, color: u8, p: usize) {
        self.at[p] = color;
        self.last = Some(p);
        let near: Vec<usize> = self.neighbours(p).collect();
        for n in near {
            if self.at[n] == 3 - color {
                let (group, free) = self.group(n);
                if !free {
                    self.taken[usize::from(color - 1)] += group.len();
                    group.iter().for_each(|q| self.at[*q] = 0);
                }
            }
        }
        let (group, free) = self.group(p);
        if !free {
            self.taken[usize::from(2 - color)] += group.len();
            group.iter().for_each(|q| self.at[*q] = 0);
            self.last = None;
        }
    }

    /// The board drawn: lines, star points, stones, the last move dotted.
    fn draw(&self) -> Option<Body> {
        #[allow(non_snake_case)]
        let (WOOD, LINE, BLACK, WHITE, RING): (Rgb, Rgb, Rgb, Rgb, Rgb) =
            ([222, 180, 100], [60, 45, 20], [24, 24, 24], [245, 245, 245], [70, 70, 70]);
        let cell = (720 / self.cols.max(self.rows) as i64).clamp(12, 40);
        let (w, h) = ((self.cols as i64 + 1) * cell, (self.rows as i64 + 1) * cell);
        let mut c = Canvas::new(w as u32, h as u32, WOOD);
        let xy = |p: usize| (cell + (p % self.cols) as i64 * cell, cell + (p / self.cols) as i64 * cell);
        for x in 0..self.cols as i64 {
            c.rect(cell + x * cell, cell, 1, (self.rows as i64 - 1) * cell + 1, LINE);
        }
        for y in 0..self.rows as i64 {
            c.rect(cell, cell + y * cell, (self.cols as i64 - 1) * cell + 1, 1, LINE);
        }
        for (x, y) in stars(self.cols, self.rows) {
            c.disc(cell + x as i64 * cell, cell + y as i64 * cell, (cell / 8).max(2), LINE);
        }
        let r = cell / 2 - 1;
        for (p, stone) in self.at.iter().enumerate().filter(|(_, s)| **s != 0) {
            let (x, y) = xy(p);
            if *stone == 1 {
                c.disc(x, y, r, BLACK);
            } else {
                c.disc(x, y, r, RING);
                c.disc(x, y, r - 1, WHITE);
            }
        }
        if let Some(p) = self.last.filter(|p| self.at[*p] != 0) {
            let (x, y) = xy(p);
            c.disc(x, y, (r / 3).max(1), if self.at[p] == 1 { WHITE } else { BLACK });
        }
        c.body()
    }
}

/// The star points of a 9, 13 or 19 board (none on other sizes).
fn stars(cols: usize, rows: usize) -> Vec<(usize, usize)> {
    if cols != rows || !matches!(cols, 9 | 13 | 19) {
        return Vec::new();
    }
    let (near, mid, far) = (if cols == 9 { 2 } else { 3 }, cols / 2, cols - 1 - if cols == 9 { 2 } else { 3 });
    let mut out = vec![(near, near), (far, near), (near, far), (far, far), (mid, mid)];
    if cols == 19 {
        out.extend([(mid, near), (mid, far), (near, mid), (far, mid)]);
    }
    out
}

/// What a game number (`GM`) names.
fn game_name(gm: &str) -> String {
    let names = [
        "Go",
        "Othello",
        "Chess",
        "Gomoku / Renju",
        "Nine Men's Morris",
        "Backgammon",
        "Chinese chess",
        "Shogi",
        "Lines of Action",
    ];
    match gm.trim().parse::<usize>() {
        Ok(n @ 1..=9) => names[n - 1].to_string(),
        Ok(11) => "Hex".to_string(),
        Ok(n) => format!("game {n}"),
        Err(_) => "Go".to_string(),
    }
}

/// `B+R` as words.
fn result_words(re: &str) -> String {
    let (who, how) = match re.split_once('+') {
        Some(("B", how)) => ("Black", how),
        Some(("W", how)) => ("White", how),
        _ => {
            return match re {
                "0" | "Draw" | "Jigo" => "draw".into(),
                "Void" => "no result".into(),
                other => other.to_string(),
            };
        }
    };
    match how {
        "R" | "Resign" => format!("{who} wins by resignation"),
        "T" | "Time" => format!("{who} wins on time"),
        "F" | "Forfeit" => format!("{who} wins by forfeit"),
        "" => format!("{who} wins"),
        n => format!("{who} wins by {n}"),
    }
}

/// One game as it is read: its root, its moves, its final board.
struct Record<'a> {
    root: &'a Node,
    go: bool,
    moves: usize,
    board: Option<Goban>,
}

fn prop<'a>(node: &'a Node, id: &str) -> &'a str {
    node.iter().find(|(k, _)| k == id).and_then(|(_, v)| v.first()).map_or("", |v| v.trim())
}

fn record(nodes: &[Node]) -> Option<Record<'_>> {
    let root = nodes.first()?;
    let go = matches!(prop(root, "GM"), "" | "1");
    let moved = |n: &Node| n.iter().any(|(k, _)| k == "B" || k == "W");
    let moves = nodes.iter().filter(|n| moved(n)).count();
    if !go {
        return Some(Record { root, go, moves, board: None });
    }
    let size = prop(root, "SZ");
    let (c, r) = size.split_once(':').unwrap_or((size, size));
    let side = |s: &str| s.trim().parse::<usize>().ok().filter(|n| (1..=52).contains(n));
    let (cols, rows) = match (side(c), side(r)) {
        (Some(c), Some(r)) => (c, r),
        _ => (19, 19),
    };
    let mut board = Goban { cols, rows, at: vec![0; cols * rows], taken: [0; 2], last: None };
    for node in nodes {
        for (id, values) in node {
            match id.as_str() {
                "AB" | "AW" | "AE" => {
                    let stone = [1, 2, 0][usize::from(id == "AW") + 2 * usize::from(id == "AE")];
                    for p in values.iter().flat_map(|v| board.points(v)).collect::<Vec<_>>() {
                        board.at[p] = stone;
                    }
                }
                // An empty move, or `tt` on a board without a 20th line, is a pass.
                "B" | "W" => {
                    let v = values.first().map_or("", |v| v.trim());
                    if let Some(p) = board.point(v.as_bytes()) {
                        board.play(if id == "B" { 1 } else { 2 }, p);
                    }
                }
                _ => {}
            }
        }
    }
    Some(Record { root, go, moves, board: Some(board) })
}

impl Record<'_> {
    fn players(&self) -> String {
        let who = |name: &str, rank: &str| match (prop(self.root, name), prop(self.root, rank)) {
            ("", _) => "?".to_string(),
            (n, "") => n.to_string(),
            (n, r) => format!("{n} ({r})"),
        };
        format!("{} – {}", who("PB", "BR"), who("PW", "WR"))
    }

    /// The root's facts, in the order a person asks for them.
    fn facts(&self) -> Vec<(&'static str, String)> {
        let root = self.root;
        let mut out = vec![("game", game_name(prop(root, "GM")))];
        let mut add = |k: &'static str, v: String| {
            if !v.is_empty() {
                out.push((k, v));
            }
        };
        add("name", prop(root, "GN").to_string());
        if self.go {
            add("black", prop(root, "PB").to_string());
            add("black rank", prop(root, "BR").to_string());
            add("white", prop(root, "PW").to_string());
            add("white rank", prop(root, "WR").to_string());
            if let Some(b) = &self.board {
                add("board", format!("{}×{}", b.cols, b.rows));
            }
            add("komi", prop(root, "KM").to_string());
            add("handicap", prop(root, "HA").to_string());
        } else {
            add("first player", prop(root, "PB").to_string());
            add("second player", prop(root, "PW").to_string());
            add("board", prop(root, "SZ").to_string());
        }
        add("result", result_words(prop(root, "RE")));
        add("date", prop(root, "DT").to_string());
        add("event", prop(root, "EV").to_string());
        add("round", prop(root, "RO").to_string());
        add("place", prop(root, "PC").to_string());
        add("rules", prop(root, "RU").to_string());
        add("time limit", prop(root, "TM").to_string());
        add("written by", prop(root, "AP").to_string());
        add("moves", self.moves.to_string());
        if let Some(b) = &self.board {
            let n = |s: u8| b.at.iter().filter(|q| **q == s).count();
            add("on the board", format!("{} black · {} white", n(1), n(2)));
            add("captured", format!("black took {} · white took {}", b.taken[0], b.taken[1]));
        }
        out
    }
}

/// An SGF file: one Go game as its final board, another game as its
/// root properties, a collection as cards.
pub(super) fn read(src: &Src) -> Result<Doc, String> {
    let (text, cut) = text_of(src);
    let (games, capped) = main_lines(&text);
    let records: Vec<Record> = games.iter().filter_map(|g| record(g)).collect();
    let mut doc = src.doc("sgf");
    if cut {
        doc = doc.note("only the file's first 4 MB are read");
    }
    if capped {
        doc = doc.note("the record is longer than is read: its first games and moves are shown");
    }
    let moves = |r: &Record| util::counted(r.moves, "move", "moves");
    match &records[..] {
        [] => Err("no game tree: no `(;` with properties".into()),
        [r] => {
            let re = prop(r.root, "RE");
            let lead = if r.go {
                format!("Go · {}", r.players())
            } else {
                format!("SGF · {}", game_name(prop(r.root, "GM")))
            };
            let summary: Vec<String> = [lead, re.to_string(), moves(r)].into_iter().filter(|s| !s.is_empty()).collect();
            doc = r.facts().into_iter().fold(doc.summary(summary.join(" · ")), |d, (k, v)| d.meta(k, v));
            Ok(match r.board.as_ref().map(Goban::draw) {
                Some(Some(body)) => doc.body(body),
                Some(None) => doc,
                None => {
                    let rows = r.root.iter().map(|(k, v)| vec![k.clone(), v.join(", ")]).collect();
                    doc.body(table(&["property", "value"], rows))
                }
            })
        }
        many => {
            let cards = many
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let lines = r
                        .facts()
                        .into_iter()
                        .filter(|(k, _)| !matches!(*k, "black" | "white" | "black rank" | "white rank"))
                        .map(|(k, v)| format!("{k}: {v}"))
                        .collect();
                    Card { kind: format!("game {}", i + 1), title: r.players(), lines }
                })
                .collect();
            Ok(doc
                .summary(format!("SGF collection · {} games", many.len()))
                .meta("games", many.len().to_string())
                .body(Body::Cards { cards }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::probe::{meta, pixels, view};

    /// A made-up 9×9 game: white's stone on the corner is taken, a pass,
    /// a side variation that is not the main line.
    const GAME: &str = "(;GM[1]FF[4]SZ[9]PB[Ada]BR[2k]PW[Bo]WR[1d]KM[5.5]RE[B+R]DT[2024-03-09]C[an \\] escaped]\n\
        ;B[ba];W[aa];B[ab](;W[ee];B[];W[tt])(;W[gg];B[hh]))";

    #[test]
    fn a_go_game_is_played_to_its_final_board() {
        let (id, doc) = view("game.sgf", GAME.as_bytes());
        assert_eq!(id, "sgf");
        assert_eq!(doc.summary, "Go · Ada (2k) – Bo (1d) · B+R · 6 moves");
        assert_eq!(meta(&doc, "result"), "Black wins by resignation");
        assert_eq!(meta(&doc, "board"), "9×9");
        assert_eq!(meta(&doc, "on the board"), "2 black · 1 white");
        assert_eq!(meta(&doc, "captured"), "black took 1 · white took 0");
        // 9 lines, 40 px apart: the taken corner is bare wood under its
        // lines' crossing, b1 is black, the centre holds the last stone
        // (white, dotted black), a star point is drawn.
        let (w, h, px) = pixels(&doc);
        assert_eq!((w, h), (400, 400));
        crate::game::probe::keep_png(&doc, "go-9");
        let big = "(;GM[1]SZ[19]AB[dd][pp];W[pd];B[dp];W[qq];B[qp];W[pq];B[oq];W[or];B[nr];W[pr];B[rr])";
        crate::game::probe::keep_png(&view("big.sgf", big.as_bytes()).1, "go-19");
        let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize..][..3].to_vec();
        assert_eq!(at(40 + 6, 40 + 6), [222, 180, 100]);
        assert_eq!(at(80, 40 + 6), [24, 24, 24]);
        assert_eq!(at(40, 80 + 6), [24, 24, 24]);
        assert_eq!(at(200 + 10, 200), [245, 245, 245]);
        assert_eq!(at(200, 200), [24, 24, 24]);
        assert_eq!(at(120, 120), [60, 45, 20]);
    }

    #[test]
    fn groups_live_by_their_liberties() {
        // A two-stone white group in the corner is taken whole; setup
        // stones and a cleared rectangle stand as written.
        let g = "(;GM[1]SZ[5]AB[ac][bb][ca]AW[aa][ab][dd:ee]AE[ee];B[ba])";
        let (games, _) = main_lines(g);
        let r = record(&games[0]).unwrap();
        let b = r.board.as_ref().unwrap();
        assert_eq!((b.at[0], b.at[5], b.taken), (0, 0, [2, 0]));
        assert_eq!(b.at.iter().filter(|s| **s == 2).count(), 3);
        // A suicide leaves no stone and counts for the other side.
        let (games, _) = main_lines("(;SZ[3]AB[ab][ba];W[aa])");
        let r = record(&games[0]).unwrap();
        assert_eq!((r.board.as_ref().unwrap().at[0], r.board.as_ref().unwrap().taken), (0, [1, 0]));
        // A rectangular board, big-board letters, and a point off it.
        let (games, _) = main_lines("(;SZ[30:4];B[Dd];W[Ee];B[zz])");
        let b = record(&games[0]).unwrap().board.unwrap();
        assert_eq!((b.cols, b.rows, b.at[3 * 30 + 29]), (30, 4, 1));
        assert!(b.draw().is_some());
    }

    #[test]
    fn other_games_and_collections_read_as_facts() {
        let (id, doc) = view("hex.sgf", b"(;FF[4]GM[11]SZ[11]PB[Ada]RE[B+];B[ff];W[gg])");
        assert_eq!((id, doc.summary.as_str()), ("sgf", "SGF · Hex · B+ · 2 moves"));
        assert_eq!(meta(&doc, "result"), "Black wins");
        assert!(matches!(&doc.body, Body::Table { rows, .. } if rows[1] == ["GM", "11"]));
        let two = format!("{GAME}\n(;GM[1]SZ[13]PB[Cy]PW[Di];B[cc])");
        let (_, doc) = view("two.sgf", two.as_bytes());
        assert_eq!(doc.summary, "SGF collection · 2 games");
        let Body::Cards { cards } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(cards[1].title, "Cy – Di");
        assert!(cards[1].lines.contains(&"board: 13×13".to_string()), "{:?}", cards[1].lines);
        // Any cut, and any depth of nesting, reads without a panic.
        (0..two.len()).for_each(|i| main_lines(&two[..i]).0.iter().for_each(|g| _ = record(g)));
        let deep = "(;".repeat(100_000);
        assert!(main_lines(&deep).0.len() <= 1);
    }
}
