use std::fs;
use std::path::PathBuf;

use rusqlite::Connection;

use super::{Code, DAY, From, Id, LOUD, Note, Store};

const START: i64 = 1_800_000_000;
const MONTH: i64 = 30 * DAY;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("memo-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn open(&self, host: usize, now: i64) -> Store {
        Store::open(&self.0.join(format!("{host}.db")), now).unwrap()
    }

    /// Whether any file here holds these bytes.
    fn holds(&self, bytes: &[u8]) -> bool {
        fs::read_dir(&self.0).unwrap().any(|f| {
            let file = fs::read(f.unwrap().path()).unwrap();
            file.windows(bytes.len()).any(|w| w == bytes)
        })
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn here() -> From {
    From {
        host: "a".into(),
        harness: Some("claude".into()),
        session: None,
    }
}

fn note(s: &Store, text: &str, life: Option<i64>) -> Note {
    Note {
        id: s.id().unwrap(),
        text: text.into(),
        loud: false,
        born: s.now,
        dies: life.map(|life| s.now + life),
        from: here(),
        code: None,
    }
}

fn write(s: &mut Store, text: &str, life: Option<i64>) -> Id {
    let note = note(s, text, life);
    assert!(s.write(&note, None).unwrap());
    note.id
}

fn held(s: &Store) -> (Vec<Note>, Vec<Id>) {
    let mut gone = s.db.prepare("SELECT id FROM gone ORDER BY id").unwrap();
    let gone = gone.query_map([], |r| r.get(0)).unwrap();
    (s.notes().unwrap(), gone.map(Result::unwrap).collect())
}

fn is_empty(s: &Store) -> bool {
    held(s) == (vec![], vec![])
}

fn swap(a: &mut Store, b: &mut Store) {
    let (from_a, from_b) = (a.bytes().unwrap(), b.bytes().unwrap());
    a.merge(&from_b).unwrap();
    b.merge(&from_a).unwrap();
}

#[test]
fn a_life_does_not_end_before_it_starts() {
    let dir = Dir::new("life");
    let mut s = dir.open(0, START);
    for life in [0, -1] {
        let note = note(&s, "a note", Some(life));
        assert!(s.write(&note, None).is_err());
    }
}

#[test]
fn a_kept_note_stays_until_dropped_everywhere_and_for_good() {
    let dir = Dir::new("kept");
    let (mut a, mut b) = (dir.open(0, START), dir.open(1, START));
    let id = write(&mut a, "a planted note", None);
    swap(&mut a, &mut b);
    let century = 100 * 365 * DAY;
    let (a, b) = (dir.open(0, START + century), dir.open(1, START + century));
    assert_eq!((a.notes().unwrap().len(), b.notes().unwrap().len()), (1, 1));
    a.drop(&id).unwrap();
    let (mut a, mut b) = (
        dir.open(0, START + 2 * century),
        dir.open(1, START + 2 * century),
    );
    swap(&mut a, &mut b);
    assert!(a.notes().unwrap().is_empty() && b.notes().unwrap().is_empty());
    assert!(!dir.holds(b"planted"));
}

#[test]
fn a_note_is_never_changed() {
    let dir = Dir::new("change");
    let mut s = dir.open(0, START);
    write(&mut s, "a note", Some(DAY));
    assert!(s.db.execute("UPDATE note SET dies = dies + 1", []).is_err());
}

#[test]
fn what_is_not_born_yet_waits() {
    let dir = Dir::new("clock");
    let mut ahead = dir.open(0, START + DAY);
    write(&mut ahead, "from the future", None);
    for (now, seen) in [(START, 0), (START + DAY, 1)] {
        let mut s = dir.open(1, now);
        s.merge(&ahead.bytes().unwrap()).unwrap();
        assert_eq!(s.notes().unwrap().len(), seen);
    }
}

#[test]
fn what_is_not_a_store_is_refused_and_changes_nothing() {
    let dir = Dir::new("not");
    let mut s = dir.open(0, START);
    write(&mut s, "a note", Some(DAY));
    let mut other = dir.open(1, START);
    write(&mut other, "another note", Some(DAY));
    other.db.pragma_update(None, "user_version", 9).unwrap();
    let newer = other.bytes().unwrap();
    assert!(Store::open(&dir.0.join("1.db"), START).is_err());
    for bytes in [
        &b""[..],
        b"not a database",
        &newer,
        &newer[..newer.len() / 2],
    ] {
        assert!(s.merge(bytes).is_err());
        assert_eq!(s.notes().unwrap().len(), 1);
    }
    write(&mut s, "still works", Some(DAY));
}

#[test]
fn a_note_dies_on_the_second() {
    let dir = Dir::new("second");
    write(&mut dir.open(0, START), "a note", Some(DAY));
    assert_eq!(dir.open(0, START + DAY - 1).notes().unwrap().len(), 1);
    assert_eq!(dir.open(0, START + DAY).notes().unwrap().len(), 0);
}

#[test]
fn the_dead_are_not_taken_in() {
    let dir = Dir::new("dead");
    let mut behind = dir.open(0, START);
    write(&mut behind, "a note", Some(DAY));
    let id = write(&mut behind, "one more", Some(DAY));
    behind.drop(&id).unwrap();
    let mut s = dir.open(1, START + DAY);
    s.merge(&behind.bytes().unwrap()).unwrap();
    assert!(is_empty(&s));
}

#[test]
fn bytes_go_even_while_another_has_the_store_open() {
    let dir = Dir::new("open");
    let other = dir.open(0, START);
    let mut s = dir.open(0, START);
    let id = write(&mut s, "a planted note", Some(DAY));
    assert_eq!(other.notes().unwrap().len(), 1);
    assert!(dir.holds(b"planted"));
    s.drop(&id).unwrap();
    assert!(!dir.holds(b"planted"));
}

/// Notes of every size, among neighbours that stay, dropped or left to die in
/// a random order: their bytes are in no file afterwards.
#[test]
fn a_forgotten_note_leaves_no_bytes() {
    let dir = Dir::new("bytes");
    let mut random = Random(7);
    let mut planted = Vec::new();
    for n in 0..600 {
        let mut s = dir.open(0, START);
        let word = format!("planted{n:04}word");
        let text = format!("{word} ").repeat(2 + random.below(if n % 9 == 0 { 900 } else { 12 }));
        let code = Code {
            repo: "r".into(),
            name: word.clone(),
            rev: "v".into(),
            path: Some(format!("path/{word}")),
        };
        let life = DAY * (1 + random.below(2) as i64 * 20);
        let mut note = note(&s, &text, Some(life));
        note.code = Some(code);
        s.write(&note, None).unwrap();
        planted.push((note.id, word, life));
    }
    assert!(planted.iter().all(|(_, w, _)| dir.holds(w.as_bytes())));

    let mut dropped = Vec::new();
    for _ in 0..200 {
        let (id, word, _) = planted.swap_remove(random.below(planted.len()));
        assert!(dir.open(0, START).drop(&id).unwrap());
        dropped.push(word);
    }
    for word in &dropped {
        assert!(!dir.holds(word.as_bytes()), "{word} was dropped");
    }
    drop(dir.open(0, START + 2 * DAY));
    for (_, word, life) in &planted {
        assert_eq!(dir.holds(word.as_bytes()), *life > 2 * DAY, "{word}");
    }
    drop(dir.open(0, START + MONTH));
    assert!(!dir.holds(b"planted"));
}

/// Three machines write, drop, and now and then swap, each away for days at a
/// time. Once all have swapped they agree, nothing dropped has come back, and
/// a life later only what was kept is left, or the ids of it.
#[test]
fn machines_agree_and_then_forget() {
    for seed in 1..=60 {
        let dir = Dir::new(&format!("agree{seed}"));
        let mut random = Random(seed * 0x9E37_79B9);
        let mut now = START;
        let mut dropped = Vec::new();
        for n in 0..120 {
            now += random.below(DAY as usize) as i64;
            let host = random.below(3);
            let mut s = dir.open(host, now);
            match random.below(5) {
                0 | 1 => {
                    let life = 1 + random.below(MONTH as usize) as i64;
                    let life = (random.below(4) != 0).then_some(life);
                    write(&mut s, &format!("note {n}"), life);
                }
                2 => {
                    let notes = s.notes().unwrap();
                    if !notes.is_empty() {
                        let id = notes[random.below(notes.len())].id;
                        assert!(s.drop(&id).unwrap());
                        dropped.push(id);
                    }
                }
                _ => swap(&mut s, &mut dir.open((host + 1) % 3, now)),
            }
        }
        let mut all = [0, 1, 2].map(|h| dir.open(h, now));
        for (a, b) in [(0, 1), (1, 2), (0, 1)] {
            let [x, y] = all.get_disjoint_mut([a, b]).unwrap();
            swap(x, y);
        }
        let held = all.each_ref().map(held);
        assert!(held[0] == held[1] && held[1] == held[2], "seed {seed}");
        assert!(held[0].0.iter().all(|n| !dropped.contains(&n.id)));
        for h in 0..3 {
            let s = dir.open(h, now + MONTH);
            assert!(s.notes().unwrap().iter().all(|n| n.dies.is_none()));
            let mut gone =
                s.db.prepare("SELECT 1 FROM gone WHERE dies IS NOT NULL")
                    .unwrap();
            assert!(!gone.exists([]).unwrap());
        }
    }
}

#[test]
fn a_place_holds_only_so_many_lasting_loud_notes() {
    let dir = Dir::new("loud");
    let mut s = dir.open(0, START);
    let loud = |s: &Store, life, repo: Option<&str>| Note {
        loud: true,
        code: repo.map(|repo| Code {
            repo: repo.into(),
            name: repo.into(),
            rev: "v".into(),
            path: None,
        }),
        ..note(s, "a note", life)
    };
    let first = loud(&s, None, Some("r"));
    assert!(s.write(&first, None).unwrap());
    for _ in 1..LOUD {
        let n = loud(&s, Some(2 * DAY), Some("r"));
        assert!(s.write(&n, None).unwrap());
    }
    let more = loud(&s, None, Some("r"));
    assert!(!s.write(&more, None).unwrap());
    for n in [
        loud(&s, Some(DAY), Some("r")),
        loud(&s, None, None),
        loud(&s, None, Some("other")),
        note(&s, "quiet one", None),
    ] {
        assert!(s.write(&n, None).unwrap());
    }
    assert!(s.write(&more, Some(&first.id)).unwrap());
    assert!(!s.notes().unwrap().contains(&first));
}

#[test]
fn a_refused_change_leaves_the_old_note() {
    let dir = Dir::new("refused");
    let mut s = dir.open(0, START);
    for _ in 0..LOUD {
        let n = Note {
            loud: true,
            ..note(&s, "a note", None)
        };
        s.write(&n, None).unwrap();
    }
    let quiet = write(&mut s, "quiet one", None);
    let n = Note {
        loud: true,
        ..note(&s, "quiet one", None)
    };
    assert!(!s.write(&n, Some(&quiet)).unwrap());
    assert!(s.notes().unwrap().iter().any(|n| n.id == quiet));
}

/// Two machines that each bring the same old store up to date still agree.
#[test]
fn an_old_store_is_brought_along() {
    let dir = Dir::new("old");
    for host in 0..2 {
        let db = Connection::open(dir.0.join(format!("{host}.db"))).unwrap();
        db.execute_batch(
            "CREATE TABLE note (id BLOB PRIMARY KEY, text TEXT, born INTEGER, dies INTEGER,
               host TEXT, harness TEXT, session TEXT, repo TEXT, rev TEXT, path TEXT, quote TEXT)
               STRICT, WITHOUT ROWID;
             CREATE TABLE gone (id BLOB PRIMARY KEY, dies INTEGER) STRICT, WITHOUT ROWID;
             CREATE TRIGGER forget AFTER INSERT ON gone
             BEGIN DELETE FROM note WHERE id = NEW.id; END;
             INSERT INTO note VALUES
               (zeroblob(16), 'an old note', 1, NULL, 'a', 'claude', 's',
                '0123456789abcdef', 'v', 'a.rs', 'fn one');
             INSERT INTO gone VALUES (randomblob(16), NULL);
             PRAGMA user_version = 1;",
        )
        .unwrap();
    }
    let (mut a, mut b) = (dir.open(0, START), dir.open(1, START));
    swap(&mut a, &mut b);
    assert_eq!(held(&a), held(&b));
    let (notes, gone) = held(&dir.open(0, START));
    assert_eq!(gone.len(), 2);
    let code = notes[0].code.as_ref().unwrap();
    assert!(!notes[0].loud && notes[0].text == "an old note" && code.name == "01234567");
    assert_eq!(code.path.as_deref(), Some("a.rs"));
}
