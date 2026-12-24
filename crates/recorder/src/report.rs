//! Printing a verification report. The checks themselves are the published reader's, from
//! `receipt-core`, and this prints them in the same layout, because somebody comparing the
//! two outputs should not have to wonder whether a difference in wording is a difference in
//! what was checked.

use receipt_core::verify;

const NAME: usize = 13;
// One wider than the longest verdict, so the opening bracket of the first note never
// touches the verdict. `not yet anchored` is exactly 16 characters and used to collide.
const VERDICT: usize = 17;
const WIDTH: usize = 86;

/// Names what was checked, in the order a reader cares about, and then says plainly what
/// it did not check.
pub fn print(report: &verify::Report) {
    let indent = " ".repeat(NAME + VERDICT);
    println!("{:<NAME$}{}", "receipt_id", report.receipt_id);
    println!("{:<NAME$}{}", "digest", report.digest);
    for check in &report.checks {
        if check.notes.is_empty() {
            println!("{:<NAME$}{}", check.name, check.verdict);
            continue;
        }
        let last = check.notes.len() - 1;
        let mut lines: Vec<String> = Vec::new();
        for (i, note) in check.notes.iter().enumerate() {
            let text = format!("{note}{}", if i == last { ")" } else { "," });
            lines.extend(wrap(&text, WIDTH - indent.len() - 1));
        }
        for (i, line) in lines.iter().enumerate() {
            if i == 0 {
                println!("{:<NAME$}{:<VERDICT$}({line}", check.name, check.verdict);
            } else {
                println!("{indent} {line}");
            }
        }
    }
    println!();
    println!("This output states what was checked. It is not a statement that the");
    println!("recorded action was correct, permitted or compliant.");
}

/// Wraps on spaces only. A digest is one word and is never broken, because a reader copies
/// it out of the output.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split(' ') {
        let line = lines.last_mut().expect("at least one line");
        if line.is_empty() {
            line.push_str(word);
        } else if line.chars().count() + 1 + word.chars().count() <= width {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(word.to_string());
        }
    }
    lines
}
