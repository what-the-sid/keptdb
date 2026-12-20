//! Storing PDF files: text page by page, and the page a passage is on.
#![cfg(feature = "pdf")]

use keptdb_core::StoreOptions;
use keptdb_search::{file_text, Engine, HashEmbedder, SearchOptions, SearchStatus};
use std::path::PathBuf;

/// A small PDF. Each page is given as text, with paragraphs separated by a
/// blank line. An empty page has nothing drawn on it, like a scanned page.
fn sample(pages: &[&str]) -> Vec<u8> {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            pages.len(),
            (0..pages.len()).map(|i| format!("{} 0 R", 4 + 2 * i)).collect::<Vec<_>>().join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    for (i, page) in pages.iter().enumerate() {
        let mut draw = String::from("BT /F1 11 Tf 72 740 Td\n");
        for line in page.lines() {
            match line.is_empty() {
                true => draw.push_str("0 -14 Td\n"),
                false => draw.push_str(&format!("({}) Tj 0 -14 Td\n", line.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)"))),
            }
        }
        draw.push_str("ET");
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            5 + 2 * i
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()));
    }
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for offset in offsets {
        out.push_str(&format!("{offset:010} 00000 n \n"));
    }
    out.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1));
    out.into_bytes()
}

const HANDBOOK: [&str; 3] = [
    "Staff Handbook\n\nOffice hours are 9 to 5 on weekdays.\n\nLunch is served at noon in the canteen.",
    "Leave\n\nEmployees receive 25 days of paid leave each year.\n\nSick leave requires a doctor's note after three days.",
    "Travel\n\nFlights must be booked two weeks ahead. The travel budget is 2,000 dollars per trip and covers local trans-\nport, hotels and meals.",
];

/// A fresh folder holding a database, removed when dropped.
struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("keptdb-pdf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
    fn engine(&self) -> Engine {
        let mut e = Engine::open(self.0.join("memory.db"), Box::new(HashEmbedder::default())).unwrap();
        e.files_root = self.0.clone();
        e
    }
    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.0.join(name), bytes).unwrap();
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn found(e: &Engine, query: &str) -> (String, String, Option<i64>) {
    let r = e.search(query, &SearchOptions::default()).unwrap();
    assert_eq!(r.status, SearchStatus::Found, "{query}");
    let hit = &r.hits[0];
    (hit.item.clone(), hit.text.clone(), e.store.page_of(&hit.item, hit.position).unwrap())
}

/// The sample used by the other packages' tests is this file's HANDBOOK.
/// Write it again with KEPTDB_WRITE_SAMPLE=1 after changing it.
#[test]
fn the_sample_file_in_the_repository_is_current() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/data/handbook.pdf");
    if std::env::var_os("KEPTDB_WRITE_SAMPLE").is_some() {
        std::fs::write(&path, sample(&HANDBOOK)).unwrap();
    }
    assert_eq!(std::fs::read(&path).unwrap(), sample(&HANDBOOK));
}

#[test]
fn a_pdf_is_stored_page_by_page_and_a_passage_knows_its_page() {
    let f = Folder::new("pages");
    f.write("handbook.pdf", &sample(&HANDBOOK));
    let mut e = f.engine();
    let (stored, read) = e.store_file("handbook", "handbook.pdf", StoreOptions::default()).unwrap();
    assert_eq!((read.pages, read.pages_without_text.len(), stored.version.number), (Some(3), 0, 1));
    assert_eq!(stored.version.passages, 5);

    assert_eq!(found(&e, "paid leave"), ("handbook".into(), "Leave\nEmployees receive 25 days of paid leave each year.".into(), Some(2)));
    assert_eq!(found(&e, "office hours").2, Some(1));
    // A word split across two lines in the file is one word again.
    let (_, text, page) = found(&e, "local transport");
    assert!(text.contains("covers local transport"), "{text}");
    assert_eq!(page, Some(3));

    // A heading is the first line of the paragraph under it, not a passage of its own.
    assert_eq!(found(&e, "lunch").1, "Lunch is served at noon in the canteen.");
    // The stored text is the pages in order, each ended by a page break.
    let text = e.store.read_item("handbook").unwrap().unwrap();
    assert_eq!(text.matches('\u{c}').count(), 3);
    assert!(text.starts_with("Staff Handbook\nOffice hours are 9 to 5 on weekdays.\n\nLunch is served"));

    // A note that is not from a PDF has no pages.
    e.store_item("notes", "Paid leave is booked through the staff portal.", StoreOptions::default()).unwrap();
    assert_eq!(e.store.page_of("notes", 0).unwrap(), None);
}

