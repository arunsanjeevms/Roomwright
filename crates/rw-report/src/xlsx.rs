//! A table as a workbook for Excel and its relatives.

use std::fmt::Write;

use jiff::{Timestamp, civil::Date, tz::TimeZone};

use crate::{Cell, Table, Width, csv::title, table::megabytes, zip::Zip};

/// Excel has a little more room on one sheet.
const MOST_ROWS: usize = 1_000_000;
/// And no more letters in one cell.
const LONGEST_TEXT: usize = 32_000;
/// Excel counts days from the end of the year 1899. This is the first of 1970.
const DAY_1970: f64 = 25_569.0;
const DAY: f64 = 24.0 * 60.0 * 60.0;

/// How cells look, by their place in the list of styles below.
const HEAD: u8 = 1;
const TIME: u8 = 2;
const MOMENT: u8 = 3;
const DATE: u8 = 4;
const COUNT: u8 = 5;
const MEMORY: u8 = 6;

const STYLES: &str = r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="4"><numFmt numFmtId="164" formatCode="[h]:mm:ss"/><numFmt numFmtId="165" formatCode="yyyy\-mm\-dd\ hh:mm"/><numFmt numFmtId="166" formatCode="yyyy\-mm\-dd"/><numFmt numFmtId="167" formatCode="0.0"/></numFmts><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFE3EAF2"/><bgColor indexed="64"/></patternFill></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="7"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1"/><xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="166" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="1" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="167" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#;

const START: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELATIONS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
const SHEET_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

/// Dates are in this time zone. A second sheet says what the report is about, one line
/// for each of these pairs.
pub fn to_xlsx(table: &Table, about: &[(&str, String)], zone: &TimeZone) -> Vec<u8> {
    to_workbook(&[("Report", table)], about, zone)
}

/// The same with several tables, each on a sheet of its own with this name. Excel takes
/// no more than 31 letters for it, and only a few signs.
pub fn to_workbook(
    tables: &[(&str, &Table)],
    about: &[(&str, String)],
    zone: &TimeZone,
) -> Vec<u8> {
    let mut sheets = Vec::new();
    for (name, table) in tables {
        let mut parts = table.rows.chunks(MOST_ROWS);
        let first = parts.next().unwrap_or_default();
        sheets.push(((*name).to_owned(), sheet(table, first, zone)));
        for (number, rows) in (2..).zip(parts) {
            sheets.push((format!("{name} {number}"), sheet(table, rows, zone)));
        }
    }
    sheets.push(("About".to_owned(), about_sheet(about)));

    let mut zip = Zip::default();
    let mut add =
        |name: &str, content: &str| zip.add(name, (START.to_owned() + content).as_bytes());
    let mut types = format!(
        "<Types xmlns=\"{PACKAGE}/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/xl/workbook.xml\" ContentType=\"{SHEET_TYPE}.sheet.main+xml\"/>\
         <Override PartName=\"/xl/styles.xml\" ContentType=\"{SHEET_TYPE}.styles+xml\"/>"
    );
    let (mut list, mut links) = (String::new(), String::new());
    for (number, (name, _)) in (1..).zip(&sheets) {
        let _ = write!(
            types,
            "<Override PartName=\"/xl/worksheets/sheet{number}.xml\" ContentType=\"{SHEET_TYPE}.worksheet+xml\"/>"
        );
        let _ = write!(list, "<sheet name=\"{name}\" sheetId=\"{number}\" r:id=\"rId{number}\"/>");
        let _ = write!(
            links,
            "<Relationship Id=\"rId{number}\" Type=\"{RELATIONS}/worksheet\" Target=\"worksheets/sheet{number}.xml\"/>"
        );
    }
    add("[Content_Types].xml", &(types + "</Types>"));
    add(
        "_rels/.rels",
        &format!(
            "<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" \
             Type=\"{RELATIONS}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
        ),
    );
    add(
        "xl/workbook.xml",
        &format!(
            "<workbook xmlns=\"{MAIN}\" xmlns:r=\"{RELATIONS}\"><sheets>{list}</sheets></workbook>"
        ),
    );
    add(
        "xl/_rels/workbook.xml.rels",
        &format!(
            "<Relationships xmlns=\"{PACKAGE}/relationships\">{links}<Relationship Id=\"rId0\" \
             Type=\"{RELATIONS}/styles\" Target=\"styles.xml\"/></Relationships>"
        ),
    );
    add("xl/styles.xml", STYLES);
    for (number, (_, content)) in (1..).zip(&sheets) {
        add(&format!("xl/worksheets/sheet{number}.xml"), content);
    }
    zip.finish()
}

