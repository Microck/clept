//! How Clept talks to its input method (palette/), on macOS.
//!
//! macOS tells only input methods where the text cursor is, without the permission to control the whole
//! Mac. A "palette" is an input method that works beside the user's keyboard layout. Clept's own takes no
//! key. It answers one request for each connection to its socket.

use std::io::{BufReader, Error, ErrorKind};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use crate::picker::{Words, line, send};

/// The bundle identifiers. macOS takes only names with "inputmethod" in them for input methods.
pub const CLEPT: &str = "dev.micr.clept";
pub const PALETTE: &str = "dev.micr.inputmethod.clept";

/// Only the user can open the folder it is in.
pub fn socket() -> PathBuf {
    std::env::temp_dir().join(PALETTE)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Where the text cursor is.
    Where,
    /// Types a text into the program with this bundle identifier, if that is the one with the keyboard.
    Insert { program: String, text: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The program with the keyboard, and its text cursor as AppKit counts: left, bottom, width and height,
    /// from the bottom left corner of the main screen.
    Cursor { program: String, at: [f64; 4] },
    Inserted,
    /// No program can say, or the wrong one has the keyboard.
    No,
}

/// Asks the input method. An error when it does not run or does not answer in time.
pub fn ask(request: &Request, patience: Duration) -> Result<Answer, Error> {
    let mut stream = UnixStream::connect(socket())?;
    stream.set_read_timeout(Some(patience))?;
    request.send(&mut stream)?;
    Answer::receive(stream)
}

impl Request {
    fn send(&self, out: &mut UnixStream) -> Result<(), Error> {
        match self {
            Request::Where => send(out, "where".into(), &[]),
            Request::Insert { program, text } => send(out, format!("insert {program} {}", text.len()), text.as_bytes()),
        }
    }

    pub fn receive(stream: &UnixStream) -> Result<Request, Error> {
        let mut input = BufReader::new(stream);
        let line = line(&mut input)?;
        let mut words = Words(line.split_ascii_whitespace());
        match (words.0.next(), words.0.next()) {
            (Some("where"), None) => Ok(Request::Where),
            (Some("insert"), Some(program)) => Ok(Request::Insert { program: program.to_owned(), text: words.text(&mut input)? }),
            _ => Err(ErrorKind::InvalidData.into()),
        }
    }
}

impl Answer {
    pub fn send(&self, mut stream: &UnixStream) -> Result<(), Error> {
        let line = match self {
            Answer::Cursor { program, at: [left, bottom, width, height] } => format!("cursor {program} {left} {bottom} {width} {height}"),
            Answer::Inserted => "inserted".into(),
            Answer::No => "no".into(),
        };
        send(&mut stream, line, &[])
    }

    fn receive(stream: UnixStream) -> Result<Answer, Error> {
        let line = line(&mut BufReader::new(stream))?;
        let mut words = Words(line.split_ascii_whitespace());
        match (words.0.next(), words.0.next()) {
            (Some("cursor"), Some(program)) => {
                let at = [words.number()?, words.number()?, words.number()?, words.number()?];
                Ok(Answer::Cursor { program: program.to_owned(), at })
            }
            (Some("inserted"), None) => Ok(Answer::Inserted),
            (Some("no"), None) => Ok(Answer::No),
            _ => Err(ErrorKind::InvalidData.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_and_answers_survive_the_socket() {
        let (mut here, there) = UnixStream::pair().unwrap();
        for request in [Request::Where, Request::Insert { program: "com.apple.TextEdit".into(), text: "één\nregel".into() }] {
            request.send(&mut here).unwrap();
            assert_eq!(Request::receive(&there).unwrap(), request);
        }
        let cursor = Answer::Cursor { program: "com.apple.Safari".into(), at: [-12.5, 900.0, 0.0, 17.25] };
        for answer in [cursor, Answer::Inserted, Answer::No] {
            answer.send(&there).unwrap();
            assert_eq!(Answer::receive(here.try_clone().unwrap()).unwrap(), answer);
        }
    }
}
