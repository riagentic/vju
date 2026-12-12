//! Maps written as plain lines: WKT geometries, IGC flight logs, NMEA
//! sentence logs and OziExplorer tracks and waypoints.

use crate::geo_map::{Fix, Journey, P, days_from_civil};
use crate::geo_vec::{Kinds, Names, Tally, fact};
use crate::plot::num;
use crate::schema::Doc;

// ---- WKT ----

/// A WKT text being read: the bytes and where the reader stands.
struct Wkt<'a> {
    s: &'a [u8],
    i: usize,
}

/// Nesting past this is refused: a file of `((((…` must not spend the stack.
const WKT_DEPTH: usize = 16;

impl Wkt<'_> {
    fn skip(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.skip();
        let hit = self.s.get(self.i) == Some(&c);
        self.i += usize::from(hit);
        hit
    }

    /// A word of letters, upper-cased.
    fn word(&mut self) -> String {
        self.skip();
        let start = self.i;
        while self.s.get(self.i).is_some_and(u8::is_ascii_alphabetic) {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[start..self.i]).to_ascii_uppercase()
    }

    /// A position: two numbers, and any further ones (Z, M) passed over.
    fn position(&mut self) -> Option<P> {
        let mut v = [f64::NAN; 2];
        let mut n = 0;
        loop {
            self.skip();
            let start = self.i;
            while self
                .s
                .get(self.i)
                .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b'e' | b'E'))
            {
                self.i += 1;
            }
            if start == self.i {
                break;
            }
            let x: f64 = std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()?;
            if n < 2 {
                v[n] = x;
            }
            n += 1;
        }
        (n >= 2).then_some((v[0], v[1]))
    }

    /// `(x y, x y, …)`; a point may stand in brackets of its own.
    fn path(&mut self) -> Option<Vec<P>> {
        if self.word_empty() {
            return Some(Vec::new());
        }
        if !self.eat(b'(') {
            return None;
        }
        let mut out = Vec::new();
        loop {
            let inner = self.eat(b'(');
            out.push(self.position()?);
            if inner && !self.eat(b')') {
                return None;
            }
            if !self.eat(b',') {
                break;
            }
        }
        self.eat(b')').then_some(out)
    }

    /// `EMPTY` in place of a body.
    fn word_empty(&mut self) -> bool {
        let at = self.i;
        if self.word() == "EMPTY" {
            return true;
        }
        self.i = at;
        false
    }

    /// `(path, path, …)`.
    fn paths(&mut self) -> Option<Vec<Vec<P>>> {
        if self.word_empty() {
            return Some(Vec::new());
        }
        if !self.eat(b'(') {
            return None;
        }
        let mut out = Vec::new();
        loop {
            out.push(self.path()?);
            if !self.eat(b',') {
                break;
            }
        }
        self.eat(b')').then_some(out)
    }

    /// One geometry, added to the tally.
    fn geometry(&mut self, t: &mut Tally, kinds: &mut Kinds, depth: usize) -> Option<()> {
        let kind = self.word();
        // The dimension marks: `Z`, `M`, `ZM`.
        let at = self.i;
        if !matches!(self.word().as_str(), "Z" | "M" | "ZM") {
            self.i = at;
        }
        match kind.as_str() {
            "POINT" => self.path()?.into_iter().for_each(|p| t.pin(p, "")),
            "MULTIPOINT" => self.path()?.into_iter().for_each(|p| t.pin(p, "")),
            "LINESTRING" => t.line(self.path()?, 0),
            "MULTILINESTRING" => self.paths()?.into_iter().for_each(|l| t.line(l, 0)),
            "POLYGON" => t.area(self.paths()?, 0),
            "MULTIPOLYGON" => {
                if !self.word_empty() {
                    if !self.eat(b'(') {
                        return None;
                    }
                    loop {
                        t.area(self.paths()?, 0);
                        if !self.eat(b',') {
                            break;
                        }
                    }
                    if !self.eat(b')') {
                        return None;
                    }
                }
            }
            "GEOMETRYCOLLECTION" if depth < WKT_DEPTH => {
                if !self.word_empty() {
                    if !self.eat(b'(') {
                        return None;
                    }
                    loop {
                        self.geometry(t, kinds, depth + 1)?;
                        if !self.eat(b',') {
                            break;
                        }
                    }
                    if !self.eat(b')') {
                        return None;
                    }
                }
            }
            _ => return None,
        }
        kinds.add(&kind);
        Some(())
    }
}

