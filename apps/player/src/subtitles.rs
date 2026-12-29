//! Portable `.srt` subtitle parser, tag stripper, cue lookup, and sidecar loader.

use std::path::{Path, PathBuf};

/// One timed subtitle cue in milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub lines: Vec<String>,
}

/// Parsed collection of subtitle cues sorted by start timestamp.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubtitleTrack {
    pub cues: Vec<SubtitleCue>,
    pub source_path: Option<PathBuf>,
}

impl SubtitleTrack {
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    pub fn len(&self) -> usize {
        self.cues.len()
    }

    /// Return all active subtitle text lines at `pos_ms` (`start_ms <= pos_ms < end_ms`).
    pub fn active_lines(&self, pos_ms: u64) -> Vec<&str> {
        let mut out = Vec::new();
        for cue in &self.cues {
            if cue.start_ms > pos_ms {
                break;
            }
            if pos_ms < cue.end_ms {
                for line in &cue.lines {
                    out.push(line.as_str());
                }
            }
        }
        out
    }

    /// Automatically locate and parse `<video_stem>.srt` next to `video_path`.
    pub fn load_for_video(video_path: &Path) -> Option<Self> {
        let srt_path = sidecar_srt_path(video_path)?;
        Self::load(&srt_path)
    }

    pub fn load(srt_path: &Path) -> Option<Self> {
        if !srt_path.is_file() {
            return None;
        }
        let bytes = std::fs::read(srt_path).ok()?;
        let text = decode_srt_bytes(&bytes);
        let mut track = parse_srt(&text);
        if track.is_empty() {
            return None;
        }
        track.source_path = Some(srt_path.to_owned());
        Some(track)
    }
}

/// Decode `.srt` bytes as UTF-8 when valid, otherwise fall back to Windows-1252 so German
/// umlauts and currency symbols in legacy subtitle files stay readable.
pub fn decode_srt_bytes(bytes: &[u8]) -> String {
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_string();
    }
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let ch = match b {
            0x00..=0x7F | 0xA0..=0xFF => b as char,
            0x80 => '\u{20AC}', // Euro sign
            0x82 => '\u{201A}',
            0x83 => '\u{0192}',
            0x84 => '\u{201E}',
            0x85 => '\u{2026}',
            0x86 => '\u{2020}',
            0x87 => '\u{2021}',
            0x88 => '\u{02C6}',
            0x89 => '\u{2030}',
            0x8A => '\u{0160}',
            0x8B => '\u{2039}',
            0x8C => '\u{0152}',
            0x8E => '\u{017D}',
            0x91 => '\u{2018}',
            0x92 => '\u{2019}',
            0x93 => '\u{201C}',
            0x94 => '\u{201D}',
            0x95 => '\u{2022}',
            0x96 => '\u{2013}',
            0x97 => '\u{2014}',
            0x98 => '\u{02DC}',
            0x99 => '\u{2122}',
            0x9A => '\u{0161}',
            0x9B => '\u{203A}',
            0x9C => '\u{0153}',
            0x9E => '\u{017E}',
            0x9F => '\u{0178}',
            _ => '\u{FFFD}',
        };
        out.push(ch);
    }
    out
}

/// Discover files only when opening the picker. Parse the chosen track on demand.
pub fn discover(video: &Path) -> Vec<PathBuf> {
    let dir = video
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tracks = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"))
                && path.is_file()
            {
                tracks.push(path);
            }
        }
    }
    tracks.sort_by(|a, b| crate::state::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    tracks
}

/// Return `<dir>/<stem>.srt` for a given video file path.
pub fn sidecar_srt_path(video_path: &Path) -> Option<PathBuf> {
    let stem = video_path.file_stem()?;
    let parent = video_path.parent().unwrap_or_else(|| Path::new(""));
    let mut file_name = stem.to_os_string();
    file_name.push(".srt");
    Some(parent.join(file_name))
}

/// Parse an SRT timestamp (`HH:MM:SS,mmm` or `HH:MM:SS.mmm`) into milliseconds.
pub fn parse_srt_timestamp_ms(raw: &str) -> Option<u64> {
    let s = raw.trim();
    let (hms, ms_str) = s.split_once(',').or_else(|| s.split_once('.'))?;
    let mut parts = hms.split(':');
    let hh = parts.next()?.trim().parse::<u64>().ok()?;
    let mm = parts.next()?.trim().parse::<u64>().ok()?;
    let ss = parts.next()?.trim().parse::<u64>().ok()?;
    if parts.next().is_some() || mm >= 60 || ss >= 60 {
        return None;
    }
    let ms_digits: String = ms_str.chars().take_while(|c| c.is_ascii_digit()).collect();
    if ms_digits.is_empty() || ms_digits.len() > 3 {
        return None;
    }
    let mut ms = ms_digits.parse::<u64>().ok()?;
    if ms_digits.len() == 1 {
        ms *= 100;
    } else if ms_digits.len() == 2 {
        ms *= 10;
    }
    Some(((hh * 3600 + mm * 60 + ss) * 1000) + ms)
}

