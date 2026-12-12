//! A chart inside a document: its title, categories and series read from
//! the chart's own part (OOXML's `c:chartSpace`, OpenDocument's
//! `office:chart`), drawn simply with its numbers under it.

use crate::office_kit::{Ev, Grid, Pack, cell_at, esc, events};

/// One line, row of bars or ring of slices: a name and a value a category.
#[derive(Debug, Default, PartialEq)]
pub struct Series {
    pub name: String,
    pub values: Vec<Option<f64>>,
}

/// What a chart says: its kind in a word (`bar`, `line`, `pie`…), its
/// title, its categories and its series.
#[derive(Debug, Default, PartialEq)]
pub struct Chart {
    pub kind: String,
    pub title: String,
    pub categories: Vec<String>,
    pub series: Vec<Series>,
}

/// The most categories and series one chart is read for.
const POINT_CAP: usize = 2000;
const SERIES_CAP: usize = 100;

/// An OOXML chart part (`word/charts/chart1.xml`): the cached values it
/// carries beside each reference.
pub fn ooxml(xml: &str) -> Option<Chart> {
    #[derive(PartialEq)]
    enum At {
        Nowhere,
        Name,
        Categories,
        Values,
    }
    let mut chart = Chart::default();
    let mut categories: Vec<Vec<String>> = Vec::new();
    let (mut at, mut point, mut in_axis, mut in_plot, mut in_series) = (At::Nowhere, 0usize, 0usize, false, false);
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        match e {
            Ev::Open(t) => match t.local() {
                "plotArea" => in_plot = true,
                "catAx" | "valAx" | "dateAx" | "serAx" if !t.empty => in_axis += 1,
                // The chart's own title, not an axis's.
                "title" if in_axis == 0 && chart.title.is_empty() && !t.empty => {
                    let raw = ev.raw_until_close(t.name);
                    let mut words = String::new();
                    let mut inner = events(raw);
                    while let Some(e) = inner.next() {
                        match e {
                            Ev::Open(t) if t.local() == "t" && !t.empty => {
                                words.push_str(&inner.text_until_close(t.name))
                            }
                            Ev::Close(name) if name.ends_with(":p") && !words.ends_with(' ') => words.push(' '),
                            _ => {}
                        }
                    }
                    chart.title = words.split_whitespace().collect::<Vec<_>>().join(" ");
                }
                kind if in_plot && chart.kind.is_empty() && kind.ends_with("Chart") => {
                    chart.kind = kind.trim_end_matches("Chart").trim_end_matches("3D").to_ascii_lowercase();
                    if chart.kind == "ofpie" {
                        chart.kind = "pie".into();
                    }
                }
                "ser" if chart.series.len() < SERIES_CAP => {
                    chart.series.push(Series::default());
                    categories.push(Vec::new());
                    in_series = true;
                }
                "tx" if in_series => at = At::Name,
                "cat" | "xVal" if in_series => at = At::Categories,
                "val" | "yVal" if in_series => at = At::Values,
                "pt" => point = t.attr("idx").and_then(|i| i.parse().ok()).unwrap_or(0),
                "v" if !t.empty && in_series => {
                    let text = ev.text_until_close(t.name);
                    let (Some(series), Some(names)) = (chart.series.last_mut(), categories.last_mut()) else {
                        continue;
                    };
                    match at {
                        At::Name if series.name.is_empty() => series.name = text.trim().to_string(),
                        At::Categories if point < POINT_CAP => {
                            if names.len() <= point {
                                names.resize(point + 1, String::new());
                            }
                            // A category of several levels: its words together.
                            let name = &mut names[point];
                            *name = if name.is_empty() {
                                text.trim().to_string()
                            } else {
                                format!("{} {name}", text.trim())
                            };
                        }
                        At::Values if point < POINT_CAP => {
                            if series.values.len() <= point {
                                series.values.resize(point + 1, None);
                            }
                            series.values[point] = text.trim().parse::<f64>().ok().filter(|v| v.is_finite());
                        }
                        _ => {}
                    }
                }
                _ => {}
            },
            Ev::Close(name) => match crate::office_kit::local(name) {
                "tx" | "cat" | "xVal" | "val" | "yVal" => at = At::Nowhere,
                "ser" => in_series = false,
                "catAx" | "valAx" | "dateAx" | "serAx" => in_axis = in_axis.saturating_sub(1),
                _ => {}
            },
            Ev::Text(_) => {}
        }
    }
    chart.categories = categories.into_iter().max_by_key(Vec::len).unwrap_or_default();
    (!chart.series.is_empty()).then_some(chart)
}

