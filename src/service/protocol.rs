//! The control protocol: one request line, one reply line, then the connection closes.
//!
//! Requests: `region`, `window`, `screen`, `screen NAME`, `desktop [copy]`, `window active [copy]`, `cancel`, `status`,
//! `version`, `quit`, `hold SIZE`. Replies start with `ok` or `error` followed by a plain sentence. `hold SIZE` is
//! followed, after its newline, by SIZE bytes of PNG that the service puts on the clipboard and keeps there. A request
//! line is at most [`MAX_LINE`] bytes and must arrive within
//! [`READ_TIME`] in total, however slowly it is sent.

use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub const MAX_LINE: usize = 256;
pub const READ_TIME: Duration = Duration::from_secs(2);
pub const WRITE_TIME: Duration = Duration::from_secs(2);
/// The longest screen name accepted.
pub const MAX_NAME: usize = 64;
/// The largest picture `hold` accepts, in bytes.
pub const MAX_HOLD: usize = 64 << 20;
/// How long the whole picture of a `hold` has to arrive.
pub const HOLD_READ_TIME: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Region,
    Window,
    /// The named screen, or the default one.
    Screen(Option<String>),
    /// Every screen in one picture, taken at once. `copy` copies without saving.
    Desktop {
        copy: bool,
    },
    /// The window that has the focus, taken at once.
    ActiveWindow {
        copy: bool,
    },
    Cancel,
    Status,
    /// The version of the program the service runs.
    Version,
    /// Stop the service after answering.
    Quit,
    /// Keep the PNG of this many bytes, sent after the request line, on the clipboard.
    Hold(usize),
    /// Keep the UTF-8 text of this many bytes, sent after the request line, on the clipboard.
    HoldText(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    Unknown,
    BadName,
    ExtraWords,
    BadSize,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ParseError::Empty => "empty request",
            ParseError::Unknown => "unknown request",
            ParseError::BadName => "not a screen name",
            ParseError::ExtraWords => "too many words",
            ParseError::BadSize => "not a picture size",
        })
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '+'))
}

pub fn parse(line: &str) -> Result<Request, ParseError> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let (verb, rest) = words.split_first().ok_or(ParseError::Empty)?;
    let no_arg = |r: Request| {
        if rest.is_empty() {
            Ok(r)
        } else {
            Err(ParseError::ExtraWords)
        }
    };
    // `desktop [copy]` and `window active [copy]`.
    let copy_flag = |rest: &[&str]| match rest {
        [] => Ok(false),
        ["copy"] => Ok(true),
        [_] => Err(ParseError::Unknown),
        _ => Err(ParseError::ExtraWords),
    };
    match *verb {
        "region" => no_arg(Request::Region),
        "window" => match rest {
            ["active", tail @ ..] => Ok(Request::ActiveWindow {
                copy: copy_flag(tail)?,
            }),
            _ => no_arg(Request::Window),
        },
        "desktop" => Ok(Request::Desktop {
            copy: copy_flag(rest)?,
        }),
        "cancel" => no_arg(Request::Cancel),
        "status" => no_arg(Request::Status),
        "version" => no_arg(Request::Version),
        "quit" => no_arg(Request::Quit),
        "hold" => hold_size(rest).map(Request::Hold),
        "holdtext" => hold_size(rest).map(Request::HoldText),
        "screen" => match rest {
            [] => Ok(Request::Screen(None)),
            [n] if valid_name(n) => Ok(Request::Screen(Some((*n).to_owned()))),
            [_] => Err(ParseError::BadName),
            _ => Err(ParseError::ExtraWords),
        },
        _ => Err(ParseError::Unknown),
    }
}

impl Request {
    pub fn to_line(&self) -> String {
        match self {
            Request::Region => "region\n".into(),
            Request::Window => "window\n".into(),
            Request::Screen(None) => "screen\n".into(),
            Request::Screen(Some(n)) => format!("screen {n}\n"),
            Request::Desktop { copy: false } => "desktop\n".into(),
            Request::Desktop { copy: true } => "desktop copy\n".into(),
            Request::ActiveWindow { copy: false } => "window active\n".into(),
            Request::ActiveWindow { copy: true } => "window active copy\n".into(),
            Request::Cancel => "cancel\n".into(),
            Request::Status => "status\n".into(),
            Request::Version => "version\n".into(),
            Request::Quit => "quit\n".into(),
            Request::Hold(n) => format!("hold {n}\n"),
            Request::HoldText(n) => format!("holdtext {n}\n"),
        }
    }
}

/// The size word of `hold` and `holdtext`.
fn hold_size(rest: &[&str]) -> Result<usize, ParseError> {
    match rest {
        [n] => match n.parse::<usize>() {
            Ok(n) if (1..=MAX_HOLD).contains(&n) => Ok(n),
            _ => Err(ParseError::BadSize),
        },
        [] => Err(ParseError::BadSize),
        _ => Err(ParseError::ExtraWords),
    }
}

/// Whether `bytes` start like a PNG file.
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])
}

