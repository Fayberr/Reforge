//! Pure search query parsing and fast filename matching.
//!
//! Matches what stock Explorer's search does in a folder that is not indexed (measured on
//! Windows 11 build 26300.10251 with about 60 queries, 2026-12-19, see
//! `docs/experiments/hidden-desktop-audit-2026-12-19.md`):
//!
//! - A search word matches the start of a word of the name. Words are split at spaces, dots and
//!   any other character that is not a letter or digit, except the hyphen (`report-10` is one
//!   word, so `10` does not find it but `report-1` does). `port` does not find `report`.
//! - The query is split the same way: `report.txt` means `report` and `txt`, all of which must
//!   match, in any order.
//! - `*` and `?` are wildcards: `rep*` and `*port` both find `report`. The pattern may start at any
//!   word start and has to match a start of the name from there.
//! - A quoted phrase has to equal whole words of the name (`"report-10"` finds `report-10.txt`,
//!   `"re"` finds nothing).
//! - `ext:txt` filters by extension, `name:` restricts terms to names, `OR` joins alternatives.
//! - `änderungsdatum:heute` (also `datemodified:today`) and `größe:klein` (also `size:>1mb`)
//!   filter by modification time and size; stock offers them in its search options menu and they
//!   work without an index. Windows supplies kinds and document properties.
//!
//! Portable across host and Windows targets so unit tests run everywhere.

#[derive(Clone, Debug, PartialEq, Eq)]
enum Term {
    /// A word of the name starts with these characters (already lower case).
    Prefix {
        lower: Vec<char>,
        ascii: Option<Vec<u8>>,
    },
    /// A pattern with `*` and `?` that matches the start of the name from some word start.
    Glob {
        lower_chars: Vec<char>,
        ascii: Option<Vec<u8>>,
    },
    /// These whole words, in a row.
    Phrase { words: Vec<Vec<char>> },
}

/// One alternative of a query: every term, one of the extensions and every filter has to match.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Alternative {
    terms: Vec<Term>,
    name_only: Vec<usize>,
    body: Vec<String>,
    properties: Vec<(&'static str, String)>,
    excluded: Vec<Alternative>,
    exts: Vec<String>,
    dates: Vec<DateFilter>,
    sizes: Vec<SizeFilter>,
    /// `art:document`: the entry has one of these kinds (`folder` for directories).
    kinds: Vec<String>,
}

/// What a search needs to know about an entry besides its name.
#[derive(Clone, Debug, Default)]
pub struct EntryInfo {
    pub size: u64,
    /// Last write time, a Windows FILETIME (100 ns ticks since 1601, UTC).
    pub modified: u64,
    /// The kind Windows files the entry under (`document`, `picture;...`, `folder`), only filled
    /// in when the query asks for it (`SearchQuery::needs_kind`).
    pub kind: Option<String>,
}

/// How a search walks and what it looks at, from stock's "Suchoptionen" menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchOptions {
    /// `Alle Unterordner` (true) or `Aktueller Ordner` (false).
    pub subfolders: bool,
    /// `Systemdateien`: entries with the system attribute.
    pub system_files: bool,
    /// `Gezippte (komprimierte) Ordner`: look inside .zip files.
    pub zip_files: bool,
    /// `Dateiinhalte`: also match the words against the text inside files.
    pub contents: bool,
}

impl Default for SearchOptions {
    /// Stock's defaults: all subfolders and system files on, zip files and contents off.
    fn default() -> Self {
        Self {
            subfolders: true,
            system_files: true,
            zip_files: false,
            contents: false,
        }
    }
}

/// A date range of the modification time, relative to now (`Heute`) or absolute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DateFilter {
    Today,
    Yesterday,
    ThisWeek,
    LastWeek,
    ThisMonth,
    LastMonth,
    ThisYear,
    LastYear,
    /// One calendar day, as days since 1970-01-01.
    Day(i64),
    Before(i64),
    After(i64),
}

/// A size range in bytes, inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SizeFilter {
    min: u64,
    max: u64,
}

/// The clock a date filter measures against: the current time and the offset of local time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    /// Now as a FILETIME.
    pub now: u64,
    /// Local time minus UTC, in 100 ns ticks.
    pub utc_offset: i64,
}

const TICKS_PER_DAY: i64 = 864_000_000_000;
/// Days between 1601-01-01 and 1970-01-01.
const DAYS_1601_TO_1970: i64 = 134_774;

/// Days since 1970-01-01 of the local date of a FILETIME.
fn local_day(filetime: u64, utc_offset: i64) -> i64 {
    (filetime as i64 + utc_offset).div_euclid(TICKS_PER_DAY) - DAYS_1601_TO_1970
}

/// (year, month 1..=12, day 1..=31) of days since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Days since 1970-01-01 of a civil date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Days from 1601-01-01 to a civil date (for FILETIME arithmetic).
pub fn days_since_1601(year: i64, month: i64, day: i64) -> i64 {
    days_from_civil(year, month, day) + DAYS_1601_TO_1970
}

impl DateFilter {
    fn matches(self, modified_day: i64, clock: Clock) -> bool {
        let today = local_day(clock.now, clock.utc_offset);
        // Monday is day 0 of the week: 1970-01-01 was a Thursday.
        let weekday = (today + 3).rem_euclid(7);
        let (year, month, _) = civil_from_days(today);
        let month_start = days_from_civil(year, month, 1);
        let (prev_year, prev_month) = if month == 1 {
            (year - 1, 12)
        } else {
            (year, month - 1)
        };
        match self {
            DateFilter::Today => modified_day == today,
            DateFilter::Yesterday => modified_day == today - 1,
            DateFilter::ThisWeek => modified_day >= today - weekday && modified_day <= today,
            DateFilter::LastWeek => {
                modified_day >= today - weekday - 7 && modified_day < today - weekday
            }
            DateFilter::ThisMonth => modified_day >= month_start && modified_day <= today,
            DateFilter::LastMonth => {
                modified_day >= days_from_civil(prev_year, prev_month, 1)
                    && modified_day < month_start
            }
            DateFilter::ThisYear => modified_day >= days_from_civil(year, 1, 1),
            DateFilter::LastYear => {
                modified_day >= days_from_civil(year - 1, 1, 1)
                    && modified_day < days_from_civil(year, 1, 1)
            }
            DateFilter::Day(day) => modified_day == day,
            DateFilter::Before(day) => modified_day < day,
            DateFilter::After(day) => modified_day > day,
        }
    }