/// Parse a timestamp range line (`HH:MM:SS,mmm --> HH:MM:SS,mmm [optional position]`).
fn parse_time_range(line: &str) -> Option<(u64, u64)> {
    let (left, right) = line.split_once("-->")?;
    let start_ms = parse_srt_timestamp_ms(left)?;
    let end_token = right.split_whitespace().next()?;
    let end_ms = parse_srt_timestamp_ms(end_token)?;
    if end_ms <= start_ms {
        return None;
    }
    Some((start_ms, end_ms))
}

/// Strip basic HTML/SRT formatting tags (`<i>`, `<b>`, `<u>`, `<font ...>`) and decode common
/// HTML entities while preserving visible text.
pub fn strip_srt_tags(input: &str) -> String {
    let mut no_tags = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => no_tags.push(ch),
            _ => {}
        }
    }
    decode_basic_entities(&no_tags)
}

fn decode_basic_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

/// Parse standard SubRip (`.srt`) content into a sorted [`SubtitleTrack`].
/// Handles UTF-8 BOM, CRLF/LF/CR line endings, whitespace-only separator lines,
/// optional numeric cue indices, basic formatting tags, and malformed blocks (skipped safely).
pub fn parse_srt(input: &str) -> SubtitleTrack {
    let cleaned = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let normalized = cleaned.replace("\r\n", "\n").replace('\r', "\n");

    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for raw in normalized.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !cur.is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(trimmed);
        }
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }

    let mut cues = Vec::new();
    for raw_lines in blocks {
        let Some(time_idx) = raw_lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let Some((start_ms, end_ms)) = parse_time_range(raw_lines[time_idx]) else {
            continue;
        };

        let mut lines = Vec::new();
        for text_line in &raw_lines[time_idx + 1..] {
            let stripped = strip_srt_tags(text_line).trim().to_string();
            if !stripped.is_empty() {
                lines.push(stripped);
            }
        }
        if !lines.is_empty() {
            cues.push(SubtitleCue {
                start_ms,
                end_ms,
                lines,
            });
        }
    }

    cues.sort_by_key(|c| (c.start_ms, c.end_ms));
    SubtitleTrack {
        cues,
        source_path: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_multi_cue_srt() {
        let srt = "\
1
00:00:00,500 --> 00:00:02,000
Hallo Welt!

2
00:00:02,500 --> 00:00:04,750
Zweite Zeile oben
und unten.
";
        let track = parse_srt(srt);
        assert_eq!(track.len(), 2);
        assert_eq!(track.cues[0].start_ms, 500);
        assert_eq!(track.cues[0].end_ms, 2000);
        assert_eq!(track.cues[0].lines, vec!["Hallo Welt!"]);
        assert_eq!(track.cues[1].start_ms, 2500);
        assert_eq!(track.cues[1].end_ms, 4750);
        assert_eq!(track.cues[1].lines, vec!["Zweite Zeile oben", "und unten."]);
    }

    #[test]
    fn handles_utf8_bom_and_crlf() {
        let srt = "\u{FEFF}1\r\n00:01:02,050 --> 00:01:05,200\r\nMit BOM und CRLF\r\n\r\n";
        let track = parse_srt(srt);
        assert_eq!(track.len(), 1);
        assert_eq!(track.cues[0].start_ms, 62_050);
        assert_eq!(track.cues[0].end_ms, 65_200);
        assert_eq!(track.cues[0].lines, vec!["Mit BOM und CRLF"]);
    }

    #[test]
    fn strips_basic_tags_and_entities() {
        let srt = "\
1
00:00:00,000 --> 00:00:03,000
<i>Kursiv</i> und <b>fett</b> <font color=\"#ff8232\">orange</font> &amp; &quot;Test&quot;
";
        let track = parse_srt(srt);
        assert_eq!(track.len(), 1);
        assert_eq!(
            track.cues[0].lines,
            vec!["Kursiv und fett orange & \"Test\""]
        );
    }

    #[test]
    fn active_lines_boundary_and_overlap_lookup() {
        let srt = "\
1
00:00:01,000 --> 00:00:03,000
Erster Text

2
00:00:02,000 --> 00:00:04,000
Zweiter Text
";
        let track = parse_srt(srt);
        assert!(track.active_lines(999).is_empty());
        assert_eq!(track.active_lines(1000), vec!["Erster Text"]);
        assert_eq!(
            track.active_lines(2500),
            vec!["Erster Text", "Zweiter Text"]
        );
        assert_eq!(track.active_lines(3000), vec!["Zweiter Text"]);
        assert!(track.active_lines(4000).is_empty());
    }

    #[test]
    fn skips_malformed_and_inverted_cues() {
        let srt = "\
bad-block-no-arrow

2
00:00:05,000 --> 00:00:02,000
Rueckwaerts

3
00:00:01,000 --> 00:00:03,000
<i></i>

4
00:00:00,100 --> 00:00:01,500 X1:10 X2:200
Gueltig
";
        let track = parse_srt(srt);
        assert_eq!(track.len(), 1);
        assert_eq!(track.cues[0].lines, vec!["Gueltig"]);
        assert_eq!(track.cues[0].start_ms, 100);
        assert_eq!(track.cues[0].end_ms, 1500);
    }

    #[test]
    fn timestamp_parser_accepts_dot_and_short_ms() {
        assert_eq!(parse_srt_timestamp_ms("01:02:03.45"), Some(3_723_450));
        assert_eq!(parse_srt_timestamp_ms("00:00:01,5"), Some(1_500));
        assert_eq!(parse_srt_timestamp_ms("00:61:00,000"), None);
        assert_eq!(parse_srt_timestamp_ms("invalid"), None);
    }

    #[test]
    fn load_for_video_finds_sidecar_srt() {
        let dir = std::env::temp_dir().join(format!("reforge-srt-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mp4 = dir.join("clip.mp4");
        let srt = dir.join("clip.srt");
        std::fs::write(&mp4, b"").unwrap();
        std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:02,000\nUntertitel Test\n").unwrap();

        let other = dir.join("other.EN.SRT");
        std::fs::write(&other, "1\n00:00:00,000 --> 00:00:01,000\nEnglish\n").unwrap();
        std::fs::create_dir(dir.join("directory.srt")).unwrap();
        assert_eq!(discover(&mp4), vec![srt.clone(), other.clone()]);
        assert_eq!(
            SubtitleTrack::load(&other).unwrap().active_lines(0),
            vec!["English"]
        );
        let loaded = SubtitleTrack::load_for_video(&mp4).expect("should load sidecar srt");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded.active_lines(500), vec!["Untertitel Test"]);
    }

    #[test]
    fn decodes_windows_1252_german_umlauts_and_euro() {
        let win1252: &[u8] = &[
            b'1', b'\r', b'\n', b'0', b'0', b':', b'0', b'0', b':', b'0', b'0', b',', b'0', b'0',
            b'0', b' ', b'-', b'-', b'>', b' ', b'0', b'0', b':', b'0', b'0', b':', b'0', b'3',
            b',', b'0', b'0', b'0', b'\r', b'\n', 0xC4, b'p', b'f', b'e', b'l', b' ', 0xE4, 0xF6,
            0xFC, 0xDF, b' ', 0xD6, 0xDC, b' ', b'5', b' ', 0x80, b'\r', b'\n',
        ];
        let text = decode_srt_bytes(win1252);
        let track = parse_srt(&text);
        assert_eq!(track.len(), 1);
        assert_eq!(track.cues[0].lines, vec!["Äpfel äöüß ÖÜ 5 €"]);
    }

    #[test]
    fn handles_empty_whitespace_separators_and_unsorted_overlaps() {
        assert!(parse_srt("").is_empty());
        assert!(parse_srt("   \r\n\t\r\n").is_empty());

        let srt = "2\r\n00:00:02,000 --> 00:00:05,000\r\nSpaeter\r\n   \r\n1\r\n00:00:01,000 --> 00:00:04,000\r\nFrueher\r\n";
        let track = parse_srt(srt);
        assert_eq!(track.len(), 2);
        assert_eq!(track.cues[0].lines, vec!["Frueher"]);
        assert_eq!(track.cues[1].lines, vec!["Spaeter"]);
        assert_eq!(track.active_lines(2500), vec!["Frueher", "Spaeter"]);
        assert_eq!(parse_srt_timestamp_ms("99:59:59,999"), Some(359_999_999));
        assert_eq!(parse_srt_timestamp_ms("00:00:60,000"), None);
        assert_eq!(parse_srt_timestamp_ms("00:00:00,1234"), None);
    }
}
