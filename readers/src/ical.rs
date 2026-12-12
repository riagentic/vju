//! Calendars as an agenda: iCalendar (RFC 5545) and vCalendar 1.0
//! events, to-dos, journals and free/busy blocks, sorted by start, each
//! with its time in its own zone, its recurrence in words, its place and
//! its people; Outlook holiday lists and todo.txt task lists beside them.

use crate::mime;
use crate::registry::{self, Format};
use crate::schema::{Body, Card, Doc};
use crate::util;
use std::path::Path;

/// The most cards one calendar shows (the true count is still said).
const CARD_CAP: usize = 5000;
/// The most attendees one event lists.
const PEOPLE_CAP: usize = 40;

/// Read a file of the calendar family.
pub fn read(path: &Path, format: Option<&str>) -> Result<Doc, String> {
    crate::file(path)?;
    let id = crate::format_of(path, format);
    let fmt = registry::by_id(&id).unwrap_or_else(|| registry::by_id("ical").unwrap());
    let bytes = crate::read_file(path)?;
    let (text, encoding) = util::decode(&bytes);
    let text = util::lf(&text);
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64)).meta("encoding", encoding);
    match fmt.id {
        "hol" => holidays(doc, fmt, &text),
        "todotxt" => todo_txt(doc, fmt, &text),
        _ => calendar(doc, fmt, &text),
    }
}

/// One content line: `NAME;PARAM=value;…:value`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prop {
    /// Uppercase, its group prefix (`item1.`) dropped.
    pub name: String,
    /// The group prefix, when there was one.
    pub group: String,
    /// `(NAME, value)`, names uppercase; a bare vCard 2.1 parameter is a `TYPE`.
    pub params: Vec<(String, String)>,
    /// As written: escapes are the property's own to undo.
    pub value: String,
}

impl Prop {
    /// The first parameter named `name` (uppercase).
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The value as text: `\n`, `\,`, `\;` and `\\` undone.
    pub fn text(&self) -> String {
        unescape(&self.value)
    }
}

/// The content lines of an iCalendar or vCard text: folded lines joined
/// (a quoted-printable value's soft breaks too), names and parameters
/// split outside quotes, a quoted-printable value decoded in its charset.
pub fn content_lines(text: &str) -> Vec<Prop> {
    let mut lines: Vec<String> = Vec::new();
    // A soft break (`=` at a quoted-printable line's end) joins too.
    let mut soft = false;
    for line in text.lines() {
        let folded = line.starts_with([' ', '\t']);
        match lines.last_mut() {
            Some(last) if soft => {
                last.pop();
                last.push_str(line);
            }
            Some(last) if folded => last.push_str(&line[1..]),
            _ => lines.push(line.to_string()),
        }
        let last = lines.last().map_or("", |l| l.as_str());
        soft = last.ends_with('=') && last.to_ascii_uppercase().contains("QUOTED-PRINTABLE");
    }
    lines.iter().filter_map(|l| prop(l)).collect()
}

/// One unfolded line as a property.
fn prop(line: &str) -> Option<Prop> {
    // The name and its parameters end at the first `:` outside quotes.
    let mut quoted = false;
    let colon = line.char_indices().find(|(_, c)| {
        quoted ^= *c == '"';
        *c == ':' && !quoted
    })?;
    let (head, value) = (&line[..colon.0], &line[colon.0 + 1..]);
    let mut parts = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (i, c) in head.char_indices() {
        quoted ^= c == '"';
        if c == ';' && !quoted {
            parts.push(&head[start..i]);
            start = i + 1;
        }
    }
    parts.push(&head[start..]);
    let full = parts[0].trim();
    let (group, name) = full.rsplit_once('.').unwrap_or(("", full));
    let params: Vec<(String, String)> = parts[1..]
        .iter()
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (k.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_string()),
            None => ("TYPE".to_string(), p.trim().to_string()),
        })
        .collect();
    let mut p = Prop { name: name.to_ascii_uppercase(), group: group.to_string(), params, value: value.to_string() };
    let encoding = p.param("ENCODING").map(str::to_ascii_uppercase);
    if encoding.as_deref() == Some("QUOTED-PRINTABLE")
        || p.params.iter().any(|(k, v)| k == "TYPE" && v.eq_ignore_ascii_case("QUOTED-PRINTABLE"))
    {
        // The decoded bytes were read as text once already: 8-bit ones
        // came through as Latin-1 characters, so they map back to bytes.
        let raw: Vec<u8> = p.value.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect();
        let bytes = mime::quoted_printable(if p.value.is_ascii() { p.value.as_bytes() } else { &raw });
        p.value = crate::charset::decode(&bytes, p.param("CHARSET").unwrap_or("utf-8")).0;
        // What it says is now plain: no escape is left to undo.
        p.value = p.value.replace("\r\n", "\n").replace('\\', "\\\\").replace('\n', "\\n");
    }
    (!p.name.is_empty()).then_some(p)
}

/// `\n`, `\,`, `\;`, `\:` and `\\` as what they stand for.
pub fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(c) => out.push(c),
                None => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    out
}

/// One component (`VEVENT`, `VALARM`…): its properties and what it holds.
#[derive(Clone, Debug, Default)]
struct Comp {
    kind: String,
    props: Vec<Prop>,
    kids: Vec<Comp>,
}