    /// `heute`, `today`, `gestern`, `this week`, `18.12.2026`, `>2026-01-01` and so on.
    fn parse(text: &str) -> Option<DateFilter> {
        let text = text.trim().trim_matches('"').to_lowercase();
        let named = match text.as_str() {
            "heute" | "today" => Some(DateFilter::Today),
            "gestern" | "yesterday" => Some(DateFilter::Yesterday),
            "diese woche" | "this week" => Some(DateFilter::ThisWeek),
            "letzte woche" | "last week" => Some(DateFilter::LastWeek),
            "diesen monat" | "this month" => Some(DateFilter::ThisMonth),
            "letzten monat" | "last month" => Some(DateFilter::LastMonth),
            "dieses jahr" | "this year" => Some(DateFilter::ThisYear),
            "letztes jahr" | "last year" => Some(DateFilter::LastYear),
            _ => None,
        };
        if named.is_some() {
            return named;
        }
        let (op, rest) = match text.chars().next()? {
            '>' => (Some('>'), &text[1..]),
            '<' => (Some('<'), &text[1..]),
            _ => (None, text.as_str()),
        };
        let day = parse_calendar_day(rest.trim())?;
        Some(match op {
            Some('>') => DateFilter::After(day),
            Some('<') => DateFilter::Before(day),
            _ => DateFilter::Day(day),
        })
    }
}

/// The canonical kind a German or English kind name stands for (`Dokument` is `document`).
fn kind_token(text: &str) -> String {
    let text = text.trim().trim_matches('"').to_lowercase();
    let canonical = match text.as_str() {
        "kalender" => "calendar",
        "kommunikation" => "communication",
        "kontakt" => "contact",
        "dokument" => "document",
        "e-mail" | "email" => "email",
        "ordner" => "folder",
        "spiel" => "game",
        "sofortnachricht" => "instantmessage",
        "notiz" => "note",
        "bild" => "picture",
        "film" => "movie",
        "musik" => "music",
        "wiedergabeliste" => "playlist",
        "programm" => "program",
        "tv-aufzeichnungen" => "recordedtv",
        "gespeicherte suche" => "savedsearch",
        "aufgabe" => "task",
        "webverlauf" => "webhistory",
        "unbekannt" => "unknown",
        other => other,
    };
    canonical.to_string()
}

/// `2026-12-18`, `18.12.2026` or `12/18/2026` as days since 1970-01-01.
fn parse_calendar_day(text: &str) -> Option<i64> {
    let parts: Vec<i64> = text
        .split(['-', '.', '/'])
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    let [a, b, c] = parts[..] else {
        return None;
    };
    let (y, m, d) = if text.contains('-') && a > 31 {
        (a, b, c)
    } else if text.contains('/') {
        (c, a, b)
    } else {
        (c, b, a)
    };
    ((1..=12).contains(&m) && (1..=31).contains(&d) && y > 1600).then(|| days_from_civil(y, m, d))
}

impl SizeFilter {
    /// `klein`, `>1mb`, `<10 kb`, `10kb..1mb`.
    fn parse(text: &str) -> Option<SizeFilter> {
        const KB: u64 = 1024;
        const MB: u64 = 1024 * KB;
        const GB: u64 = 1024 * MB;
        let text = text.trim().trim_matches('"').to_lowercase();
        let named = match text.as_str() {
            "leer" | "empty" => Some((0, 0)),
            "sehr klein" | "tiny" => Some((1, 16 * KB)),
            "klein" | "small" => Some((16 * KB + 1, MB)),
            "mittel" | "medium" => Some((MB + 1, 128 * MB)),
            "groß" | "gross" | "large" => Some((128 * MB + 1, GB)),
            "sehr groß" | "sehr gross" | "huge" => Some((GB + 1, 4 * GB)),
            "riesig" | "gigantic" => Some((4 * GB + 1, u64::MAX)),
            _ => None,
        };
        if let Some((min, max)) = named {
            return Some(SizeFilter { min, max });
        }
        if let Some((a, b)) = text.split_once("..") {
            return Some(SizeFilter {
                min: parse_bytes(a)?,
                max: parse_bytes(b)?,
            });
        }
        if let Some(rest) = text.strip_prefix(">=") {
            return Some(SizeFilter {
                min: parse_bytes(rest)?,
                max: u64::MAX,
            });
        }
        if let Some(rest) = text.strip_prefix('>') {
            return Some(SizeFilter {
                min: parse_bytes(rest)?.saturating_add(1),
                max: u64::MAX,
            });
        }
        if let Some(rest) = text.strip_prefix("<=") {
            return Some(SizeFilter {
                min: 0,
                max: parse_bytes(rest)?,
            });
        }
        if let Some(rest) = text.strip_prefix('<') {
            return Some(SizeFilter {
                min: 0,
                max: parse_bytes(rest)?.saturating_sub(1),
            });
        }
        let exact = parse_bytes(&text)?;
        Some(SizeFilter {
            min: exact,
            max: exact,
        })
    }

    fn matches(self, size: u64) -> bool {
        size >= self.min && size <= self.max
    }
}

