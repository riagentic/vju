//! Excel workbooks (OOXML): every sheet, its cells where the sheet has
//! them, numbers as their formats show them, merged cells, formulas.

use crate::office_kit::{Ev, Grid, Pack, cell_at, cell_name, events, workbook};
use crate::office_numfmt;
use crate::office_ooxml::rels;
use crate::schema::{Doc, ROW_CAP};

/// The workbook's shared strings, in order: each `<si>`'s text, its
/// phonetic guide left out.
fn shared_strings(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        match e {
            Ev::Open(t) => match t.local() {
                "si" if t.empty => out.push(String::new()),
                "si" => cur = Some(String::new()),
                "rPh" if !t.empty => _ = ev.raw_until_close(t.name),
                "t" if !t.empty => {
                    let text = ev.text_until_close(t.name);
                    if let Some(c) = &mut cur {
                        c.push_str(&text);
                    }
                }
                _ => {}
            },
            Ev::Close(n) if crate::office_kit::local(n) == "si" => out.extend(cur.take()),
            _ => {}
        }
    }
    out
}

/// Each cell style's number format code, by the style's index.
fn style_formats(xml: &str) -> Vec<String> {
    let mut custom: Vec<(u32, String)> = Vec::new();
    let mut out = Vec::new();
    let mut in_xfs = false;
    for e in events(xml) {
        match e {
            Ev::Open(t) => match t.local() {
                "numFmt" => {
                    let id = t.attr("numFmtId").and_then(|n| n.parse().ok()).unwrap_or(0);
                    custom.push((id, t.attr("formatCode").unwrap_or_default()));
                }
                "cellXfs" => in_xfs = !t.empty,
                "xf" if in_xfs => {
                    let id: u32 = t.attr("numFmtId").and_then(|n| n.parse().ok()).unwrap_or(0);
                    let code = custom
                        .iter()
                        .find(|(n, _)| *n == id)
                        .map_or_else(|| office_numfmt::builtin(id).to_string(), |(_, c)| c.clone());
                    out.push(code);
                }
                _ => {}
            },
            Ev::Close(n) if crate::office_kit::local(n) == "cellXfs" => in_xfs = false,
            _ => {}
        }
    }
    out
}

/// One worksheet part read into `grid`.
fn sheet(xml: &str, grid: &mut Grid, shared: &[String], formats: &[String], date1904: bool) {
    // The open cell: its place, its type, its style.
    let mut cell: Option<((usize, usize), String, usize)> = None;
    let mut value = String::new();
    let mut row = 0usize;
    let mut next = (0usize, 0usize);
    // A shared formula's first cell and text, by its index.
    let mut masters: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        match e {
            Ev::Open(t) => match t.local() {
                "row" => {
                    row = t.attr("r").and_then(|r| r.parse::<usize>().ok()).map_or(next.0, |r| r.saturating_sub(1));
                    next = (row + 1, 0);
                    if row >= ROW_CAP {
                        // Past the cap only the sheet's extent matters: the
                        // last row with a value says it (rows that only
                        // carry a height are no content), and the merges
                        // follow the rows.
                        let rest = &xml[ev.at().min(xml.len())..];
                        let value = ["</v>", "</is>", "</f>"].iter().filter_map(|end| rest.rfind(end)).max();
                        if let Some(end) = value {
                            let last = rest[..end].rfind("<row ").and_then(|at| {
                                let r = rest[at..end].split('>').next()?.split(" r=\"").nth(1)?;
                                r.split('"').next()?.parse::<usize>().ok()
                            });
                            grid.reach(last.unwrap_or(row + 1).saturating_sub(1).max(row), 0);
                        }
                        let merges = rest.find("<mergeCells").unwrap_or(rest.len());
                        ev = events(&rest[merges..]);
                    }
                }
                "c" => {
                    let at = t.attr("r").and_then(|r| cell_at(&r)).unwrap_or((row, next.1));
                    next.1 = at.1 + 1;
                    value.clear();
                    let style = t.attr("s").and_then(|s| s.parse().ok()).unwrap_or(0);
                    cell = (!t.empty).then(|| (at, t.attr("t").unwrap_or_default(), style));
                }
                "v" | "t" if cell.is_some() && !t.empty => value.push_str(&ev.text_until_close(t.name)),
                "rPh" if !t.empty => _ = ev.raw_until_close(t.name),
                "f" => {
                    let Some((at, ..)) = &cell else { continue };
                    let shared_id = t.attr("si").filter(|_| t.attr("t").as_deref() == Some("shared"));
                    let text = if t.empty { String::new() } else { ev.text_until_close(t.name) };
                    let here = cell_name(at.0, at.1);
                    match (shared_id, text.is_empty()) {
                        (Some(id), false) => {
                            masters.insert(id, (here, text.clone()));
                            grid.formula(at.0, at.1, format!("={text}"));
                        }
                        (Some(id), true) => {
                            if let Some((master, text)) = masters.get(&id) {
                                grid.formula(
                                    at.0,
                                    at.1,
                                    format!("={text} (shared from {master}, shifted to this cell)"),
                                );
                            }
                        }
                        (None, false) => grid.formula(at.0, at.1, format!("={text}")),
                        (None, true) => {}
                    }
                }
                "mergeCell" => {
                    let Some(range) = t.attr("ref") else { continue };
                    let (a, b) = range.split_once(':').unwrap_or((&range, &range));
                    if let (Some(a), Some(b)) = (cell_at(a), cell_at(b)) {
                        grid.merge(a.0, a.1, (b.0 + 1).saturating_sub(a.0), (b.1 + 1).saturating_sub(a.1));
                    }
                }
                _ => {}
            },
            Ev::Close(n) if crate::office_kit::local(n) == "c" => {
                let Some((at, kind, style)) = cell.take() else { continue };
                let raw = std::mem::take(&mut value);
                let shown = match kind.as_str() {
                    "s" => raw.trim().parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default(),
                    "b" => if raw.trim() == "1" { "TRUE" } else { "FALSE" }.to_string(),
                    "" | "n" => match (raw.trim().parse::<f64>(), formats.get(style)) {
                        (Ok(n), Some(code)) => office_numfmt::format(n, code, date1904),
                        (Ok(n), None) => office_numfmt::format(n, "General", date1904),
                        (Err(_), _) => raw,
                    },
                    // A string, an error's own text, an ISO date.
                    _ => raw,
                };
                grid.set(at.0, at.1, shown);
            }
            _ => {}
        }
    }
}

