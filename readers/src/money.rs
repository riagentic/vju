//! Bank statements as statements: OFX/QFX/QBO (SGML and XML), QIF,
//! ISO 20022 camt.052/053/054 and SWIFT MT940/MT942 — the transactions
//! as a table (date, who, what for, amount), with the account, the
//! balances the file states and the totals of what is listed. Amounts
//! are summed as decimals, never as floats.

use crate::pimxml::{self, El};
use crate::registry::Format;
use crate::schema::{Body, Doc, ROW_CAP};
use crate::util;
use std::path::Path;

/// Read a statement file.
pub fn read(path: &Path, fmt: &Format) -> Result<Doc, String> {
    let bytes = crate::read_file(path)?;
    let (text, _) = util::decode(&bytes);
    let text = util::lf(&text);
    let doc = fmt.doc(path).meta("size", util::size(bytes.len() as u64));
    let statement = match fmt.id {
        "ofx" => ofx(&text),
        "qif" => qif(&text),
        "camt" => camt(&text),
        _ => mt940(&text),
    }?;
    Ok(statement.into_doc(doc, fmt))
}

/// A decimal amount in ten-thousandths: exact for every currency's
/// minor unit, and summed without rounding.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
struct Amount(i128);

impl Amount {
    /// `-1,234.56`, `1.234,56`, `1234,5`, `+12`: the last `.` or `,`
    /// followed by one to four digits is the decimal mark, the rest
    /// group thousands.
    fn parse(s: &str) -> Option<Amount> {
        let s = s.trim();
        let negative = s.starts_with('-') || (s.starts_with('(') && s.ends_with(')'));
        let digits: String = s.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',')).collect();
        if !digits.chars().any(|c| c.is_ascii_digit()) || digits.len() > 30 {
            return None;
        }
        let mark = digits.rfind(['.', ',']).filter(|at| {
            let after = digits.len() - at - 1;
            // `1,234` with nothing else is a thousand; `1,23` and `1.2345` are fractions.
            after != 3 || digits.matches(['.', ',']).count() == 1 && digits[*at..].starts_with('.')
        });
        let (whole, frac) = match mark {
            Some(at) => (&digits[..at], &digits[at + 1..]),
            None => (digits.as_str(), ""),
        };
        let whole: String = whole.chars().filter(char::is_ascii_digit).collect();
        let frac: String = frac.chars().filter(char::is_ascii_digit).chain("0000".chars()).take(4).collect();
        let n = whole.parse::<i128>().unwrap_or(0).checked_mul(10_000)? + frac.parse::<i128>().ok()?;
        Some(Amount(if negative { -n } else { n }))
    }

    /// `-1234.56`: two decimals, more only when the amount has them.
    fn shown(&self) -> String {
        let (n, sign) = (self.0.unsigned_abs(), if self.0 < 0 { "-" } else { "" });
        let frac = format!("{:04}", n % 10_000);
        let frac = if frac.ends_with("00") { &frac[..2] } else { frac.trim_end_matches('0') };
        format!("{sign}{}.{frac}", n / 10_000)
    }
}

/// One transaction as a row.
#[derive(Debug, Default)]
struct Entry {
    date: String,
    /// Who paid or was paid.
    party: String,
    /// What for: memo, reference, category.
    details: String,
    kind: String,
    amount: Option<Amount>,
    currency: String,
}

/// A statement: its account's facts and its transactions.
#[derive(Debug, Default)]
struct Statement {
    facts: Vec<(String, String)>,
    entries: Vec<Entry>,
    notes: Vec<String>,
    /// The fourth column's name: what `kind` holds in this format.
    kind_label: &'static str,
}

impl Statement {
    fn fact(&mut self, k: &str, v: impl Into<String>) {
        let v = v.into();
        if !v.trim().is_empty() {
            self.facts.push((k.to_string(), v.trim().to_string()));
        }
    }