/// `10`, `10kb`, `1,5 mb` as bytes (1024 based, like Windows).
fn parse_bytes(text: &str) -> Option<u64> {
    let text = text.trim();
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(text.len());
    let number: f64 = text[..split].replace(',', ".").parse().ok()?;
    let unit = match text[split..].trim() {
        "" | "b" | "byte" | "bytes" => 1.0,
        "kb" | "k" => 1024.0,
        "mb" | "m" => 1024.0 * 1024.0,
        "gb" | "g" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((number * unit) as u64)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    raw: String,
    alternatives: Vec<Alternative>,
    /// Syntax that needs the native parser, including grouped expressions.
    unsupported: bool,
    /// What date filters measure against; set by the caller before searching.
    clock: Clock,
    options: SearchOptions,
}

/// Whether `c` ends a word of a name. A hyphen stays inside the word, like in stock.
fn is_separator(c: char) -> bool {
    !c.is_alphanumeric() && c != '-'
}

fn lower_char(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

fn lowered(text: &str) -> Vec<char> {
    text.chars().map(lower_char).collect()
}

/// The words of `text`, split like stock splits names (a hyphen stays inside a word).
fn words_of(text: &str) -> Vec<Vec<char>> {
    lowered(text)
        .split(|&c| is_separator(c))
        .filter(|w| !w.is_empty())
        .map(<[char]>::to_vec)
        .collect()
}

fn ascii_bytes(chars: &[char]) -> Option<Vec<u8>> {
    chars
        .iter()
        .all(char::is_ascii)
        .then(|| chars.iter().map(|&c| c as u8).collect())
}

impl SearchQuery {
    pub fn parse(input: &str) -> Self {
        let trimmed = input.trim();
        let mut q = SearchQuery {
            raw: trimmed.to_string(),
            alternatives: Vec::new(),
            unsupported: trimmed
                .split('"')
                .step_by(2)
                .any(|s| s.contains(['(', ')'])),
            clock: Clock::default(),
            options: SearchOptions::default(),
        };
        let mut current = Alternative::default();
        let mut tokens = tokenize(trimmed).into_iter();
        while let Some((token, quoted)) = tokens.next() {
            if token.is_empty() {
                continue;
            }
            if quoted {
                let words = words_of(&token);
                if !words.is_empty() {
                    current.terms.push(Term::Phrase { words });
                }
                continue;
            }
            if matches!(token.as_str(), "AND" | "UND") {
                continue;
            }
            if matches!(token.as_str(), "NOT" | "NICHT") {
                if let Some((negative, phrase)) = tokens.next() {
                    let part = if phrase {
                        format!("\"{negative}\"")
                    } else {
                        negative
                    };
                    let mut parsed = Self::parse(&part);
                    if parsed.unsupported || parsed.needs_documents() {
                        q.unsupported = true;
                    }
                    current.excluded.append(&mut parsed.alternatives);
                }
                continue;
            }
            if token == "OR" || token == "ODER" {
                if !current.is_blank() {
                    q.alternatives.push(std::mem::take(&mut current));
                }
                continue;
            }
            let mut rest = token.as_str();
            let owned_rest;
            let mut name_only = false;
            if let Some((key, value)) = token.split_once(':')
                && key.len() >= 2
                && key.chars().all(|c| c.is_alphabetic() || c == '.')
            {
                let value = value.trim_start_matches('=');
                let is_phrase = value.starts_with('"');
                let value = value.trim_matches('"').to_string();
                match key.to_lowercase().as_str() {
                    "ext" | "erweiterung" | "fileextension" | "system.fileextension" => {
                        let ext = value.trim_start_matches('.').to_lowercase();
                        if !ext.is_empty() {
                            current.exts.push(ext);
                        }
                        continue;
                    }
                    "content"
                    | "contents"
                    | "inhalt"
                    | "dateiinhalt"
                    | "system.search.contents" => {
                        if value.is_empty() {
                            q.unsupported = true;
                        } else {
                            current.body.push(value.to_lowercase());
                        }
                        continue;
                    }
                    "name"
                    | "filename"
                    | "dateiname"
                    | "system.filename"
                    | "system.itemnamedisplay" => {
                        name_only = true;
                        if is_phrase {
                            let words = words_of(&value);
                            if !words.is_empty() {
                                current.name_only.push(current.terms.len());
                                current.terms.push(Term::Phrase { words });
                            }
                            continue;
                        }
                        owned_rest = value;
                        rest = &owned_rest;
                    }
                    "änderungsdatum" | "datemodified" | "modified" | "system.datemodified" => {
                        match DateFilter::parse(&value) {
                            Some(filter) => current.dates.push(filter),
                            None => q.unsupported = true,
                        }
                        continue;
                    }
                    "art" | "kind" | "system.kind" => {
                        let kind = kind_token(&value);
                        if kind.is_empty() {
                            q.unsupported = true;
                        } else {
                            current.kinds.push(kind);
                        }
                        continue;
                    }
                    "größe" | "size" | "system.size" => {
                        match SizeFilter::parse(&value) {
                            Some(filter) => current.sizes.push(filter),
                            None => q.unsupported = true,
                        }
                        continue;
                    }
                    key => {
                        let canonical = match key {
                            "autor" | "autoren" | "author" | "authors" | "system.author" => {
                                "System.Author"
                            }
                            "titel" | "title" | "system.title" => "System.Title",
                            "tags" | "markierungen" | "keywords" | "system.keywords" => {
                                "System.Keywords"
                            }
                            "subject" | "betreff" | "system.subject" => "System.Subject",
                            "comment" | "comments" | "kommentare" | "system.comment" => {
                                "System.Comment"
                            }
                            "album" | "system.music.albumtitle" => "System.Music.AlbumTitle",
                            "artist" | "interpreten" | "system.music.artist" => {
                                "System.Music.Artist"
                            }
                            _ => {
                                q.unsupported = true;
                                continue;
                            }
                        };
                        if value.is_empty() {
                            q.unsupported = true;
                        } else {
                            current.properties.push((canonical, value.to_lowercase()));
                        }
                        continue;
                    }
                }
            }
            for piece in rest.split(|c: char| is_separator(c) && c != '*' && c != '?') {
                if piece.is_empty() {
                    continue;
                }
                if name_only {
                    current.name_only.push(current.terms.len());
                }
                let lower = lowered(piece);
                let ascii = ascii_bytes(&lower);
                if piece.contains('*') || piece.contains('?') {
                    current.terms.push(Term::Glob {
                        lower_chars: lower,
                        ascii,
                    });
                } else {
                    current.terms.push(Term::Prefix { lower, ascii });
                }
            }
        }
        if !current.is_blank() {
            q.alternatives.push(current);
        }
        q
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    pub fn is_empty(&self) -> bool {
        !self.unsupported && self.alternatives.iter().all(Alternative::is_blank)
    }

    pub fn needs_kind(&self) -> bool {
        self.alternatives
            .iter()
            .any(|a| !a.kinds.is_empty() || a.excluded.iter().any(|e| !e.kinds.is_empty()))
    }

    pub fn needs_documents(&self) -> bool {
        self.options.contents || self.alternatives.iter().any(Alternative::requires_document)
    }

    /// Plain words in indexed locations also find content and metadata by default.
    pub fn use_index(&self) -> bool {
        !self.needs_documents()
            && !self.raw.contains(['*', '?'])
            && self
                .alternatives
                .iter()
                .any(|alt| alt.terms.len() > alt.name_only.len())
    }

    /// By default the local language and the handlers installed on this PC decide
    /// which document properties and explicit content filters Windows recognizes.
    /// The Dateiinhalte option also enables our own text and Office readers.
    pub fn needs_native_parser(&self) -> bool {
        self.unsupported
            || (!self.options.contents
                && self.alternatives.iter().any(Alternative::requires_document))
    }

    /// Keep extension, date, name and document conditions on the same side of each OR.
    /// Plain terms may match the file name or, with Dateiinhalte, the file body.
    pub fn matches_document(
        &self,
        name: &str,
        info: &EntryInfo,
        mut property: impl FnMut(&str) -> Option<String>,
        mut contains: impl FnMut(&[String]) -> bool,
    ) -> bool {
        if self.unsupported {
            return false;
        }
        let chars = lowered(name);
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase());
        self.alternatives.iter().any(|alt| {
            if !alt.matches_info(info, self.clock)
                || !alt.matches_extension(ext.as_deref(), false)
                || alt.excluded.iter().any(|e| {
                    e.matches_info(info, self.clock)
                        && e.matches_chars(&chars, ext.as_deref(), false)
                })
            {
                return false;
            }
            let mut needles = alt.body.clone();
            for (i, term) in alt.terms.iter().enumerate() {
                if term.matches(&chars) {
                    continue;
                }
                if !self.options.contents || alt.name_only.contains(&i) {
                    return false;
                }
                match term {
                    Term::Glob { .. } => return false,
                    Term::Prefix { lower, .. } => needles.push(lower.iter().collect()),
                    Term::Phrase { words } => needles.push(
                        words
                            .iter()
                            .map(|w| w.iter().collect::<String>())
                            .collect::<Vec<_>>()
                            .join(" "),
                    ),
                }
            }
            alt.properties
                .iter()
                .all(|(key, value)| property(key).is_some_and(|s| s.to_lowercase().contains(value)))
                && (needles.is_empty() || contains(&needles))
        })
    }

    /// Set how the search walks and what it looks at (stock's "Suchoptionen").
    pub fn set_options(&mut self, options: SearchOptions) {
        self.options = options;
    }

    pub fn options(&self) -> SearchOptions {
        self.options
    }

    /// Set what date filters measure against (the current time and the local offset).
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// Match a UTF-16 filename slice without allocating on the common ASCII path. Size and date
    /// filters see an entry of size 0 and no date; use `matches_entry_utf16` to apply them.
    pub fn matches_utf16(&self, name: &[u16], is_dir: bool) -> bool {
        self.matches_entry_utf16(name, is_dir, &EntryInfo::default())
    }

    /// Like `matches_utf16`, also applying the size and date filters to `info`.
    pub fn matches_entry_utf16(&self, name: &[u16], is_dir: bool, info: &EntryInfo) -> bool {
        if self.is_empty() || self.unsupported {
            return false;
        }
        if name.iter().all(|&c| c < 128) {
            return self.alternatives.iter().any(|alt| {
                !alt.requires_document()
                    && alt.matches_ascii(name, is_dir)
                    && alt.matches_info(info, self.clock)
                    && !alt
                        .excluded
                        .iter()
                        .any(|e| e.matches_ascii(name, is_dir) && e.matches_info(info, self.clock))
            });
        }
        self.matches_entry(&String::from_utf16_lossy(name), is_dir, info)
    }

    pub fn matches(&self, name: &str, is_dir: bool) -> bool {
        self.matches_entry(name, is_dir, &EntryInfo::default())
    }

    pub fn matches_entry(&self, name: &str, is_dir: bool, info: &EntryInfo) -> bool {
        if self.is_empty() || self.unsupported {
            return false;
        }
        let chars = lowered(name);
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase());
        self.alternatives.iter().any(|alt| {
            !alt.requires_document()
                && alt.matches_chars(&chars, ext.as_deref(), is_dir)
                && alt.matches_info(info, self.clock)
                && !alt.excluded.iter().any(|e| {
                    e.matches_chars(&chars, ext.as_deref(), is_dir)
                        && e.matches_info(info, self.clock)
                })
        })
    }

    /// Byte ranges of `name` that the query's words matched, for highlighting. Words matched in
    /// every place they start a word; overlaps are merged away by the caller.
    pub fn highlight_ranges(&self, name: &str) -> Vec<(usize, usize)> {
        if self.unsupported {
            return Vec::new();
        }
        let chars = lowered(name);
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase());
        let Some(alt) = self
            .alternatives
            .iter()
            .find(|alt| alt.matches_chars(&chars, ext.as_deref(), false))
        else {
            return Vec::new();
        };
        let offsets: Vec<usize> = name
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(name.len()))
            .collect();
        let mut hits = Vec::new();
        for term in &alt.terms {
            match term {
                Term::Prefix { lower, .. } => {
                    for start in word_starts(&chars) {
                        if chars[start..].starts_with(lower) {
                            hits.push((offsets[start], offsets[start + lower.len()]));
                        }
                    }
                }
                Term::Glob { lower_chars, .. } => {
                    let literal: Vec<char> = lower_chars
                        .iter()
                        .copied()
                        .take_while(|&c| c != '*' && c != '?')
                        .collect();
                    if literal.is_empty() {
                        continue;
                    }
                    for start in word_starts(&chars) {
                        if glob_prefix_chars(lower_chars, &chars[start..])
                            && chars[start..].starts_with(&literal)
                        {
                            hits.push((offsets[start], offsets[start + literal.len()]));
                        }
                    }
                }
                Term::Phrase { words } => {
                    let first = &words[0];
                    for start in word_starts(&chars) {
                        if chars[start..].starts_with(first) {
                            hits.push((offsets[start], offsets[start + first.len()]));
                        }
                    }
                }
            }
        }
        hits
    }
}

