//! A scanner for the top-level map of a RON file that records where every
//! entry sits, so edits can splice text and leave everything else, comments
//! included, byte for byte as it was.

use std::ops::Range;

/// One `key: value` pair of the map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// First byte of the key.
    pub start: usize,
    /// One past the entry's comma, or past its value when it has none.
    pub end: usize,
    pub key: Range<usize>,
    pub value: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Map {
    /// Index of the opening brace.
    pub open: usize,
    /// Index of the closing brace.
    pub close: usize,
    pub entries: Vec<Entry>,
}

/// Skips whitespace and comments (`//` and nested `/* */`) from `i`.
fn skip_trivia(s: &[u8], mut i: usize) -> Result<usize, String> {
    loop {
        match s.get(i) {
            Some(c) if c.is_ascii_whitespace() => i += 1,
            Some(b'/') if s.get(i + 1) == Some(&b'/') => {
                while i < s.len() && s[i] != b'\n' {
                    i += 1;
                }
            }
            Some(b'/') if s.get(i + 1) == Some(&b'*') => {
                let mut depth = 1;
                i += 2;
                while depth > 0 {
                    match (s.get(i), s.get(i + 1)) {
                        (Some(b'/'), Some(b'*')) => {
                            depth += 1;
                            i += 2;
                        }
                        (Some(b'*'), Some(b'/')) => {
                            depth -= 1;
                            i += 2;
                        }
                        (Some(_), _) => i += 1,
                        (None, _) => return Err("a comment is never closed".into()),
                    }
                }
            }
            _ => return Ok(i),
        }
    }
}

/// `i` is at the opening quote; returns the index after the closing one.
fn skip_string(s: &[u8], mut i: usize) -> Result<usize, String> {
    i += 1;
    while let Some(&c) = s.get(i) {
        match c {
            b'\\' => i += 2,
            b'"' => return Ok(i + 1),
            _ => i += 1,
        }
    }
    Err("a string is never closed".into())
}

/// `i` is at an `r` that may start a raw string such as `r#"..."#`.
fn raw_string_end(s: &[u8], i: usize) -> Option<Result<usize, String>> {
    let mut j = i + 1;
    while s.get(j) == Some(&b'#') {
        j += 1;
    }
    if s.get(j) != Some(&b'"') {
        return None;
    }
    let hashes = j - i - 1;
    j += 1;
    while j < s.len() {
        if s[j] == b'"'
            && s[j + 1..]
                .iter()
                .take(hashes)
                .filter(|c| **c == b'#')
                .count()
                == hashes
        {
            return Some(Ok(j + 1 + hashes));
        }
        j += 1;
    }
    Some(Err("a raw string is never closed".into()))
}

fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Scans one key or value from `i` up to a depth-zero byte in `stop`.
/// Returns where it stopped and the end of its last significant byte.
fn scan_item(s: &[u8], mut i: usize, stop: &[u8]) -> Result<(usize, usize), String> {
    let mut stack: Vec<u8> = Vec::new();
    let mut last = i;
    loop {
        i = skip_trivia(s, i)?;
        let Some(&c) = s.get(i) else {
            return Err("the file ends inside an entry".into());
        };
        if stack.is_empty() && stop.contains(&c) {
            return Ok((i, last));
        }
        match c {
            b'"' => i = skip_string(s, i)?,
            b'r' if (i == 0 || !is_ident_byte(s[i - 1])) && raw_string_end(s, i).is_some() => {
                i = raw_string_end(s, i).expect("checked")?;
            }
            b'\'' => {
                i += 1;
                while let Some(&d) = s.get(i) {
                    i += if d == b'\\' { 2 } else { 1 };
                    if d == b'\'' {
                        break;
                    }
                }
            }
            b'(' | b'[' | b'{' => {
                stack.push(c);
                i += 1;
            }
            b')' | b']' | b'}' => {
                let want = match c {
                    b')' => b'(',
                    b']' => b'[',
                    _ => b'{',
                };
                if stack.pop() != Some(want) {
                    return Err(format!("unbalanced {:?} at byte {i}", c as char));
                }
                i += 1;
            }
            _ => i += 1,
        }
        last = i;
    }
}

/// Scans the file as a RON map of entries. Anything else is an error.
pub fn scan(text: &str) -> Result<Map, String> {
    let s = text.as_bytes();
    let open = skip_trivia(s, 0)?;
    if s.get(open) != Some(&b'{') {
        return Err("the file is not a map starting with `{`".into());
    }
    let mut entries = Vec::new();
    let mut i = open + 1;
    let close = loop {
        i = skip_trivia(s, i)?;
        match s.get(i) {
            None => return Err("the map is never closed".into()),
            Some(b'}') => break i,
            Some(_) => {}
        }
        let start = i;
        let (colon, key_end) = scan_item(s, i, b":")?;
        if key_end == start {
            return Err(format!("an entry at byte {start} has no key"));
        }
        let value_start = skip_trivia(s, colon + 1)?;
        let (stop, value_end) = scan_item(s, value_start, b",}")?;
        if value_end == value_start {
            return Err(format!("the entry at byte {start} has no value"));
        }
        let mut end = value_end;
        if s[stop] == b',' {
            end = stop + 1;
            i = end;
        } else {
            i = stop;
        }
        entries.push(Entry {
            start,
            end,
            key: start..key_end,
            value: value_start..value_end,
        });
    };
    let after = skip_trivia(s, close + 1)?;
    if after != s.len() {
        return Err(format!("unexpected text after the map at byte {after}"));
    }
    // The map must also be RON that the real parser accepts.
    ron::from_str::<ron::Value>(text).map_err(|e| e.to_string())?;
    Ok(Map {
        open,
        close,
        entries,
    })
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |n| n + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |n| at + n)
}

