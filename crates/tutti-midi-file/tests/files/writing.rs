//! Writing a file: a writer is given the whole file in one piece; an opened
//! file and a reader are the app's own.

use std::io::Cursor;

use tutti_midi_file::{MidiFile, SmfDivision, StandardMidiFile, WriteError};

use crate::common::{encoded, read_bytes, track};

fn file(tpq: u16) -> StandardMidiFile {
    crate::common::format0(SmfDivision::per_quarter(tpq), track(vec![])).unwrap()
}

#[test]
fn a_write_to_an_opened_file_holds_exactly_the_files_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.mid");
    let f = file(480);
    f.write(std::fs::File::create(&path).unwrap()).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), encoded(&f));
    assert_eq!(
        MidiFile::read(std::fs::File::open(&path).unwrap()).unwrap(),
        MidiFile::Standard(f)
    );
}

/// A file and its bytes read to equal files.
#[test]
fn a_read_from_a_file_equals_a_read_from_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.mid");
    let f = file(240);
    f.write(std::fs::File::create(&path).unwrap()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(
        MidiFile::read(std::fs::File::open(&path).unwrap()).unwrap(),
        MidiFile::read(Cursor::new(bytes)).unwrap()
    );
}

/// What a writer is given reads back as the file.
#[test]
fn a_write_to_a_vec_reads_back_as_the_file() {
    let f = file(192);
    let mut bytes = Vec::new();
    f.write(&mut bytes).unwrap();
    assert!(!bytes.is_empty());
    assert_eq!(read_bytes(bytes).unwrap(), f);
}

/// A writer is appended to, in one piece.
#[test]
fn a_write_to_a_writer_appends_the_whole_file() {
    let f = file(96);
    let mut bytes = b"head".to_vec();
    f.write(&mut bytes).unwrap();
    assert_eq!(&bytes[..4], b"head");
    // The SMF header chunk (SMF 1.0 section 2.1) follows what was there, whole.
    assert_eq!(&bytes[4..8], b"MThd");
    assert_eq!(read_bytes(&bytes[4..]).unwrap(), f);
}

#[test]
fn a_failing_writer_is_a_writer_error() {
    struct Full;
    impl std::io::Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let err = file(96).write(&mut Full).unwrap_err();
    assert!(matches!(err, WriteError::Writer(_)), "{err:?}");
}

#[test]
fn a_failing_reader_is_an_io_error_not_a_parse_error() {
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }
    let err = MidiFile::read(Broken).unwrap_err();
    assert!(matches!(err, tutti_midi_file::ReadError::Io(_)), "{err:?}");
}