/// Reads exactly `size` bytes within `limit` in total.
pub fn read_payload(
    stream: &mut UnixStream,
    size: usize,
    limit: Duration,
) -> Result<Vec<u8>, ReadError> {
    let deadline = Instant::now() + limit;
    let mut out = vec![0u8; size];
    let mut got = 0;
    while got < size {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ReadError::TooSlow);
        }
        stream.set_read_timeout(Some(left)).map_err(ReadError::Io)?;
        match stream.read(&mut out[got..]) {
            Ok(0) => return Err(ReadError::Closed),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(ReadError::TooSlow);
            }
            Err(e) => return Err(ReadError::Io(e)),
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Ok(String),
    Error(String),
}

impl Reply {
    pub fn to_line(&self) -> String {
        match self {
            Reply::Ok(t) if t.is_empty() => "ok\n".into(),
            Reply::Ok(t) => format!("ok {}\n", one_line(t)),
            Reply::Error(t) => format!("error {}\n", one_line(t)),
        }
    }

    /// Reads a reply line. Anything that is not `ok ...` is an error.
    pub fn from_line(line: &str) -> Reply {
        let line = line.trim_end();
        if line == "ok" {
            Reply::Ok(String::new())
        } else if let Some(t) = line.strip_prefix("ok ") {
            Reply::Ok(t.to_owned())
        } else if let Some(t) = line.strip_prefix("error ") {
            Reply::Error(t.to_owned())
        } else {
            Reply::Error(format!("unexpected reply {line:?}"))
        }
    }
}

fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[derive(Debug)]
pub enum ReadError {
    /// More than [`MAX_LINE`] bytes without a newline.
    TooLong,
    /// The peer closed before finishing a line.
    Closed,
    /// No complete line within the time allowed.
    TooSlow,
    Io(io::Error),
}

