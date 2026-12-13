//! Chess: a position (FEN, EPD) drawn as a board, and games (PGN)
//! played through move by move to the position they end in.

use super::draw::{Canvas, Rgb, glyph};
use super::text_of;
use crate::game::{Src, table};
use crate::schema::{Body, Card, Doc};
use crate::util;

/// A position: the board (a1 is 0, h8 is 63; a square holds its FEN
/// letter or 0), the side to move, and what a move's legality needs.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pos {
    sq: [u8; 64],
    white: bool,
    /// Castling rights, `K`, `Q`, `k`, `q`: the square of the rook that
    /// may still castle (any file, as Chess960 starts have it).
    castle: [Option<usize>; 4],
    /// The square a pawn just passed over.
    ep: Option<usize>,
    half: u32,
    full: u32,
}

const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/// The square `df` files and `dr` ranks from `sq`, when on the board.
fn step(sq: usize, df: i32, dr: i32) -> Option<usize> {
    let (f, r) = (sq as i32 % 8 + df, sq as i32 / 8 + dr);
    ((0..8).contains(&f) && (0..8).contains(&r)).then_some((r * 8 + f) as usize)
}

const KNIGHT: [(i32, i32); 8] = [(1, 2), (2, 1), (2, -1), (1, -2), (-1, -2), (-2, -1), (-2, 1), (-1, 2)];
const DIAG: [(i32, i32); 4] = [(1, 1), (1, -1), (-1, -1), (-1, 1)];
const LINE: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// `e4` as a square.
fn square(s: &[u8]) -> Option<usize> {
    match s {
        [f @ b'a'..=b'h', r @ b'1'..=b'8'] => Some(usize::from(r - b'1') * 8 + usize::from(f - b'a')),
        _ => None,
    }
}

fn name(sq: usize) -> String {
    format!("{}{}", char::from(b'a' + (sq % 8) as u8), sq / 8 + 1)
}

impl Pos {
    /// A FEN's position: the placement and the side are required, the
    /// rest defaults (an EPD has operations where a FEN has counters).
    pub fn from_fen(s: &str) -> Option<Pos> {
        let mut fields = s.split_whitespace();
        let mut sq = [0u8; 64];
        let ranks: Vec<&str> = fields.next()?.split('/').collect();
        if ranks.len() != 8 {
            return None;
        }
        for (i, rank) in ranks.iter().enumerate() {
            let mut f = 0usize;
            for c in rank.bytes() {
                match c {
                    b'1'..=b'8' => f += usize::from(c - b'0'),
                    _ if b"PNBRQKpnbrqk".contains(&c) && f < 8 => {
                        sq[(7 - i) * 8 + f] = c;
                        f += 1;
                    }
                    _ => return None,
                }
            }
            if f != 8 {
                return None;
            }
        }
        let white = match fields.next()? {
            "w" => true,
            "b" => false,
            _ => return None,
        };
        let rights = fields.next().unwrap_or("-");
        // `K`/`Q` name the outermost rook on that side of the king; a
        // file letter (Shredder-FEN, `HAha`) names its rook.
        let mut castle = [None; 4];
        for c in rights.bytes().filter(|c| *c != b'-') {
            let white = c.is_ascii_uppercase();
            let (base, rook) = if white { (0, b'R') } else { (56, b'r') };
            let king = (base..base + 8).find(|s| sq[*s] == if white { b'K' } else { b'k' });
            let at = match c.to_ascii_lowercase() {
                b'k' => king.and_then(|k| (k + 1..base + 8).rev().find(|s| sq[*s] == rook)),
                b'q' => king.and_then(|k| (base..k).find(|s| sq[*s] == rook)),
                f @ b'a'..=b'h' => Some(base + usize::from(f - b'a')).filter(|s| sq[*s] == rook),
                _ => return None,
            };
            // A right with no king or rook at home is written by some
            // programs: it is no right, and no reason to refuse the rest.
            if let (Some(at), Some(k)) = (at, king) {
                castle[usize::from(!white) * 2 + usize::from(at < k)] = Some(at);
            }
        }
        let ep = match fields.next().unwrap_or("-") {
            "-" => None,
            e => Some(square(e.as_bytes()).filter(|q| matches!(q / 8, 2 | 5))?),
        };
        let half = fields.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let full = fields.next().and_then(|n| n.parse().ok()).unwrap_or(1);
        Some(Pos { sq, white, castle, ep, half, full })
    }

    /// The position as a FEN.
    pub fn fen(&self) -> String {
        let mut out = String::new();
        for r in (0..8).rev() {
            let mut gap = 0;
            for f in 0..8 {
                match self.sq[r * 8 + f] {
                    0 => gap += 1,
                    p => {
                        if gap > 0 {
                            out.push_str(&gap.to_string());
                        }
                        gap = 0;
                        out.push(char::from(p));
                    }
                }
            }
            if gap > 0 {
                out.push_str(&gap.to_string());
            }
            if r > 0 {
                out.push('/');
            }
        }
        let rights = self.letters();
        format!(
            "{out} {} {} {} {} {}",
            if self.white { 'w' } else { 'b' },
            if rights.is_empty() { "-" } else { &rights },
            self.ep.map(name).unwrap_or_else(|| "-".into()),
            self.half,
            self.full
        )
    }

    /// The rights as FEN letters: `KQkq` for rooks in the corners, the
    /// rook's file for any other (`Hah`).
    fn letters(&self) -> String {
        let letter = |(i, at): (usize, &Option<usize>)| {
            let at = (*at)?;
            let c = if at % 8 == if i % 2 == 0 { 7 } else { 0 } { b"kq"[i % 2] } else { b'a' + (at % 8) as u8 };
            Some(char::from(if i < 2 { c.to_ascii_uppercase() } else { c }))
        };
        self.castle.iter().enumerate().filter_map(letter).collect()
    }