#[test]
fn storing_the_file_again_adds_a_version_only_when_it_changed() {
    let f = Folder::new("versions");
    f.write("handbook.pdf", &sample(&HANDBOOK));
    let mut e = f.engine();
    e.store_file("handbook", "handbook.pdf", StoreOptions::default()).unwrap();
    assert!(e.store.stale_items(&f.0).unwrap().is_empty());

    // The file changes on disk: the stored document is flagged until it is stored again.
    let mut pages = HANDBOOK;
    pages[1] = "Leave\n\nEmployees receive 30 days of paid leave each year.";
    f.write("handbook.pdf", &sample(&pages));
    assert_eq!(e.store.stale_items(&f.0).unwrap().len(), 1);

    let (stored, _) = e.store_file("handbook", "handbook.pdf", StoreOptions::default()).unwrap();
    assert_eq!((stored.changed, stored.version.number, stored.new_passages), (true, 2, 1));
    assert_eq!(found(&e, "paid leave").1, "Leave\nEmployees receive 30 days of paid leave each year.");
    assert!(e.store.stale_items(&f.0).unwrap().is_empty());
    let (again, _) = e.store_file("handbook", "handbook.pdf", StoreOptions::default()).unwrap();
    assert!(!again.changed);
}

#[test]
fn pages_without_text_are_counted_and_do_not_shift_the_page_numbers() {
    let f = Folder::new("blank");
    f.write("scan.pdf", &sample(&["", "The lease ends in March.", "", "Rent is paid on the first."]));
    let mut e = f.engine();
    let (_, read) = e.store_file("lease", "scan.pdf", StoreOptions::default()).unwrap();
    assert_eq!((read.pages, read.pages_without_text.clone()), (Some(4), vec![1, 3]));
    assert_eq!(found(&e, "lease ends").2, Some(2));
    assert_eq!(found(&e, "rent paid").2, Some(4));
}

#[test]
fn files_that_cannot_be_read_are_refused_with_a_reason() {
    let f = Folder::new("refused");
    let mut e = f.engine();
    let refuse = |e: &mut Engine, name: &str| e.store_file("x", name, StoreOptions::default()).unwrap_err().to_string();

    f.write("scanned.pdf", &sample(&["", ""]));
    assert!(refuse(&mut e, "scanned.pdf").contains("no text found in this PDF (2 pages)"), "{}", refuse(&mut e, "scanned.pdf"));
    f.write("damaged.pdf", b"%PDF-1.4\nthis is not really a PDF");
    assert!(refuse(&mut e, "damaged.pdf").contains("damaged.pdf: could not read this PDF"), "{}", refuse(&mut e, "damaged.pdf"));
    let mut cut = sample(&HANDBOOK);
    cut.truncate(cut.len() / 2);
    f.write("cut.pdf", &cut);
    assert!(refuse(&mut e, "cut.pdf").contains("could not read this PDF"));
    f.write("photo.jpg", &[0xff, 0xd8, 0xff, 0xe0, 0, 16]);
    assert!(refuse(&mut e, "photo.jpg").contains("not a PDF and not plain text"));
    assert!(refuse(&mut e, "missing.pdf").contains("cannot read missing.pdf"));
    assert!(e.store.items().unwrap().is_empty());

    // A plain text file is stored as it is.
    f.write("notes.md", "Parking permits are issued by the facilities team.".as_bytes());
    let (_, read) = e.store_file("notes", "notes.md", StoreOptions::default()).unwrap();
    assert_eq!(read.pages, None);
    assert_eq!(file_text(b"plain").unwrap().text, "plain");
}