impl Alternative {
    fn requires_document(&self) -> bool {
        !self.body.is_empty() || !self.properties.is_empty()
    }
    fn is_blank(&self) -> bool {
        self.terms.is_empty()
            && self.exts.is_empty()
            && self.dates.is_empty()
            && self.sizes.is_empty()
            && self.kinds.is_empty()
            && !self.requires_document()
            && self.excluded.is_empty()
    }

    /// The size and date filters of this alternative.
    fn matches_info(&self, info: &EntryInfo, clock: Clock) -> bool {
        if !self.sizes.iter().all(|f| f.matches(info.size)) {
            return false;
        }
        if !self.kinds.is_empty() {
            let own = info.kind.as_deref().unwrap_or("unknown");
            if !self
                .kinds
                .iter()
                .any(|want| own.split(';').any(|k| k == want))
            {
                return false;
            }
        }
        if self.dates.is_empty() {
            return true;
        }
        let day = local_day(info.modified, clock.utc_offset);
        self.dates.iter().all(|f| f.matches(day, clock))
    }

    fn matches_ascii(&self, name: &[u16], is_dir: bool) -> bool {
        if !self.exts.is_empty() {
            if is_dir {
                return false;
            }
            let Some(ext) = ascii_ext_utf16(name) else {
                return false;
            };
            if !self
                .exts
                .iter()
                .any(|want| want.is_ascii() && eq_ascii_u16_bytes(ext, want.as_bytes()))
            {
                return false;
            }
        }
        self.terms.iter().all(|term| match term {
            Term::Prefix {
                ascii: Some(needle),
                ..
            } => word_prefix_ascii_u16(name, needle),
            Term::Glob {
                ascii: Some(pattern),
                ..
            } => glob_word_ascii_u16(name, pattern),
            // Non-ASCII terms cannot match an all-ASCII name; phrases take the general path.
            Term::Prefix { .. } | Term::Glob { .. } => false,
            Term::Phrase { words } => {
                let chars: Vec<char> = name
                    .iter()
                    .map(|&c| lower_char(char::from(c as u8)))
                    .collect();
                phrase_matches(&chars, words)
            }
        })
    }