/// A chart nobody could read is still said, never dropped.
pub const UNREAD: &str = "<p class=\"nopic\">[chart: its numbers could not be read]</p>";

/// The chart in a package's part `target`, as HTML.
pub fn ooxml_html(pack: &Pack, target: &str) -> String {
    pack.text(target).and_then(|xml| ooxml(&xml)).map_or_else(|| UNREAD.to_string(), |chart| chart.html())
}

/// The cells `local-table.$B$2:.$B$5` names, as `(row, column)` places.
fn cells(range: &str) -> Vec<(usize, usize)> {
    let place = |side: &str| cell_at(side.rsplit('.').next().unwrap_or(side));
    let (from, to) = range.split_once(':').unwrap_or((range, range));
    let (Some(a), Some(b)) = (place(from), place(to)) else { return Vec::new() };
    let mut out = Vec::new();
    for row in a.0.min(b.0)..=a.0.max(b.0) {
        for col in a.1.min(b.1)..=a.1.max(b.1) {
            if out.len() < POINT_CAP {
                out.push((row, col));
            }
        }
    }
    out
}

/// An OpenDocument chart (an embedded object's `content.xml`, or the
/// document a flat file nests): its series by the cells they name in the
/// chart's own table.
pub fn odf(xml: &str) -> Option<Chart> {
    let mut chart = Chart::default();
    // Each series: its values' range and its label's cell.
    let mut ranges: Vec<(String, String)> = Vec::new();
    let mut categories = String::new();
    let mut table: Vec<Vec<(String, Option<f64>)>> = Vec::new();
    let mut found = false;
    let mut ev = events(xml);
    while let Some(e) = ev.next() {
        let Ev::Open(t) = e else { continue };
        match t.name {
            "chart:chart" => {
                found = true;
                let class = t.attr("chart:class").unwrap_or_default();
                chart.kind = match class.rsplit(':').next().unwrap_or_default() {
                    "circle" => "pie".into(),
                    "ring" => "doughnut".into(),
                    other => other.to_string(),
                };
            }
            "chart:title" if !t.empty => {
                chart.title = ev.text_until_close(t.name).split_whitespace().collect::<Vec<_>>().join(" ")
            }
            "chart:subtitle" | "chart:footer" if !t.empty => {
                ev.raw_until_close(t.name);
            }
            "chart:categories" => categories = t.attr("table:cell-range-address").unwrap_or_default(),
            "chart:series" if ranges.len() < SERIES_CAP => ranges.push((
                t.attr("chart:values-cell-range-address").unwrap_or_default(),
                t.attr("chart:label-cell-address").unwrap_or_default(),
            )),
            "table:table-row" if !t.empty && table.len() < POINT_CAP + 1 => table.push(Vec::new()),
            "table:table-cell" => {
                let repeat = t.attr("table:number-columns-repeated").and_then(|n| n.parse::<usize>().ok()).unwrap_or(1);
                let value = t.attr("office:value").and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
                let text = if t.empty { String::new() } else { ev.text_until_close(t.name).trim().to_string() };
                if let Some(row) = table.last_mut() {
                    for _ in 0..repeat.min(SERIES_CAP + 1).min((SERIES_CAP + 1).saturating_sub(row.len())) {
                        row.push((text.clone(), value));
                    }
                }
            }
            _ => {}
        }
    }
    if !found {
        return None;
    }
    let cell = |at: &(usize, usize)| table.get(at.0).and_then(|row| row.get(at.1));
    let text = |at: &(usize, usize)| cell(at).map(|c| c.0.clone()).unwrap_or_default();
    for (values, label) in &ranges {
        chart.series.push(Series {
            name: cells(label).first().map(text).unwrap_or_default(),
            values: cells(values).iter().map(|at| cell(at).and_then(|c| c.1)).collect(),
        });
    }
    chart.categories = cells(&categories).iter().map(text).collect();
    // No categories named: the table's first column beside the first series' cells.
    if chart.categories.is_empty()
        && let Some((values, _)) = ranges.first()
    {
        let beside: Vec<(usize, usize)> = cells(values).iter().filter(|at| at.1 > 0).map(|at| (at.0, 0)).collect();
        chart.categories = beside.iter().map(text).collect();
    }
    // A chart that names no cells: its table read as a table, a series a column.
    if chart.series.is_empty() && table.len() > 1 {
        let width = table.iter().map(Vec::len).max().unwrap_or(0);
        chart.categories = table[1..].iter().map(|row| row.first().map(|c| c.0.clone()).unwrap_or_default()).collect();
        for col in 1..width {
            chart.series.push(Series {
                name: table[0].get(col).map(|c| c.0.clone()).unwrap_or_default(),
                values: table[1..].iter().map(|row| row.get(col).and_then(|c| c.1)).collect(),
            });
        }
    }
    Some(chart)
}