impl Comp {
    fn get(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    fn text(&self, name: &str) -> String {
        self.get(name).map(Prop::text).unwrap_or_default().trim().to_string()
    }
}

/// The components of a text, nested as `BEGIN`/`END` nest them; what
/// stands outside any is the root's. A nest past 16 levels stays flat.
fn components(text: &str) -> Comp {
    let mut stack = vec![Comp::default()];
    for p in content_lines(text) {
        match p.name.as_str() {
            "BEGIN" if stack.len() < 16 => {
                stack.push(Comp { kind: p.value.trim().to_ascii_uppercase(), ..Comp::default() })
            }
            "END" if stack.len() > 1 => {
                let done = stack.pop().unwrap();
                stack.last_mut().unwrap().kids.push(done);
            }
            "BEGIN" | "END" => {}
            _ => stack.last_mut().unwrap().props.push(p),
        }
    }
    // A file cut before its last END still gives what it held.
    while stack.len() > 1 {
        let done = stack.pop().unwrap();
        stack.last_mut().unwrap().kids.push(done);
    }
    stack.pop().unwrap()
}

/// A date or a date-time as its property wrote it.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
struct Stamp {
    date: (i64, i64, i64),
    time: Option<(i64, i64, i64)>,
    utc: bool,
}

impl Stamp {
    /// `20261204`, `20261204T103000`, `20261204T103000Z`, or the same
    /// with `-` and `:` (jCal, vCard 4).
    fn parse(v: &str) -> Option<Stamp> {
        let v = v.trim();
        let utc = v.ends_with(['Z', 'z']);
        let digits: String = v.chars().filter(|c| c.is_ascii_digit() || matches!(c, 'T' | 't')).collect();
        let (d, t) = digits.split_once(['T', 't']).unwrap_or((&digits, ""));
        if d.len() != 8 {
            return None;
        }
        let n = |s: &str| s.parse::<i64>().ok();
        let date = (n(&d[..4])?, n(&d[4..6])?, n(&d[6..8])?);
        let time = match t.len() {
            0 => None,
            4 => Some((n(&t[..2])?, n(&t[2..4])?, 0)),
            l if l >= 6 => Some((n(&t[..2])?, n(&t[2..4])?, n(&t[4..6])?)),
            _ => return None,
        };
        ((1..=12).contains(&date.1) && (1..=31).contains(&date.2)).then_some(Stamp { date, time, utc })
    }

    /// Seconds on its own clock (no zone applied): for spans and order.
    fn secs(&self) -> i64 {
        let (h, m, s) = self.time.unwrap_or((0, 0, 0));
        mime::days(self.date.0, self.date.1, self.date.2) * 86_400 + h * 3600 + m * 60 + s
    }

    /// `2026-12-04` or `2026-12-04 10:30`.
    fn shown(&self) -> String {
        let mut out = format!("{:04}-{:02}-{:02}", self.date.0, self.date.1, self.date.2);
        if let Some((h, m, s)) = self.time {
            out.push_str(&format!(" {h:02}:{m:02}"));
            if s != 0 {
                out.push_str(&format!(":{s:02}"));
            }
        }
        out
    }
}

/// The zone a date-time property is in, as words after the time: its
/// `TZID`, `UTC`, or that it floats.
fn zone(p: &Prop, s: &Stamp) -> String {
    match (s.time.is_some(), s.utc, p.param("TZID")) {
        (false, ..) => String::new(),
        (true, true, _) => " UTC".into(),
        (true, false, Some(tz)) => format!(" {tz}"),
        (true, false, None) => " (local time, zone unknown)".into(),
    }
}

/// An ISO 8601 duration (`PT1H30M`, `P2D`, `-PT15M`) in seconds.
fn duration(v: &str) -> Option<i64> {
    let v = v.trim();
    let (sign, v) = match v.strip_prefix('-') {
        Some(r) => (-1, r),
        None => (1, v.strip_prefix('+').unwrap_or(v)),
    };
    let v = v.strip_prefix(['P', 'p'])?;
    let (mut total, mut num, mut any) = (0i64, String::new(), false);
    for c in v.chars() {
        match c.to_ascii_uppercase() {
            d if d.is_ascii_digit() => num.push(d),
            'T' => {}
            unit => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                any = true;
                total = total.checked_add(n.checked_mul(match unit {
                    'W' => 604_800,
                    'D' => 86_400,
                    'H' => 3600,
                    'M' => 60,
                    'S' => 1,
                    _ => return None,
                })?)?;
            }
        }
    }
    (any && num.is_empty()).then_some(sign * total)
}

/// Seconds as a person says a span: `1 h 30 min`, `2 days`, `45 s`.
fn span(secs: i64) -> String {
    let s = secs.abs();
    let mut parts = Vec::new();
    for (unit, one, many) in [(604_800, "week", "weeks"), (86_400, "day", "days")] {
        if s >= unit && s % 86_400 == 0 && (unit == 86_400 || s % unit == 0) {
            return util::counted((s / unit) as usize, one, many);
        }
    }
    if s >= 86_400 {
        parts.push(util::counted((s / 86_400) as usize, "day", "days"));
    }
    for (n, unit) in [(s % 86_400 / 3600, "h"), (s % 3600 / 60, "min"), (s % 60, "s")] {
        if n > 0 {
            parts.push(format!("{n} {unit}"));
        }
    }
    if parts.is_empty() { "0 min".into() } else { parts.join(" ") }
}

const DAYS: [(&str, &str); 7] =
    [("MO", "Mon"), ("TU", "Tue"), ("WE", "Wed"), ("TH", "Thu"), ("FR", "Fri"), ("SA", "Sat"), ("SU", "Sun")];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// `1` as `1st`, `-1` as `last`, `-2` as `2nd to last`.
