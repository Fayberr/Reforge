//! Streaming text and Office Open XML search. No document text survives a query.
use quick_xml::{Reader, events::Event};
use std::io::{BufReader, Read, Seek};
use std::sync::atomic::{AtomicBool, Ordering};

struct Matcher<'a> {
    remaining: Vec<&'a str>,
    overlap: usize,
    text: String,
}
impl<'a> Matcher<'a> {
    fn new(terms: &'a [String]) -> Self {
        Self {
            remaining: terms.iter().map(String::as_str).collect(),
            overlap: terms.iter().map(String::len).max().unwrap_or(0),
            text: String::new(),
        }
    }
    fn feed(&mut self, chunk: &str) -> bool {
        if chunk.is_ascii() {
            let start = self.text.len();
            self.text.push_str(chunk);
            self.text[start..].make_ascii_lowercase();
        } else {
            self.text.push_str(&chunk.to_lowercase());
        }
        self.remaining.retain(|needle| !self.text.contains(needle));
        let offset = self
            .text
            .floor_char_boundary(self.text.len().saturating_sub(self.overlap));
        self.text.drain(..offset);
        self.remaining.is_empty()
    }
}

pub fn office(ext: &str) -> bool {
    matches!(ext, "docx" | "docm" | "xlsx" | "xlsm" | "pptx" | "pptm")
}

pub fn contains(
    mut input: impl Read + Seek,
    ext: &str,
    terms: &[String],
    cancel: &AtomicBool,
) -> bool {
    if terms.is_empty() || cancel.load(Ordering::Relaxed) {
        return false;
    }
    let mut matcher = Matcher::new(terms);
    if office(ext) {
        return office_contains(input, &mut matcher, cancel);
    }
    let mut bytes = [0u8; 65536];
    let mut text = String::new();
    let mut decoder = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(n) = input.read(&mut bytes) else {
            return false;
        };
        let chunk = &bytes[..n];
        if decoder.is_none() {
            if n == 0 {
                return false;
            }
            let encoding = if let Some((enc, _)) = encoding_rs::Encoding::for_bom(chunk) {
                enc
            } else if chunk.contains(&0) {
                return false;
            } else if std::str::from_utf8(chunk).is_err_and(|e| e.error_len().is_some()) {
                encoding_rs::WINDOWS_1252
            } else {
                encoding_rs::UTF_8
            };
            decoder = Some(encoding.new_decoder_with_bom_removal());
        }
        let d = decoder.as_mut().unwrap();
        text.clear();
        text.reserve(d.max_utf8_buffer_length(n).unwrap());
        let (_, read, _) = d.decode_to_string(chunk, &mut text, n == 0);
        if read != n {
            return false;
        }
        if matcher.feed(&text) {
            return true;
        }
        if n == 0 {
            return false;
        }
    }
}

fn office_contains(
    input: impl Read + Seek,
    matcher: &mut Matcher<'_>,
    cancel: &AtomicBool,
) -> bool {
    let Ok(mut zip) = zip::ZipArchive::new(input) else {
        return false;
    };
    let mut left = 64 * 1024 * 1024u64;
    let mut buf = Vec::new();
    let mut text = String::new();
    for i in 0..zip.len().min(16384) {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(file) = zip.by_index(i) else { continue };
        let Ok(path) = file.name() else { continue };
        let path: &str = &path;
        if !(matches!(
            path,
            "word/document.xml"
                | "word/footnotes.xml"
                | "word/endnotes.xml"
                | "xl/sharedStrings.xml"
        ) || (path.ends_with(".xml")
            && [
                "ppt/slides/slide",
                "ppt/notesSlides/notesSlide",
                "xl/worksheets/sheet",
                "word/header",
                "word/footer",
            ]
            .iter()
            .any(|prefix| path.starts_with(prefix))))
        {
            continue;
        }
        let size = file.size();
        if size > left || size > 16 * 1024 * 1024 {
            continue;
        }
        left -= size;
        let mut xml = Reader::from_reader(BufReader::new(file.take(size)));
        let mut in_text = false;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            buf.clear();
            match xml.read_event_into(&mut buf) {
                Ok(Event::Start(e)) if e.local_name().as_ref() == b"t" => in_text = true,
                Ok(Event::End(e)) => match e.local_name().as_ref() {
                    b"t" => in_text = false,
                    b"p" | b"si" | b"c" => text.push(' '),
                    _ => (),
                },
                Ok(Event::Text(e)) if in_text => text.push_str(&String::from_utf8_lossy(&e)),
                Ok(Event::GeneralRef(e)) if in_text => {
                    if let Ok(Some(c)) = e.resolve_char_ref() {
                        text.push(c);
                    } else if let Ok(name) = e.decode()
                        && let Some(s) = quick_xml::escape::resolve_predefined_entity(&name)
                    {
                        text.push_str(s);
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => (),
            }
            if text.len() >= 32768 {
                if matcher.feed(&text) {
                    return true;
                }
                text.clear();
            }
        }
        text.push(' ');
        if matcher.feed(&text) {
            return true;
        }
        text.clear();
    }
    false
}

pub fn office_property(input: impl Read + Seek, property: &str) -> Option<String> {
    let tag = match property {
        "System.Author" => "creator",
        "System.Title" => "title",
        "System.Keywords" => "keywords",
        "System.Subject" => "subject",
        "System.Comment" => "description",
        _ => return None,
    };
    let mut zip = zip::ZipArchive::new(input).ok()?;
    let file = zip.by_name("docProps/core.xml").ok()?;
    let mut xml = String::new();
    file.take(256 * 1024).read_to_string(&mut xml).ok()?;
    let mut reader = Reader::from_str(&xml);
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) if e.local_name().as_ref() == tag.as_bytes() => {
                let value = reader.read_text(e.name()).ok()?;
                let raw = value.xml10_content().ok()?;
                return Some(quick_xml::escape::unescape(&raw).ok()?.into_owned());
            }
            Event::Eof => return None,
            _ => (),
        }
    }
}