    fn rights(&self) -> String {
        let r = self.letters();
        if r.is_empty() { "none".into() } else { r }
    }

    /// Whether `p` is a piece of the side `white`.
    fn own(p: u8, white: bool) -> bool {
        p != 0 && p.is_ascii_uppercase() == white
    }

    /// Whether a piece of the side `by_white` attacks `sq`.
    fn attacked(&self, sq: usize, by_white: bool) -> bool {
        let is = |at: Option<usize>, kinds: &[u8]| {
            at.is_some_and(|a| Self::own(self.sq[a], by_white) && kinds.contains(&self.sq[a].to_ascii_uppercase()))
        };
        // A pawn attacks one rank forward: it stands one rank behind.
        let back = if by_white { -1 } else { 1 };
        if is(step(sq, -1, back), b"P") || is(step(sq, 1, back), b"P") {
            return true;
        }
        if KNIGHT.iter().any(|(f, r)| is(step(sq, *f, *r), b"N")) {
            return true;
        }
        if DIAG.iter().chain(&LINE).any(|(f, r)| is(step(sq, *f, *r), b"K")) {
            return true;
        }
        let ray = |dirs: &[(i32, i32)], kinds: &[u8]| {
            dirs.iter().any(|(f, r)| {
                let mut at = step(sq, *f, *r);
                while let Some(a) = at {
                    if self.sq[a] != 0 {
                        return is(Some(a), kinds);
                    }
                    at = step(a, *f, *r);
                }
                false
            })
        };
        ray(&DIAG, b"BQ") || ray(&LINE, b"RQ")
    }