fn newline(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// `text` without entry `index`. When the entry has its line to itself (a
/// trailing `//` comment counts as part of it) the whole line goes.
pub fn remove_entry(text: &str, map: &Map, index: usize) -> String {
    let e = &map.entries[index];
    let ls = line_start(text, e.start);
    let le = line_end(text, e.end);
    let before_blank = text[ls..e.start].trim().is_empty();
    let rest = text[e.end..le].trim();
    let rest_ok = rest.is_empty() || rest.starts_with("//");
    let (from, to) = if before_blank && rest_ok {
        (ls, (le + 1).min(text.len()))
    } else {
        let mut to = e.end;
        while text.as_bytes().get(to) == Some(&b' ') {
            to += 1;
        }
        (e.start, to)
    };
    format!("{}{}", &text[..from], &text[to..])
}

/// `text` with `entry` (without a trailing comma) added after the last entry.
pub fn append_entry(text: &str, map: &Map, entry: &str) -> String {
    let nl = newline(text);
    let indent = map
        .entries
        .last()
        .map(|e| {
            let ls = line_start(text, e.start);
            &text[ls..e.start]
        })
        .filter(|p| p.trim().is_empty() && !p.is_empty())
        .unwrap_or("    ");
    let mut out = text.to_string();
    let mut close = map.close;
    // The last entry needs a comma before another follows.
    if let Some(last) = map.entries.last()
        && !text[last.start..last.end].ends_with(',')
    {
        out.insert(last.value.end, ',');
        close += 1;
    }
    let ls = line_start(&out, close);
    if out[ls..close].trim().is_empty() {
        out.insert_str(ls, &format!("{indent}{entry},{nl}"));
    } else {
        // The brace shares a line with other text: put the entry on its own line.
        let ws = out[..close].trim_end().len();
        out.replace_range(ws..close, &format!("{nl}{indent}{entry},{nl}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<&str> {
        let map = scan(text).unwrap();
        map.entries.iter().map(|e| &text[e.key.clone()]).collect()
    }

    #[test]
    fn finds_entries_with_nested_brackets_strings_and_comments() {
        let text = "// head\n{\n    // note\n    (modifiers: [Super], key: \"a,}\"): Spawn(\"x: {y}\"), // tail\n    Launcher: r#\"a\"b,\"#,\n    /* c /* nested */ d */ B: 1\n}\n";
        assert_eq!(
            keys(text),
            vec!["(modifiers: [Super], key: \"a,}\")", "Launcher", "B"]
        );
        let map = scan(text).unwrap();
        assert_eq!(&text[map.entries[1].value.clone()], "r#\"a\"b,\"#");
        assert_eq!(&text[map.entries[0].value.clone()], "Spawn(\"x: {y}\")");
    }

    #[test]
    fn empty_map_and_trailing_comma_forms() {
        assert!(scan("{}").unwrap().entries.is_empty());
        assert_eq!(keys("{ A: 1, B: 2 }"), vec!["A", "B"]);
        assert_eq!(keys("{ A: 1, B: 2, }"), vec!["A", "B"]);
    }

    #[test]
    fn broken_files_are_errors() {
        for bad in [
            "",
            "[]",
            "{ A: 1",
            "{ A: (1 }",
            "{ A: \"x }",
            "{ A 1 }",
            "{ A: }",
            "{ : 1 }",
            "{ A: 1 } junk",
            "{ A: 1 /* open }",
            "{ A: 1 b: 2 }",
        ] {
            assert!(scan(bad).is_err(), "{bad:?} should not scan");
        }
    }

    #[test]
    fn removing_a_lone_line_takes_the_line_and_its_comment() {
        let text = "{\n    A: 1,\n    B: 2, // mine\n    C: 3,\n}\n";
        let map = scan(text).unwrap();
        assert_eq!(remove_entry(text, &map, 1), "{\n    A: 1,\n    C: 3,\n}\n");
    }

    #[test]
    fn removing_an_entry_that_shares_its_line_keeps_the_rest() {
        let text = "{ A: 1, B: 2, C: 3 }";
        let map = scan(text).unwrap();
        assert_eq!(remove_entry(text, &map, 1), "{ A: 1, C: 3 }");
    }

    #[test]
    fn appending_matches_the_layout_it_finds() {
        let text = "{\n  A: 1,\n}\n";
        let map = scan(text).unwrap();
        assert_eq!(append_entry(text, &map, "B: 2"), "{\n  A: 1,\n  B: 2,\n}\n");
        let text = "{\n    A: 1\n}";
        let map = scan(text).unwrap();
        assert_eq!(
            append_entry(text, &map, "B: 2"),
            "{\n    A: 1,\n    B: 2,\n}"
        );
        let text = "{ A: 1 }";
        let map = scan(text).unwrap();
        assert_eq!(append_entry(text, &map, "B: 2"), "{ A: 1,\n    B: 2,\n}");
        let text = "{\r\n    A: 1,\r\n}\r\n";
        let map = scan(text).unwrap();
        assert_eq!(
            append_entry(text, &map, "B: 2"),
            "{\r\n    A: 1,\r\n    B: 2,\r\n}\r\n"
        );
        let text = "{\n    // only a comment\n}\n";
        let map = scan(text).unwrap();
        assert_eq!(
            append_entry(text, &map, "B: 2"),
            "{\n    // only a comment\n    B: 2,\n}\n"
        );
    }
}