/// WKT geometries, one after another (a line each, or `;` between).
pub(crate) fn wkt(mut doc: Doc, text: &str) -> Doc {
    let mut w = Wkt { s: text.as_bytes(), i: 0 };
    let (mut t, mut kinds) = (Tally::default(), Kinds::default());
    let (mut n, mut bad, mut srid) = (0usize, 0usize, None);
    while w.i < w.s.len() {
        w.skip();
        if w.i >= w.s.len() {
            break;
        }
        // EWKT: `SRID=4326;` before the geometry.
        if w.s[w.i..].len() >= 5 && w.s[w.i..w.i + 5].eq_ignore_ascii_case(b"SRID=") {
            let end = w.s[w.i..].iter().position(|c| *c == b';').map_or(w.s.len(), |p| w.i + p);
            srid = std::str::from_utf8(&w.s[w.i + 5..end]).ok().and_then(|s| s.trim().parse::<u32>().ok()).or(srid);
            w.i = (end + 1).min(w.s.len());
        }
        match w.geometry(&mut t, &mut kinds, 0) {
            Some(()) => n += 1,
            None => {
                // Not a geometry: the rest of its line is passed over.
                bad += 1;
                w.i = w.s[w.i..].iter().position(|c| *c == b'\n').map_or(w.s.len(), |p| w.i + p + 1);
            }
        }
        while w.eat(b';') {}
    }
    if n == 0 {
        return doc.note("no WKT geometry in it");
    }
    doc = kinds.fact(doc.meta("geometries", n.to_string()), "kinds");
    if let Some(srid) = srid {
        doc = doc.meta("SRID", srid.to_string());
        t.map.projected = !matches!(srid, 0 | 4326 | 4269 | 4258 | 4979);
    }
    if bad > 0 {
        doc = doc.note(format!("{bad} lines of it are no WKT geometry"));
    }
    t.finish(doc)
}

// ---- IGC ----

/// Digits at `a..b` of a record, as a number.
fn digits(line: &str, a: usize, b: usize) -> Option<f64> {
    let s = line.get(a..b)?;
    s.bytes().all(|c| c.is_ascii_digit()).then(|| s.parse().ok()).flatten()
}

/// `DDMMYY` as days since 1970 (a two-digit year past 79 is the 1900s).
fn ddmmyy(s: &str) -> Option<i64> {
    let (d, m, y) = (digits(s, 0, 2)? as i64, digits(s, 2, 4)? as i64, digits(s, 4, 6)? as i64);
    ((1..=31).contains(&d) && (1..=12).contains(&m))
        .then(|| days_from_civil(if y >= 80 { 1900 + y } else { 2000 + y }, m, d))
}