fn sheet(table: &Table, rows: &[Vec<Cell>], zone: &TimeZone) -> String {
    let mut text = format!(
        "<worksheet xmlns=\"{MAIN}\"><sheetViews><sheetView workbookViewId=\"0\">\
         <pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/>\
         </sheetView></sheetViews><cols>"
    );
    for (number, column) in (1..).zip(&table.columns) {
        let width = match column.width {
            Width::Small => 14,
            Width::Medium => 18,
            Width::Name => 26,
            Width::Wide => 48,
        };
        let _ = write!(
            text,
            "<col min=\"{number}\" max=\"{number}\" width=\"{width}\" customWidth=\"1\"/>"
        );
    }
    text += "</cols><sheetData><row r=\"1\">";
    for column in 0..table.columns.len() {
        words(&mut text, (column, 1), &title(table, column), HEAD);
    }
    text += "</row>";
    for (number, row) in (2..).zip(rows) {
        let _ = write!(text, "<row r=\"{number}\">");
        for (column, cell) in row.iter().enumerate() {
            let place = (column, number);
            match cell {
                Cell::Text(content) => words(&mut text, place, content, 0),
                Cell::Time(ms) => size(&mut text, place, *ms as f64 / 1000.0 / DAY, TIME),
                Cell::Moment(at) => size(&mut text, place, moment(*at, zone), MOMENT),
                Cell::Day(day) => size(&mut text, place, date(*day), DATE),
                Cell::Count(count) => size(&mut text, place, *count as f64, COUNT),
                Cell::Memory(bytes) => size(&mut text, place, megabytes(*bytes), MEMORY),
            }
        }
        text += "</row>";
    }
    let last = letters(table.columns.len().saturating_sub(1));
    let _ =
        write!(text, "</sheetData><autoFilter ref=\"A1:{last}{}\"/></worksheet>", rows.len() + 1);
    text
}

fn about_sheet(about: &[(&str, String)]) -> String {
    let mut text = format!(
        "<worksheet xmlns=\"{MAIN}\"><cols><col min=\"1\" max=\"1\" width=\"18\" \
         customWidth=\"1\"/><col min=\"2\" max=\"2\" width=\"70\" customWidth=\"1\"/></cols>\
         <sheetData>"
    );
    for (number, (name, content)) in (1..).zip(about) {
        let _ = write!(text, "<row r=\"{number}\">");
        words(&mut text, (0, number), name, HEAD);
        words(&mut text, (1, number), content, 0);
        text += "</row>";
    }
    text + "</sheetData></worksheet>"
}

fn words(text: &mut String, (column, row): (usize, usize), content: &str, style: u8) {
    let _ = write!(
        text,
        "<c r=\"{}{row}\" s=\"{style}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
        letters(column),
        escaped(content)
    );
}

fn size(text: &mut String, (column, row): (usize, usize), size: f64, style: u8) {
    let _ = write!(text, "<c r=\"{}{row}\" s=\"{style}\"><v>{size}</v></c>", letters(column));
}

/// What Excel calls a column: A to Z, then AA and so on.
fn letters(column: usize) -> String {
    let last = char::from(b'A' + (column % 26) as u8);
    match column / 26 {
        0 => last.to_string(),
        more => letters(more - 1) + &last.to_string(),
    }
}