    /// The statement as the window's document: a table of transactions,
    /// the totals of what came in and what went out, per currency.
    fn into_doc(self, mut doc: Doc, fmt: &Format) -> Doc {
        for (k, v) in &self.facts {
            doc = doc.meta(k.clone(), v.clone());
        }
        let total = self.entries.len();
        let mut currencies: Vec<&str> = Vec::new();
        for e in &self.entries {
            if !currencies.contains(&e.currency.as_str()) {
                currencies.push(&e.currency);
            }
        }
        let mut net_line = String::new();
        for cur in &currencies {
            let of = |keep: fn(i128) -> bool| {
                Amount(
                    self.entries
                        .iter()
                        .filter(|e| e.currency == *cur)
                        .filter_map(|e| e.amount)
                        .filter(|a| keep(a.0))
                        .map(|a| a.0)
                        .sum(),
                )
            };
            let (inn, out) = (of(|a| a > 0), of(|a| a < 0));
            let tag = if cur.is_empty() { String::new() } else { format!(" {cur}") };
            doc = doc
                .meta(format!("money in{tag}"), inn.shown())
                .meta(format!("money out{tag}"), out.shown())
                .meta(format!("net{tag}"), Amount(inn.0 + out.0).shown());
            if net_line.is_empty() {
                net_line = format!(" · net {}{tag}", Amount(inn.0 + out.0).shown());
            }
        }
        doc = doc.meta("transactions", total.to_string());
        for n in self.notes {
            doc = doc.note(n);
        }
        if total > ROW_CAP {
            doc = doc.note(format!("{total} transactions: the first {ROW_CAP} are listed; the totals are of them all"));
        }
        let with_currency = currencies.len() > 1;
        let mut columns: Vec<String> = ["date", "who", "details", self.kind_label, "amount"].map(String::from).to_vec();
        columns.extend(with_currency.then(|| "currency".to_string()));
        let rows = self
            .entries
            .into_iter()
            .take(ROW_CAP)
            .map(|e| {
                let mut row = vec![e.date, e.party, e.details, e.kind, e.amount.map(|a| a.shown()).unwrap_or_default()];
                row.extend(with_currency.then_some(e.currency));
                row
            })
            .collect();
        doc.summary(format!("{} · {}{net_line}", fmt.label(), util::counted(total, "transaction", "transactions")))
            .body(Body::Table { columns, rows, total, mono: false })
    }
}

/// An OFX date (`20261204093000.000[-5:EST]`) as `2026-12-04`, with its
/// time and zone when it carries a time that is not midnight.
fn ofx_date(v: &str) -> String {
    let v = v.trim();
    let digits: String = v.chars().take_while(char::is_ascii_digit).collect();
    if digits.len() < 8 {
        return v.to_string();
    }
    let mut out = format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..8]);
    if digits.len() >= 12 && &digits[8..12] != "0000" {
        out.push_str(&format!(" {}:{}", &digits[8..10], &digits[10..12]));
        // `[-5:EST]`; a time with no zone is GMT by the standard.
        match v.split_once('[').map(|(_, z)| z.trim_end_matches(']')) {
            Some(z) => out.push_str(&format!(
                " (UTC{})",
                z.split(':')
                    .next()
                    .map(|o| if o.starts_with(['-', '+']) { o.to_string() } else { format!("+{o}") })
                    .unwrap_or_default()
            )),
            None => out.push_str(" UTC"),
        }
    }
    out
}