fn ordinal(n: i64) -> String {
    let word = |n: i64| {
        let suffix = match (n % 10, n % 100) {
            (1, 11) | (2, 12) | (3, 13) => "th",
            (1, _) => "st",
            (2, _) => "nd",
            (3, _) => "rd",
            _ => "th",
        };
        format!("{n}{suffix}")
    };
    match n {
        -1 => "last".into(),
        n if n < 0 => format!("{} to last", word(-n)),
        n => word(n),
    }
}

/// A recurrence rule in words: `every 2 weeks on Mon, Wed until
/// 2027-01-01`. A part this reader has no words for is said as written.
fn rrule(rule: &str) -> String {
    let parts: Vec<(String, &str)> = rule
        .split(';')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim()))
        .collect();
    let get = |k: &str| parts.iter().find(|(n, _)| n == k).map(|(_, v)| *v);
    let Some(freq) = get("FREQ") else { return format!("{rule} (as written)") };
    let interval: i64 = get("INTERVAL").and_then(|v| v.parse().ok()).unwrap_or(1);
    let (one, many) = match freq.to_ascii_uppercase().as_str() {
        "SECONDLY" => ("second", "seconds"),
        "MINUTELY" => ("minute", "minutes"),
        "HOURLY" => ("hour", "hours"),
        "DAILY" => ("day", "days"),
        "WEEKLY" => ("week", "weeks"),
        "MONTHLY" => ("month", "months"),
        "YEARLY" => ("year", "years"),
        _ => return format!("{rule} (as written)"),
    };
    let mut out = if interval == 1 { format!("every {one}") } else { format!("every {interval} {many}") };
    if let Some(days) = get("BYDAY") {
        let said: Vec<String> = days
            .split(',')
            .map(|d| {
                let d = d.trim();
                let at = d.len().saturating_sub(2);
                let name = DAYS
                    .iter()
                    .find(|(k, _)| d.get(at..).is_some_and(|t| t.eq_ignore_ascii_case(k)))
                    .map_or(d, |(_, n)| *n);
                match d.get(..at).and_then(|n| n.parse::<i64>().ok()) {
                    Some(n) => format!("the {} {name}", ordinal(n)),
                    None => name.to_string(),
                }
            })
            .collect();
        out.push_str(&format!(" on {}", said.join(", ")));
    }
    if let Some(days) = get("BYMONTHDAY") {
        let said: Vec<String> = days.split(',').filter_map(|d| d.trim().parse().ok()).map(ordinal).collect();
        out.push_str(&format!(" on the {} day", said.join(", ")));
    }
    if let Some(months) = get("BYMONTH") {
        let said: Vec<&str> = months
            .split(',')
            .filter_map(|m| m.trim().parse::<usize>().ok())
            .filter_map(|m| MONTHS.get(m.wrapping_sub(1)).copied())
            .collect();
        out.push_str(&format!(" in {}", said.join(", ")));
    }
    if let Some(pos) = get("BYSETPOS") {
        let said: Vec<String> = pos.split(',').filter_map(|d| d.trim().parse().ok()).map(ordinal).collect();
        out.push_str(&format!(", the {} of those", said.join(", ")));
    }
    if let Some(n) = get("COUNT") {
        out.push_str(&format!(", {n} times"));
    }
    if let Some(until) = get("UNTIL") {
        let when = Stamp::parse(until)
            .map_or(until.to_string(), |s| format!("{}{}", s.shown(), if s.utc { " UTC" } else { "" }));
        out.push_str(&format!(" until {when}"));
    }
    let rest: Vec<String> = parts
        .iter()
        .filter(|(k, _)| {
            !matches!(
                k.as_str(),
                "FREQ" | "INTERVAL" | "BYDAY" | "BYMONTHDAY" | "BYMONTH" | "BYSETPOS" | "COUNT" | "UNTIL" | "WKST"
            )
        })
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    if !rest.is_empty() {
        out.push_str(&format!(" ({})", rest.join(", ")));
    }
    out
}

/// A vCalendar 1.0 rule (`W2 MO WE #10`): its unit and interval in
/// words, the rest as written.
fn rrule_v1(rule: &str) -> String {
    let mut tokens = rule.split_whitespace();
    let Some(first) = tokens.next() else { return String::new() };
    let split = first.find(|c: char| c.is_ascii_digit()).unwrap_or(first.len());
    let (unit, n) = (first[..split].to_ascii_uppercase(), first[split..].parse::<i64>().unwrap_or(1));
    let (one, many) = match unit.as_str() {
        "D" => ("day", "days"),
        "W" => ("week", "weeks"),
        "MP" | "MD" => ("month", "months"),
        "YM" | "YD" => ("year", "years"),
        _ => return format!("{rule} (as written)"),
    };
    let mut out = if n == 1 { format!("every {one}") } else { format!("every {n} {many}") };
    for t in tokens {
        match (t.strip_prefix('#'), DAYS.iter().find(|(k, _)| t.eq_ignore_ascii_case(k)), Stamp::parse(t)) {
            (Some("0"), ..) => out.push_str(", forever"),
            (Some(n), ..) => out.push_str(&format!(", {n} times")),
            (_, Some((_, name)), _) => out.push_str(&format!(" {name}")),
            (_, _, Some(s)) => out.push_str(&format!(" until {}", s.shown())),
            _ => out.push_str(&format!(" {t}")),
        }
    }
    out
}

/// A person a property names: `CN` and the address, without `mailto:`.
fn person(p: &Prop) -> String {
    let value = p.value.trim();
    let addr = value.get(..7).filter(|s| s.eq_ignore_ascii_case("mailto:")).map_or(value, |_| &value[7..]);
    match p.param("CN").map(str::trim).filter(|n| !n.is_empty() && *n != addr) {
        Some(name) => format!("{name} <{addr}>"),
        None => addr.to_string(),
    }
}