/// Reads one line, at most [`MAX_LINE`] bytes, within `limit` in total. Bytes after the newline stay unread.
pub fn read_line(stream: &mut UnixStream, limit: Duration) -> Result<String, ReadError> {
    let deadline = Instant::now() + limit;
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ReadError::TooSlow);
        }
        stream.set_read_timeout(Some(left)).map_err(ReadError::Io)?;
        match stream.read(&mut byte) {
            Ok(0) => return Err(ReadError::Closed),
            Ok(_) if byte[0] == b'\n' => {
                return String::from_utf8(line)
                    .map_err(|_| ReadError::Io(io::Error::from(io::ErrorKind::InvalidData)));
            }
            Ok(_) => {
                if line.len() == MAX_LINE {
                    return Err(ReadError::TooLong);
                }
                line.push(byte[0]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(ReadError::TooSlow);
            }
            Err(e) => return Err(ReadError::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn each_verb_parses() {
        assert_eq!(parse("region"), Ok(Request::Region));
        assert_eq!(parse("window\r"), Ok(Request::Window));
        assert_eq!(parse("screen"), Ok(Request::Screen(None)));
        assert_eq!(
            parse("screen DP-1"),
            Ok(Request::Screen(Some("DP-1".into())))
        );
        assert_eq!(parse("  cancel  "), Ok(Request::Cancel));
        assert_eq!(parse("status"), Ok(Request::Status));
        assert_eq!(parse("version"), Ok(Request::Version));
        assert_eq!(parse("quit"), Ok(Request::Quit));
        assert_eq!(parse("quit now"), Err(ParseError::ExtraWords));
    }

    #[test]
    fn hold_takes_a_size_from_one_byte_up_to_the_limit() {
        assert_eq!(parse("hold 1"), Ok(Request::Hold(1)));
        assert_eq!(parse("hold 67108864"), Ok(Request::Hold(64 << 20)));
        assert_eq!(parse("hold 67108865"), Err(ParseError::BadSize));
        for bad in ["hold", "hold 0", "hold -5", "hold ten", "hold 1.5"] {
            assert_eq!(parse(bad), Err(ParseError::BadSize), "{bad}");
        }
        assert_eq!(parse("hold 5 6"), Err(ParseError::ExtraWords));
        assert_eq!(Request::Hold(1234).to_line(), "hold 1234\n");
    }

    #[test]
    fn holdtext_takes_the_same_sizes_as_hold() {
        assert_eq!(parse("holdtext 1"), Ok(Request::HoldText(1)));
        assert_eq!(parse("holdtext 67108864"), Ok(Request::HoldText(64 << 20)));
        assert_eq!(parse("holdtext 67108865"), Err(ParseError::BadSize));
        assert_eq!(parse("holdtext"), Err(ParseError::BadSize));
        assert_eq!(parse("holdtext 5 6"), Err(ParseError::ExtraWords));
        assert_eq!(Request::HoldText(77).to_line(), "holdtext 77\n");
    }

    #[test]
    fn the_one_key_captures_parse_with_and_without_copy() {
        assert_eq!(parse("desktop"), Ok(Request::Desktop { copy: false }));
        assert_eq!(parse("desktop copy"), Ok(Request::Desktop { copy: true }));
        assert_eq!(
            parse("window active"),
            Ok(Request::ActiveWindow { copy: false })
        );
        assert_eq!(
            parse("window active copy"),
            Ok(Request::ActiveWindow { copy: true })
        );
        assert_eq!(parse("desktop paste"), Err(ParseError::Unknown));
        assert_eq!(parse("desktop copy x"), Err(ParseError::ExtraWords));
        assert_eq!(parse("window active copy x"), Err(ParseError::ExtraWords));
        assert_eq!(parse("window now"), Err(ParseError::ExtraWords));
    }

    #[test]
    fn bad_requests_are_named() {
        assert_eq!(parse(""), Err(ParseError::Empty));
        assert_eq!(parse("   "), Err(ParseError::Empty));
        assert_eq!(parse("record"), Err(ParseError::Unknown));
        assert_eq!(parse("Region"), Err(ParseError::Unknown));
        assert_eq!(parse("region now"), Err(ParseError::ExtraWords));
        assert_eq!(parse("screen a b"), Err(ParseError::ExtraWords));
        assert_eq!(parse("screen ../etc"), Err(ParseError::BadName));
        assert_eq!(parse("screen a;b"), Err(ParseError::BadName));
        assert_eq!(
            parse(&format!("screen {}", "x".repeat(65))),
            Err(ParseError::BadName)
        );
        assert_eq!(
            parse(&format!("screen {}", "x".repeat(64))),
            Ok(Request::Screen(Some("x".repeat(64))))
        );
    }

    #[test]
    fn requests_round_trip_through_their_line() {
        for r in [
            Request::Region,
            Request::Window,
            Request::Screen(None),
            Request::Screen(Some("eDP-1".into())),
            Request::Desktop { copy: false },
            Request::Desktop { copy: true },
            Request::ActiveWindow { copy: false },
            Request::ActiveWindow { copy: true },
            Request::Version,
            Request::Cancel,
            Request::Status,
        ] {
            assert_eq!(parse(&r.to_line()), Ok(r));
        }
    }

    #[test]
    fn replies_are_one_line_and_read_back() {
        assert_eq!(Reply::Ok(String::new()).to_line(), "ok\n");
        assert_eq!(Reply::Ok("saved".into()).to_line(), "ok saved\n");
        assert_eq!(Reply::Error("no".into()).to_line(), "error no\n");
        assert_eq!(Reply::Error("a\nb".into()).to_line(), "error a b\n");
        assert_eq!(Reply::from_line("ok\n"), Reply::Ok(String::new()));
        assert_eq!(
            Reply::from_line("ok saved it\n"),
            Reply::Ok("saved it".into())
        );
        assert_eq!(
            Reply::from_line("error busy\n"),
            Reply::Error("busy".into())
        );
        assert!(matches!(Reply::from_line("okay\n"), Reply::Error(_)));
        assert!(matches!(Reply::from_line(""), Reply::Error(_)));
    }

    #[test]
    fn a_line_is_read_up_to_the_newline_only() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        b.write_all(b"status\nextra").unwrap();
        assert_eq!(read_line(&mut a, Duration::from_secs(1)).unwrap(), "status");
        let mut rest = [0u8; 5];
        a.read_exact(&mut rest).unwrap();
        assert_eq!(&rest, b"extra");
    }

    #[test]
    fn an_oversized_line_is_refused_at_the_limit() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        b.write_all(&vec![b'x'; MAX_LINE]).unwrap();
        b.write_all(b"\n").unwrap();
        assert_eq!(
            read_line(&mut a, Duration::from_secs(1)).unwrap().len(),
            MAX_LINE
        );
        let (mut a, mut b) = UnixStream::pair().unwrap();
        b.write_all(&vec![b'x'; MAX_LINE + 1]).unwrap();
        assert!(matches!(
            read_line(&mut a, Duration::from_secs(1)),
            Err(ReadError::TooLong)
        ));
    }

    #[test]
    fn a_peer_that_closes_midway_is_reported() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        b.write_all(b"regi").unwrap();
        drop(b);
        assert!(matches!(
            read_line(&mut a, Duration::from_secs(1)),
            Err(ReadError::Closed)
        ));
    }

    #[test]
    fn silence_times_out() {
        let (mut a, _b) = UnixStream::pair().unwrap();
        let begun = Instant::now();
        assert!(matches!(
            read_line(&mut a, Duration::from_millis(100)),
            Err(ReadError::TooSlow)
        ));
        assert!(begun.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_trickle_cannot_outlast_the_total_time() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        let writer = std::thread::spawn(move || {
            for _ in 0..20 {
                if b.write_all(b"r").is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        });
        let begun = Instant::now();
        assert!(matches!(
            read_line(&mut a, Duration::from_millis(200)),
            Err(ReadError::TooSlow)
        ));
        assert!(begun.elapsed() < Duration::from_millis(600));
        drop(a);
        writer.join().unwrap();
    }

    #[test]
    fn bytes_that_are_not_text_are_an_error() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        b.write_all(&[0xff, 0xfe, b'\n']).unwrap();
        assert!(matches!(
            read_line(&mut a, Duration::from_secs(1)),
            Err(ReadError::Io(_))
        ));
    }
}