/// OFX, as SGML (a tag's value runs to the next tag, closing tags
/// optional) or as XML: the same elements either way.
fn ofx(text: &str) -> Result<Statement, String> {
    let start = text.find("<OFX>").or_else(|| text.find("<ofx>")).ok_or("no <OFX> element: not an OFX statement")?;
    // (depth-free) a flat walk: aggregates open and close, leaves carry values.
    let mut s = Statement { kind_label: "type", ..Statement::default() };
    let mut path: Vec<String> = Vec::new();
    let mut cur: Option<Entry> = None;
    let mut cur_currency = String::new();
    let mut balance: Option<(String, String)> = None;
    for piece in text[start..].split('<').skip(1) {
        let Some((tag, value)) = piece.split_once('>') else { continue };
        let value = crate::letter::entities(value.trim());
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim().to_ascii_uppercase();
            if name == "STMTTRN" {
                s.entries.extend(cur.take());
            }
            if matches!(name.as_str(), "LEDGERBAL" | "AVAILBAL")
                && let Some((amount, date)) = balance.take()
            {
                let label = if name == "LEDGERBAL" { "balance" } else { "available" };
                let as_of = if date.is_empty() { String::new() } else { format!(" as of {date}") };
                s.fact(label, format!("{}{as_of}", Amount::parse(&amount).map_or(amount.clone(), |a| a.shown())));
            }
            if let Some(at) = path.iter().rposition(|p| *p == name) {
                path.truncate(at);
            }
            continue;
        }
        let name = tag.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
        if value.is_empty() {
            // An aggregate opens.
            if name == "STMTTRN" {
                s.entries.extend(cur.take());
                cur = Some(Entry { currency: cur_currency.clone(), ..Entry::default() });
            }
            if matches!(name.as_str(), "LEDGERBAL" | "AVAILBAL") {
                balance = Some((String::new(), String::new()));
            }
            path.push(name);
            continue;
        }
        let inside = |agg: &str| path.iter().any(|p| p == agg);
        match (name.as_str(), cur.as_mut()) {
            ("DTPOSTED", Some(e)) => e.date = ofx_date(&value),
            ("DTUSER", Some(e)) if e.date.is_empty() => e.date = ofx_date(&value),
            ("TRNAMT", Some(e)) => e.amount = Amount::parse(&value),
            ("NAME", Some(e)) => e.party = value,
            ("MEMO", Some(e)) => e.details = value,
            ("CHECKNUM", Some(e)) => e.details = format!("{} #{value}", e.details).trim().to_string(),
            ("TRNTYPE", Some(e)) => e.kind = value.to_ascii_lowercase(),
            ("CURSYM", Some(e)) => e.currency = value,
            ("CURDEF", _) => {
                cur_currency = value.clone();
                s.fact("currency", value);
            }
            ("ORG", _) if inside("FI") => s.fact("institution", value),
            ("BANKID", _) if inside("BANKACCTFROM") => s.fact("bank id", value),
            ("ACCTID", _) if inside("BANKACCTFROM") || inside("CCACCTFROM") || inside("INVACCTFROM") => {
                s.fact("account", value)
            }
            ("ACCTTYPE", _) if inside("BANKACCTFROM") => s.fact("account type", value.to_ascii_lowercase()),
            ("DTSTART", _) if inside("BANKTRANLIST") => s.fact("from", ofx_date(&value)),
            ("DTEND", _) if inside("BANKTRANLIST") => s.fact("to", ofx_date(&value)),
            ("BALAMT", _) => {
                if let Some(b) = balance.as_mut() {
                    b.0 = value;
                }
            }
            ("DTASOF", _) => {
                if let Some(b) = balance.as_mut() {
                    b.1 = ofx_date(&value);
                }
            }
            _ => {}
        }
        // SGML closes a leaf by starting the next tag: nothing to pop.
        // A balance in SGML may never close: its two leaves are enough.
        if let Some((amount, date)) = balance.as_ref().filter(|(a, d)| !a.is_empty() && !d.is_empty()) {
            let label = if path.iter().any(|p| p == "AVAILBAL") { "available" } else { "balance" };
            let line = format!("{} as of {date}", Amount::parse(amount).map_or(amount.clone(), |a| a.shown()));
            s.fact(label, line);
            balance = None;
        }
    }
    s.entries.extend(cur.take());
    Ok(s)
}