/// A number as a person writes it: whole when it is whole, else to four
/// places without trailing zeros.
fn number(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The colours of the series, readable on a light and on a dark page.
const COLOURS: [&str; 8] = ["#4e79a7", "#f28e2b", "#59a14f", "#e15759", "#b07aa1", "#76b7b2", "#edc948", "#9c755f"];

/// What is drawn: the first of many categories and series.
const DRAWN_POINTS: usize = 60;
const DRAWN_SERIES: usize = 8;

impl Chart {
    /// How many points a series has at most.
    fn points(&self) -> usize {
        self.series.iter().map(|s| s.values.len()).max().unwrap_or(0).max(self.categories.len())
    }

    /// The category at `i`, by name or by number.
    fn category(&self, i: usize) -> String {
        self.categories.get(i).filter(|c| !c.is_empty()).cloned().unwrap_or_else(|| (i + 1).to_string())
    }

    /// The series at `i`, by name or by number.
    fn series_name(&self, i: usize) -> String {
        self.series
            .get(i)
            .map(|s| s.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("Series {}", i + 1))
    }

    /// What the chart is, in words: `Line chart · Sales by year`.
    pub fn label(&self) -> String {
        let kind = if self.kind.is_empty() { "Chart".to_string() } else { format!("{} chart", capital(&self.kind)) };
        if self.title.is_empty() { kind } else { format!("{kind} · {}", self.title) }
    }

    /// The chart as HTML: a simple drawing, and the numbers it draws.
    pub fn html(&self) -> String {
        let points = self.points();
        let mut out = format!("<figure class=\"chart\"><figcaption>{}</figcaption>", esc(&self.label()));
        if points == 0 || self.series.iter().all(|s| s.values.iter().all(Option::is_none)) {
            out.push_str("<p class=\"nopic\">the chart carries no numbers of its own</p></figure>");
            return out;
        }
        out.push_str(&self.svg());
        // The numbers: a category a row, a series a column.
        out.push_str("<table><tr><th></th>");
        for i in 0..self.series.len() {
            out.push_str(&format!("<th>{}</th>", esc(&self.series_name(i))));
        }
        out.push_str("</tr>");
        for row in 0..points.min(200) {
            out.push_str(&format!("<tr><th>{}</th>", esc(&self.category(row))));
            for s in &self.series {
                out.push_str(&format!(
                    "<td class=\"right\">{}</td>",
                    s.values.get(row).copied().flatten().map(number).unwrap_or_default()
                ));
            }
            out.push_str("</tr>");
        }
        out.push_str("</table>");
        if points > 200 {
            out.push_str(&format!("<p class=\"nopic\">the first 200 of {points} categories are listed</p>"));
        }
        out.push_str("</figure>");
        out
    }

    /// The drawing: slices for a pie, lines for a line-like chart, else
    /// columns; the first categories and series when there are many.
    fn svg(&self) -> String {
        let points = self.points().min(DRAWN_POINTS);
        let series = &self.series[..self.series.len().min(DRAWN_SERIES)];
        let pie = matches!(self.kind.as_str(), "pie" | "doughnut");
        let lines = matches!(self.kind.as_str(), "line" | "area" | "scatter" | "radar" | "stock" | "bubble");
        let mut svg = format!(
            "<svg viewBox=\"0 0 640 300\" role=\"img\" aria-label=\"{}\" font-size=\"11\" font-family=\"system-ui,sans-serif\">",
            esc(&self.label())
        );
        // The legend's entries: a pie's are its categories.
        let legend: Vec<String> = if pie {
            (0..points).map(|i| self.category(i)).collect()
        } else {
            (0..series.len()).map(|i| self.series_name(i)).collect()
        };
        if pie {
            let values: Vec<f64> =
                (0..points).map(|i| series[0].values.get(i).copied().flatten().unwrap_or(0.0).max(0.0)).collect();
            let total: f64 = values.iter().sum();
            let (cx, cy, r) = (320.0, 130.0, 110.0);
            let mut angle = -std::f64::consts::FRAC_PI_2;
            for (i, v) in values.iter().enumerate() {
                if total <= 0.0 || *v <= 0.0 {
                    continue;
                }
                let sweep = v / total * std::f64::consts::TAU;
                let colour = COLOURS[i % COLOURS.len()];
                if sweep >= std::f64::consts::TAU - 1e-9 {
                    svg.push_str(&format!("<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" fill=\"{colour}\"/>"));
                } else {
                    let (x0, y0) = (cx + r * angle.cos(), cy + r * angle.sin());
                    let (x1, y1) = (cx + r * (angle + sweep).cos(), cy + r * (angle + sweep).sin());
                    svg.push_str(&format!(
                        "<path d=\"M{cx} {cy}L{x0:.1} {y0:.1}A{r} {r} 0 {} 1 {x1:.1} {y1:.1}Z\" fill=\"{colour}\"/>",
                        u8::from(sweep > std::f64::consts::PI)
                    ));
                }
                angle += sweep;
            }
            if self.kind == "doughnut" {
                svg.push_str(&format!(
                    "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{}\" fill=\"var(--paper,#fff)\"/>",
                    r * 0.5
                ));
            }
        } else {
            let all = series.iter().flat_map(|s| s.values.iter().take(points).flatten().copied());
            let (low, high) = all.fold((0.0f64, 0.0f64), |(low, high), v| (low.min(v), high.max(v)));
            let high = if high == low { low + 1.0 } else { high };
            let (left, right, top, bottom) = (56.0, 628.0, 12.0, 238.0);
            let y = |v: f64| bottom - (v - low) / (high - low) * (bottom - top);
            // Five lines across, each with its number.
            for step in 0..=4 {
                let v = low + (high - low) * f64::from(step) / 4.0;
                svg.push_str(&format!(
                    "<line x1=\"{left}\" x2=\"{right}\" y1=\"{0:.1}\" y2=\"{0:.1}\" stroke=\"currentColor\" stroke-opacity=\".18\"/><text x=\"{1}\" y=\"{2:.1}\" text-anchor=\"end\" fill=\"currentColor\">{3}</text>",
                    y(v),
                    left - 6.0,
                    y(v) + 4.0,
                    number((v * 100.0).round() / 100.0)
                ));
            }
            let slot = (right - left) / points.max(1) as f64;
            // A name under every category that has room for one.
            let every = (points as f64 / 12.0).ceil().max(1.0) as usize;
            for i in (0..points).step_by(every) {
                let name: String = self.category(i).chars().take(12).collect();
                svg.push_str(&format!(
                    "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"middle\" fill=\"currentColor\">{}</text>",
                    left + slot * (i as f64 + 0.5),
                    bottom + 15.0,
                    esc(&name)
                ));
            }
            for (n, s) in series.iter().enumerate() {
                let colour = COLOURS[n % COLOURS.len()];
                if lines {
                    // A missing value breaks the line.
                    let mut run = String::new();
                    let mut dots = String::new();
                    for i in 0..=points {
                        match s.values.get(i).copied().flatten().filter(|_| i < points) {
                            Some(v) => {
                                let (px, py) = (left + slot * (i as f64 + 0.5), y(v));
                                run.push_str(&format!("{px:.1},{py:.1} "));
                                dots.push_str(&format!(
                                    "<circle cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"2.5\" fill=\"{colour}\"/>"
                                ));
                            }
                            None if !run.is_empty() => {
                                svg.push_str(&format!(
                                    "<polyline points=\"{}\" fill=\"none\" stroke=\"{colour}\" stroke-width=\"2\"/>",
                                    run.trim_end()
                                ));
                                run.clear();
                            }
                            None => {}
                        }
                    }
                    svg.push_str(&dots);
                } else {
                    let width = slot * 0.8 / series.len() as f64;
                    for i in 0..points {
                        let Some(v) = s.values.get(i).copied().flatten() else { continue };
                        let (from, to) = (y(v).min(y(0.0)), y(v).max(y(0.0)));
                        svg.push_str(&format!(
                            "<rect x=\"{:.1}\" y=\"{from:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"{colour}\"/>",
                            left + slot * (i as f64 + 0.1) + width * n as f64,
                            width.max(0.5),
                            (to - from).max(0.5)
                        ));
                    }
                }
            }
        }
        // The legend: as many entries as one line holds.
        let mut x = 56.0;
        for (i, name) in legend.iter().enumerate() {
            let name: String = name.chars().take(24).collect();
            let width = 22.0 + name.chars().count() as f64 * 6.2;
            if x + width > 628.0 || (legend.len() == 1 && !pie) {
                break;
            }
            svg.push_str(&format!(
                "<rect x=\"{x:.0}\" y=\"276\" width=\"10\" height=\"10\" fill=\"{}\"/><text x=\"{:.0}\" y=\"285\" fill=\"currentColor\">{}</text>",
                COLOURS[i % COLOURS.len()],
                x + 14.0,
                esc(&name)
            ));
            x += width;
        }
        svg.push_str("</svg>");
        if self.points() > points || self.series.len() > series.len() {
            svg.push_str(&format!(
                "<p class=\"nopic\">the first {points} categories of {} series are drawn; every number is below</p>",
                series.len()
            ));
        }
        svg
    }

    /// The chart's numbers as a sheet of a workbook: a category a row.
    pub fn grid(&self, name: String) -> Grid {
        let mut grid = Grid::new(name);
        for i in 0..self.series.len() {
            grid.set(0, i + 1, self.series_name(i));
        }
        for row in 0..self.points() {
            grid.set(row + 1, 0, self.category(row));
            for (col, s) in self.series.iter().enumerate() {
                if let Some(v) = s.values.get(row).copied().flatten() {
                    grid.set(row + 1, col + 1, number(v));
                }
            }
        }
        grid
    }
}

/// `word` with its first letter a capital.
fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OOXML: &str = r#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>Sales &amp;</a:t></a:r><a:r><a:t> growth</a:t></a:r></a:p></c:rich></c:tx></c:title>
        <c:plotArea><c:barChart><c:barDir val="col"/>
        <c:ser><c:idx val="0"/><c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:pt idx="0"><c:v>North</c:v></c:pt></c:strCache></c:strRef></c:tx>
          <c:cat><c:strRef><c:strCache><c:ptCount val="3"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt><c:pt idx="2"><c:v>Q3</c:v></c:pt></c:strCache></c:strRef></c:cat>
          <c:val><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="2"><c:v>-2.5</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>
        <c:ser><c:idx val="1"/><c:tx><c:v>South</c:v></c:tx><c:val><c:numRef><c:numCache><c:pt idx="0"><c:v>4</c:v></c:pt><c:pt idx="1"><c:v>NaN</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>
        </c:barChart><c:catAx><c:title><c:tx><c:rich><a:p><a:r><a:t>Quarter</a:t></a:r></a:p></c:rich></c:tx></c:title></c:catAx></c:plotArea></c:chart></c:chartSpace>"#;

    /// An OOXML chart gives its title (not an axis's), its kind, its
    /// categories and each series by the points it caches; a point not
    /// cached is no value.
    #[test]
    fn an_ooxml_chart_reads_its_cached_series() {
        let chart = ooxml(OOXML).unwrap();
        assert_eq!((chart.kind.as_str(), chart.title.as_str()), ("bar", "Sales & growth"));
        assert_eq!(chart.categories, ["Q1", "Q2", "Q3"]);
        assert_eq!(chart.series[0], Series { name: "North".into(), values: vec![Some(10.0), None, Some(-2.5)] });
        assert_eq!(chart.series[1], Series { name: "South".into(), values: vec![Some(4.0), None] });
        let html = chart.html();
        assert!(
            html.starts_with("<figure class=\"chart\"><figcaption>Bar chart · Sales &amp; growth</figcaption><svg "),
            "{html}"
        );
        assert_eq!(html.matches("<rect ").count(), 3 + 2, "three bars and two legend marks: {html}");
        assert!(html.contains("<tr><th></th><th>North</th><th>South</th></tr><tr><th>Q1</th><td class=\"right\">10</td><td class=\"right\">4</td></tr>"), "{html}");
        assert!(html.contains("<tr><th>Q3</th><td class=\"right\">-2.5</td><td class=\"right\"></td></tr>"), "{html}");
        assert_eq!(ooxml("<c:chartSpace><c:chart/></c:chartSpace>"), None);
        for cut in (0..OOXML.len()).step_by(7) {
            if OOXML.is_char_boundary(cut) {
                let _ = ooxml(&OOXML[..cut]).map(|c| c.html());
            }
        }
    }

    /// An OpenDocument chart's series are the cells they name in its own
    /// table: a column hidden between them is not a series.
    #[test]
    fn an_opendocument_chart_reads_the_cells_its_series_name() {
        let xml = r#"<office:chart><chart:chart chart:class="chart:circle"><chart:title><text:p>Users</text:p></chart:title><chart:subtitle><text:p>sub</text:p></chart:subtitle>
            <chart:plot-area><chart:axis chart:dimension="x"><chart:categories table:cell-range-address="local-table.$A$2:.$A$3"/></chart:axis>
            <chart:series chart:values-cell-range-address="local-table.$C$2:.$C$3" chart:label-cell-address="local-table.$C$1"/></chart:plot-area>
            <table:table table:name="local-table"><table:table-header-rows><table:table-row><table:table-cell><text:p/></table:table-cell><table:table-cell><text:p>Hidden</text:p></table:table-cell><table:table-cell><text:p>Paid</text:p></table:table-cell></table:table-row></table:table-header-rows>
            <table:table-rows><table:table-row><table:table-cell><text:p>2016</text:p></table:table-cell><table:table-cell office:value="NaN"><text:p>NaN</text:p></table:table-cell><table:table-cell office:value="25"><text:p>25</text:p></table:table-cell></table:table-row>
            <table:table-row><table:table-cell><text:p>2017</text:p></table:table-cell><table:table-cell office:value="1"/><table:table-cell office:value="75.5"><text:p>75.5</text:p></table:table-cell></table:table-row></table:table-rows></table:table></chart:chart></office:chart>"#;
        let chart = odf(xml).unwrap();
        assert_eq!((chart.kind.as_str(), chart.title.as_str()), ("pie", "Users"));
        assert_eq!(chart.categories, ["2016", "2017"]);
        assert_eq!(chart.series, [Series { name: "Paid".into(), values: vec![Some(25.0), Some(75.5)] }]);
        let html = chart.html();
        assert_eq!(html.matches("<path ").count(), 2, "{html}");
        assert!(html.contains("<tr><th>2017</th><td class=\"right\">75.5</td></tr>"), "{html}");
        let mut budget = usize::MAX;
        let sheet = chart.grid("Chart".into()).sheet(&mut budget);
        assert_eq!(sheet.rows, [["", "Paid"], ["2016", "25"], ["2017", "75.5"]]);
        assert_eq!(odf("<office:text/>"), None);
        // A chart with no numbers says so, and draws nothing.
        let empty = Chart { kind: "line".into(), series: vec![Series::default()], ..Chart::default() };
        assert!(empty.html().contains("carries no numbers") && !empty.html().contains("<svg"));
    }

    const ODF: &str = r#"<office:document-content><office:body><office:chart><chart:chart chart:class="chart:bar"><chart:plot-area>
        <chart:series chart:values-cell-range-address="local-table.$B$2:.$B$2" chart:label-cell-address="local-table.$B$1"/></chart:plot-area>
        <table:table table:name="local-table"><table:table-row><table:table-cell/><table:table-cell><text:p>Paid</text:p></table:table-cell></table:table-row>
        <table:table-row><table:table-cell><text:p>2016</text:p></table:table-cell><table:table-cell office:value="25"/></table:table-row></table:table></chart:chart></office:chart></office:body></office:document-content>"#;

    fn page(doc: &crate::schema::Doc) -> &str {
        match &doc.body {
            crate::schema::Body::Html { html } => html.split_once("<body").map_or(html.as_str(), |(_, b)| b),
            other => panic!("not a page: {other:?}"),
        }
    }

    fn tabs(doc: &crate::schema::Doc) -> Vec<(&str, &Vec<Vec<String>>)> {
        match &doc.body {
            crate::schema::Body::Sheets { sheets } => sheets.iter().map(|s| (s.name.as_str(), &s.rows)).collect(),
            other => panic!("not a workbook: {other:?}"),
        }
    }

    /// A chart in a Word file, on a slide and on a sheet is found through
    /// the relationships that lead to its part; one whose part is gone is
    /// said, never dropped.
    #[test]
    fn a_chart_in_an_ooxml_file_is_drawn_from_its_part() {
        use crate::zip::tests::stored_members;
        let rel = |target: &str, kind: &str| {
            format!(
                r#"<Relationships><Relationship Id="rId7" Type="http://x/{kind}" Target="{target}"/></Relationships>"#
            )
        };
        let frame = r#"<a:graphic><a:graphicData><c:chart r:id="rId7"/></a:graphicData></a:graphic>"#;
        let word = format!(
            "<w:document><w:body><w:p><w:r><w:t>Before</w:t></w:r></w:p><w:p><w:r><w:drawing>{frame}</w:drawing></w:r></w:p><w:p><w:r><w:drawing><a:graphic><a:graphicData><c:chart r:id=\"gone\"/></a:graphicData></a:graphic></w:drawing></w:r></w:p></w:body></w:document>"
        );
        let zip = stored_members(&[
            ("word/document.xml", word.as_bytes()),
            ("word/_rels/document.xml.rels", rel("charts/chart1.xml", "chart").as_bytes()),
            ("word/charts/chart1.xml", OOXML.as_bytes()),
        ]);
        let doc = crate::office::read(&crate::scratch::file("c.docx", zip), Some("docx")).unwrap();
        let h = page(&doc);
        assert!(
            h.contains("<figcaption>Bar chart · Sales &amp; growth</figcaption><svg ")
                && h.contains("could not be read"),
            "{h}"
        );
        let slide =
            format!("<p:sld><p:cSld><p:spTree><p:graphicFrame>{frame}</p:graphicFrame></p:spTree></p:cSld></p:sld>");
        let zip = stored_members(&[
            ("ppt/presentation.xml", b"<p:presentation/>"),
            ("ppt/slides/slide1.xml", slide.as_bytes()),
            ("ppt/slides/_rels/slide1.xml.rels", rel("../charts/chart1.xml", "chart").as_bytes()),
            ("ppt/charts/chart1.xml", OOXML.as_bytes()),
        ]);
        let doc = crate::office::read(&crate::scratch::file("c.pptx", zip), Some("pptx")).unwrap();
        assert!(page(&doc).contains("<figcaption>Bar chart · Sales &amp; growth</figcaption>"), "{}", page(&doc));
        let zip = stored_members(&[
            ("xl/workbook.xml", b"<workbook><sheets><sheet name=\"Data\" sheetId=\"1\"/></sheets></workbook>"),
            (
                "xl/worksheets/sheet1.xml",
                b"<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData></worksheet>",
            ),
            ("xl/worksheets/_rels/sheet1.xml.rels", rel("../drawings/drawing1.xml", "drawing").as_bytes()),
            ("xl/drawings/drawing1.xml", format!("<xdr:wsDr>{frame}</xdr:wsDr>").as_bytes()),
            ("xl/drawings/_rels/drawing1.xml.rels", rel("../charts/chart1.xml", "chart").as_bytes()),
            ("xl/charts/chart1.xml", OOXML.as_bytes()),
        ]);
        let doc = crate::office::read(&crate::scratch::file("c.xlsx", zip), Some("xlsx")).unwrap();
        let tabs = tabs(&doc);
        assert_eq!(
            (tabs.len(), tabs[1].0, tabs[1].1[1].as_slice()),
            (2, "Data · Bar chart · Sales & growth", &["Q1".to_string(), "10".into(), "4".into()][..])
        );
        assert!(doc.notes.iter().any(|n| n.starts_with("1 chart: not drawn here")), "{:?}", doc.notes);
    }

    /// An OpenDocument chart is an object's folder in a packed file and
    /// a whole nested document in a flat one: the text after it stays.
    #[test]
    fn a_chart_in_an_opendocument_file_is_drawn_packed_or_flat() {
        use crate::zip::tests::stored_members;
        let body = |object: &str| {
            format!(
                "<office:body><office:text><text:p>Before</text:p><text:p><draw:frame>{object}<draw:image xlink:href=\"ObjectReplacements/Object 1\"/></draw:frame></text:p><text:p>After</text:p></office:text></office:body>"
            )
        };
        let packed = format!(
            "<office:document-content>{}</office:document-content>",
            body("<draw:object xlink:href=\"./Object 1\"><loext:p/></draw:object>")
        );
        let zip = stored_members(&[
            ("mimetype", b"application/vnd.oasis.opendocument.text"),
            ("content.xml", packed.as_bytes()),
            ("Object 1/content.xml", ODF.as_bytes()),
            ("ObjectReplacements/Object 1", b"\x89PNG\r\n\x1a\n"),
        ]);
        let doc = crate::office::read(&crate::scratch::file("c.odt", zip), Some("odt")).unwrap();
        let h = page(&doc);
        assert!(
            h.contains("<p>Before</p>")
                && h.contains("<figcaption>Bar chart</figcaption><svg ")
                && h.contains("<p>After</p>"),
            "{h}"
        );
        assert!(!h.contains("<img"), "the stand-in picture is not shown beside the chart: {h}");
        let nested = ODF.replace("office:document-content", "office:document");
        let flat = format!(
            "<office:document office:mimetype=\"application/vnd.oasis.opendocument.text\">{}</office:document>",
            body(&format!("<draw:object>{nested}</draw:object>"))
        );
        let doc = crate::office::read(&crate::scratch::file("c.fodt", flat), Some("fodt")).unwrap();
        let h = page(&doc);
        assert!(h.contains("<figcaption>Bar chart</figcaption>") && h.contains("<p>After</p>"), "{h}");
        let sheet = format!(
            "<office:document office:mimetype=\"application/vnd.oasis.opendocument.spreadsheet\"><office:body><office:spreadsheet><table:table table:name=\"Data\"><table:shapes><draw:frame><draw:object>{nested}</draw:object></draw:frame></table:shapes><table:table-row><table:table-cell><text:p>cell</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document>"
        );
        let doc = crate::office::read(&crate::scratch::file("c.fods", sheet), Some("fods")).unwrap();
        let tabs = tabs(&doc);
        assert_eq!(
            tabs.iter().map(|t| t.0).collect::<Vec<_>>(),
            ["Data", "Data · Bar chart"],
            "the chart's own table is no sheet of the workbook"
        );
        assert_eq!(tabs[1].1, &vec![vec!["".to_string(), "Paid".into()], vec!["2016".into(), "25".into()]]);
    }
}