    fn matches_chars(&self, chars: &[char], ext: Option<&str>, is_dir: bool) -> bool {
        self.matches_extension(ext, is_dir) && self.terms.iter().all(|t| t.matches(chars))
    }
    fn matches_extension(&self, ext: Option<&str>, is_dir: bool) -> bool {
        if !self.exts.is_empty() {
            if is_dir {
                return false;
            }
            let Some(ext) = ext else {
                return false;
            };
            if !self.exts.iter().any(|want| want == ext) {
                return false;
            }
        }
        true
    }
}
impl Term {
    fn matches(&self, chars: &[char]) -> bool {
        match self {
            Term::Prefix { lower, .. } => {
                word_starts(chars).any(|start| chars[start..].starts_with(lower))
            }
            Term::Glob { lower_chars, .. } => {
                word_starts(chars).any(|start| glob_prefix_chars(lower_chars, &chars[start..]))
            }
            Term::Phrase { words } => phrase_matches(chars, words),
        }
    }
}

/// Indices at which a word of `chars` starts.
fn word_starts(chars: &[char]) -> impl Iterator<Item = usize> + '_ {
    (0..chars.len())
        .filter(move |&i| !is_separator(chars[i]) && (i == 0 || is_separator(chars[i - 1])))
}

/// Whether the words of `chars` contain `words` in a row, each one whole.
fn phrase_matches(chars: &[char], words: &[Vec<char>]) -> bool {
    let name_words: Vec<&[char]> = chars
        .split(|&c| is_separator(c))
        .filter(|w| !w.is_empty())
        .collect();
    name_words
        .windows(words.len())
        .any(|window| window.iter().zip(words).all(|(a, b)| *a == b.as_slice()))
}

fn tokenize(input: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == '"' {
            chars.next();
            let mut phrase = String::new();
            for ch in chars.by_ref() {
                if ch == '"' {
                    break;
                }
                phrase.push(ch);
            }
            out.push((phrase, true));
        } else {
            let mut tok = String::new();
            let mut in_quote = false;
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() && !in_quote {
                    break;
                }
                if ch == '"' {
                    // `änderungsdatum:"diese woche"`: spaces inside quotes stay in the token.
                    in_quote = !in_quote;
                }
                tok.push(ch);
                chars.next();
            }
            out.push((tok, false));
        }
    }
    out
}

#[inline]
fn is_separator_u16(c: u16) -> bool {
    // ASCII only: a letter, digit or hyphen stays inside a word.
    !(c as u8).is_ascii_alphanumeric() && c != u16::from(b'-')
}

/// Whether a word of the all-ASCII `name` starts with `needle_lower`.
#[inline]
fn word_prefix_ascii_u16(name: &[u16], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    let first = needle_lower[0];
    let limit = match name.len().checked_sub(needle_lower.len()) {
        Some(limit) => limit,
        None => return false,
    };
    for i in 0..=limit {
        if (i == 0 || is_separator_u16(name[i - 1]))
            && to_ascii_lower_u16(name[i]) == first
            && name[i + 1..i + needle_lower.len()]
                .iter()
                .zip(&needle_lower[1..])
                .all(|(&h, &n)| to_ascii_lower_u16(h) == n)
        {
            return true;
        }
    }
    false
}