/// An IGC flight log: its `B` fixes drawn, its header said.
pub(crate) fn igc(mut doc: Doc, text: &str) -> Doc {
    let mut t = Tally::default();
    t.map.journeys = true;
    let mut fixes: Vec<Fix> = Vec::new();
    let (mut date, mut day, mut last) = (None::<i64>, 0i64, -1.0);
    for line in text.lines().map(str::trim_end) {
        if let Some(h) = line.strip_prefix('H').filter(|h| h.len() >= 4) {
            // `HFDTE010524` or `HFDTEDATE:010524,01`; others `HFPLTPILOT:Name`.
            let (code, rest) = (&h[1..4.min(h.len())], h.get(4..).unwrap_or(""));
            let value = rest.split_once(':').map_or(rest, |(_, v)| v).trim();
            match code {
                "DTE" => date = ddmmyy(value).or(date),
                "GTY" => doc = fact(doc, "glider", value),
                "GID" => doc = fact(doc, "glider id", value),
                "CID" => doc = fact(doc, "competition id", value),
                "PLT" => doc = fact(doc, "pilot", value),
                "FTY" => doc = fact(doc, "logger", value),
                "SIT" => doc = fact(doc, "site", value),
                _ => {}
            }
        } else if line.starts_with('B') && line.len() >= 35 {
            // B HHMMSS DDMMmmm N DDDMMmmm E V PPPPP GGGGG
            let (Some(h), Some(m), Some(s)) = (digits(line, 1, 3), digits(line, 3, 5), digits(line, 5, 7)) else {
                continue;
            };
            let (Some(lat_d), Some(lat_m)) = (digits(line, 7, 9), digits(line, 9, 14)) else { continue };
            let (Some(lon_d), Some(lon_m)) = (digits(line, 15, 18), digits(line, 18, 23)) else { continue };
            let lat = (lat_d + lat_m / 60_000.0) * if &line[14..15] == "S" { -1.0 } else { 1.0 };
            let lon = (lon_d + lon_m / 60_000.0) * if &line[23..24] == "W" { -1.0 } else { 1.0 };
            let alt = |a: usize| line.get(a..a + 5).and_then(|v| v.trim().parse::<f64>().ok());
            let (pressure, gps) = (alt(25), alt(30));
            let tod = h * 3600.0 + m * 60.0 + s;
            // A flight past midnight: the clock starts again.
            if tod < last - 43_200.0 {
                day += 1;
            }
            last = tod;
            fixes.push(Fix {
                at: (lon, lat),
                ele: gps.filter(|g| *g != 0.0).or(pressure),
                time: date.map(|d| ((d + day) * 86_400) as f64 + tod),
            });
        }
    }
    if fixes.is_empty() {
        return doc.note("no position fixes (B records) in it");
    }
    doc = Journey::of([&fixes[..]]).facts(doc);
    t.line(fixes.iter().map(|f| f.at).collect(), 0);
    t.finish(doc)
}

// ---- NMEA ----

/// An NMEA sentence: `$` or `!`, a talker and a type, fields, `*hh`
/// that is the XOR of what stands between.
pub(crate) fn nmea_sentence(line: &str) -> bool {
    let line = line.trim();
    let Some(body) = line.strip_prefix('$').or_else(|| line.strip_prefix('!')) else { return false };
    let Some((data, sum)) = body.rsplit_once('*') else { return false };
    data.len() >= 6
        && data.as_bytes()[..5].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && u8::from_str_radix(sum.get(..2).unwrap_or(""), 16).is_ok_and(|s| s == data.bytes().fold(0, |a, b| a ^ b))
}

/// `ddmm.mmmm` with its hemisphere as degrees.
fn nmea_angle(v: &str, hemi: &str) -> Option<f64> {
    let dot = v.find('.').unwrap_or(v.len());
    let deg: f64 = v.get(..dot.checked_sub(2)?)?.parse().ok()?;
    let min: f64 = v.get(dot - 2..)?.parse().ok()?;
    let sign = match hemi {
        "N" | "E" => 1.0,
        "S" | "W" => -1.0,
        _ => return None,
    };
    (min < 60.0).then_some((deg + min / 60.0) * sign)
}

/// `hhmmss.ss` as seconds of the day.
fn nmea_clock(v: &str) -> Option<f64> {
    Some(digits(v, 0, 2)? * 3600.0 + digits(v, 2, 4)? * 60.0 + v.get(4..)?.parse::<f64>().ok()?)
}