/// When a component happens, as one line, and its start for sorting.
fn when(c: &Comp) -> (Option<String>, Option<Stamp>) {
    let Some(start_prop) = c.get("DTSTART") else { return (None, None) };
    let Some(start) = Stamp::parse(&start_prop.value) else {
        return (Some(format!("{} (as written)", start_prop.value.trim())), None);
    };
    let end =
        c.get("DTEND").and_then(|p| Stamp::parse(&p.value).map(|s| (s.secs(), s.shown(), zone(p, &s)))).or_else(|| {
            let d = duration(&c.get("DURATION")?.value)?;
            let s = start.secs() + d;
            let line = crate::schema::utc(s);
            let line = line.trim_end_matches(" UTC");
            // On the start's own clock, to the minute like the start.
            Some((
                s,
                if start.time.is_some() { line[..16].to_string() } else { line[..10].to_string() },
                zone(start_prop, &start),
            ))
        });
    let z = zone(start_prop, &start);
    let line = match (start.time.is_some(), end) {
        // An all-day event ends on the day after its last day.
        (false, Some((e, _, _))) if e - start.secs() > 86_400 => {
            let last = crate::schema::utc(e - 86_400);
            format!("{} → {} ({}, all day)", start.shown(), &last[..10], span(e - start.secs()))
        }
        (false, _) => format!("{} (all day)", start.shown()),
        (true, Some((e, shown, ez))) if e > start.secs() => {
            // The same day says its date once; the same zone, once.
            let end = if shown[..10] == start.shown()[..10] { shown[11..].to_string() } else { shown };
            match ez == z {
                true => format!("{} → {end}{z} ({})", start.shown(), span(e - start.secs())),
                false => format!("{}{z} → {end}{ez} ({})", start.shown(), span(e - start.secs())),
            }
        }
        (true, _) => format!("{}{z}", start.shown()),
    };
    (Some(line), Some(start))
}

/// An alarm in words: `15 min before`, `at the start`, `1 day before the end`.
fn alarm(a: &Comp) -> String {
    let Some(t) = a.get("TRIGGER") else { return a.text("ACTION").to_ascii_lowercase() };
    let edge = if t.param("RELATED").is_some_and(|r| r.eq_ignore_ascii_case("END")) { "the end" } else { "the start" };
    let when = match (duration(&t.value), Stamp::parse(&t.value)) {
        (Some(0), _) => format!("at {edge}"),
        (Some(d), _) if d < 0 => format!("{} before{}", span(d), if edge == "the end" { " the end" } else { "" }),
        (Some(d), _) => format!("{} after {edge}", span(d)),
        (None, Some(s)) => format!("at {}{}", s.shown(), zone(t, &s)),
        (None, None) => format!("{} (as written)", t.value.trim()),
    };
    match a.text("ACTION").to_ascii_lowercase().as_str() {
        "" | "display" => when,
        action => format!("{when} ({action})"),
    }
}