/// QIF: `!Type:` sections of records, one field a line by its first
/// letter, `^` ending each. Dates stay as written: the format does not
/// say whether the day or the month comes first.
fn qif(text: &str) -> Result<Statement, String> {
    let mut s = Statement { kind_label: "category", ..Statement::default() };
    let mut kinds: Vec<String> = Vec::new();
    let mut accounts: Vec<String> = Vec::new();
    let (mut in_account, mut listed) = (false, true);
    let mut cur = Entry::default();
    let mut any = false;
    for line in text.lines().map(str::trim_end) {
        if let Some(header) = line.strip_prefix('!') {
            let lower = header.to_ascii_lowercase();
            in_account = lower.starts_with("account");
            // Lists of categories, classes and securities hold no transactions.
            listed = lower.starts_with("type:")
                && !["cat", "class", "memorized", "security", "prices", "budget"]
                    .iter()
                    .any(|k| lower[5..].starts_with(k));
            if listed && !kinds.contains(&header[5..].to_string()) {
                kinds.push(header[5..].trim().to_string());
            }
            continue;
        }
        let Some(code) = line.chars().next() else { continue };
        let value = line[code.len_utf8()..].trim();
        if in_account {
            if code == 'N' {
                accounts.push(value.to_string());
            }
            continue;
        }
        if !listed {
            continue;
        }
        match code {
            '^' => {
                if any {
                    s.entries.push(std::mem::take(&mut cur));
                }
                any = false;
                continue;
            }
            'D' => cur.date = value.to_string(),
            'T' | 'U' => cur.amount = Amount::parse(value).or(cur.amount),
            'P' => cur.party = value.to_string(),
            'M' => cur.details = value.to_string(),
            'L' => cur.kind = value.to_string(),
            'N' if !value.is_empty() => cur.details = format!("{} #{value}", cur.details).trim().to_string(),
            _ => continue,
        }
        any = true;
    }
    if any {
        s.entries.push(cur);
    }
    if kinds.is_empty() && s.entries.is_empty() {
        return Err("no `!Type:` section: not a QIF file".into());
    }
    s.fact("sections", kinds.join(", "));
    s.fact("accounts", accounts.join(", "));
    if !s.entries.is_empty() {
        s.notes.push("dates are as written: QIF does not say whether the day or the month comes first".into());
    }
    Ok(s)
}

/// ISO 20022 cash management: a statement (camt.053), an intraday report
/// (camt.052) or a notification (camt.054) — its entries, its account
/// and its balances.
fn camt(text: &str) -> Result<Statement, String> {
    let root = pimxml::parse(text).ok_or("no XML element here")?;
    let mut s = Statement { kind_label: "value date", ..Statement::default() };
    let (kind, top) = ["BkToCstmrStmt", "BkToCstmrAcctRpt", "BkToCstmrDbtCdtNtfctn"]
        .iter()
        .zip(["statement (camt.053)", "account report (camt.052)", "notification (camt.054)"])
        .find_map(|(name, kind)| Some((kind, root.kid(name)?)))
        .ok_or("no camt message here: neither a statement, a report nor a notification")?;
    s.fact("message", kind);
    s.fact("created", top.t("GrpHdr/CreDtTm"));
    let statements: Vec<&El> =
        top.kids.iter().filter(|k| matches!(k.name.as_str(), "Stmt" | "Rpt" | "Ntfctn")).collect();
    let signed =
        |el: &El, amount: Option<Amount>| amount.map(|a| if el.t("CdtDbtInd") == "DBIT" { Amount(-a.0) } else { a });
    for st in &statements {
        s.fact(
            "account",
            [st.t("Acct/Id/IBAN"), st.t("Acct/Id/Othr/Id")].into_iter().find(|v| !v.is_empty()).unwrap_or(""),
        );
        s.fact("owner", st.t("Acct/Ownr/Nm"));
        s.fact(
            "bank",
            [st.t("Acct/Svcr/FinInstnId/Nm"), st.t("Acct/Svcr/FinInstnId/BIC"), st.t("Acct/Svcr/FinInstnId/BICFI")]
                .into_iter()
                .find(|v| !v.is_empty())
                .unwrap_or(""),
        );
        for bal in st.named("Bal") {
            let label = match [bal.t("Tp/CdOrPrtry/Cd"), bal.t("Tp/CdOrPrtry/Prtry")]
                .into_iter()
                .find(|v| !v.is_empty())
                .unwrap_or("")
            {
                "OPBD" | "PRCD" => "opening balance",
                "CLBD" => "closing balance",
                "CLAV" => "closing available",
                "ITBD" => "interim balance",
                _ => "balance",
            };
            let Some(amt) = bal.kid("Amt") else { continue };
            let amount = signed(bal, Amount::parse(&amt.text)).map_or(amt.text.clone(), |a| a.shown());
            s.fact(
                label,
                format!(
                    "{amount} {} on {}",
                    amt.attr("Ccy"),
                    [bal.t("Dt/Dt"), bal.t("Dt/DtTm")].into_iter().find(|v| !v.is_empty()).unwrap_or("")
                ),
            );
        }
        for n in st.named("Ntry") {
            let amt = n.kid("Amt");
            let date = |name: &str| {
                [n.t(&format!("{name}/Dt")), n.t(&format!("{name}/DtTm"))]
                    .into_iter()
                    .find(|v| !v.is_empty())
                    .unwrap_or("")
                    .to_string()
            };
            // The other party: the creditor of what went out, the debtor of what came in.
            let mut details: Vec<&El> = Vec::new();
            n.all("TxDtls", &mut details);
            let out = n.t("CdtDbtInd") == "DBIT";
            let party = details
                .iter()
                .flat_map(|d| {
                    if out {
                        [d.t("RltdPties/Cdtr/Nm"), d.t("RltdPties/Cdtr/Pty/Nm")]
                    } else {
                        [d.t("RltdPties/Dbtr/Nm"), d.t("RltdPties/Dbtr/Pty/Nm")]
                    }
                })
                .find(|v| !v.is_empty())
                .unwrap_or("");
            let mut what: Vec<String> = Vec::new();
            for d in &details {
                let mut lines = Vec::new();
                d.all("Ustrd", &mut lines);
                what.extend(lines.iter().map(|l| l.text.trim().to_string()).filter(|l| !l.is_empty()));
            }
            if what.is_empty() {
                what.push(n.t("AddtlNtryInf").to_string());
            }
            s.entries.push(Entry {
                date: date("BookgDt"),
                party: party.to_string(),
                details: what.join(" "),
                kind: date("ValDt"),
                amount: signed(n, amt.and_then(|a| Amount::parse(&a.text))),
                currency: amt.map(|a| a.attr("Ccy").to_string()).unwrap_or_default(),
            });
        }
    }
    if statements.len() > 1 {
        s.fact("statements", statements.len().to_string());
    }
    Ok(s)
}

