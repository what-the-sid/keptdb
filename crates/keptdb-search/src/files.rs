//! Text from files: plain text as it is, and PDF files page by page.
//!
//! A PDF's pages are joined with a page break after each one, so a passage
//! found later can be traced to its page ([`keptdb_core::Store::page_of`]).
//! Only text that is in the file is read: a scanned page is a picture, and
//! has none.

use crate::Result;

/// Files larger than this are not read.
pub const MAX_FILE_BYTES: u64 = 256 << 20;

/// A paragraph longer than this is cut at line ends into pieces of about
/// [`PIECE`] characters, so that one passage stays about one idea.
const LONG: usize = 1_500;
const PIECE: usize = 1_000;
/// A paragraph of one line no longer than this, with no full stop at its end,
/// is taken as a heading.
const HEADING: usize = 80;

/// The text of a file, ready to store.
#[derive(Debug, Clone, PartialEq)]
pub struct FileText {
    pub text: String,
    /// The number of pages, for a PDF.
    pub pages: Option<usize>,
    /// Pages with no text to read: scanned or blank pages, and any that
    /// could not be read. They are listed by page number.
    pub pages_without_text: Vec<usize>,
}

/// Read a file's bytes as text: a PDF page by page, anything else as UTF-8.
pub fn file_text(bytes: &[u8]) -> Result<FileText> {
    let head = &bytes[..bytes.len().min(1024)];
    if head.windows(5).any(|w| w == b"%PDF-") {
        return pdf(bytes);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(FileText { text: text.to_string(), pages: None, pages_without_text: vec![] }),
        Err(_) => Err("not a PDF and not plain text (UTF-8); only those two kinds of file are read".into()),
    }
}

#[cfg(not(feature = "pdf"))]
fn pdf(_: &[u8]) -> Result<FileText> {
    Err("this is a PDF, and this build of KeptDB was made without PDF reading (the `pdf` feature)".into())
}

#[cfg(feature = "pdf")]
fn pdf(bytes: &[u8]) -> Result<FileText> {
    use keptdb_core::PAGE_BREAK;
    use std::panic::{catch_unwind, set_hook, take_hook, AssertUnwindSafe};
    // The PDF library can panic on a damaged file. A panic is caught and
    // reported as an error, and its message is kept off the screen.
    let hook = take_hook();
    set_hook(Box::new(|_| {}));
    let pages = catch_unwind(AssertUnwindSafe(|| -> Result<Vec<Option<String>>> {
        let mut doc = pdf_extract::Document::load_mem(bytes).map_err(|e| format!("could not read this PDF: {e}"))?;
        if doc.is_encrypted() && doc.decrypt("").is_err() {
            return Err("this PDF is locked with a password, so its text cannot be read".into());
        }
        let count = doc.get_pages().len() as u32;
        Ok((1..=count)
            .map(|number| {
                catch_unwind(AssertUnwindSafe(|| {
                    let mut text = String::new();
                    pdf_extract::output_doc_page(&doc, &mut pdf_extract::PlainTextOutput::new(&mut text), number).ok().map(|_| text)
                }))
                .ok()
                .flatten()
            })
            .collect())
    }));
    set_hook(hook);
    let pages = pages.map_err(|_| "could not read this PDF: the file is damaged or of a kind that is not supported")??;

    let (mut text, mut without) = (String::new(), Vec::new());
    for (i, page) in pages.iter().enumerate() {
        let tidy = page.as_deref().map(tidy).unwrap_or_default();
        if tidy.is_empty() {
            without.push(i + 1);
        }
        text.push_str(&tidy);
        text.push('\n');
        text.push(PAGE_BREAK);
        text.push('\n');
    }
    if without.len() == pages.len() {
        return Err(match pages.len() {
            0 => "this PDF has no pages".into(),
            n => format!("no text found in this PDF ({n} pages): its pages are probably scanned pictures, which are not read").into(),
        });
    }
    Ok(FileText { text, pages: Some(pages.len()), pages_without_text: without })
}

