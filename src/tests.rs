use std::fs;
use std::path::PathBuf;

use super::{At, Code, DAY, From, Gone, Held, LONGEST, Store};

const START: i64 = 1_800_000_000;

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

fn swap(a: &mut Store, b: &mut Store) {
    let (from_a, from_b) = (a.held().unwrap(), b.held().unwrap());
    a.merge(&from_b).unwrap();
    b.merge(&from_a).unwrap();
}

#[test]
fn a_note_must_die_within_the_longest_life() {
    let dir = Dir::new("life");
    let s = dir.open(0, START);
    for life in [0, -1, LONGEST + 1, i64::MAX] {
        assert!(s.write("a note", life, &here(), None).is_err(), "{life}");
    }
    assert!(s.write("a note", LONGEST, &here(), None).is_ok());
}

#[test]
fn a_note_is_never_changed() {
    let dir = Dir::new("change");
    let s = dir.open(0, START);
    s.write("a note", DAY, &here(), None).unwrap();
    assert!(s.db.execute("UPDATE note SET dies = dies + 1", []).is_err());
}

#[test]
fn a_fast_clock_cannot_stretch_a_life() {
    let dir = Dir::new("clock");
    let ahead = dir.open(0, START + 5 * DAY);
    let id = ahead
        .write("from the future", LONGEST, &here(), None)
        .unwrap();
    let mut s = dir.open(1, START);
    s.merge(&ahead.held().unwrap()).unwrap();
    s.merge(&Held {
        notes: vec![],
        gone: vec![Gone {
            id,
            dies: START + LONGEST + 1,
        }],
    })
    .unwrap();
    let held = s.held().unwrap();
    assert!(held.notes.is_empty() && held.gone.is_empty());
}

#[test]
fn a_note_dies_on_the_second() {
    let dir = Dir::new("second");
    dir.open(0, START)
        .write("a note", DAY, &here(), None)
        .unwrap();
    assert_eq!(dir.open(0, START + DAY - 1).notes().unwrap().len(), 1);
    assert_eq!(dir.open(0, START + DAY).notes().unwrap().len(), 0);
}

#[test]
fn the_dead_are_not_taken_in() {
    let dir = Dir::new("dead");
    let behind = dir.open(0, START);
    behind.write("a note", DAY, &here(), None).unwrap();
    let id = behind.write("one more", DAY, &here(), None).unwrap();
    behind.drop(&id).unwrap();
    let mut s = dir.open(1, START + DAY);
    s.merge(&behind.held().unwrap()).unwrap();
    let held = s.held().unwrap();
    assert!(held.notes.is_empty() && held.gone.is_empty());
}

#[test]
fn bytes_go_even_while_another_has_the_store_open() {
    let dir = Dir::new("open");
    let other = dir.open(0, START);
    let s = dir.open(0, START);
    let id = s.write("a planted note", DAY, &here(), None).unwrap();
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
        let s = dir.open(0, START);
        let word = format!("planted{n:04}word");
        let text = format!("{word} ").repeat(2 + random.below(if n % 9 == 0 { 900 } else { 12 }));
        let code = Code {
            repo: "r".into(),
            rev: "v".into(),
            at: Some(At {
                path: format!("path/{word}"),
                quote: word.clone(),
            }),
        };
        let life = DAY * (1 + random.below(2) as i64 * 20);
        let id = s.write(&text, life, &here(), Some(&code)).unwrap();
        planted.push((id, word, life));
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
    drop(dir.open(0, START + LONGEST));
    assert!(!dir.holds(b"planted"));
}

/// Three machines write, drop, and now and then swap, each away for days at a
/// time. Once all have swapped they agree, nothing dropped has come back, and
/// a life later nothing is left, not even the ids.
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
                    let life = 1 + random.below(LONGEST as usize) as i64;
                    s.write(&format!("note {n}"), life, &here(), None).unwrap();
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
        let held = all.each_ref().map(|s| s.held().unwrap());
        assert!(held[0] == held[1] && held[1] == held[2], "seed {seed}");
        assert!(held[0].notes.iter().all(|n| !dropped.contains(&n.id)));
        for h in 0..3 {
            let held = dir.open(h, now + LONGEST).held().unwrap();
            assert!(held.notes.is_empty() && held.gone.is_empty());
        }
    }
}