/// Whether the wildcard pattern matches the start of the all-ASCII `name` from some word start.
fn glob_word_ascii_u16(name: &[u16], pattern_lower: &[u8]) -> bool {
    (0..name.len()).any(|i| {
        (i == 0 || is_separator_u16(name[i - 1]))
            && !is_separator_u16(name[i])
            && glob_prefix_ascii_u16(pattern_lower, &name[i..])
    })
}

/// `glob_ascii_u16` with an implicit `*` at the end.
fn glob_prefix_ascii_u16(pat_lower: &[u8], text: &[u16]) -> bool {
    let mut open = pat_lower.to_vec();
    open.push(b'*');
    glob_ascii_u16(&open, text)
}

/// `glob_chars` with an implicit `*` at the end.
fn glob_prefix_chars(pat: &[char], text: &[char]) -> bool {
    let mut open = pat.to_vec();
    open.push('*');
    glob_chars(&open, text)
}

#[inline]
fn to_ascii_lower_u16(c: u16) -> u8 {
    let b = c as u8;
    b.to_ascii_lowercase()
}

fn ascii_ext_utf16(name: &[u16]) -> Option<&[u16]> {
    let dot = name.iter().rposition(|&c| c == b'.' as u16)?;
    Some(&name[dot + 1..])
}

fn eq_ascii_u16_bytes(a: &[u16], b_lower: &[u8]) -> bool {
    a.len() == b_lower.len()
        && a.iter()
            .zip(b_lower)
            .all(|(&x, &y)| to_ascii_lower_u16(x) == y)
}

fn glob_ascii_u16(pat_lower: &[u8], text: &[u16]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < text.len() {
        if pi < pat_lower.len()
            && (pat_lower[pi] == b'?' || pat_lower[pi] == to_ascii_lower_u16(text[ti]))
        {
            pi += 1;
            ti += 1;
        } else if pi < pat_lower.len() && pat_lower[pi] == b'*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < pat_lower.len() && pat_lower[pi] == b'*' {
        pi += 1;
    }
    pi == pat_lower.len()
}

fn glob_chars(pat: &[char], text: &[char]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < text.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }
    pi == pat.len()
}

/// `query` with its `key:value` filter replaced by `key:value` (or added). `keys` are every
/// spelling of the filter (`änderungsdatum`, `datemodified`, ...), lower case. A value with a
/// space is quoted: `änderungsdatum:"diese woche"`.
pub fn with_filter(query: &str, keys: &[&str], key: &str, value: &str) -> String {
    let mut kept: Vec<String> = tokenize_raw(query.trim())
        .into_iter()
        .filter(|token| {
            token.split_once(':').is_none_or(|(k, _)| {
                let k = k.to_lowercase();
                !keys.contains(&k.as_str())
            })
        })
        .collect();
    let value = if let Some(rest) = value.strip_prefix('=') {
        if rest.contains(' ') && !rest.starts_with('"') {
            format!("=\"{rest}\"")
        } else {
            value.to_string()
        }
    } else if value.contains(' ') && !value.starts_with('"') {
        format!("\"{value}\"")
    } else {
        value.to_string()
    };
    kept.push(format!("{key}:{value}"));
    kept.join(" ")
}