/// An NMEA log: its position sentences drawn as the journey they record.
pub(crate) fn nmea(mut doc: Doc, text: &str) -> Doc {
    let mut t = Tally::default();
    t.map.journeys = true;
    let mut kinds = Kinds::default();
    let mut fixes: Vec<(f64, Fix)> = Vec::new();
    let (mut sentences, mut bad, mut date, mut knots) = (0usize, 0usize, None::<i64>, 0.0f64);
    for line in text.lines().map(str::trim) {
        let Some(body) = line.strip_prefix('$').or_else(|| line.strip_prefix('!')) else { continue };
        sentences += 1;
        if !nmea_sentence(line) {
            bad += 1;
            continue;
        }
        let data = body.rsplit_once('*').map_or(body, |(d, _)| d);
        let f: Vec<&str> = data.split(',').collect();
        let kind = f[0].get(2..).unwrap_or("");
        kinds.add(kind);
        // (clock, latitude, longitude, altitude) of the sentences that fix a position.
        let get = |i: usize| f.get(i).copied().unwrap_or("");
        let fix = match kind {
            "GGA" if get(6) != "0" => {
                Some((get(1), nmea_angle(get(2), get(3)), nmea_angle(get(4), get(5)), get(9).parse().ok()))
            }
            "RMC" if get(2) == "A" => {
                date = ddmmyy(get(9)).or(date);
                knots = knots.max(get(7).parse().unwrap_or(0.0));
                Some((get(1), nmea_angle(get(3), get(4)), nmea_angle(get(5), get(6)), None))
            }
            "GLL" if get(6) != "V" => Some((get(5), nmea_angle(get(1), get(2)), nmea_angle(get(3), get(4)), None)),
            _ => None,
        };
        let Some((clock, Some(lat), Some(lon), ele)) = fix else { continue };
        let tod = nmea_clock(clock).unwrap_or(-1.0);
        // GGA and RMC of one second are one fix: the height joins it.
        match fixes.last_mut() {
            Some((last, fix)) if *last == tod && tod >= 0.0 => fix.ele = fix.ele.or(ele),
            _ => fixes.push((tod, Fix { at: (lon, lat), ele, time: None })),
        }
    }
    doc = kinds.fact(doc.meta("sentences", sentences.to_string()), "kinds");
    if bad > 0 {
        doc = doc.note(format!("{bad} sentences fail their checksum and are left out"));
    }
    if fixes.is_empty() {
        return doc.note("no position in its sentences");
    }
    // The date an RMC gave dates every fix; the clock passing midnight adds a day.
    if let Some(d) = date {
        let (mut day, mut last) = (0i64, -1.0);
        for (tod, fix) in fixes.iter_mut().filter(|(tod, _)| *tod >= 0.0) {
            if *tod < last - 43_200.0 {
                day += 1;
            }
            last = *tod;
            fix.time = Some(((d + day) * 86_400) as f64 + *tod);
        }
    }
    let fixes: Vec<Fix> = fixes.into_iter().map(|(_, f)| f).collect();
    doc = Journey::of([&fixes[..]]).facts(doc);
    if knots > 0.0 {
        doc = doc.meta("top speed", format!("{} km/h", num((knots * 1.852 * 10.0).round() / 10.0)));
    }
    t.line(fixes.iter().map(|f| f.at).collect(), 0);
    t.finish(doc)
}

// ---- OziExplorer ----

/// A Delphi date (days since 1899-12-30) as seconds since 1970.
fn delphi(days: f64) -> Option<f64> {
    (days > 1.0 && days.is_finite()).then_some((days - 25_569.0) * 86_400.0)
}

/// Feet as metres; OziExplorer writes -777 for "no height".
fn feet(v: Option<&&str>) -> Option<f64> {
    v.and_then(|v| v.trim().parse::<f64>().ok()).filter(|f| *f > -777.0).map(|f| f * 0.3048)
}

/// An OziExplorer track (`.plt`) or waypoint file (`.wpt`).
pub(crate) fn ozi(mut doc: Doc, text: &str) -> Doc {
    let mut lines = text.lines();
    let head = lines.next().unwrap_or("").trim().to_string();
    doc = fact(doc, "file", &head);
    doc = fact(doc, "datum", lines.next().unwrap_or("").split(',').next().unwrap_or(""));
    let mut t = Tally::default();
    let number = |v: Option<&&str>| v.and_then(|v| v.trim().parse::<f64>().ok());
    if head.contains("Waypoint") {
        let mut names = Names::default();
        for line in lines.skip(2) {
            let f: Vec<&str> = line.split(',').collect();
            let (Some(lat), Some(lon)) = (number(f.get(2)), number(f.get(3))) else { continue };
            let name = f.get(1).map_or("", |n| n.trim());
            names.add(name);
            t.pin((lon, lat), name);
        }
        doc = names.fact(doc, "waypoints");
    } else {
        t.map.journeys = true;
        // Line 5 names the track; line 6 counts its points.
        let mut rest = lines.skip(2);
        let name = rest.next().and_then(|l| l.split(',').nth(3).map(str::trim).map(str::to_string)).unwrap_or_default();
        doc = fact(doc, "track", &name);
        rest.next();
        let mut segs: Vec<Vec<Fix>> = Vec::new();
        for line in rest {
            let f: Vec<&str> = line.split(',').collect();
            let (Some(lat), Some(lon)) = (number(f.first()), number(f.get(1))) else { continue };
            // A point marked 1 starts a new stretch.
            if segs.is_empty() || f.get(2).is_some_and(|c| c.trim() == "1") {
                segs.push(Vec::new());
            }
            let fix = Fix { at: (lon, lat), ele: feet(f.get(3)), time: number(f.get(4)).and_then(delphi) };
            segs.last_mut().unwrap().push(fix);
        }
        doc = Journey::of(segs.iter().map(Vec::as_slice)).facts(doc);
        for seg in segs {
            t.line(seg.iter().map(|f| f.at).collect(), 0);
        }
    }
    if t.map.is_empty() {
        return doc.note("no position in it");
    }
    t.finish(doc)
}