/// Clean one page of text from a PDF: paragraphs separated by one blank line,
/// each heading on the first line of the paragraph under it, words that were split across two lines joined again, and letters that a
/// font drew as one glyph (such as "fi") written out so that they can be found.
#[cfg_attr(not(feature = "pdf"), allow(dead_code))]
fn tidy(page: &str) -> String {
    let mut clean = String::with_capacity(page.len());
    for c in page.chars() {
        match c {
            '\u{fb00}' => clean.push_str("ff"),
            '\u{fb01}' => clean.push_str("fi"),
            '\u{fb02}' => clean.push_str("fl"),
            '\u{fb03}' => clean.push_str("ffi"),
            '\u{fb04}' => clean.push_str("ffl"),
            '\u{a0}' | '\t' => clean.push(' '),
            '\u{ad}' | '\r' => {}
            '\n' => clean.push('\n'),
            c if c.is_control() => {}
            c => clean.push(c),
        }
    }
    let mut paragraphs: Vec<Vec<String>> = vec![vec![]];
    for line in clean.lines().map(str::trim_end) {
        if line.trim().is_empty() {
            paragraphs.push(vec![]);
            continue;
        }
        let lines = paragraphs.last_mut().expect("never empty");
        // "ver-" at the end of one line and "sion" at the start of the next are one word.
        let joins = lines.last().is_some_and(|prev: &String| {
            let mut end = prev.chars().rev();
            end.next() == Some('-') && end.next().is_some_and(char::is_alphabetic) && line.trim_start().starts_with(char::is_lowercase)
        });
        if joins {
            let (word, rest) = line.trim_start().split_once(' ').unwrap_or((line.trim_start(), ""));
            let prev = lines.last_mut().expect("checked");
            prev.pop();
            prev.push_str(word);
            if !rest.is_empty() {
                lines.push(rest.to_string());
            }
        } else {
            lines.push(line.to_string());
        }
    }
    // A heading stays with the paragraph under it: by itself it answers nothing,
    // and it says what that paragraph is about.
    let mut joined: Vec<Vec<String>> = Vec::new();
    let mut heading: Vec<String> = Vec::new();
    for lines in paragraphs.into_iter().filter(|p| !p.is_empty()) {
        let is_heading = lines.len() == 1 && lines[0].len() <= HEADING && lines[0].ends_with(|c: char| c.is_alphanumeric() || c == ')');
        heading.extend(lines);
        if !is_heading {
            joined.push(std::mem::take(&mut heading));
        }
    }
    if !heading.is_empty() {
        joined.push(heading);
    }
    let mut out: Vec<String> = Vec::new();
    for lines in &joined {
        if lines.iter().map(|l| l.len() + 1).sum::<usize>() <= LONG {
            out.push(lines.join("\n"));
            continue;
        }
        let mut piece = String::new();
        for line in lines {
            if !piece.is_empty() && piece.len() + line.len() > PIECE {
                out.push(std::mem::take(&mut piece));
            }
            if !piece.is_empty() {
                piece.push('\n');
            }
            piece.push_str(line);
        }
        out.push(piece);
    }
    out.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_cleaned_for_search() {
        let page = "The ofﬁce is open from 9 to 5. It is ultimately intended to be a conformant implementa-\ntion of the standard.\n   \n\n\nSecond para-\ngraph.\u{c}\nWell-\nKnown stays.";
        assert_eq!(
            tidy(page),
            "The office is open from 9 to 5. It is ultimately intended to be a conformant implementation\nof the standard.\n\nSecond paragraph.\nWell-\nKnown stays."
        );
        assert_eq!(tidy(" \n\n "), "");
        // Headings join the paragraph under them; a line that ends a sentence is not one.
        assert_eq!(tidy("3 Leave\n\n3.1 Paid leave\n\nStaff get 25 days.\n\nAsk early.\n\n- 4 -"), "3 Leave\n3.1 Paid leave\nStaff get 25 days.\n\nAsk early.\n\n- 4 -");
    }

    #[test]
    fn a_long_paragraph_is_cut_at_line_ends() {
        let line = "Twenty characters x.";
        let page = vec![line; 200].join("\n");
        let pieces: Vec<&str> = tidy(&page).split("\n\n").map(|_| "").collect();
        assert_eq!(pieces.len(), 5);
        assert!(tidy(&page).split("\n\n").all(|p| p.len() <= PIECE && p.lines().all(|l| l == line)));
        assert_eq!(tidy(&page).replace("\n\n", "\n"), page);
    }

    #[test]
    fn plain_text_passes_through_and_other_files_are_refused() {
        assert_eq!(file_text("héllo\n\nworld".as_bytes()).unwrap().text, "héllo\n\nworld");
        assert!(file_text(&[0xff, 0xfe, 0x00, 0x41]).unwrap_err().to_string().contains("not a PDF and not plain text"));
    }
}
