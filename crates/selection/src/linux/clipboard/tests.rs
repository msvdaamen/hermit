use std::cell::{Cell, RefCell};
use std::io::{PipeReader, Read as _, Write as _};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::executor::block_on;

use super::{Backend, Entry, HINT_TYPE, Held, holds, read_until, save, worth_keeping, write_until};

/// A clipboard with contents of another app.
#[derive(Default)]
struct Fake {
    formats: Vec<(&'static str, Vec<u8>)>,
    own: RefCell<Option<Arc<Entry>>>,
    /// The types that were asked for.
    read: RefCell<Vec<String>>,
    changes: Cell<u64>,
    /// Whether something else is copied while it is read.
    changes_on_read: bool,
}

impl Fake {
    fn new(formats: &[(&'static str, &str)]) -> Self {
        Self {
            formats: formats
                .iter()
                .map(|(name, contents)| (*name, contents.as_bytes().to_vec()))
                .collect(),
            ..Self::default()
        }
    }
}

impl Backend for Fake {
    async fn held(&self) -> anyhow::Result<(Held, u64)> {
        let types: Vec<String> = self
            .formats
            .iter()
            .map(|(name, _)| (*name).into())
            .collect();
        let held = match self.own.borrow().clone() {
            Some(own) => Held::Own(own),
            None if types.is_empty() => Held::Nothing,
            None => Held::Other(types),
        };
        Ok((held, self.changes.get()))
    }

    async fn receive(&self, name: &str) -> anyhow::Result<PipeReader> {
        self.read.borrow_mut().push(name.to_owned());
        if self.changes_on_read {
            self.changes.set(self.changes.get() + 1);
        }
        let (reader, mut writer) = std::io::pipe()?;
        let (_, contents) = self
            .formats
            .iter()
            .find(|(format, _)| *format == name)
            .expect("only what is offered is asked for");
        writer.write_all(contents)?;
        Ok(reader)
    }

    async fn set(&self, entry: Option<Arc<Entry>>) -> anyhow::Result<()> {
        *self.own.borrow_mut() = entry;
        Ok(())
    }
}

fn saved(fake: &Fake) -> Option<Vec<(String, String)>> {
    let entry = block_on(save(fake))?;
    let text = |(name, contents): &(String, Vec<u8>)| {
        (name.clone(), String::from_utf8(contents.clone()).unwrap())
    };
    Some(entry.formats.iter().map(text).collect())
}

#[test]
fn contents_are_kept_in_every_type() {
    let formats = [
        ("text/html", "<b>a</b>"),
        ("text/plain", "a"),
        ("application/x-some-app", "\0"),
    ];
    let kept = formats.map(|(name, contents)| (name.to_owned(), contents.to_owned()));
    assert_eq!(saved(&Fake::new(&formats)), Some(kept.to_vec()));
}

#[test]
fn an_empty_clipboard_is_emptied_again() {
    assert_eq!(saved(&Fake::new(&[])), None);
}

#[test]
fn a_secret_is_neither_read_nor_kept() {
    let fake = Fake::new(&[("text/plain", "hunter2"), (HINT_TYPE, "secret")]);
    assert_eq!(saved(&fake), None);
    assert_eq!(*fake.read.borrow(), [HINT_TYPE]);
    // It can also say that there is no secret.
    let fake = Fake::new(&[("text/plain", "a"), (HINT_TYPE, "")]);
    assert_eq!(saved(&fake).unwrap().len(), 2);
}

#[test]
fn contents_that_change_while_they_are_read_are_not_kept() {
    let fake = Fake {
        changes_on_read: true,
        ..Fake::new(&[("text/plain", "a")])
    };
    assert_eq!(saved(&fake), None);
}

#[test]
fn what_hermit_put_there_is_kept_as_it_is() {
    let fake = Fake::new(&[]);
    let entry = Entry::text("a");
    block_on(fake.set(Some(entry.clone()))).unwrap();
    assert!(Arc::ptr_eq(&block_on(save(&fake)).unwrap(), &entry));
    assert!(block_on(holds(&fake, &entry)));
    // The same text, but copied anew.
    assert!(!block_on(holds(&fake, &Entry::text("a"))));
}

#[test]
fn only_what_adds_something_is_read() {
    let keep = |types: &[&str]| -> Vec<String> {
        let types: Vec<String> = types.iter().map(|name| (*name).to_owned()).collect();
        worth_keeping(&types).map(str::to_owned).collect()
    };
    assert_eq!(
        keep(&[
            "image/bmp",
            "image/png",
            "image/gif",
            "TARGETS",
            "text/html"
        ]),
        ["image/png", "image/gif", "text/html"]
    );
    // Without a PNG, there is no telling which has it all.
    assert_eq!(keep(&["image/jpeg", "image/bmp"]).len(), 2);
}

#[test]
fn passing_text_is_marked_and_tells_when_it_is_read() {
    let (entry, mut reads) = Entry::temporary("the");
    assert!(entry.types().any(|name| name == HINT_TYPE));
    assert!(!Entry::text("the").types().any(|name| name == HINT_TYPE));

    let read = |name: &str| {
        let (mut reader, writer) = std::io::pipe().unwrap();
        entry.hand_over(name, writer.into()).unwrap();
        let mut contents = String::new();
        reader.read_to_string(&mut contents).unwrap();
        contents
    };
    // Clipboard managers read this one to know what not to read.
    assert_eq!(read(HINT_TYPE), "secret");
    assert!(reads.try_recv().is_err());
    let before = Instant::now();
    assert_eq!(read("UTF8_STRING"), "the");
    assert!(block_on(reads.next()).unwrap() >= before);
}

#[test]
fn contents_longer_than_a_pipe_holds_arrive_whole() {
    let (reader, writer) = std::io::pipe().unwrap();
    let contents = b"0123456789".repeat(50_000);
    let written = contents.clone();
    let deadline = Instant::now() + Duration::from_secs(10);
    let app = thread::spawn(move || write_until(writer, &written, deadline));

    let read = read_until(reader, deadline, contents.len()).unwrap();
    app.join().unwrap().unwrap();
    assert_eq!(read, contents);
}

#[test]
fn an_app_that_never_finishes_is_given_up_on() {
    // Writing some and then nothing must not start the wait over.
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(b"some").unwrap();
    let started = Instant::now();
    assert!(read_until(reader, started + Duration::from_millis(50), 100).is_err());
    assert!(started.elapsed() >= Duration::from_millis(50));

    // Nor may one that never reads keep a thread.
    let (_reader, writer) = std::io::pipe().unwrap();
    let deadline = Instant::now() + Duration::from_millis(50);
    assert!(write_until(writer, &[0; 1_000_000], deadline).is_err());
}

#[test]
fn more_than_can_be_kept_is_not_read_on() {
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(&[0; 101]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    assert!(read_until(reader, deadline, 100).is_err());
}