#[cfg(test)]
mod tests {
    use crate::schema::Body;
    use crate::sci::lab::{id, meta, open, svg};

    #[test]
    fn wkt_draws_every_kind_and_knows_its_srid() {
        let text = "SRID=4326;POINT (2.2945 48.8584)\n\
                    LINESTRING Z (2.25 48.84 30, 2.30 48.86 31, 2.36 48.85 32)\n\
                    POLYGON ((2.30 48.87, 2.32 48.87, 2.32 48.88, 2.30 48.87), (2.305 48.871, 2.31 48.871, 2.31 48.875, 2.305 48.871))\n\
                    MULTIPOINT ((2.31 48.85), (2.33 48.85)); MULTIPOINT (2.34 48.85, 2.35 48.85)\n\
                    MULTIPOLYGON (((0 0, 1 0, 1 1, 0 0)), ((2 2, 3 2, 3 3, 2 2)))\n\
                    GEOMETRYCOLLECTION (POINT (1 1), MULTILINESTRING ((0 0, 1 1), (2 2, 3 3)))\n\
                    POINT EMPTY\nnot a geometry\n";
        let doc = open("shapes.wkt", text);
        assert_eq!(doc.format, "wkt");
        assert_eq!((meta(&doc, "geometries"), meta(&doc, "SRID")), ("8", "4326"));
        assert_eq!((meta(&doc, "points"), meta(&doc, "lines"), meta(&doc, "areas")), ("6", "3", "3"));
        assert!(doc.notes.iter().any(|n| n.contains("1 lines")));
        assert_eq!(svg(&doc).matches("fill-rule=\"evenodd\"").count(), 3);
        assert_eq!(id("shapes.txt", "POLYGON((0 0,1 0,1 1,0 0))"), "wkt");
        assert_eq!(id("notes.txt", "POINT of order: (see below)"), "txt");
        for bad in ["POINT (", "POLYGON ((1 2, 3", "GEOMETRYCOLLECTION (((((((((((((((((((((((", "LINESTRING (a b)"] {
            assert!(matches!(open("bad.wkt", bad).body, Body::Text { .. }), "{bad}");
        }
    }

    #[test]
    fn an_igc_log_is_its_flight() {
        // Three fixes a minute apart, one arc-minute of latitude each:
        // 2 × 1.852 km (a nautical mile is one minute of latitude).
        let text = "AXYZ001\nHFDTE010524\nHFPLTPILOT:A Pilot\nHFGTYGLIDERTYPE:Discus\nHFGIDGLIDERID:D-1234\n\
                    B1000004730000N01000000EA0050000520\nB1001004731000N01000000EA0060000620\nB1002004732000N01000000EA0070000720\n";
        let doc = open("flight.igc", text);
        assert_eq!(doc.format, "igc");
        assert_eq!((meta(&doc, "glider"), meta(&doc, "track points")), ("Discus", "3"));
        assert_eq!(meta(&doc, "length"), "3.71 km");
        assert_eq!(meta(&doc, "start"), "2024-05-01 10:00:00 UTC");
        assert_eq!(meta(&doc, "elevation"), "520 … 720 m");
        assert_eq!(meta(&doc, "climb"), "200 m up, 0 m down");
        assert_eq!(svg(&doc).matches("<path fill=\"none\" stroke=\"#1565c0\"").count(), 1);
        assert_eq!(id("flight.txt", text), "igc");
        assert!(matches!(open("bad.igc", "AXYZ001\nHFDTE010524\nB10").body, Body::Text { .. }));
    }