/// `261204` as `2026-12-04`.
fn swift_date(v: &str) -> String {
    match v.len() == 6 && v.bytes().all(|b| b.is_ascii_digit()) {
        true => format!("20{}-{}-{}", &v[..2], &v[2..4], &v[4..]),
        false => v.to_string(),
    }
}

/// A SWIFT balance field (`C261204EUR1234,56`) as `1234.56 EUR on 2026-12-04`.
fn swift_balance(v: &str) -> String {
    let (Some(sign), Some(date), Some(cur), Some(amount)) = (v.get(..1), v.get(1..7), v.get(7..10), v.get(10..)) else {
        return v.to_string();
    };
    let amount = Amount::parse(amount).map(|a| if sign == "D" { Amount(-a.0) } else { a });
    format!("{} {cur} on {}", amount.map_or(v.to_string(), |a| a.shown()), swift_date(date))
}

/// SWIFT MT940 (a statement) or MT942 (an interim report): `:61:` lines
/// with their `:86:` details, between the opening and closing balances.
fn mt940(text: &str) -> Result<Statement, String> {
    let mut s = Statement { kind_label: "value date", ..Statement::default() };
    // Fields: `:tag:` at a line's start, the value running to the next.
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let tagged = line
            .strip_prefix(':')
            .and_then(|r| r.split_once(':'))
            .filter(|(t, _)| (2..=3).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric()));
        match (tagged, fields.last_mut()) {
            (Some((tag, value)), _) => fields.push((tag.to_string(), value.to_string())),
            (None, Some((_, v))) if !line.starts_with('-') && !line.starts_with('{') => {
                v.push('\n');
                v.push_str(line);
            }
            _ => {}
        }
    }
    let mut currency = String::new();
    for (tag, value) in &fields {
        let first = value.lines().next().unwrap_or("").trim();
        match tag.as_str() {
            "20" => s.fact("reference", first),
            "25" => s.fact("account", first),
            "28C" | "28" => s.fact("statement number", first),
            "60F" | "60M" => {
                currency = first.get(7..10).unwrap_or("").to_string();
                s.fact(
                    if tag == "60F" { "opening balance" } else { "opening balance (interim)" },
                    swift_balance(first),
                );
            }
            "62F" | "62M" => {
                s.fact(if tag == "62F" { "closing balance" } else { "closing balance (interim)" }, swift_balance(first))
            }
            "64" => s.fact("closing available", swift_balance(first)),
            "34F" if currency.is_empty() => currency = first.get(..3).unwrap_or("").to_string(),
            "61" => {
                // value date, [entry date], D/C[R], [currency's last letter], amount, type…
                let digits = first.bytes().take_while(u8::is_ascii_digit).count();
                let (value_date, entry) =
                    (first.get(..6).unwrap_or(""), first.get(6..digits.min(10)).filter(|e| e.len() == 4));
                let rest = first.get(digits.min(10)..).unwrap_or("");
                let mark_len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
                let mark = &rest[..mark_len];
                // A reversal turns the sign round: `RC` takes out, `RD` puts back.
                let out = matches!(mark.get(..2), Some("RC")) || (mark.starts_with('D') && !mark.starts_with("RD"));
                let rest = &rest[mark_len..];
                let amount_len = rest.bytes().take_while(|b| b.is_ascii_digit() || *b == b',').count();
                let amount = Amount::parse(&rest[..amount_len]).map(|a| if out { Amount(-a.0) } else { a });
                let booked = entry
                    .map(|e| format!("{}{e}", &value_date[..2.min(value_date.len())]))
                    .unwrap_or(value_date.to_string());
                // `customer reference//bank reference`; NONREF is none.
                let tail = rest[amount_len..].get(4..).unwrap_or("");
                let reference =
                    tail.split("//").filter(|r| !r.is_empty() && *r != "NONREF").collect::<Vec<_>>().join(" · ");
                s.entries.push(Entry {
                    date: swift_date(&booked),
                    kind: swift_date(value_date),
                    details: [reference.as_str(), value.lines().nth(1).unwrap_or("")]
                        .into_iter()
                        .filter(|p| !p.is_empty())
                        .collect::<Vec<_>>()
                        .join(" "),
                    amount,
                    currency: currency.clone(),
                    ..Entry::default()
                });
            }
            "86" => {
                // The details of the entry before it: free text, or
                // `?20`-style subfields whose `?32`/`?33` name the party.
                if let Some(e) = s.entries.last_mut().filter(|e| e.party.is_empty()) {
                    let flat = value.replace('\n', "");
                    if flat.contains("?20") || flat.contains("?32") {
                        let mut what = String::new();
                        for sub in flat.split('?').skip(1) {
                            let (Some(code), Some(v)) = (sub.get(..2), sub.get(2..)) else { continue };
                            match code.parse::<u8>() {
                                Ok(20..=29 | 60..=63) => what.push_str(v),
                                Ok(32 | 33) => e.party.push_str(v),
                                _ => {}
                            }
                        }
                        e.details = format!("{} {what}", e.details).trim().to_string();
                    } else {
                        e.details = format!("{} {}", e.details, value.replace('\n', " ")).trim().to_string();
                    }
                }
            }
            _ => {}
        }
    }
    if !fields.iter().any(|(t, _)| t == "20" || t == "25") {
        return Err("no `:20:` or `:25:` field: not a SWIFT statement".into());
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_as(name: &str, id: &str, text: &str) -> Doc {
        let p = crate::scratch::file(name, text);
        crate::mail::read(&p, Some(id)).unwrap()
    }

    fn meta<'a>(doc: &'a Doc, k: &str) -> &'a str {
        doc.meta.iter().find(|m| m.k == k).map_or("", |m| m.v.as_str())
    }

    fn rows(doc: &Doc) -> &Vec<Vec<String>> {
        match &doc.body {
            Body::Table { rows, .. } => rows,
            other => panic!("no table: {other:?}"),
        }
    }

    #[test]
    fn amounts_are_exact_decimals() {
        let a = |s: &str| Amount::parse(s).map(|a| a.shown());
        assert_eq!(a("-1,234.56").as_deref(), Some("-1234.56"));
        assert_eq!(a("1.234,56").as_deref(), Some("1234.56"));
        assert_eq!(a("1234,5").as_deref(), Some("1234.50"));
        assert_eq!(a("1,234").as_deref(), Some("1234.00"));
        assert_eq!(a("0.125").as_deref(), Some("0.125"));
        assert_eq!(a("(12.00)").as_deref(), Some("-12.00"));
        assert_eq!(a("+7").as_deref(), Some("7.00"));
        assert_eq!((a("abc"), a("")), (None, None));
        // Ten times 0.10 is 1.00: no float drifts.
        assert_eq!(Amount((0..10).map(|_| Amount::parse("0.10").unwrap().0).sum()).shown(), "1.00");
    }

    #[test]
    fn an_ofx_statement_reads_as_sgml_and_as_xml() {
        let sgml = "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\n\n<OFX>\n<SIGNONMSGSRSV1><SONRS><FI><ORG>Example Bank<FID>1</FI></SONRS></SIGNONMSGSRSV1>\n<BANKMSGSRSV1><STMTTRNRS><STMTRS>\n<CURDEF>EUR\n<BANKACCTFROM><BANKID>123<ACCTID>DE00 0000<ACCTTYPE>CHECKING</BANKACCTFROM>\n\
<BANKTRANLIST><DTSTART>20261201<DTEND>20261231\n<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261204093000[-5:EST]<TRNAMT>-42.50<FITID>1<NAME>Caf&amp;eacute; &amp; Co<MEMO>Lunch</STMTTRN>\n\
<STMTTRN><TRNTYPE>CREDIT<DTPOSTED>20261205<TRNAMT>1000.00<FITID>2<NAME>Example Employer<CHECKNUM>77</STMTTRN>\n</BANKTRANLIST>\n<LEDGERBAL><BALAMT>957.50<DTASOF>20261231</LEDGERBAL>\n</STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>\n";
        let doc = read_as("a.ofx", "ofx", sgml);
        assert_eq!(doc.summary, "OFX statement · 2 transactions · net 957.50 EUR");
        assert_eq!(
            (meta(&doc, "institution"), meta(&doc, "account"), meta(&doc, "account type")),
            ("Example Bank", "DE00 0000", "checking")
        );
        assert_eq!(
            (meta(&doc, "from"), meta(&doc, "to"), meta(&doc, "balance")),
            ("2026-12-01", "2026-12-31", "957.50 as of 2026-12-31")
        );
        assert_eq!((meta(&doc, "money in EUR"), meta(&doc, "money out EUR")), ("1000.00", "-42.50"));
        let r = rows(&doc);
        assert_eq!(r[0], ["2026-12-04 09:30 (UTC-5)", "Caf&eacute; & Co", "Lunch", "debit", "-42.50"]);
        assert_eq!(r[1], ["2026-12-05", "Example Employer", "#77", "credit", "1000.00"]);
        let xml = "<?xml version=\"1.0\"?><?OFX OFXHEADER=\"200\"?><OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>USD</CURDEF><BANKTRANLIST><STMTTRN><TRNTYPE>POS</TRNTYPE><DTPOSTED>20261204</DTPOSTED><TRNAMT>-3.10</TRNAMT><NAME>Shop</NAME></STMTTRN></BANKTRANLIST><LEDGERBAL><BALAMT>10.00</BALAMT><DTASOF>20261204</DTASOF></LEDGERBAL></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";
        let doc = read_as("b.qfx", "ofx", xml);
        assert_eq!(rows(&doc)[0], ["2026-12-04", "Shop", "", "pos", "-3.10"]);
        assert_eq!(meta(&doc, "balance"), "10.00 as of 2026-12-04");
    }

    #[test]
    fn a_qif_file_lists_its_transactions() {
        let qif = "!Account\nNChecking\nTBank\n^\n!Type:Bank\nD12/04'26\nT-42.50\nPCorner Shop\nMMilk\nLGroceries\nN101\n^\nD12/05'26\nT1,000.00\nPEmployer\n^\n!Type:Cat\nNGroceries\n^\n";
        let doc = read_as("a.qif", "qif", qif);
        assert_eq!(doc.summary, "QIF statement · 2 transactions · net 957.50");
        assert_eq!((meta(&doc, "accounts"), meta(&doc, "sections")), ("Checking", "Bank"));
        assert_eq!(rows(&doc)[0], ["12/04'26", "Corner Shop", "Milk #101", "Groceries", "-42.50"]);
        assert!(doc.notes.iter().any(|n| n.contains("day or the month")));
    }

    #[test]
    fn a_camt_statement_reads_its_entries_and_balances() {
        let xml = "<?xml version=\"1.0\"?><Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.02\"><BkToCstmrStmt><GrpHdr><CreDtTm>2026-12-05T06:00:00</CreDtTm></GrpHdr><Stmt>\
<Acct><Id><IBAN>DE00123</IBAN></Id><Ownr><Nm>Ada Lovelace</Nm></Ownr></Acct>\
<Bal><Tp><CdOrPrtry><Cd>OPBD</Cd></CdOrPrtry></Tp><Amt Ccy=\"EUR\">100.00</Amt><CdtDbtInd>CRDT</CdtDbtInd><Dt><Dt>2026-12-04</Dt></Dt></Bal>\
<Bal><Tp><CdOrPrtry><Cd>CLBD</Cd></CdOrPrtry></Tp><Amt Ccy=\"EUR\">20.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><Dt><Dt>2026-12-04</Dt></Dt></Bal>\
<Ntry><Amt Ccy=\"EUR\">150.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><BookgDt><Dt>2026-12-04</Dt></BookgDt><ValDt><Dt>2026-12-05</Dt></ValDt><NtryDtls><TxDtls><RltdPties><Cdtr><Nm>Landlord Ltd</Nm></Cdtr><Dbtr><Nm>Ada Lovelace</Nm></Dbtr></RltdPties><RmtInf><Ustrd>Rent</Ustrd><Ustrd>December</Ustrd></RmtInf></TxDtls></NtryDtls></Ntry>\
<Ntry><Amt Ccy=\"EUR\">30.00</Amt><CdtDbtInd>CRDT</CdtDbtInd><BookgDt><Dt>2026-12-04</Dt></BookgDt><AddtlNtryInf>Refund</AddtlNtryInf></Ntry>\
</Stmt></BkToCstmrStmt></Document>";
        let doc = read_as("a.xml", "camt", xml);
        assert_eq!(doc.summary, "ISO 20022 bank statement · 2 transactions · net -120.00 EUR");
        assert_eq!(
            (meta(&doc, "message"), meta(&doc, "account"), meta(&doc, "owner")),
            ("statement (camt.053)", "DE00123", "Ada Lovelace")
        );
        assert_eq!(
            (meta(&doc, "opening balance"), meta(&doc, "closing balance")),
            ("100.00 EUR on 2026-12-04", "-20.00 EUR on 2026-12-04")
        );
        assert_eq!(rows(&doc)[0], ["2026-12-04", "Landlord Ltd", "Rent December", "2026-12-05", "-150.00"]);
        assert_eq!(rows(&doc)[1], ["2026-12-04", "", "Refund", "", "30.00"]);
    }

    #[test]
    fn a_swift_statement_reads_its_lines() {
        let mt = "{1:F01EXAMPLEXXXX0000000000}{4:\n:20:STMT1\n:25:DE00123/EUR\n:28C:5/1\n:60F:C261203EUR100,00\n:61:2612041204D150,00NTRFNONREF//B1\nmore\n:86:166?00Transfer?20Rent?21December?32Landlord Ltd\n:61:261204CR30,5NMSCREF7\n:86:Refund for\nan order\n:62F:D261204EUR19,50\n-}\n";
        let doc = read_as("a.sta", "mt940", mt);
        assert_eq!(doc.summary, "SWIFT MT940 statement · 2 transactions · net -119.50 EUR");
        assert_eq!(
            (meta(&doc, "account"), meta(&doc, "opening balance"), meta(&doc, "closing balance")),
            ("DE00123/EUR", "100.00 EUR on 2026-12-03", "-19.50 EUR on 2026-12-04")
        );
        assert_eq!(rows(&doc)[0], ["2026-12-04", "Landlord Ltd", "B1 more RentDecember", "2026-12-04", "-150.00"]);
        assert_eq!(rows(&doc)[1], ["2026-12-04", "", "REF7 Refund for an order", "2026-12-04", "30.50"]);
    }

    #[test]
    fn hostile_statements_do_not_panic() {
        for text in [
            "",
            "<OFX>",
            "<OFX><STMTTRN><TRNAMT>x<DTPOSTED>1",
            "!Type:Bank\nT\nD\n^\n^",
            ":20:\n:61:\n:61:9\n:86:?\n:60F:C\n:62F:",
            "<Document><BkToCstmrStmt><Stmt><Ntry/><Bal/></Stmt></BkToCstmrStmt></Document>",
            ":61:261204éD1,NX",
        ] {
            for id in ["ofx", "qif", "camt", "mt940"] {
                let p = crate::scratch::file("h.dat", text);
                _ = crate::mail::read(&p, Some(id));
            }
        }
    }
}