/// An Excel workbook: every sheet a tab.
pub fn read(doc: Doc, pack: &Pack) -> Doc {
    let label = doc.summary.clone();
    let book_part = rels(pack, "")
        .into_values()
        .find(|r| r.kind == "officeDocument")
        .map(|r| r.target)
        .filter(|t| pack.has(t))
        .unwrap_or_else(|| "xl/workbook.xml".to_string());
    let book = pack.text(&book_part).unwrap_or_default();
    let book_rels = rels(pack, &book_part);
    let part_of = |kind: &str, default: &str| {
        book_rels.values().find(|r| r.kind == kind).map_or_else(|| default.to_string(), |r| r.target.clone())
    };
    let shared =
        pack.text(&part_of("sharedStrings", "xl/sharedStrings.xml")).map(|x| shared_strings(&x)).unwrap_or_default();
    let formats = pack.text(&part_of("styles", "xl/styles.xml")).map(|x| style_formats(&x)).unwrap_or_default();
    let mut date1904 = false;
    // The sheets in the workbook's order: name, part, hidden.
    let mut listed: Vec<(String, Option<String>, bool, String)> = Vec::new();
    for e in events(&book) {
        let Ev::Open(t) = e else { continue };
        match t.local() {
            "workbookPr" => date1904 = matches!(t.attr("date1904").as_deref(), Some("1" | "true")),
            "sheet" => {
                let rel = t.attr("r:id").or_else(|| t.attr_local("id")).and_then(|id| book_rels.get(&id));
                listed.push((
                    t.attr("name").unwrap_or_default(),
                    rel.map(|r| r.target.clone()),
                    t.attr("state").is_some_and(|s| s != "visible"),
                    rel.map(|r| r.kind.clone()).unwrap_or_default(),
                ));
            }
            _ => {}
        }
    }
    // A workbook part that names no sheet: the worksheet parts themselves.
    if listed.is_empty() {
        let mut parts: Vec<&String> =
            pack.names.iter().filter(|n| n.starts_with("xl/worksheets/") && n.ends_with(".xml")).collect();
        parts.sort_by_key(|n| crate::office_kit::natural(n));
        listed = parts
            .into_iter()
            .enumerate()
            .map(|(i, n)| (format!("Sheet{}", i + 1), Some(n.clone()), false, "worksheet".into()))
            .collect();
    }
    let mut grids = Vec::new();
    let mut chart_grids = Vec::new();
    let mut other = Vec::new();
    for (i, (name, part, hidden, kind)) in listed.into_iter().enumerate().take(1000) {
        // Without relationships the parts are numbered as the sheets are.
        let part = part.unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", i + 1));
        let drawn = charts(pack, &part);
        if !matches!(kind.as_str(), "worksheet" | "") {
            // A chart sheet is its chart: the chart's numbers stand for it.
            if drawn.is_empty() {
                other.push(format!("{name} ({kind})"));
            }
            chart_grids.extend(drawn.into_iter().map(|c| c.grid(format!("{name} · {}", c.label()))));
            continue;
        }
        let mut grid = Grid::new(name.clone());
        grid.hidden = hidden;
        if let Some(xml) = pack.text(&part) {
            sheet(&xml, &mut grid, &shared, &formats, date1904);
        }
        grids.push(grid);
        chart_grids.extend(drawn.into_iter().map(|c| c.grid(format!("{name} · {}", c.label()))));
    }
    let chart_count = chart_grids.len();
    grids.extend(chart_grids);
    let mut doc = doc;
    if date1904 {
        doc = doc.meta("date system", "1904");
    }
    if chart_count > 0 {
        doc = doc.note(format!(
            "{}: not drawn here, the numbers of each are a sheet of their own, after the workbook's",
            crate::util::counted(chart_count, "chart", "charts")
        ));
    }
    if !other.is_empty() {
        doc = doc.note(format!("not a grid of cells, so not shown: {}", other.join(", ")));
    }
    if pack.names.iter().any(|n| n.ends_with("vbaProject.bin")) {
        doc = doc.note("it carries macros (a VBA project): they are not run and not shown");
    }
    workbook(doc, &label, grids)
}