/// One event, to-do, journal or free/busy block as a card.
fn card(c: &Comp, v1: bool) -> Card {
    let kind = match c.kind.as_str() {
        "VEVENT" => "event",
        "VTODO" => "to-do",
        "VJOURNAL" => "journal",
        _ => "free/busy",
    };
    let mut lines = Vec::new();
    let mut put = |label: &str, v: String| {
        if !v.trim().is_empty() {
            lines.push(format!("{label}: {}", v.trim()));
        }
    };
    put("when", when(c).0.unwrap_or_default());
    for (name, label) in [("DUE", "due"), ("COMPLETED", "completed"), ("RECURRENCE-ID", "replaces the occurrence of")] {
        if let Some(p) = c.get(name) {
            put(label, Stamp::parse(&p.value).map_or(p.value.clone(), |s| format!("{}{}", s.shown(), zone(p, &s))));
        }
    }
    if let Some(r) = c.get("RRULE") {
        let mut said = if v1 { rrule_v1(&r.value) } else { rrule(&r.value) };
        let count =
            |name: &str| c.props.iter().filter(|p| p.name == name).map(|p| p.value.split(',').count()).sum::<usize>();
        for (name, one, many) in [("EXDATE", "date left out", "dates left out"), ("RDATE", "extra date", "extra dates")]
        {
            if count(name) > 0 {
                said.push_str(&format!(" · {}", util::counted(count(name), one, many)));
            }
        }
        put("repeats", said);
    }
    put("where", c.text("LOCATION"));
    if let Some(o) = c.get("ORGANIZER") {
        put("organizer", person(o));
    }
    let people: Vec<&Prop> = c.props.iter().filter(|p| p.name == "ATTENDEE").collect();
    for p in people.iter().take(PEOPLE_CAP) {
        let mut facts: Vec<String> = Vec::new();
        facts.extend(match p.param("ROLE").unwrap_or("").to_ascii_uppercase().as_str() {
            "CHAIR" | "OWNER" => Some("chair".to_string()),
            "OPT-PARTICIPANT" => Some("optional".to_string()),
            "NON-PARTICIPANT" => Some("for information".to_string()),
            _ => None,
        });
        facts.extend(p.param("PARTSTAT").or(p.param("STATUS")).map(|s| s.to_ascii_lowercase().replace('-', " ")));
        facts.extend(
            p.param("RSVP")
                .filter(|r| r.eq_ignore_ascii_case("TRUE") || r.eq_ignore_ascii_case("YES"))
                .map(|_| "reply asked".to_string()),
        );
        let who = person(p);
        put("attendee", if facts.is_empty() { who } else { format!("{who} — {}", facts.join(", ")) });
    }
    if people.len() > PEOPLE_CAP {
        put("attendees", format!("{} in all: the first {PEOPLE_CAP} are listed", people.len()));
    }
    put("status", c.text("STATUS").to_ascii_lowercase().replace('-', " "));
    if c.text("TRANSP").eq_ignore_ascii_case("TRANSPARENT") {
        put("shows as", "free".into());
    }
    put("done", c.get("PERCENT-COMPLETE").map(|p| format!("{} %", p.value.trim())).unwrap_or_default());
    put(
        "priority",
        match c.text("PRIORITY").parse::<u8>() {
            Ok(1..=4) => "high".into(),
            Ok(5) => "medium".into(),
            Ok(6..=9) => "low".into(),
            _ => String::new(),
        },
    );
    put(
        "class",
        match c.text("CLASS").to_ascii_lowercase().as_str() {
            "" | "public" => String::new(),
            other => other.to_string(),
        },
    );
    let categories: Vec<String> = c.props.iter().filter(|p| p.name == "CATEGORIES").map(Prop::text).collect();
    put("categories", categories.join(", "));
    put("link", c.text("URL"));
    for a in c.kids.iter().filter(|k| k.kind == "VALARM") {
        put("reminder", alarm(a));
    }
    for (name, label) in [("AALARM", "reminder (sound)"), ("DALARM", "reminder")] {
        if let Some(p) = c.get(name) {
            let at = p.value.split(';').next().unwrap_or("");
            put(label, Stamp::parse(at).map_or(at.to_string(), |s| format!("at {}{}", s.shown(), zone(p, &s))));
        }
    }
    let busy = c.props.iter().filter(|p| p.name == "FREEBUSY").map(|p| p.value.split(',').count()).sum::<usize>();
    if busy > 0 {
        put("busy", util::counted(busy, "period", "periods"));
    }
    let details = c.text("DESCRIPTION");
    if !details.is_empty() {
        lines.push(details);
    }
    let title = [c.text("SUMMARY"), c.text("DESCRIPTION").lines().next().unwrap_or("").to_string()]
        .into_iter()
        .find(|t| !t.is_empty())
        .unwrap_or_else(|| format!("(no title: {kind})"));
    Card { kind: kind.into(), title, lines }
}