/// A single open archive for optional body matching. Never extract entries to disk.
/// Bound the total expanded data as well as a single member.
pub struct Archive<R: Read + Seek> {
    zip: zip::ZipArchive<R>,
    remaining: u64,
}

impl<R: Read + Seek> Archive<R> {
    pub fn new(input: R) -> Option<Self> {
        Some(Self {
            zip: zip::ZipArchive::new(input).ok()?,
            remaining: 64 * 1024 * 1024,
        })
    }
    pub fn matches(&mut self, path: &str, terms: &[String], cancel: &AtomicBool) -> bool {
        if cancel.load(Ordering::Relaxed) || !safe_member(path) {
            return false;
        }
        let Ok(file) = self.zip.by_name(&path.replace('\\', "/")) else {
            return false;
        };
        let size = file.size();
        if size == 0
            || size > self.remaining
            || size > 16 * 1024 * 1024
            || file.is_dir()
            || file.is_symlink()
            || file.enclosed_name().is_none()
        {
            return false;
        }
        self.remaining -= size;
        let ext = path
            .rsplit_once('.')
            .map(|(_, e)| e.to_lowercase())
            .unwrap_or_default();
        let mut data = Vec::new();
        let mut reader = file.take(size);
        let mut block = [0u8; 32768];
        loop {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            match reader.read(&mut block) {
                Ok(0) => break,
                Ok(n) => data.extend_from_slice(&block[..n]),
                Err(_) => return false,
            }
        }
        data.len() == size as usize && contains(std::io::Cursor::new(data), &ext, terms, cancel)
    }
}

pub fn safe_member(path: &str) -> bool {
    path.split(['\\', '/']).all(|part| {
        !matches!(part.trim_end_matches(' '), "" | "." | "..") && !part.contains([':', '\0'])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    static RUN: AtomicBool = AtomicBool::new(false);
    fn find(data: &[u8], terms: &[&str]) -> bool {
        contains(
            Cursor::new(data),
            "txt",
            &terms.iter().map(|t| t.to_string()).collect::<Vec<_>>(),
            &RUN,
        )
    }

    #[test]
    fn large_text_and_split_unicode() {
        let mut bytes = vec![b'a'; 65535];
        bytes.extend("Ärger cool".as_bytes());
        bytes.resize(17 * 1024 * 1024, b' ');
        bytes.extend(b"Last");
        assert!(find(&bytes, &["ärger cool", "last"]));
        assert!(!find(&bytes[..1000], &["last"]));
        assert!(!find(b"name\0bytes", &["bytes"]));
        assert!(find(b"Gr\xfcne", &["grüne"]));
    }

    #[test]
    fn both_utf16_byte_orders() {
        for convert in [u16::to_be_bytes, u16::to_le_bytes] {
            let bytes: Vec<_> = "\u{feff}GROß 🌐".encode_utf16().flat_map(convert).collect();
            assert!(find(&bytes, &["groß 🌐"]));
        }
    }

    #[test]
    fn zip_content_is_bounded_and_stays_inside_archive() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("nested/info.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"Archive body").unwrap();
        let mut archive = Archive::new(zip.finish().unwrap()).unwrap();
        assert!(archive.matches(r"nested\info.txt", &["body".into()], &RUN));
        archive.remaining = 4;
        assert!(!archive.matches(r"nested\info.txt", &["body".into()], &RUN));
        for unsafe_path in [
            "../bad",
            r"folder\..\bad",
            r"C:\bad",
            r"\outside",
            "foo:stream",
        ] {
            assert!(!safe_member(unsafe_path));
        }
    }

    #[test]
    fn office_text_runs_and_properties() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (path, text) in [
            (
                "word/document.xml",
                "<w:p><w:r><w:t>Sp</w:t></w:r><w:r><w:t>lit &amp; text</w:t></w:r></w:p>",
            ),
            ("xl/sharedStrings.xml", "<si><t>Cells</t></si>"),
            ("ppt/slides/slide1.xml", "<a:p><a:t>Slides</a:t></a:p>"),
            (
                "docProps/core.xml",
                "<cp:coreProperties><dc:creator>Example</dc:creator></cp:coreProperties>",
            ),
            ("word/unused.xml", "<w:t>unrelated</w:t>"),
        ] {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        let doc = zip.finish().unwrap().into_inner();
        for word in [
            "split & text",
            "cells",
            "slides",
            "unrelated",
            "creator",
            "example",
        ] {
            assert_eq!(
                contains(Cursor::new(&doc), "docx", &[word.into()], &RUN),
                matches!(word, "split & text" | "cells" | "slides")
            );
        }
        assert_eq!(
            office_property(Cursor::new(&doc), "System.Author").as_deref(),
            Some("Example")
        );
        assert!(!contains(
            Cursor::new(&doc),
            "docx",
            &["split".into()],
            &AtomicBool::new(true)
        ));
    }
}