/// The query's tokens as typed (quotes kept), split at spaces outside quotes.
fn tokenize_raw(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quote = false;
    for c in input.chars() {
        if c == '"' {
            in_quote = !in_quote;
        }
        if c.is_whitespace() && !in_quote {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_replace_their_own_key_and_keep_the_rest() {
        let keys = ["änderungsdatum", "datemodified", "modified"];
        assert_eq!(
            with_filter("report", &keys, "änderungsdatum", "heute"),
            "report änderungsdatum:heute"
        );
        assert_eq!(
            with_filter(
                "report änderungsdatum:heute art:document",
                &keys,
                "änderungsdatum",
                "diese woche"
            ),
            "report art:document änderungsdatum:\"diese woche\""
        );
        assert_eq!(
            with_filter(
                "\"two words\" DateModified:gestern",
                &keys,
                "änderungsdatum",
                "heute"
            ),
            "\"two words\" änderungsdatum:heute"
        );
        assert_eq!(with_filter("  ", &keys, "größe", "klein"), "größe:klein");
        let kind_keys = ["art", "kind", "system.kind"];
        let saved = with_filter("report", &kind_keys, "art", "=gespeicherte suche");
        assert_eq!(saved, "report art:=\"gespeicherte suche\"");
        let parsed = SearchQuery::parse(&saved);
        assert!(parsed.needs_kind());
        assert!(!parsed.needs_native_parser());
        assert!(parsed.matches_entry(
            "report.search-ms",
            false,
            &EntryInfo {
                kind: Some("savedsearch".to_string()),
                ..EntryInfo::default()
            },
        ));
        assert_eq!(
            with_filter("report System.Kind:=video", &kind_keys, "art", "=bild"),
            "report art:=bild"
        );
    }

    fn utf16(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn hit(query: &str, name: &str) -> bool {
        SearchQuery::parse(query).matches_utf16(&utf16(name), false)
    }

    #[test]
    fn a_word_matches_where_a_name_word_starts() {
        // Measured on stock: "report" finds report-10.txt, "port" and "10" do not.
        assert!(hit("report", "report-10.txt"));
        assert!(hit("REPORT", "report-10.txt"));
        assert!(!hit("port", "report-10.txt"));
        assert!(!hit("10", "report-10.txt"));
        assert!(!hit("bum", "Album 02"));
        assert!(hit("zebra", "Album Zebra"));
        assert!(hit("alb", "Album Zebra"));
        assert!(hit("02", "Album 02"));
        assert!(!hit("2", "Album 02"));
    }

    #[test]
    fn words_split_at_dots_and_punctuation_but_not_hyphens() {
        assert!(hit("txt", "report-10.txt"));
        assert!(hit(".txt", "report-10.txt"));
        assert!(!hit("placeholder", "movie-placeholder.mp4"));
        assert!(hit("score", "under_score.txt"));
        assert!(hit("xyz", "paren(xyz).txt"));
        assert!(hit("mail", "x@mail.txt"));
        assert!(hit("bplus", "a+bplus.txt"));
        assert!(!hit("case", "camelCaseName.txt"));
        assert!(hit("spaced", "dash - spaced.txt"));
    }

    #[test]
    fn the_query_is_split_like_a_name_and_any_order_matches() {
        assert!(hit("report.txt", "report-10.txt"));
        assert!(hit("report.txt", "report-2.txt"));
        assert!(hit("report-2.txt", "report-2.txt"));
        assert!(!hit("report-2.txt", "report-10.txt"));
        assert!(hit("zeb alb", "Album Zebra"));
        assert!(!hit("report 10", "report-10.txt"));
        assert!(hit("report-1", "report-10.txt"));
        assert!(!hit("-10", "report-10.txt"));
    }

    #[test]
    fn wildcards_start_at_a_word_and_match_the_start_of_the_name_from_there() {
        assert!(hit("rep*", "report-10.txt"));
        assert!(hit("*port", "report-10.txt"));
        assert!(hit("album*02", "Album 02"));
        assert!(hit("*.txt", "report-10.txt"));
        assert!(hit("*.TXT", "report-10.txt"));
        assert!(hit("Üb*g", "übung.txt"));
        assert!(!hit("zz*", "report-10.txt"));
    }

    #[test]
    fn quoted_phrases_equal_whole_words() {
        assert!(hit("\"report-10\"", "report-10.txt"));
        assert!(!hit("\"re\"", "report-10.txt"));
        assert!(!hit("\"report 10\"", "report-10.txt"));
        assert!(hit("\"album 02\"", "Album 02"));
        assert!(hit("\"my file\"", "Copy of My File (1).txt"));
        assert!(!hit("\"my file\"", "my_other_file.txt"));
    }

    #[test]
    fn unicode_names_use_the_general_path() {
        assert!(hit("Änderung", "änderungsdatum.txt"));
        assert!(!hit("andere", "änderungsdatum.txt"));
        assert!(hit("über", "Über test.txt"));
        assert!(hit("test", "Über test.txt"));
    }

    #[test]
    fn or_joins_alternatives_and_extensions_filter() {
        assert!(hit("report OR album", "Album 02"));
        assert!(hit("report OR album", "report-2.txt"));
        assert!(!hit("report OR album", "sample.csv"));
        let q = SearchQuery::parse("ext:rs main");
        assert!(q.matches_utf16(&utf16("main.rs"), false));
        assert!(!q.matches_utf16(&utf16("main.txt"), false));
        assert!(!q.matches_utf16(&utf16("main.rs"), true));
        assert!(hit("ext:.TXT", "Report.txt"));
        assert!(hit("name:rep*", "report.txt"));
    }

    #[test]
    fn filters_that_need_an_index_find_nothing_like_stock() {
        assert!(!hit("eigenschaft:folder", "Album 02"));
        assert!(!hit("author:me", "report.txt"));
        assert!(!SearchQuery::parse("type:png").matches_utf16(&utf16("a.png"), false));
        assert!(!SearchQuery::parse("author:me").is_empty());
    }

    #[test]
    fn highlighted_ranges_cover_the_matched_words() {
        let q = SearchQuery::parse("report");
        assert_eq!(q.highlight_ranges("report-10.txt"), vec![(0, 6)]);
        let q = SearchQuery::parse("foo BAR");
        assert_eq!(
            q.highlight_ranges("Foo bar FOO.txt"),
            vec![(0, 3), (8, 11), (4, 7)]
        );
        assert_eq!(
            SearchQuery::parse("ext:txt").highlight_ranges("a.txt"),
            vec![]
        );
        assert_eq!(
            SearchQuery::parse("über").highlight_ranges("Über x").len(),
            1
        );
        assert_eq!(
            SearchQuery::parse("x").highlight_ranges("İx x"),
            vec![(4, 5)]
        );
    }

    fn dated(query: &str, name: &str, size: u64, ago_days: i64) -> bool {
        // Now is Saturday 2026-12-19 12:00 local (UTC+1); the entry is `ago_days` earlier.
        let now_days = days_from_civil(2026, 12, 19) + DAYS_1601_TO_1970;
        let now = (now_days * TICKS_PER_DAY + 12 * 36_000_000_000 - 36_000_000_000) as u64;
        let mut q = SearchQuery::parse(query);
        q.set_clock(Clock {
            now,
            utc_offset: 36_000_000_000,
        });
        let modified = now - (ago_days * TICKS_PER_DAY) as u64;
        q.matches_entry_utf16(
            &utf16(name),
            false,
            &EntryInfo {
                size,
                modified,
                kind: None,
            },
        )
    }

    #[test]
    fn date_filters_follow_the_calendar() {
        assert!(dated("änderungsdatum:heute", "a.txt", 1, 0));
        assert!(!dated("änderungsdatum:heute", "a.txt", 1, 1));
        assert!(dated("datemodified:gestern", "a.txt", 1, 1));
        // 2026-12-19 is a Saturday: this week began Monday the 14th.
        assert!(dated("änderungsdatum:\"diese woche\"", "a.txt", 1, 5));
        assert!(!dated("änderungsdatum:\"diese woche\"", "a.txt", 1, 6));
        assert!(dated("änderungsdatum:\"letzte woche\"", "a.txt", 1, 6));
        assert!(dated("änderungsdatum:\"diesen monat\"", "a.txt", 1, 18));
        assert!(!dated("änderungsdatum:\"diesen monat\"", "a.txt", 1, 19));
        assert!(dated("änderungsdatum:\"letzten monat\"", "a.txt", 1, 19));
        assert!(dated("änderungsdatum:\"dieses jahr\"", "a.txt", 1, 352));
        assert!(dated("änderungsdatum:\"letztes jahr\"", "a.txt", 1, 353));
        assert!(dated("änderungsdatum:18.12.2026", "a.txt", 1, 1));
        assert!(dated("änderungsdatum:>2026-12-17", "a.txt", 1, 1));
        assert!(!dated("änderungsdatum:<2026-12-17", "a.txt", 1, 1));
        assert!(dated("report änderungsdatum:heute", "report.txt", 1, 0));
        assert!(!dated("report änderungsdatum:heute", "other.txt", 1, 0));
        assert!(!dated("änderungsdatum:unsinn", "a.txt", 1, 0));
    }

    #[test]
    fn size_filters_use_stocks_names_and_comparisons() {
        assert!(dated("größe:leer", "a.txt", 0, 0));
        assert!(dated("größe:\"sehr klein\"", "a.txt", 4_000, 0));
        assert!(!dated("größe:klein", "a.txt", 4_000, 0));
        assert!(dated("größe:klein", "a.txt", 100_000, 0));
        assert!(dated("size:>10kb", "a.txt", 20_000, 0));
        assert!(!dated("size:>10kb", "a.txt", 10_240, 0));
        assert!(dated("size:<1mb", "a.txt", 1_000, 0));
        assert!(dated("size:1kb..2kb", "a.txt", 1500, 0));
        assert!(dated("größe:riesig", "a.txt", 5 * 1024 * 1024 * 1024, 0));
    }

    #[test]
    fn kind_filters_use_the_kind_the_caller_supplies() {
        let q = SearchQuery::parse("art:dokument report");
        assert!(q.needs_kind());
        let info = |kind: &str| EntryInfo {
            kind: Some(kind.to_string()),
            ..EntryInfo::default()
        };
        assert!(q.matches_entry_utf16(&utf16("report.txt"), false, &info("document")));
        assert!(!q.matches_entry_utf16(&utf16("report.png"), false, &info("picture")));
        let q = SearchQuery::parse("kind:communication");
        assert!(q.matches_entry_utf16(&utf16("a.eml"), false, &info("email;communication")));
        assert!(SearchQuery::parse("art:ordner").matches_entry_utf16(
            &utf16("Album"),
            true,
            &info("folder")
        ));
        assert!(!SearchQuery::parse("report").needs_kind());
    }

    #[test]
    fn content_queries_keep_names_filters_and_branches_separate() {
        let body = |text: &str, name: &str, value: &str, contents: bool| {
            let mut query = SearchQuery::parse(text);
            query.options.contents = contents;
            query.matches_document(
                name,
                &EntryInfo::default(),
                |_| None,
                |needles| needles.iter().all(|n| value.contains(n)),
            )
        };
        assert!(body(
            "Hello \"big world\" ext:txt",
            "foo.txt",
            "hello big world",
            true
        ));
        assert!(body("ext:md red OR ext:txt blue", "foo.txt", "blue", true));
        assert!(!body("ext:md red OR ext:txt blue", "foo.txt", "red", true));
        assert!(!body("name:red", "foo.txt", "red", true));
        assert!(body(
            "name:foo inhalt:\"Big world\"",
            "foo.txt",
            "big world",
            false
        ));
        assert!(body("content:blue AND ext:md", "foo.md", "blue", false));
        assert!(!body("content:blue AND ext:md", "foo.txt", "blue", false));
        assert!(!body("rep*", "foo.txt", "report", true));
        assert!(!hit("content:blue", "blue.txt"));
        assert!(!hit("name:\"foo bar\"", "foo something bar.txt"));
        assert!(hit(
            "dateiname:foo UND system.fileextension:=.txt",
            "foo.txt"
        ));
        assert!(hit("foo NOT old", "foo new.txt"));
        assert!(!hit("foo NICHT old", "foo old.txt"));
        assert!(hit("report NOT ext:log", "report.txt"));
        assert!(!hit("report NOT ext:log", "report.log"));
        assert!(SearchOptions::default().subfolders && SearchOptions::default().system_files);
    }

    #[test]
    fn default_document_queries_use_the_localized_windows_parser() {
        for text in [
            "inhalt:word",
            "System.Author:Alex",
            "(foo OR bar) ext:log",
            "System.ItemName:x",
        ] {
            assert!(SearchQuery::parse(text).needs_native_parser());
        }
        let mut q = SearchQuery::parse("inhalt:word");
        q.options.contents = true;
        assert!(!q.needs_native_parser());
        assert!(!SearchQuery::parse("name:report ext:txt").needs_native_parser());
        assert!(!SearchQuery::parse("name:report ext:txt").use_index());
        assert!(SearchQuery::parse("report ext:txt").use_index());
    }

    #[test]
    fn property_query_uses_the_right_field_and_filters() {
        let q = SearchQuery::parse(r#"autor:"Alex A" title:report ext:docx"#);
        let props = |key: &str| match key {
            "System.Author" => Some("Alex A".into()),
            "System.Title" => Some("Annual Report".into()),
            _ => None,
        };
        assert!(!q.matches("Alex A report.docx", false));
        assert!(q.matches_document("file.docx", &EntryInfo::default(), props, |_| false));
        assert!(!q.matches_document("file.txt", &EntryInfo::default(), props, |_| false));
    }

    #[test]
    fn calendar_helpers_round_trip() {
        for days in [-1000i64, 0, 10_000, 20_807, 30_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(civil_from_days(20_806), (2026, 12, 19));
    }

    #[test]
    fn empty_or_whitespace_matches_nothing() {
        assert!(SearchQuery::parse("").is_empty());
        assert!(SearchQuery::parse("   \"\"  ").is_empty());
        assert!(!SearchQuery::parse(" ").matches_utf16(&utf16("a.txt"), false));
    }

    #[test]
    fn no_em_dash_in_sources() {
        assert!(!include_str!("search_query.rs").contains('\u{2014}'));
    }
}