/// A calendar file: its events, to-dos, journals and free/busy blocks
/// as cards, in the order they happen.
fn calendar(mut doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    let root = components(text);
    let calendars: Vec<&Comp> = root.kids.iter().filter(|k| k.kind == "VCALENDAR").collect();
    // Components with no calendar around them are still read.
    let holders: Vec<&Comp> = if calendars.is_empty() { vec![&root] } else { calendars.clone() };
    let v1 = fmt.id == "vcs" || holders.iter().any(|c| c.text("VERSION") == "1.0");
    let mut items: Vec<(Option<Stamp>, &Comp)> = Vec::new();
    let mut zones: Vec<String> = Vec::new();
    for cal in &holders {
        for k in &cal.kids {
            match k.kind.as_str() {
                "VEVENT" | "VTODO" | "VJOURNAL" | "VFREEBUSY" => items.push((when(k).1, k)),
                "VTIMEZONE" => zones.push(k.text("TZID")),
                _ => {}
            }
        }
    }
    if items.is_empty() && calendars.is_empty() {
        return Err("no calendar here: no BEGIN:VCALENDAR and no event".into());
    }
    // In the order they happen; what has no start comes last, in file order.
    items.sort_by(|a, b| match (a.0, b.0) {
        (Some(x), Some(y)) => x.secs().cmp(&y.secs()),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    let first = |name: &str| holders.iter().map(|c| c.text(name)).find(|v| !v.is_empty()).unwrap_or_default();
    let names: Vec<String> = holders
        .iter()
        .map(|c| [c.text("X-WR-CALNAME"), c.text("NAME")].into_iter().find(|n| !n.is_empty()).unwrap_or_default())
        .filter(|n| !n.is_empty())
        .collect();
    for (k, v) in [
        ("calendar", names.join(", ")),
        ("made by", first("PRODID")),
        ("version", first("VERSION")),
        ("method", first("METHOD").to_ascii_lowercase()),
        ("time zones", zones.join(", ")),
    ] {
        if !v.is_empty() {
            doc = doc.meta(k, v);
        }
    }
    if calendars.len() > 1 {
        doc = doc.meta("calendars", calendars.len().to_string());
    }
    let mut counts = Vec::new();
    for (kind, one, many) in [
        ("VEVENT", "event", "events"),
        ("VTODO", "to-do", "to-dos"),
        ("VJOURNAL", "journal entry", "journal entries"),
        ("VFREEBUSY", "free/busy block", "free/busy blocks"),
    ] {
        let n = items.iter().filter(|(_, c)| c.kind == kind).count();
        if n > 0 {
            counts.push(util::counted(n, one, many));
            doc = doc.meta(many, n.to_string());
        }
    }
    let starts: Vec<&Stamp> = items.iter().filter_map(|(s, _)| s.as_ref()).collect();
    if let (Some(a), Some(b)) = (starts.first(), starts.last()) {
        doc = doc.meta("from", a.shown()).meta("to", b.shown());
    }
    if items.len() > CARD_CAP {
        doc = doc.note(format!("{} entries: the first {CARD_CAP} are shown", items.len()));
    }
    let what = if counts.is_empty() { "no entries".to_string() } else { counts.join(", ") };
    let label = if names.len() == 1 { format!("{} · {}", fmt.label(), names[0]) } else { fmt.label().to_string() };
    let cards = items.iter().take(CARD_CAP).map(|(_, c)| card(c, v1)).collect();
    Ok(doc.summary(format!("{label} · {what}")).body(Body::Cards { cards }))
}

/// A calendar part of a message, as an invitation's facts: its method,
/// what, when, where, who asks and who is asked.
pub fn invite(text: &str) -> Vec<(String, String)> {
    let root = components(&util::lf(text));
    let Some(cal) = root.kids.iter().find(|k| k.kind == "VCALENDAR") else { return Vec::new() };
    let mut out = vec![("method".to_string(), cal.text("METHOD").to_ascii_lowercase())];
    if let Some(e) = cal.kids.iter().find(|k| matches!(k.kind.as_str(), "VEVENT" | "VTODO")) {
        out.push(("event".into(), e.text("SUMMARY")));
        out.push(("when".into(), when(e).0.unwrap_or_default()));
        out.push(("repeats".into(), e.get("RRULE").map(|r| rrule(&r.value)).unwrap_or_default()));
        out.push(("where".into(), e.text("LOCATION")));
        out.push(("organizer".into(), e.get("ORGANIZER").map(person).unwrap_or_default()));
        let people = e.props.iter().filter(|p| p.name == "ATTENDEE").count();
        if people > 0 {
            out.push(("attendees".into(), people.to_string()));
        }
        out.push(("status".into(), e.text("STATUS").to_ascii_lowercase()));
    }
    out.retain(|(_, v)| !v.is_empty());
    out
}

/// An Outlook holiday list: `[Country] count`, then `name,yyyy/mm/dd`
/// lines — a table of every holiday with its country.
fn holidays(doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    let mut rows = Vec::new();
    let mut places: Vec<&str> = Vec::new();
    let mut place = "";
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix('[') {
            place = rest.split(']').next().unwrap_or("").trim();
            places.push(place);
        } else if let Some((name, date)) = line.rsplit_once(',') {
            let d: Vec<&str> = date.trim().split('/').collect();
            let date = match d[..] {
                [y, m, day] if y.len() == 4 => format!("{y}-{m:0>2}-{day:0>2}"),
                _ => continue,
            };
            rows.push(vec![date, name.trim().to_string(), place.to_string()]);
        }
    }
    if rows.is_empty() {
        return Err("no holiday here: a holiday list is `[Country] n` and `name,yyyy/mm/dd` lines".into());
    }
    rows.sort();
    let total = rows.len();
    Ok(doc
        .meta("holidays", total.to_string())
        .meta("lists", places.join(", "))
        .summary(format!(
            "{} · {} · {}",
            fmt.label(),
            util::counted(total, "holiday", "holidays"),
            util::counted(places.len(), "list", "lists")
        ))
        .body(Body::Table {
            columns: ["date", "holiday", "list"].map(String::from).to_vec(),
            rows,
            total,
            mono: false,
        }))
}

/// A todo.txt list: one task a line — `x` done, `(A)` priority, dates,
/// `+project`, `@context`, `key:value` — as cards, open tasks first by
/// priority.
fn todo_txt(doc: Doc, fmt: &Format, text: &str) -> Result<Doc, String> {
    let is_date = |t: &str| t.len() == 10 && Stamp::parse(t).is_some() && t.as_bytes()[4] == b'-';
    // (done, priority, card)
    let mut tasks: Vec<(bool, char, Card)> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let mut tokens: Vec<&str> = line.split_whitespace().collect();
        let done = tokens.first() == Some(&"x");
        if done {
            tokens.remove(0);
        }
        let priority = tokens
            .first()
            .filter(|t| t.len() == 3 && t.starts_with('(') && t.ends_with(')'))
            .and_then(|t| t.chars().nth(1))
            .filter(char::is_ascii_uppercase);
        if priority.is_some() {
            tokens.remove(0);
        }
        // Done tasks carry the completion date, then the creation date.
        let mut dates = Vec::new();
        while tokens.first().is_some_and(|t| is_date(t)) && dates.len() < 2 {
            dates.push(tokens.remove(0));
        }
        let (mut projects, mut contexts, mut extra, mut words) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for t in tokens {
            match (t.strip_prefix('+'), t.strip_prefix('@'), t.split_once(':')) {
                (Some(p), ..) if !p.is_empty() => projects.push(p),
                (_, Some(c), _) if !c.is_empty() => contexts.push(c),
                (_, _, Some((k, v)))
                    if !k.is_empty()
                        && !v.is_empty()
                        && !v.starts_with('/')
                        && k.chars().all(char::is_alphanumeric) =>
                {
                    extra.push(format!("{k}: {v}"));
                }
                _ => {}
            }
            words.push(t);
        }
        let mut lines = Vec::new();
        lines.extend(priority.map(|p| format!("priority: {p}")));
        match (done, dates.as_slice()) {
            (true, [completed, created]) => {
                lines.extend([format!("completed: {completed}"), format!("created: {created}")])
            }
            (true, [completed]) => lines.push(format!("completed: {completed}")),
            (false, [created, ..]) => lines.push(format!("created: {created}")),
            _ => {}
        }
        if !projects.is_empty() {
            lines.push(format!("projects: {}", projects.join(", ")));
        }
        if !contexts.is_empty() {
            lines.push(format!("contexts: {}", contexts.join(", ")));
        }
        lines.extend(extra);
        tasks.push((
            done,
            priority.unwrap_or('~'),
            Card { kind: if done { "done" } else { "to do" }.into(), title: words.join(" "), lines },
        ));
    }
    let total = tasks.len();
    let open = tasks.iter().filter(|t| !t.0).count();
    // Stable: tasks of one rank stay in the file's order.
    tasks.sort_by_key(|t| (t.0, t.1));
    let mut doc =
        doc.meta("tasks", total.to_string()).meta("open", open.to_string()).meta("done", (total - open).to_string());
    if total > CARD_CAP {
        doc = doc.note(format!("{total} tasks: the first {CARD_CAP} are shown"));
    }
    let cards = tasks.into_iter().take(CARD_CAP).map(|t| t.2).collect();
    Ok(doc.summary(format!("{} · {open} open, {} done", fmt.label(), total - open)).body(Body::Cards { cards }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards(doc: &Doc) -> &[Card] {
        match &doc.body {
            Body::Cards { cards } => cards,
            other => panic!("no cards: {other:?}"),
        }
    }

    const CAL: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Example//Cal//EN\r\nX-WR-CALNAME:Work\r\nMETHOD:PUBLISH\r\n\
BEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nBEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
BEGIN:VEVENT\r\nSUMMARY:Later\\, with a comma\r\nDTSTART;VALUE=DATE:20261224\r\nDTEND;VALUE=DATE:20261227\r\nTRANSP:TRANSPARENT\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nSUMMARY:Stand\r\n -up\r\nDTSTART;TZID=Europe/Berlin:20261204T103000\r\nDTEND;TZID=Europe/Berlin:20261204T110000\r\n\
RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;UNTIL=20270101T000000Z\r\nEXDATE;TZID=Europe/Berlin:20261216T103000,20261230T103000\r\n\
LOCATION:Room 1\\; left\r\nORGANIZER;CN=Ada Lovelace:mailto:ada@example.org\r\n\
ATTENDEE;CN=\"Babbage; Charles\";ROLE=REQ-PARTICIPANT;PARTSTAT=ACCEPTED;RSVP=TRUE:mailto:charles@example.com\r\n\
ATTENDEE;ROLE=OPT-PARTICIPANT;PARTSTAT=NEEDS-ACTION:MAILTO:team@example.com\r\nSTATUS:CONFIRMED\r\nCATEGORIES:work,team\r\n\
URL:https://example.org/standup\r\nDESCRIPTION:Line one\\nLine two\r\n\
BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nBEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER;RELATED=END:PT0S\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nSUMMARY:Call\r\nDTSTART:20261205T090000Z\r\nDURATION:PT1H30M\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nSUMMARY:Floating\r\nDTSTART:20261206T080000\r\nEND:VEVENT\r\n\
BEGIN:VTODO\r\nSUMMARY:File report\r\nDUE:20261210T170000Z\r\nPRIORITY:1\r\nPERCENT-COMPLETE:40\r\nSTATUS:IN-PROCESS\r\nEND:VTODO\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn a_calendar_reads_as_an_agenda() {
        let p = crate::scratch::file("a.ics", CAL);
        let doc = read(&p, Some("ical")).unwrap();
        assert_eq!(doc.summary, "iCalendar · Work · 4 events, 1 to-do");
        let meta = |k: &str| doc.meta.iter().find(|m| m.k == k).map_or("", |m| m.v.as_str());
        assert_eq!((meta("calendar"), meta("time zones"), meta("method")), ("Work", "Europe/Berlin", "publish"));
        let c = cards(&doc);
        let titles: Vec<&str> = c.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Stand-up", "Call", "Floating", "Later, with a comma", "File report"], "sorted by start");
        let has =
            |i: usize, line: &str| assert!(c[i].lines.iter().any(|l| l == line), "{line:?} not in {:#?}", c[i].lines);
        has(0, "when: 2026-12-04 10:30 → 11:00 Europe/Berlin (30 min)");
        has(0, "repeats: every 2 weeks on Mon, Wed until 2027-01-01 00:00 UTC · 2 dates left out");
        has(0, "where: Room 1; left");
        has(0, "organizer: Ada Lovelace <ada@example.org>");
        has(0, "attendee: Babbage; Charles <charles@example.com> — accepted, reply asked");
        has(0, "attendee: team@example.com — optional, needs action");
        has(0, "reminder: 15 min before");
        has(0, "reminder: at the end (email)");
        has(0, "categories: work,team");
        has(0, "Line one\nLine two");
        has(1, "when: 2026-12-05 09:00 → 10:30 UTC (1 h 30 min)");
        has(2, "when: 2026-12-06 08:00 (local time, zone unknown)");
        has(3, "when: 2026-12-24 → 2026-12-26 (3 days, all day)");
        has(3, "shows as: free");
        has(4, "due: 2026-12-10 17:00 UTC");
        has(4, "priority: high");
        has(4, "done: 40 %");
        assert_eq!(c[4].kind, "to-do");
    }

    #[test]
    fn rules_spans_and_alarms_are_said_in_words() {
        assert_eq!(rrule("FREQ=DAILY;COUNT=10"), "every day, 10 times");
        assert_eq!(rrule("FREQ=MONTHLY;BYDAY=-1FR,1MO"), "every month on the last Fri, the 1st Mon");
        assert_eq!(rrule("FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=15"), "every year on the 15th day in Mar");
        assert_eq!(
            rrule("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1"),
            "every month on Mon, Tue, Wed, Thu, Fri, the last of those"
        );
        assert_eq!(rrule("FREQ=HOURLY;INTERVAL=3;BYMINUTE=0"), "every 3 hours (BYMINUTE=0)");
        assert_eq!(rrule("nonsense"), "nonsense (as written)");
        assert_eq!(rrule_v1("W2 MO WE #10"), "every 2 weeks Mon Wed, 10 times");
        assert_eq!(
            (duration("PT1H30M"), duration("-P1W"), duration("P1DT12H"), duration("PX")),
            (Some(5400), Some(-604_800), Some(129_600), None)
        );
        assert_eq!(
            (span(5400), span(172_800), span(604_800), span(90_000)),
            ("1 h 30 min".into(), "2 days".into(), "1 week".into(), "1 day 1 h".into())
        );
        assert_eq!(
            (ordinal(1), ordinal(22), ordinal(13), ordinal(-2)),
            ("1st".into(), "22nd".into(), "13th".into(), "2nd to last".into())
        );
    }

    #[test]
    fn an_old_vcalendar_reads_too() {
        let vcs = "BEGIN:VCALENDAR\nVERSION:1.0\nBEGIN:VEVENT\nSUMMARY;ENCODING=QUOTED-PRINTABLE;CHARSET=ISO-8859-1:Caf=E9 =\nmeeting\nDTSTART:20261204T093000Z\nDTEND:20261204T100000Z\nRRULE:D1 #5\nAALARM:20261204T092000Z;;;\nEND:VEVENT\nEND:VCALENDAR\n";
        let p = crate::scratch::file("a.vcs", vcs);
        let doc = read(&p, Some("vcs")).unwrap();
        let c = cards(&doc);
        assert_eq!(c[0].title, "Café meeting");
        assert!(c[0].lines.contains(&"repeats: every day, 5 times".to_string()), "{:?}", c[0].lines);
        assert!(c[0].lines.contains(&"reminder (sound): at 2026-12-04 09:20 UTC".to_string()), "{:?}", c[0].lines);
    }

    #[test]
    fn an_invitation_is_summed_up() {
        let inv = invite(
            "BEGIN:VCALENDAR\nMETHOD:REQUEST\nBEGIN:VEVENT\nSUMMARY:Review\nDTSTART:20261204T093000Z\nDTEND:20261204T103000Z\nORGANIZER;CN=Ada:mailto:ada@example.org\nATTENDEE:mailto:b@example.org\nEND:VEVENT\nEND:VCALENDAR\n",
        );
        let get = |k: &str| inv.iter().find(|(n, _)| n == k).map_or("", |(_, v)| v.as_str());
        assert_eq!(
            (get("method"), get("event"), get("organizer"), get("attendees")),
            ("request", "Review", "Ada <ada@example.org>", "1")
        );
        assert_eq!(get("when"), "2026-12-04 09:30 → 10:30 UTC (1 h)");
    }

    #[test]
    fn holidays_and_tasks_are_listed() {
        let p = crate::scratch::file(
            "a.hol",
            "[Exampleland] 2\nNew Year's Day,2027/1/1\nFounders, and Friends Day,2026/12/04\n[Otherland] 1\nMidwinter,2026/12/21\n",
        );
        let doc = read(&p, Some("hol")).unwrap();
        assert_eq!(doc.summary, "Outlook holidays · 3 holidays · 2 lists");
        let Body::Table { rows, .. } = &doc.body else { panic!("no table") };
        assert_eq!(rows[0], ["2026-12-04", "Founders, and Friends Day", "Exampleland"]);
        assert_eq!(rows[2], ["2027-01-01", "New Year's Day", "Exampleland"]);
        let p = crate::scratch::file(
            "todo.txt",
            "(B) 2026-12-01 Call Bob +house @phone due:2026-12-10\nx 2026-12-03 2026-12-01 Pay rent +house\n(A) Write report @work see http://example.org/x\nplain task\n",
        );
        let doc = read(&p, Some("todotxt")).unwrap();
        assert_eq!(doc.summary, "todo.txt tasks · 3 open, 1 done");
        let c = cards(&doc);
        assert_eq!(c.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), ["to do", "to do", "to do", "done"]);
        assert_eq!(c[0].title, "Write report @work see http://example.org/x");
        assert_eq!(c[0].lines, ["priority: A", "contexts: work"]);
        assert_eq!(
            c[1].lines,
            ["priority: B", "created: 2026-12-01", "projects: house", "contexts: phone", "due: 2026-12-10"]
        );
        assert_eq!(c[3].lines, ["completed: 2026-12-03", "created: 2026-12-01", "projects: house"]);
    }

    /// Cut, nested and nonsense calendars read or are refused: no panic.
    #[test]
    fn hostile_calendars_do_not_panic() {
        for text in [
            "",
            "BEGIN:VCALENDAR",
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:99999999T999999\nDTEND:2026\nDURATION:P99999999999999999999W\nRRULE:FREQ=WEEKLY;BYDAY=,,X;UNTIL=\nEND:VEVENT",
            ":::\n;;;:\nBEGIN\nEND:\n",
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART;VALUE=DATE:20261204\nDTEND;VALUE=DATE:00000101\nTRIGGER:x\nEND:VEVENT\n",
        ] {
            _ = read(&crate::scratch::file("h.ics", text), Some("ical"));
            _ = read(&crate::scratch::file("h.hol", text), Some("hol"));
            _ = read(&crate::scratch::file("todo.txt", text), Some("todotxt"));
            _ = invite(text);
        }
        let deep = "BEGIN:VEVENT\n".repeat(50_000);
        _ = read(&crate::scratch::file("d.ics", deep), Some("ical"));
    }
}