    fn sentence(body: &str) -> String {
        format!("${body}*{:02X}\r\n", body.bytes().fold(0u8, |a, b| a ^ b))
    }

    #[test]
    fn an_nmea_log_is_its_journey() {
        let text = [
            sentence("GPRMC,100000.00,A,4730.000,N,01000.000,E,10.0,0.0,010524,,,A"),
            sentence("GPGGA,100000.00,4730.000,N,01000.000,E,1,08,0.9,500.0,M,47.0,M,,"),
            sentence("GPGSV,1,1,00"),
            sentence("GPRMC,100100.00,A,4731.000,N,01000.000,E,20.0,0.0,010524,,,A"),
            sentence("GPGGA,100100.00,4731.000,N,01000.000,E,1,08,0.9,560.0,M,47.0,M,,"),
            "$GPGGA,100200.00,4732.000,N,01000.000,E,1,08,0.9,560.0,M,47.0,M,,*00\r\n".to_string(),
        ]
        .concat();
        let doc = open("log.nmea", &text);
        assert_eq!(doc.format, "nmea");
        assert_eq!((meta(&doc, "sentences"), meta(&doc, "kinds")), ("6", "RMC 2, GGA 2, GSV 1"));
        assert_eq!((meta(&doc, "track points"), meta(&doc, "length")), ("2", "1.85 km"));
        assert_eq!(meta(&doc, "start"), "2024-05-01 10:00:00 UTC");
        assert_eq!(meta(&doc, "average speed"), "111.2 km/h");
        assert_eq!(meta(&doc, "top speed"), "37 km/h");
        assert_eq!(meta(&doc, "elevation"), "500 … 560 m");
        assert!(doc.notes.iter().any(|n| n.contains("1 sentences fail")));
        assert_eq!(id("log.txt", &text), "nmea");
        assert_eq!(id("cash.txt", "$GPRMC is a sentence\n$100 is a price\n"), "txt");
    }

    #[test]
    fn ozi_tracks_and_waypoints_draw() {
        let plt = "OziExplorer Track Point File Version 2.1\r\nWGS 84\r\nAltitude is in Feet\r\nReserved 3\r\n\
                   0,2,255,Ridge walk,0,0,2,8421376\r\n3\r\n\
                   47.5,10.0,1,1640.4,45413.4166667,01-May-24,10:00:00\r\n\
                   47.516667,10.0,0,1968.5,45413.4236111,01-May-24,10:10:00\r\n\
                   47.6,10.1,1,-777,45413.5,01-May-24,12:00:00\r\n";
        let doc = open("walk.plt", plt);
        assert_eq!(doc.format, "ozi");
        assert_eq!(
            (meta(&doc, "track"), meta(&doc, "datum"), meta(&doc, "track points")),
            ("Ridge walk", "WGS 84", "3")
        );
        assert_eq!(meta(&doc, "length"), "1.85 km");
        assert_eq!(meta(&doc, "elevation"), "500 … 600 m");
        assert_eq!(meta(&doc, "start"), "2024-05-01 10:00:00 UTC");
        let wpt = "OziExplorer Waypoint File Version 1.1\r\nWGS 84\r\nReserved 2\r\ngarmin\r\n\
                   1,Summit,47.5,10.0,45413.4,0,1,3,0,65535,The top,0,0,0,6562\r\n\
                   2,Hut,47.6,10.1,45413.4,0,1,3,0,65535,,0,0,0,-777\r\n";
        let doc = open("points.wpt", wpt);
        assert_eq!((meta(&doc, "waypoints"), meta(&doc, "points")), ("Summit, Hut", "2"));
        assert!(svg(&doc).contains("Summit"));
        assert_eq!(id("points.txt", wpt), "ozi");
    }
}