    /// Whether the mover's piece on `from` moves to `to` by its own
    /// rule (the king's safety aside; castling is its own move).
    fn reaches(&self, from: usize, to: usize) -> bool {
        let (p, target) = (self.sq[from], self.sq[to]);
        if from == to || Self::own(target, self.white) {
            return false;
        }
        let (df, dr) = (to as i32 % 8 - from as i32 % 8, to as i32 / 8 - from as i32 / 8);
        let clear = || {
            let (sf, sr) = (df.signum(), dr.signum());
            let mut at = step(from, sf, sr);
            while let Some(a) = at.filter(|a| *a != to) {
                if self.sq[a] != 0 {
                    return false;
                }
                at = step(a, sf, sr);
            }
            true
        };
        match p.to_ascii_uppercase() {
            b'N' => KNIGHT.contains(&(df, dr)),
            b'K' => df.abs() <= 1 && dr.abs() <= 1,
            b'B' => df.abs() == dr.abs() && clear(),
            b'R' => (df == 0 || dr == 0) && clear(),
            b'Q' => (df == 0 || dr == 0 || df.abs() == dr.abs()) && clear(),
            b'P' => {
                let (fwd, home) = if self.white { (1, 1) } else { (-1, 6) };
                match (df, dr) {
                    (0, d) if d == fwd => target == 0,
                    (0, d) if d == 2 * fwd => {
                        from / 8 == home && target == 0 && step(from, 0, fwd).is_some_and(|m| self.sq[m] == 0)
                    }
                    (-1 | 1, d) if d == fwd => target != 0 || self.ep == Some(to),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The mover's king's square.
    fn king(&self, white: bool) -> Option<usize> {
        self.sq.iter().position(|p| *p == if white { b'K' } else { b'k' })
    }

    /// Whether the side `white` stands in check.
    fn checked(&self, white: bool) -> bool {
        self.king(white).is_some_and(|k| self.attacked(k, !white))
    }

    /// Make the move: en passant takes its pawn, castling brings its
    /// rook, rights and counters follow.
    fn play(&mut self, from: usize, to: usize, promo: Option<u8>) {
        let p = self.sq[from];
        let pawn = p.eq_ignore_ascii_case(&b'p');
        let takes = self.sq[to] != 0 || (pawn && self.ep == Some(to));
        if pawn && self.ep == Some(to) && from % 8 != to % 8 {
            self.sq[from / 8 * 8 + to % 8] = 0;
        }
        self.sq[to] = match promo {
            Some(q) if self.white => q.to_ascii_uppercase(),
            Some(q) => q.to_ascii_lowercase(),
            None => p,
        };
        self.sq[from] = 0;
        self.ep = (pawn && from.abs_diff(to) == 16).then_some((from + to) / 2);
        for right in &mut self.castle {
            if right.is_some_and(|rook| rook == from || rook == to) {
                *right = None;
            }
        }
        if p.eq_ignore_ascii_case(&b'k') {
            self.no_castling();
        }
        self.half = if pawn || takes { 0 } else { self.half + 1 };
        self.turn();
    }

    /// The mover's king has moved: both its rights are gone.
    fn no_castling(&mut self) {
        let side = usize::from(!self.white) * 2;
        self.castle[side] = None;
        self.castle[side + 1] = None;
    }

    fn turn(&mut self) {
        if !self.white {
            self.full += 1;
        }
        self.white = !self.white;
    }

    /// A null move (`--`, `Z0`): the turn passes.
    fn pass(&mut self) {
        self.ep = None;
        self.half += 1;
        self.turn();
    }

    /// A piece from the hand set on an empty square (Crazyhouse's
    /// `N@f3`, `@e4`): whether it was in hand is not followed.
    pub fn drop(&mut self, token: &str) -> Result<(), String> {
        let t = token.trim_end_matches(['+', '#', '!', '?']);
        let (piece, to) = t.split_once('@').ok_or("not a move")?;
        let piece = match piece.as_bytes() {
            [] | [b'P'] => b'P',
            [c @ (b'N' | b'B' | b'R' | b'Q')] => *c,
            _ => return Err("no piece is dropped so".into()),
        };
        let to = square(to.as_bytes()).ok_or("not a move")?;
        if self.sq[to] != 0 {
            return Err("the square is taken".into());
        }
        if piece == b'P' && matches!(to / 8, 0 | 7) {
            return Err("no pawn is dropped on the first or last rank".into());
        }
        self.sq[to] = if self.white { piece } else { piece.to_ascii_lowercase() };
        if self.checked(self.white) {
            self.sq[to] = 0;
            return Err("the king would stay in check".into());
        }
        self.ep = None;
        self.half += 1;
        self.turn();
        Ok(())
    }

    /// Castle on the king's (`short`) or the queen's side, when the
    /// right, the empty squares and the king's safe path allow it: the
    /// king ends on the g or c file, the rook on f or d, wherever they
    /// started (Chess960).
    fn castles(&mut self, short: bool) -> Result<(), String> {
        let base = if self.white { 0 } else { 56 };
        let (king, rook) = if self.white { (b'K', b'R') } else { (b'k', b'r') };
        let right = self.castle[usize::from(!self.white) * 2 + usize::from(!short)];
        let king_at = (base..base + 8).find(|s| self.sq[*s] == king);
        let (Some(rook_at), Some(king_at)) = (right.filter(|r| self.sq[*r] == rook), king_at) else {
            return Err("the right to castle there is gone".into());
        };
        let (king_to, rook_to) = if short { (base + 6, base + 5) } else { (base + 2, base + 3) };
        let span = |a: usize, b: usize| a.min(b)..=a.max(b);
        if span(king_at, king_to).chain(span(rook_at, rook_to)).any(|s| s != king_at && s != rook_at && self.sq[s] != 0)
        {
            return Err("a piece stands between king and rook".into());
        }
        if span(king_at, king_to).any(|s| self.attacked(s, !self.white)) {
            return Err("the king would start in, cross or enter check".into());
        }
        self.sq[king_at] = 0;
        self.sq[rook_at] = 0;
        self.sq[king_to] = king;
        self.sq[rook_to] = rook;
        self.no_castling();
        self.ep = None;
        self.half += 1;
        self.turn();
        Ok(())
    }

    /// A move written as its two squares (`g1f3`, `e7e8q`, as engines
    /// do): `None` when the token is not of that shape or names no move
    /// (a pawn's `e2e4` is long algebraic too, and is left to SAN).
    fn coordinates(&mut self, t: &str) -> Option<Result<(), String>> {
        let b = t.as_bytes();
        let (from, to) = (square(b.get(..2)?)?, square(b.get(2..4)?)?);
        let promo = match b.get(4..) {
            Some([]) => None,
            Some([c]) if b"qrbnQRBN".contains(c) => Some(c.to_ascii_uppercase()),
            _ => return None,
        };
        let p = self.sq[from];
        if !Self::own(p, self.white) {
            return None;
        }
        if p.eq_ignore_ascii_case(&b'k') && promo.is_none() && from / 8 == to / 8 {
            // Castling: the king's two steps, or the king "taking" its
            // own rook (Chess960 engines).
            let own_rook = Self::own(self.sq[to], self.white) && self.sq[to].eq_ignore_ascii_case(&b'r');
            if own_rook || from.abs_diff(to) == 2 {
                return Some(self.castles(to > from));
            }
        }
        let last = if self.white { 7 } else { 0 };
        if (p.eq_ignore_ascii_case(&b'p') && to / 8 == last) != promo.is_some() || !self.reaches(from, to) {
            return None;
        }
        let mut after = self.clone();
        after.play(from, to, promo);
        if after.checked(self.white) {
            return Some(Err("the king would be left in check".into()));
        }
        *self = after;
        Some(Ok(()))
    }

    /// Play one move written in SAN (`Nbd2`, `exd6`, `O-O`, `a8=Q+`):
    /// the one legal move it names, or why there is none.
    pub fn san(&mut self, token: &str) -> Result<(), String> {
        let t = token.trim_end_matches(['+', '#', '!', '?']);
        match t {
            "O-O" | "0-0" => return self.castles(true),
            "O-O-O" | "0-0-0" => return self.castles(false),
            "--" | "Z0" | "0000" | "@@@@" => {
                self.pass();
                return Ok(());
            }
            _ => {}
        }
        if let Some(done) = self.coordinates(t) {
            return done;
        }
        let mut b: Vec<u8> = t.bytes().filter(|c| !matches!(c, b'x' | b'=' | b':' | b'-')).collect();
        let promo = match b.last() {
            Some(c @ (b'Q' | b'R' | b'B' | b'N')) if b.len() > 2 => {
                let c = *c;
                b.pop();
                Some(c)
            }
            _ => None,
        };
        let piece = match b.first() {
            Some(c @ (b'K' | b'Q' | b'R' | b'B' | b'N')) => {
                let c = *c;
                b.remove(0);
                c
            }
            Some(b'P') => {
                b.remove(0);
                b'P'
            }
            _ => b'P',
        };
        if b.len() < 2 || b.len() > 4 {
            return Err("not a move".into());
        }
        let to = square(&b[b.len() - 2..]).ok_or("not a move")?;
        let (mut file, mut rank) = (None, None);
        for c in &b[..b.len() - 2] {
            match c {
                b'a'..=b'h' => file = Some(usize::from(c - b'a')),
                b'1'..=b'8' => rank = Some(usize::from(c - b'1')),
                _ => return Err("not a move".into()),
            }
        }
        let last = if self.white { 7 } else { 0 };
        if (piece == b'P' && to / 8 == last) != promo.is_some() {
            return Err(if promo.is_some() { "nothing promotes there" } else { "the pawn must promote" }.into());
        }
        let mine = if self.white { piece } else { piece.to_ascii_lowercase() };
        let movers: Vec<usize> = (0..64)
            .filter(|from| self.sq[*from] == mine)
            .filter(|from| file.is_none_or(|f| from % 8 == f) && rank.is_none_or(|r| from / 8 == r))
            .filter(|from| self.reaches(*from, to))
            .filter(|from| {
                let mut after = self.clone();
                after.play(*from, to, promo);
                !after.checked(self.white)
            })
            .collect();
        match movers[..] {
            [from] => {
                self.play(from, to, promo);
                Ok(())
            }
            [] => Err("no piece can make that move".into()),
            _ => Err("more than one piece can make that move".into()),
        }
    }

    /// The board drawn: white at the bottom, a1 dark in the bottom-left
    /// corner, files and ranks named along the edges.
    pub fn draw(&self) -> Option<Body> {
        const SQ: i64 = 48;
        #[allow(non_snake_case)]
        let (LEFT, TOP, EDGE): (i64, i64, i64) = (22, 8, 22);
        #[allow(non_snake_case)]
        let (LIGHT, DARK, GROUND, INK): (Rgb, Rgb, Rgb, Rgb) =
            ([240, 217, 181], [181, 136, 99], [48, 46, 43], [220, 220, 215]);
        let side = (LEFT + 8 * SQ + TOP) as u32;
        let mut c = Canvas::new(side, (TOP + 8 * SQ + EDGE) as u32, GROUND);
        for (sq, &p) in self.sq.iter().enumerate() {
            let (f, r) = ((sq % 8) as i64, (sq / 8) as i64);
            let (x, y) = (LEFT + f * SQ, TOP + (7 - r) * SQ);
            c.rect(x, y, SQ, SQ, if (f + r) % 2 == 0 { DARK } else { LIGHT });
            if let Some(rows) = piece_mask(p.to_ascii_uppercase()) {
                let (fill, edge) =
                    if p.is_ascii_uppercase() { ([255, 255, 255], [0, 0, 0]) } else { ([28, 28, 28], [235, 235, 235]) };
                c.mask(x, y, &rows, 3, fill, Some(edge), 2);
            }
        }
        for i in 0..8u8 {
            let (file, rank) = (glyph(char::from(b'a' + i))?, glyph(char::from(b'8' - i))?);
            c.mask(LEFT + i64::from(i) * SQ + 19, TOP + 8 * SQ + 4, &file, 2, INK, None, 0);
            c.mask(6, TOP + i64::from(i) * SQ + 17, &rank, 2, INK, None, 0);
        }
        c.body()
    }
}

/// A piece's shape, 16×16 (`#` is the piece), by its upper-case letter.
fn piece_mask(p: u8) -> Option<[&'static str; 16]> {
    Some(match p {
        b'P' => [
            "................",
            "................",
            "................",
            "......####......",
            ".....######.....",
            ".....######.....",
            "......####......",
            ".....######.....",
            "......####......",
            "......####......",
            ".....######.....",
            "....########....",
            "...##########...",
            "...##########...",
            "................",
            "................",
        ],
        b'R' => [
            "................",
            "................",
            "...##.####.##...",
            "...##.####.##...",
            "...##########...",
            "...##########...",
            "....########....",
            "....########....",
            "....########....",
            "....########....",
            "....########....",
            "...##########...",
            "..############..",
            "..############..",
            "................",
            "................",
        ],
        b'N' => [
            "................",
            "................",
            "......##.#......",
            ".....######.....",
            "....########....",
            "...##.#######...",
            "..###########...",
            "..#####.#####...",
            "...###..#####...",
            ".......######...",
            "......#######...",
            ".....########...",
            "....##########..",
            "....##########..",
            "................",
            "................",
        ],
        b'B' => [
            "................",
            ".......##.......",
            ".......##.......",
            "......####......",
            ".....###.##.....",
            ".....##.###.....",
            ".....######.....",
            "......####......",
            "......####......",
            ".....######.....",
            "......####......",
            ".....######.....",
            "...##########...",
            "...##########...",
            "................",
            "................",
        ],
        b'Q' => [
            "................",
            "..#....##....#..",
            "..#..#.##.#..#..",
            "..#..#.##.#..#..",
            "..##.######.##..",
            "..##.######.##..",
            "...##########...",
            "...##########...",
            "....########....",
            "....########....",
            "....########....",
            "...##########...",
            "..############..",
            "..############..",
            "................",
            "................",
        ],
        b'K' => [
            "................",
            ".......##.......",
            ".....######.....",
            ".......##.......",
            "...###.##.###...",
            "..############..",
            "..############..",
            "..############..",
            "...##########...",
            "....########....",
            "....########....",
            "...##########...",
            "..############..",
            "..############..",
            "................",
            "................",
        ],
        _ => return None,
    })
}

/// Whether a line opens as a position: eight ranks and a side to move.
pub(super) fn is_fen(line: &str) -> bool {
    Pos::from_fen(line).is_some()
}

/// A FEN or EPD file: one position drawn, or a table of many.
pub(super) fn read_fen(src: &Src) -> Result<Doc, String> {
    let (text, cut) = text_of(src);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    // What follows the four position fields: a FEN's two counters, or
    // an EPD's operations.
    let rest = |l: &str| -> (bool, String) {
        let f: Vec<&str> = l.split_whitespace().skip(4).collect();
        let counters = f.len() == 2 && f.iter().all(|n| n.parse::<u32>().is_ok());
        (counters, if counters { String::new() } else { f.join(" ") })
    };
    let good: Vec<(&str, Pos)> = lines.iter().filter_map(|l| Pos::from_fen(l).map(|p| (*l, p))).collect();
    let mut doc = src.doc("fen");
    if cut {
        doc = doc.note("only the file's first 4 MB are read");
    }
    if good.len() < lines.len() {
        doc = doc.note(format!("{} are no positions", util::counted(lines.len() - good.len(), "line", "lines")));
    }
    let side = |p: &Pos| if p.white { "White" } else { "Black" };
    match &good[..] {
        [] => Err("no line is a position (eight ranks and a side to move)".into()),
        [(line, p)] => {
            let (counters, ops) = rest(line);
            let mut doc = doc
                .summary(format!("Chess position · {} to move", side(p)))
                .meta("to move", side(p))
                .meta("castling rights", p.rights())
                .meta("en passant", p.ep.map(name).unwrap_or_else(|| "none".into()));
            if counters {
                doc = doc.meta("halfmove clock", p.half.to_string()).meta("move number", p.full.to_string());
            } else if !ops.is_empty() {
                doc = doc.meta("operations", ops);
            }
            doc = doc.meta("pieces", pieces(p));
            Ok(match p.draw() {
                Some(body) => doc.body(body),
                None => doc,
            })
        }
        many => {
            let rows = many
                .iter()
                .map(|(line, p)| {
                    let placement = line.split_whitespace().next().unwrap_or("").to_string();
                    let ep = p.ep.map(name).unwrap_or_else(|| "-".into());
                    let (counters, ops) = rest(line);
                    let more = if counters { format!("move {}", p.full) } else { ops };
                    vec![placement, side(p).to_string(), p.rights(), ep, more]
                })
                .collect();
            Ok(doc
                .summary(format!("Chess positions · {}", many.len()))
                .meta("positions", many.len().to_string())
                .body(table(&["position", "to move", "castling", "en passant", "operations"], rows)))
        }
    }
}

/// `White 16 · Black 16`: the men on the board.
fn pieces(p: &Pos) -> String {
    let n = |white: bool| p.sq.iter().filter(|q| Pos::own(**q, white)).count();
    format!("White {} · Black {}", n(true), n(false))
}

/// One game of a PGN: its tags, and where playing its moves led.
struct Game {
    tags: Vec<(String, String)>,
    pos: Pos,
    plies: usize,
    /// The move that could not be played, and why.
    stop: Option<String>,
    result: String,
    moved: bool,
    rules: Rules,
}

/// What a game's `Variant` tag asks of its moves.
#[derive(Clone, Copy, PartialEq)]
enum Rules {
    /// Chess's own moves (Chess960, Three-check and King of the Hill
    /// differ in the start or the end, not in a move).
    Chess,
    /// Chess with pieces dropped from the hand.
    Drops,
    /// Other moves (Antichess, Atomic, Horde…): named, never played.
    Other,
}

fn rules(variant: &str) -> Rules {
    let v: String = variant.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_lowercase();
    match v.as_str() {
        "" | "standard" | "chess" | "normal" | "fromposition" | "chess960" | "fischerandom" | "fischerrandom"
        | "frc" | "threecheck" | "3check" | "kingofthehill" | "koth" => Rules::Chess,
        "crazyhouse" | "zh" | "bughouse" => Rules::Drops,
        _ => Rules::Other,
    }
}

impl Game {
    fn new() -> Self {
        Game {
            tags: Vec::new(),
            pos: Pos::from_fen(START).expect("the start position is a FEN"),
            plies: 0,
            stop: None,
            result: String::new(),
            moved: false,
            rules: Rules::Chess,
        }
    }

    fn tag(&self, k: &str) -> &str {
        self.tags.iter().find(|(n, v)| n == k && !v.is_empty() && v != "?").map_or("", |(_, v)| v)
    }

    fn players(&self) -> String {
        let or = |s: &str| if s.is_empty() { "?".to_string() } else { s.to_string() };
        format!("{} – {}", or(self.tag("White")), or(self.tag("Black")))
    }

    fn result(&self) -> &str {
        if self.result.is_empty() { self.tag("Result") } else { &self.result }
    }

    fn moves(&self) -> String {
        if self.rules == Rules::Other {
            return self.tag("Variant").to_string();
        }
        util::counted(self.plies.div_ceil(2), "move", "moves")
    }

    /// Where the game stands, in words: its last position, the one
    /// before the move that cannot be played, or why none is given.
    fn stands(&self) -> String {
        match &self.stop {
            None => format!("final position {}", self.pos.fen()),
            Some(why) if self.rules == Rules::Other => why.clone(),
            Some(stop) => format!("{stop}; reached {}", self.pos.fen()),
        }
    }

    /// One token of the move text: a move number, a result, a move.
    fn token(&mut self, tok: &str, play: bool) {
        if matches!(tok, "1-0" | "0-1" | "1/2-1/2" | "*") {
            self.result = tok.to_string();
            self.moved = true;
            return;
        }
        // `12.`, `12...`, `12.e4`: the number goes, the move stays.
        let digits = tok.len() - tok.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let tok = if tok[digits..].starts_with('.') || digits == tok.len() {
            tok[digits..].trim_start_matches('.')
        } else {
            tok
        };
        if tok.is_empty() || tok.starts_with('$') || tok == "e.p." {
            return;
        }
        if !self.moved && self.plies == 0 {
            // A game from a set-up position starts there.
            if let Some(p) = Some(self.tag("FEN")).filter(|f| !f.is_empty()).and_then(Pos::from_fen) {
                self.pos = p;
            }
            self.rules = rules(self.tag("Variant"));
            if self.rules == Rules::Other {
                self.stop =
                    Some(format!("a game of {}: its moves follow other rules and are not played", self.tag("Variant")));
            }
        }
        self.moved = true;
        if !play || self.stop.is_some() {
            return;
        }
        let at = format!("{}{} {tok}", self.pos.full, if self.pos.white { "." } else { "…" });
        let played =
            if self.rules == Rules::Drops && tok.contains('@') { self.pos.drop(tok) } else { self.pos.san(tok) };
        match played {
            Ok(()) => self.plies += 1,
            Err(why) => self.stop = Some(format!("{at} cannot be played: {why}")),
        }
    }
}

/// A tag pair line: `[Name "value"]`.
pub(super) fn tag_pair(line: &str) -> Option<(String, String)> {
    let inner = line.strip_prefix('[')?;
    let (name, rest) = inner.split_once(char::is_whitespace)?;
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let (open, close) = (rest.find('"')?, rest.rfind('"')?);
    let value = rest.get(open + 1..close)?.replace("\\\"", "\"").replace("\\\\", "\\");
    Some((name.to_string(), value))
}

/// The games whose moves are played and shown; the rest are counted.
const GAME_CAP: usize = 2000;

/// The games of a PGN text: the first [`GAME_CAP`] played through, and
/// the count of all.
fn games(text: &str) -> (Vec<Game>, usize) {
    let (mut out, mut total, mut cur) = (Vec::new(), 0usize, Game::new());
    let (mut brace, mut paren) = (false, 0u32);
    let mut close = |cur: &mut Game, out: &mut Vec<Game>| {
        let done = std::mem::replace(cur, Game::new());
        if !done.tags.is_empty() || done.moved {
            total += 1;
            if out.len() < GAME_CAP {
                out.push(done);
            }
        }
    };
    for line in text.lines() {
        if !brace && paren == 0 {
            let t = line.trim_start();
            if t.starts_with('%') {
                continue;
            }
            if let Some(pair) = tag_pair(t) {
                if cur.moved {
                    close(&mut cur, &mut out);
                }
                cur.tags.push(pair);
                continue;
            }
        }
        let play = out.len() < GAME_CAP;
        let mut tok = String::new();
        for c in line.chars().chain([' ']) {
            if brace {
                brace = c != '}';
                continue;
            }
            let ends = matches!(c, '{' | ';' | '(' | ')') || c.is_whitespace();
            if ends && !tok.is_empty() {
                if paren == 0 {
                    cur.token(&tok, play);
                }
                tok.clear();
            }
            match c {
                '{' => brace = true,
                ';' => break,
                '(' => paren += 1,
                ')' => paren = paren.saturating_sub(1),
                c if !ends && tok.len() < 16 => tok.push(c),
                _ => {}
            }
        }
    }
    close(&mut cur, &mut out);
    (out, total)
}

/// A PGN file: one game as its final position drawn, many as cards.
pub(super) fn read_pgn(src: &Src) -> Result<Doc, String> {
    let (text, cut) = text_of(src);
    let (mut list, total) = games(&text);
    let mut doc = src.doc("pgn");
    if cut {
        doc = doc.note("only the file's first 4 MB are read");
    }
    if list.iter().all(|g| g.tags.is_empty() && g.plies == 0) {
        return Err("no game: no tag pairs and no moves".into());
    }
    if list.len() == 1 {
        let g = list.remove(0);
        let mut doc = doc.summary([g.players(), g.result().to_string(), g.moves()].join(" · "));
        for k in ["White", "Black", "WhiteElo", "BlackElo", "Event", "Site", "Date", "Round", "ECO", "Opening"] {
            if !g.tag(k).is_empty() {
                doc = doc.meta(k.to_lowercase(), g.tag(k));
            }
        }
        if !g.tag("Variant").is_empty() {
            doc = doc.meta("variant", g.tag("Variant"));
        }
        doc = doc.meta("result", g.result());
        if !g.tag("FEN").is_empty() {
            doc = doc.meta("starts from", g.tag("FEN"));
        }
        if g.rules == Rules::Other {
            // No board: the start may be another too (Horde).
            return Ok(doc.note(g.stands()));
        }
        doc = doc
            .meta("moves", format!("{} ({} plies)", g.moves(), g.plies))
            .meta(if g.stop.is_some() { "position reached" } else { "final position" }, g.pos.fen());
        if let Some(stop) = &g.stop {
            doc = doc.note(format!("{stop}; the position before it is drawn"));
        }
        if g.rules == Rules::Drops {
            doc = doc.note("the pieces in hand are not shown");
        }
        return Ok(match g.pos.draw() {
            Some(body) => doc.body(body),
            None => doc,
        });
    }
    if total > list.len() {
        doc = doc.note(format!("the first {} of {total} games are shown", list.len()));
    }
    let cards = list
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let mut lines = Vec::new();
            let event: Vec<&str> =
                ["Event", "Site", "Round", "Date"].iter().map(|k| g.tag(k)).filter(|v| !v.is_empty()).collect();
            if !event.is_empty() {
                lines.push(event.join(" · "));
            }
            let opening: Vec<&str> = ["ECO", "Opening"].iter().map(|k| g.tag(k)).filter(|v| !v.is_empty()).collect();
            if !opening.is_empty() {
                lines.push(opening.join(" · "));
            }
            lines.push(format!("{} · {}", if g.result().is_empty() { "no result" } else { g.result() }, g.moves()));
            lines.push(g.stands());
            Card { kind: format!("game {}", i + 1), title: g.players(), lines }
        })
        .collect();
    Ok(doc.summary(format!("Chess games · {total}")).meta("games", total.to_string()).body(Body::Cards { cards }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::probe::{meta, pixels, view};

    fn after(fen: &str, moves: &str) -> Result<String, String> {
        let mut p = Pos::from_fen(fen).unwrap();
        moves.split_whitespace().try_for_each(|m| p.san(m))?;
        Ok(p.fen())
    }

    /// A made-up game with castling on both wings, a capture en passant
    /// and a knight named by its file: the position it ends in, worked
    /// out by hand.
    const GAME: &str = "[Event \"Club night\"]\n[Site \"?\"]\n[Date \"2024.03.09\"]\n[White \"Ada\"]\n[Black \"Bo\"]\n\
        [Result \"1/2-1/2\"]\n[ECO \"C50\"]\n\n1. e4 e5 2. Nf3 Nc6 3. Bc4 Bc5 {quiet} 4. O-O Nf6 5. d4 exd4 6. e5 d5\n\
        7. exd6 $1 (7. Bb5 Ne4) Qxd6 8. Re1+ Be6 ; a comment to the line's end\n9. Bxe6 fxe6 10. Nbd2 O-O-O 1/2-1/2\n";
    const END: &str = "2kr3r/ppp3pp/2nqpn2/2b5/3p4/5N2/PPPN1PPP/R1BQR1K1 w - - 2 11";

    #[test]
    fn a_fen_round_trips() {
        for fen in [START, END, "8/8/8/3pP3/8/8/8/K6k w - d6 0 2"] {
            assert_eq!(Pos::from_fen(fen).unwrap().fen(), fen);
        }
        for bad in [
            "",
            "8/8/8/8/8/8/8 w",
            "9/8/8/8/8/8/8/8 w",
            "8/8/8/8/8/8/8/8 x",
            "8/8/8/8/8/8/8/8 w - e4",
            "ppppppppp/8/8/8/8/8/8/8 w",
        ] {
            assert!(Pos::from_fen(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn moves_follow_the_rules() {
        // En passant takes the pawn that passed; only right after it did.
        assert_eq!(after("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 2", "exd6").unwrap(), "4k3/8/3P4/8/8/8/8/4K3 b - - 0 2");
        assert!(after("4k3/8/8/3pP3/8/8/8/4K3 w - - 0 2", "exd6").is_err());
        // A double step names the square passed over.
        assert_eq!(after(START, "e4").unwrap(), "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1");
        // Promotion, plain and by capture, to the piece named.
        assert_eq!(after("8/P6k/8/8/8/8/6p1/K6R w - - 0 1", "a8=Q gxh1=N").unwrap(), "Q7/7k/8/8/8/8/8/K6n w - - 0 2");
        assert!(after("8/P6k/8/8/8/8/8/K7 w - - 0 1", "a8").is_err());
        // A pinned knight cannot move: `Ne2` names the other one.
        assert_eq!(after("4k3/8/8/8/1b6/2N5/8/4K1N1 w - - 0 1", "Ne2").unwrap(), "4k3/8/8/8/1b6/2N5/4N3/4K3 b - - 1 1");
        // Two free knights need a file.
        assert!(after("4k3/8/8/8/8/2N5/8/4K1N1 w - - 0 1", "Ne2").unwrap_err().contains("more than one"));
        assert!(after("4k3/8/8/8/8/2N5/8/4K1N1 w - - 0 1", "Nge2").is_ok());
        // Rights go with the rook that moved or fell, and with the king.
        assert_eq!(
            after("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1", "Rxh8+ Ke7").unwrap(),
            "r6R/4k3/8/8/8/8/8/R3K3 w Q - 1 2"
        );
        assert_eq!(
            after("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1", "O-O-O O-O").unwrap(),
            "r4rk1/8/8/8/8/8/8/2KR3R w - - 2 2"
        );
        // No castling across an attacked square, or out of check.
        assert!(after("r3k3/8/8/8/8/8/8/3RK3 b q - 0 1", "O-O-O").is_err());
        assert!(after("r3k3/8/8/8/8/8/8/4RK2 b q - 0 1", "O-O-O").is_err());
        assert!(after("r3k3/8/8/8/8/8/8/1R3K2 b q - 0 1", "O-O-O").is_ok());
        // A king never steps into check; nonsense is no move.
        assert!(after("4k3/8/8/8/8/8/8/4K2r w - - 0 1", "Kf1").is_err());
        for junk in ["x", "Zz9", "e9", "Qxx", "O-O-O-O", "e4e4e4e4"] {
            assert!(after(START, junk).is_err(), "{junk}");
        }
    }

    #[test]
    fn a_game_is_played_to_its_final_position() {
        let (id, doc) = view("club.pgn", GAME.as_bytes());
        assert_eq!(id, "pgn");
        assert_eq!(doc.summary, "Ada – Bo · 1/2-1/2 · 10 moves");
        assert_eq!(meta(&doc, "final position"), END);
        assert_eq!(meta(&doc, "moves"), "10 moves (20 plies)");
        assert_eq!(meta(&doc, "eco"), "C50");
        assert!(doc.notes.is_empty(), "{:?}", doc.notes);
        // The board: a1 dark, h1 light, the white king on g1, the black
        // king on c8 (dark fill, light rim).
        let (w, _, px) = pixels(&doc);
        let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize..][..3].to_vec();
        let square = |f: u32, r: u32, dx: u32, dy: u32| at(22 + f * 48 + dx, 8 + (7 - r) * 48 + dy);
        assert_eq!(square(1, 0, 3, 3), [240, 217, 181]);
        assert_eq!(square(0, 0, 3, 3), [181, 136, 99]);
        assert_eq!(square(7, 7, 3, 3), [181, 136, 99]);
        assert_eq!(square(6, 0, 24, 30), [255, 255, 255]);
        assert_eq!(square(2, 7, 24, 30), [28, 28, 28]);
        assert_eq!(square(4, 3, 24, 30), [240, 217, 181]);
    }

    #[test]
    fn a_move_that_cannot_be_played_stops_the_game_there() {
        let (_, doc) = view("bad.pgn", b"[Event \"x\"]\n\n1. e4 e5 2. Ke3 Nc6 *\n");
        assert!(doc.notes[0].starts_with("2. Ke3 cannot be played"), "{:?}", doc.notes);
        assert_eq!(meta(&doc, "position reached"), "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq e6 0 2");
        // A set-up start is where the moves begin.
        let (_, doc) = view(
            "setup.pgn",
            b"[Event \"x\"]\n[SetUp \"1\"]\n[FEN \"4k3/8/8/8/8/8/4P3/4K3 w - - 0 1\"]\n\n1. e4 Kd7 *",
        );
        assert_eq!(meta(&doc, "final position"), "8/3k4/8/8/4P3/8/8/4K3 w - - 1 2");
    }

    #[test]
    fn variants_are_played_by_their_rules_or_named() {
        // Chess960: the rooks castle from where they stand, and the
        // rights are written by file.
        let frc = "nbbrknrq/pppppppp/8/8/8/8/PPPPPPPP/NBBRKNRQ w KQkq - 0 1";
        assert_eq!(Pos::from_fen(frc).unwrap().fen(), "nbbrknrq/pppppppp/8/8/8/8/PPPPPPPP/NBBRKNRQ w GDgd - 0 1");
        assert_eq!(
            after("nbbrk1rq/pppppppp/8/8/8/8/PPPPPPPP/NBBRK1RQ w KQkq - 0 1", "O-O O-O").unwrap(),
            "nbbr1rkq/pppppppp/8/8/8/8/PPPPPPPP/NBBR1RKQ w - - 2 2"
        );
        assert_eq!(Pos::from_fen("4k3/8/8/8/8/8/8/1R2K1R1 w GB - 0 1").unwrap().rights(), "GB");
        // Moves by their squares, castling as the king's two steps or
        // onto its rook; a null move passes.
        assert_eq!(
            after(START, "g1f3 g8f6 g2g3 g7g6 f1g2 f8g7 e1g1 e8h8 -- Z0").unwrap(),
            "rnbq1rk1/ppppppbp/5np1/8/8/5NP1/PPPPPPBP/RNBQ1RK1 w - - 6 6"
        );
        assert_eq!(after("8/P6k/8/8/8/8/8/K7 w - - 0 1", "a7a8q").unwrap(), "Q7/7k/8/8/8/8/8/K7 b - - 0 1");
        assert!(after(START, "e2e5").is_err());
        // Crazyhouse drops a piece; standard chess has none.
        let zh = b"[Variant \"Crazyhouse\"]\n\n1. e4 d5 2. exd5 Qxd5 3. P@d4 @e4 *\n";
        let (_, doc) = view("zh.pgn", zh);
        assert_eq!(meta(&doc, "final position"), "rnb1kbnr/ppp1pppp/8/3q4/3Pp3/8/PPPP1PPP/RNBQKBNR w KQkq - 2 4");
        assert_eq!(doc.notes, ["the pieces in hand are not shown"]);
        let (_, doc) = view("std.pgn", &zh[24..]);
        assert!(doc.notes[0].starts_with("3. P@d4 cannot be played"), "{:?}", doc.notes);
        // Antichess moves are not chess moves: the game is named, and no
        // board is drawn.
        let (_, doc) = view("anti.pgn", b"[Variant \"Antichess\"]\n[Result \"1-0\"]\n\n1. e3 b5 2. Bxb5 1-0\n");
        assert_eq!(doc.summary, "? \u{2013} ? \u{b7} 1-0 \u{b7} Antichess");
        assert_eq!(doc.notes, ["a game of Antichess: its moves follow other rules and are not played"]);
        assert_eq!(doc.body, Body::None);
    }

    #[test]
    fn many_games_are_cards() {
        let two = format!("{GAME}\n[Event \"Second\"]\n[White \"Cy\"]\n[Black \"Di\"]\n\n1.d4 d5 2.c4 0-1\n");
        let (id, doc) = view("two.pgn", two.as_bytes());
        assert_eq!((id, doc.summary.as_str()), ("pgn", "Chess games · 2"));
        let Body::Cards { cards } = &doc.body else { panic!("{:?}", doc.body) };
        assert_eq!(cards[0].title, "Ada – Bo");
        assert!(cards[0].lines.contains(&format!("final position {END}")), "{:?}", cards[0].lines);
        assert_eq!(cards[1].lines[1], "0-1 · 2 moves");
        // Any cut of the text reads without a panic.
        (0..two.len()).filter(|i| two.is_char_boundary(*i)).for_each(|i| _ = games(&two[..i]));
        let deep = "(".repeat(5000) + &"{".repeat(10) + "1. e4";
        assert_eq!(games(&deep).1, 0);
    }

    #[test]
    fn a_position_is_drawn() {
        let (id, doc) = view("p.fen", b"8/8/8/3pP3/8/8/8/K6k w - d6 0 2\n");
        assert_eq!(id, "fen");
        assert_eq!(doc.summary, "Chess position · White to move");
        assert_eq!(meta(&doc, "en passant"), "d6");
        assert_eq!(meta(&doc, "pieces"), "White 2 · Black 2");
        let (w, h, _) = pixels(&doc);
        assert_eq!((w, h), (414, 414));
        crate::game::probe::keep_png(&doc, "chess-endgame");
        crate::game::probe::keep_png(&view("s.fen", format!("{START}\n").as_bytes()).1, "chess-start");
        crate::game::probe::keep_png(&view("club.pgn", GAME.as_bytes()).1, "chess-pgn-final");
        // Content names it under any name; an EPD keeps its operations.
        let (id, doc) = view("p.txt", b"rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - bm e4; id \"one\";\n");
        assert_eq!(id, "fen");
        assert_eq!(meta(&doc, "operations"), "bm e4; id \"one\";");
        let (_, doc) = view("p.epd", b"8/8/8/8/8/8/8/K6k w - - bm Kb2;\n8/8/8/8/8/8/8/K6k b - - bm Kg2;\nnot one\n");
        assert!(matches!(&doc.body, Body::Table { rows, .. } if rows.len() == 2 && rows[1][1] == "Black"));
        assert_eq!(doc.notes, ["1 line are no positions"]);
    }
}
