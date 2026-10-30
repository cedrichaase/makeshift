//! Reading a STEP file's header (ISO 10303-21) as written, kernel-free.
//!
//! The bytes are untrusted: the scan is bounded ([`HEADER_SCAN_LIMIT`]),
//! never panics, and gives empty fields for anything it can't find.

use crate::StepHeader;

/// How many bytes from the start of the file the header scan looks at.
pub const HEADER_SCAN_LIMIT: usize = 1 << 20;

/// A parameter of a header entity.
#[derive(Debug, PartialEq)]
enum Param {
    Str(String),
    List(Vec<Param>),
    Other,
}

/// `FILE_SCHEMA`, and `FILE_NAME`'s name, time stamp and originating
/// system, as written (STEP string escapes such as `\X2\…\X0\` are kept).
/// `units` is left empty: it comes from the shape representations.
pub fn parse_header(bytes: &[u8]) -> StepHeader {
    let b = &bytes[..bytes.len().min(HEADER_SCAN_LIMIT)];
    let mut h = StepHeader::default();
    let Some(start) = find(b, b"HEADER;") else {
        return h;
    };
    let rest = &b[start..];
    let end = find(rest, b"ENDSEC;").unwrap_or(rest.len());
    let header = &rest[..end];
    if let Some(args) = entity_args(header, b"FILE_NAME") {
        let s = |i: usize| match args.get(i) {
            Some(Param::Str(s)) => s.clone(),
            _ => String::new(),
        };
        h.file_name = s(0);
        h.file_date = s(1);
        h.originating_system = s(5);
    }
    if let Some(args) = entity_args(header, b"FILE_SCHEMA") {
        let mut names = Vec::new();
        if let Some(Param::List(l)) = args.first() {
            for p in l {
                if let Param::Str(s) = p {
                    names.push(s.trim().to_string());
                }
            }
        }
        h.schema = names.join(", ");
    }
    h
}

/// A unit name as OCCT's `FileUnits` gives it, in makeshift's spelling.
pub fn unit_name(occt: &str) -> String {
    match occt.trim().to_ascii_lowercase().as_str() {
        "mm" | "millimetre" | "millimeter" => "mm".into(),
        "cm" | "centimetre" | "centimeter" => "cm".into(),
        "m" | "metre" | "meter" => "m".into(),
        "km" | "kilometre" | "kilometer" => "km".into(),
        "um" | "micrometre" | "micrometer" | "micron" => "um".into(),
        "in" | "inch" => "in".into(),
        "ft" | "foot" => "ft".into(),
        "mi" | "mile" => "mi".into(),
        other => other.into(),
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The parameters of the first instance of entity `name` in `header`.
fn entity_args(header: &[u8], name: &[u8]) -> Option<Vec<Param>> {
    let mut from = 0;
    while let Some(i) = find(&header[from..], name) {
        let at = from + i;
        from = at + name.len();
        // a whole keyword: not preceded or followed by a name character
        let before_ok = at == 0 || !is_name(header[at - 1]);
        let mut j = at + name.len();
        while j < header.len() && header[j].is_ascii_whitespace() {
            j += 1;
        }
        if before_ok && header.get(j) == Some(&b'(') {
            let mut p = Parser {
                b: header,
                i: j + 1,
                depth: 0,
            };
            return p.list();
        }
    }
    None
}

fn is_name(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    depth: u32,
}

impl Parser<'_> {
    fn skip_space(&mut self) {
        loop {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if self.b[self.i.min(self.b.len())..].starts_with(b"/*") {
                match find(&self.b[self.i + 2..], b"*/") {
                    Some(k) => self.i += 2 + k + 2,
                    None => self.i = self.b.len(),
                }
            } else {
                return;
            }
        }
    }

    /// The items of a list whose `(` has been read, up to its `)`.
    fn list(&mut self) -> Option<Vec<Param>> {
        self.depth += 1;
        if self.depth > 32 {
            return None;
        }
        let mut items = Vec::new();
        loop {
            self.skip_space();
            match *self.b.get(self.i)? {
                b')' => {
                    self.i += 1;
                    self.depth -= 1;
                    return Some(items);
                }
                b',' => self.i += 1,
                b'(' => {
                    self.i += 1;
                    items.push(Param::List(self.list()?));
                }
                b'\'' => {
                    self.i += 1;
                    items.push(Param::Str(self.string()?));
                }
                _ => {
                    // anything else ($, *, numbers, enums, typed values):
                    // skip to the next separator at this level
                    while let Some(&c) = self.b.get(self.i) {
                        if c == b',' || c == b')' {
                            break;
                        }
                        if c == b'(' {
                            self.i += 1;
                            self.list()?;
                            continue;
                        }
                        if c == b'\'' {
                            self.i += 1;
                            self.string()?;
                            continue;
                        }
                        self.i += 1;
                    }
                    items.push(Param::Other);
                }
            }
        }
    }

    /// A string whose opening quote has been read; `''` is a quote.
    fn string(&mut self) -> Option<String> {
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            if c == b'\'' {
                if self.b.get(self.i) == Some(&b'\'') {
                    out.push(b'\'');
                    self.i += 1;
                } else {
                    return Some(String::from_utf8_lossy(&out).into_owned());
                }
            } else if c != b'\n' && c != b'\r' {
                out.push(c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('a'),'2;1');\n\
        FILE_NAME('Part ''1''.stp','2024-01-02T03:04:05',('me'),('org'),\n\
        'pre /* not a comment */','SolidWorks 2023',' ');\n\
        /* comment */ FILE_SCHEMA (('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\n\
        ENDSEC;\nDATA;\n#1=FILE_NAME('x');\nENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn reads_the_header_as_written() {
        let h = parse_header(HEAD.as_bytes());
        assert_eq!(h.file_name, "Part '1'.stp");
        assert_eq!(h.file_date, "2024-01-02T03:04:05");
        assert_eq!(h.originating_system, "SolidWorks 2023");
        assert_eq!(h.schema, "AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }");
    }

    #[test]
    fn garbage_and_truncation_give_empty_fields() {
        for n in 0..HEAD.len() {
            let _ = parse_header(&HEAD.as_bytes()[..n]);
        }
        assert_eq!(parse_header(b""), StepHeader::default());
        assert_eq!(
            parse_header(b"HEADER;FILE_NAME((((((("),
            StepHeader::default()
        );
        let deep = format!("HEADER;FILE_NAME({}", "(".repeat(10_000));
        assert_eq!(parse_header(deep.as_bytes()), StepHeader::default());
        let h = parse_header(b"HEADER;FILE_NAME('a','b');ENDSEC;");
        assert_eq!(h.file_name, "a");
        assert_eq!(h.originating_system, "");
    }

    #[test]
    fn unit_names() {
        assert_eq!(unit_name("MM"), "mm");
        assert_eq!(unit_name("INCH"), "in");
    }
}
