//! Rows and columns out of the words read in a picture, to paste a table into a spreadsheet.
//!
//! Words that overlap in height make a row. Within a row, a gap wider than about a letter's height
//! separates cells. Columns are where cells of several rows line up; a cell that spans several, such as a
//! title, goes into the first of them.

use crate::ocr::Word;

/// A row of cells.
pub type Table = Vec<Vec<String>>;

/// Gap between words, in letter heights, beyond which they are in different cells.
const CELL_GAP: f32 = 1.1;

struct Cell {
    left: f32,
    right: f32,
    text: String,
}

pub fn from_words(lines: &[Vec<Word>]) -> Table {
    let mut words: Vec<&Word> = lines.iter().flatten().filter(|w| !w.text.trim().is_empty()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    words.sort_by(|a, b| (a.y + a.h / 2.0).total_cmp(&(b.y + b.h / 2.0)));

    // Rows: a word joins the row whose middle falls within its height.
    let mut rows: Vec<Vec<&Word>> = Vec::new();
    for w in words {
        let middle = w.y + w.h / 2.0;
        match rows.last_mut() {
            Some(row) if row.iter().any(|o| middle >= o.y && middle <= o.y + o.h) => row.push(w),
            _ => rows.push(vec![w]),
        }
    }

    // Cells: words close together, left to right.
    let rows: Vec<Vec<Cell>> = rows
        .into_iter()
        .map(|mut row| {
            row.sort_by(|a, b| a.x.total_cmp(&b.x));
            let height = median(row.iter().map(|w| w.h).collect());
            let mut cells: Vec<Cell> = Vec::new();
            for w in row {
                match cells.last_mut() {
                    Some(c) if w.x - c.right <= height * CELL_GAP => {
                        c.text.push(' ');
                        c.text.push_str(&w.text);
                        c.right = c.right.max(w.x + w.w);
                    }
                    _ => cells.push(Cell { left: w.x, right: w.x + w.w, text: w.text.clone() }),
                }
            }
            cells
        })
        .collect();

    // Columns: the stretches covered by cells of rows with several cells, merged where they overlap.
    let mut spans: Vec<(f32, f32)> = rows.iter().filter(|r| r.len() > 1).flatten().map(|c| (c.left, c.right)).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut columns: Vec<(f32, f32)> = Vec::new();
    for (l, r) in spans {
        match columns.last_mut() {
            Some(c) if l <= c.1 => c.1 = c.1.max(r),
            _ => columns.push((l, r)),
        }
    }
    if columns.len() < 2 {
        // No table: one line of text per row.
        return rows.into_iter().map(|r| vec![r.into_iter().map(|c| c.text).collect::<Vec<_>>().join(" ")]).collect();
    }

    rows.into_iter()
        .map(|row| {
            let mut out = vec![String::new(); columns.len()];
            for cell in row {
                // The column it starts in, or the nearest one to its left.
                let at = columns.iter().rposition(|c| c.0 <= cell.left + 1.0).unwrap_or(0);
                let slot = &mut out[at];
                if !slot.is_empty() {
                    slot.push(' ');
                }
                slot.push_str(&cell.text);
            }
            while out.len() > 1 && out.last().is_some_and(String::is_empty) {
                out.pop();
            }
            out
        })
        .collect()
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(10.0)
}

/// Tab-separated, which every spreadsheet splits into cells when pasted.
pub fn to_tsv(table: &Table) -> String {
    table.iter().map(|r| r.iter().map(|c| c.replace(['\t', '\n'], " ")).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\r\n")
}

/// As HTML, which Word, Excel and Google Sheets paste as a real table.
pub fn to_html(table: &Table) -> String {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut html = String::from("<table>");
    for row in table {
        html.push_str("<tr>");
        for cell in row {
            html.push_str("<td>");
            html.push_str(&escape(cell));
            html.push_str("</td>");
        }
        html.push_str("</tr>");
    }
    html.push_str("</table>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, x: f32, y: f32) -> Word {
        Word { text: text.into(), x, y, w: text.len() as f32 * 7.0, h: 14.0 }
    }

    #[test]
    fn words_become_rows_and_columns() {
        // A price list read line by line, with a title above it and a slightly crooked row.
        let lines = vec![
            vec![w("Price", 10.0, 0.0), w("list", 50.0, 0.0)],
            vec![w("Item", 10.0, 30.0), w("Qty", 200.0, 30.0), w("Price", 300.0, 30.0)],
            vec![w("Wireless", 10.0, 55.0), w("keyboard", 75.0, 55.0), w("2", 205.0, 56.0), w("49.90", 300.0, 54.0)],
            vec![w("Mouse", 10.0, 80.0), w("1", 205.0, 80.0), w("19.00", 300.0, 81.0)],
        ];
        let t = from_words(&lines);
        assert_eq!(t[0], ["Price list"]);
        assert_eq!(t[1], ["Item", "Qty", "Price"]);
        assert_eq!(t[2], ["Wireless keyboard", "2", "49.90"]);
        assert_eq!(t[3], ["Mouse", "1", "19.00"]);
        assert_eq!(to_tsv(&t).lines().nth(2), Some("Wireless keyboard\t2\t49.90"));
        assert!(to_html(&[vec!["a<b".to_string()]].to_vec()).contains("<td>a&lt;b</td>"));
    }

    #[test]
    fn empty_cells_keep_their_column() {
        let lines = vec![
            vec![w("Mon", 0.0, 0.0), w("Maths", 100.0, 0.0), w("Room 4", 200.0, 0.0)],
            vec![w("Tue", 0.0, 30.0), w("Room 9", 200.0, 30.0)],
        ];
        assert_eq!(from_words(&lines)[1], ["Tue", "", "Room 9"]);
    }

    #[test]
    fn plain_text_stays_lines() {
        let lines = vec![vec![w("Hello", 0.0, 0.0), w("there", 45.0, 0.0)], vec![w("Second", 0.0, 30.0), w("line", 52.0, 30.0)]];
        assert_eq!(from_words(&lines), [vec!["Hello there".to_string()], vec!["Second line".to_string()]]);
        assert!(from_words(&[]).is_empty());
    }
}