fn moment(at: Timestamp, zone: &TimeZone) -> f64 {
    let here = at.as_second() + i64::from(zone.to_offset(at).seconds());
    here as f64 / DAY + DAY_1970
}

fn date(day: Date) -> f64 {
    let since = day.duration_since(jiff::civil::date(1970, 1, 1));
    since.as_secs() as f64 / DAY + DAY_1970
}

/// XML knows no way to write most control characters.
fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for letter in text.chars().take(LONGEST_TEXT) {
        match letter {
            '&' => escaped += "&amp;",
            '<' => escaped += "&lt;",
            '>' => escaped += "&gt;",
            '"' => escaped += "&quot;",
            '\t' | '\n' => escaped.push(letter),
            '\u{FFFE}' | '\u{FFFF}' => {}
            letter if letter.is_control() => {}
            letter => escaped.push(letter),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{table::tests::example, zip::tests::unpack};

    fn part<'a>(files: &'a [(String, Vec<u8>)], name: &str) -> &'a str {
        let (_, content) = files.iter().find(|(known, _)| known == name).unwrap();
        std::str::from_utf8(content).unwrap()
    }

    #[test]
    fn a_table_becomes_a_workbook() {
        let about = [("Period", "Monday & Tuesday".to_owned())];
        let zone = TimeZone::fixed(jiff::tz::offset(2));
        let workbook = to_xlsx(&example(), &about, &zone);
        if let Ok(path) = std::env::var("ROOMWRIGHT_TEST_WORKBOOK") {
            std::fs::write(path, &workbook).unwrap();
        }
        let files = unpack(&workbook);
        let names: Vec<_> = files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names[0], "[Content_Types].xml");
        assert_eq!(names.len(), 7);
        let sheet = part(&files, "xl/worksheets/sheet1.xml");
        for wanted in [
            "Rivers, and &quot;lakes&quot;",
            "Most memory (MB)",
            // One hour, one minute and one second.
            "<c r=\"B2\" s=\"2\"><v>0.0423726851",
            // Two in the morning.
            "<c r=\"C2\" s=\"3\"><v>25569.083333333332</v></c>",
            "<c r=\"D2\" s=\"4\"><v>46385</v></c>",
            "<c r=\"E2\" s=\"5\"><v>3</v></c>",
            "<c r=\"F2\" s=\"6\"><v>1.5</v></c>",
            "<autoFilter ref=\"A1:F3\"/>",
        ] {
            assert!(sheet.contains(wanted), "{wanted} isn't in {sheet}");
        }
        assert!(part(&files, "xl/worksheets/sheet2.xml").contains("Monday &amp; Tuesday"));
    }

    #[test]
    fn every_table_gets_a_sheet() {
        let table = example();
        let tables = [("PCs", &table), ("Drives", &table)];
        let files = unpack(&to_workbook(&tables, &[], &TimeZone::UTC));
        let list = part(&files, "xl/workbook.xml");
        for wanted in
            ["\"PCs\" sheetId=\"1\"", "\"Drives\" sheetId=\"2\"", "\"About\" sheetId=\"3\""]
        {
            assert!(list.contains(wanted), "{wanted} isn't in {list}");
        }
        assert!(part(&files, "xl/worksheets/sheet2.xml").contains("Most memory"));
    }

    #[test]
    fn columns_have_letters() {
        for (column, name) in
            [(0, "A"), (25, "Z"), (26, "AA"), (51, "AZ"), (52, "BA"), (702, "AAA")]
        {
            assert_eq!(letters(column), name);
        }
        assert_eq!(escaped("a\u{0}<b>\u{1b}\n"), "a&lt;b&gt;\n");
    }

    #[test]
    fn an_empty_report_is_a_workbook_too() {
        let files = unpack(&to_xlsx(&Table::default(), &[], &TimeZone::UTC));
        assert!(part(&files, "xl/worksheets/sheet1.xml").contains("<row r=\"1\"></row>"));
    }
}
