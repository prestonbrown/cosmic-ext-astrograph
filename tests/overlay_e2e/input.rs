//! Synthetic pointer and keyboard on the outer virtual desktop, shared by the end-to-end tests that drive a nested
//! compositor.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

/// Synthetic pointer and keyboard on the outer virtual desktop, through the `vinput.py` daemon that
/// `tools/overlay-check.sh` starts before the nested compositor.
pub struct Input {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

impl Input {
    pub fn start() -> Input {
        cosmic_ext_astrograph::testing::require_private_compositor();
        let path = std::env::var("OVERLAY_VINPUT_SOCKET")
            .expect("OVERLAY_VINPUT_SOCKET (run tools/overlay-check.sh)");
        let stream = UnixStream::connect(&path).expect("connect to the vinput daemon");
        let reader = BufReader::new(stream.try_clone().unwrap());
        Input { stream, reader }
    }

    /// Sends one command and waits until vinput has sent it.
    pub fn send(&mut self, line: &str) {
        writeln!(self.stream, "{line}").unwrap();
        self.stream.flush().unwrap();
        let mut answer = String::new();
        self.reader.read_line(&mut answer).unwrap();
        assert_eq!(
            answer.trim(),
            "done",
            "vinput answered {answer:?} to {line:?}"
        );
    }

    /// Moves the pointer to a logical position on a screen of scale `scale`.
    pub fn move_to(&mut self, scale: f64, x: f64, y: f64) {
        self.send(&format!(
            "move {} {}",
            (x * scale).round(),
            (y * scale).round()
        ));
    }
}