/// The charts drawn on a sheet: the sheet part names a drawing part,
/// and that names each chart's part.
fn charts(pack: &Pack, part: &str) -> Vec<crate::office_chart::Chart> {
    let mut out = Vec::new();
    for drawing in rels(pack, part).into_values().filter(|r| r.kind == "drawing" && !r.external) {
        let by_id = rels(pack, &drawing.target);
        let Some(xml) = pack.text(&drawing.target) else { continue };
        for e in events(&xml) {
            let Ev::Open(t) = e else { continue };
            if t.name != "c:chart" || out.len() >= 50 {
                continue;
            }
            let target = t.attr("r:id").and_then(|id| by_id.get(&id)).filter(|r| !r.external);
            out.extend(target.and_then(|r| pack.text(&r.target)).and_then(|xml| crate::office_chart::ooxml(&xml)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::office::read;
    use crate::schema::{Body, Sheet};
    use crate::zip::tests::stored_members;

    fn sheets(doc: &crate::schema::Doc) -> &[Sheet] {
        match &doc.body {
            Body::Sheets { sheets } => sheets,
            other => panic!("not a workbook: {other:?}"),
        }
    }

    /// Every sheet is there, in the workbook's order, by its
    /// relationship — not by its part's number; a cell sits where its
    /// reference says; a number reads as its format shows it; merged
    /// cells, formulas, errors and a hidden sheet are kept.
    #[test]
    fn a_workbook_keeps_every_sheet_and_what_its_cells_show() {
        let styles = r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="yyyy\-mm\-dd"/>
            <numFmt numFmtId="165" formatCode="0.00 &quot;days&quot;"/></numFmts>
            <cellXfs><xf numFmtId="0"/><xf numFmtId="164"/><xf numFmtId="165"/><xf numFmtId="10"/><xf numFmtId="4"/></cellXfs></styleSheet>"#;
        let strings = "<sst><si><t>name</t></si><si><r><t>A</t></r><r><t>da</t></r><rPh><t>x</t></rPh></si></sst>";
        let one = r#"<worksheet><sheetData>
            <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="str"><f>"o"&amp;"k"</f><v>ok</v></c><c r="D1" t="inlineStr"><is><t>n</t></is></c></row>
            <row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2"/><c r="C2" s="1"><v>45292</v></c><c r="D2" s="2"><f t="shared" si="0" ref="D2:D3">A2+1</f><v>2</v></c></row>
            <row r="4"><c r="A4" t="b"><v>1</v></c><c r="B4" s="3"><v>0.125</v></c><c r="C4" s="4"><v>1234.5</v></c><c r="D4" t="e"><v>#DIV/0!</v></c></row>
            <row r="5"><c r="D5" s="2"><f t="shared" si="0"/><v>3</v></c></row>
            </sheetData><mergeCells count="1"><mergeCell ref="A5:B6"/></mergeCells></worksheet>"#;
        let two = r#"<worksheet><sheetData><row><c><v>7</v></c><c><v>0.30000000000000004</v></c></row></sheetData></worksheet>"#;
        let book = r#"<workbook><workbookPr/><sheets><sheet name="Year &amp; day" sheetId="5" r:id="rId2"/>
            <sheet name="Secret" sheetId="1" state="hidden" r:id="rId1"/><sheet name="Chart" sheetId="9" r:id="rId3"/></sheets></workbook>"#;
        let rels = r#"<Relationships><Relationship Id="rId1" Type="t/worksheet" Target="worksheets/sheet1.xml"/>
            <Relationship Id="rId2" Type="t/worksheet" Target="/xl/worksheets/sheet2.xml"/>
            <Relationship Id="rId3" Type="t/chartsheet" Target="chartsheets/sheet1.xml"/></Relationships>"#;
        let zip = stored_members(&[
            ("xl/workbook.xml", book.as_bytes()),
            ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
            ("xl/styles.xml", styles.as_bytes()),
            ("xl/sharedStrings.xml", strings.as_bytes()),
            ("xl/worksheets/sheet1.xml", two.as_bytes()),
            ("xl/worksheets/sheet2.xml", one.as_bytes()),
        ]);
        let p = crate::scratch::file("a.xlsx", zip);
        let doc = read(&p, Some("xlsx")).unwrap();
        let s = sheets(&doc);
        assert_eq!(
            s.iter().map(|s| (s.name.as_str(), s.hidden)).collect::<Vec<_>>(),
            [("Year & day", false), ("Secret", true)]
        );
        assert_eq!(s[0].columns, ["A", "B", "C", "D"]);
        assert_eq!(s[0].rows[0], ["name", "ok", "", "n"]);
        assert_eq!(s[0].rows[1], ["Ada", "", "2024-01-01", "2.00 days"]);
        assert_eq!(s[0].rows[2], ["", "", "", ""], "row 3 is absent: an empty row, not a shift");
        assert_eq!(s[0].rows[3], ["TRUE", "12.50%", "1,234.50", "#DIV/0!"]);
        assert_eq!(s[0].merges, [[4, 0, 2, 2]]);
        let formulas: Vec<(u32, u32, &str)> = s[0].formulas.iter().map(|f| (f.row, f.col, f.text.as_str())).collect();
        assert_eq!(formulas[0], (0, 1, "=\"o\"&\"k\""));
        assert_eq!(formulas[1], (1, 3, "=A2+1"));
        assert!(formulas[2].2.starts_with("=A2+1 (shared from D2"), "{formulas:?}");
        assert_eq!(s[1].rows[0], ["7", "0.3"], "cells without references follow each other; no float noise");
        assert_eq!(doc.summary, "Excel workbook · 2 sheets · 6 rows");
        assert!(doc.notes.iter().any(|n| n.contains("Chart (chartsheet)")), "{:?}", doc.notes);
        assert!(
            doc.notes.iter().any(|n| n.contains("hidden in the workbook") && n.contains("Secret")),
            "{:?}",
            doc.notes
        );
    }

    /// A sheet past the row cap is cut there, and still says how far it
    /// goes and what it merges.
    #[test]
    fn a_huge_sheet_is_cut_at_the_row_cap_and_says_its_extent() {
        let mut xml = String::from("<worksheet><sheetData>");
        for r in 1..=crate::schema::ROW_CAP + 50 {
            xml.push_str(&format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{r}</v></c></row>"));
        }
        xml.push_str("</sheetData><mergeCells><mergeCell ref=\"A1:B1\"/></mergeCells></worksheet>");
        let p = crate::scratch::file("big.xlsx", stored_members(&[("xl/worksheets/sheet1.xml", xml.as_bytes())]));
        let doc = read(&p, Some("xlsx")).unwrap();
        let s = &sheets(&doc)[0];
        assert_eq!(
            (s.name.as_str(), s.rows.len(), s.total),
            ("Sheet1", crate::schema::ROW_CAP, crate::schema::ROW_CAP + 50)
        );
        assert_eq!(s.merges, [[0, 0, 1, 2]]);
        assert!(doc.notes.iter().any(|n| n.contains("cut")), "{:?}", doc.notes);
        // Rows past it that only carry a height are no content.
        let mut xml = String::from("<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>7</v></c></row>");
        for r in 2..=crate::schema::ROW_CAP + 50 {
            xml.push_str(&format!("<row r=\"{r}\" ht=\"12\"></row>"));
        }
        xml.push_str("</sheetData></worksheet>");
        let p = crate::scratch::file("tall.xlsx", stored_members(&[("xl/worksheets/sheet1.xml", xml.as_bytes())]));
        let doc = read(&p, Some("xlsx")).unwrap();
        assert_eq!((sheets(&doc)[0].total, doc.notes.len()), (1, 0), "{:?}", doc.notes);
        // A package with no sheet says so.
        let p = crate::scratch::file("none.xlsx", stored_members(&[("xl/workbook.xml", b"<workbook/>")]));
        assert!(matches!(read(&p, Some("xlsx")).unwrap().body, Body::Unsupported { .. }));
    }
}
