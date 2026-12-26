use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};
use std::{fs, thread};

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("memo-cli-{}-{name}", std::process::id()));
        fs::create_dir_all(home.join("repo")).unwrap();
        let home = Self(home);
        fs::write(home.repo().join("a.rs"), "fn one() {}\nfn two() {}\n").unwrap();
        for args in [
            &["init", "-q"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "x",
            ],
        ] {
            assert!(
                Command::new("git")
                    .args(args)
                    .current_dir(home.repo())
                    .status()
                    .unwrap()
                    .success()
            );
        }
        home
    }

    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }

    fn run(&self, dir: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_memo"))
            .args(args)
            .current_dir(dir)
            .env("XDG_STATE_HOME", &self.0)
            .env("CLAUDE_CODE_SESSION_ID", "s")
            .output()
            .unwrap()
    }

    fn ok(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.run(dir, args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn a_note_is_shown_where_it_belongs_and_doubted_when_its_code_goes() {
    let home = Home::new("belongs");
    let (repo, out) = (home.repo(), home.0.clone());
    home.ok(
        &repo,
        &["one is slow when cold", "--at", "a.rs", "fn one()"],
    );
    home.ok(&repo, &["the disk is loud", "--anywhere", "--keep"]);
    let here = home.ok(&repo, &[]);
    assert!(
        here.contains("one is slow")
            && here.contains("the disk")
            && !here.contains("in doubt")
            && here.contains("ago, kept")
    );
    let there = home.ok(&out, &[]);
    assert!(!there.contains("one is slow") && there.contains("the disk"));
    assert!(
        home.ok(&out, &["find", "SLOW", "a.rs"])
            .contains("another repository")
    );

    fs::write(repo.join("a.rs"), "fn two() {}\n").unwrap();
    assert!(home.ok(&repo, &[]).contains("in doubt"));
}

#[test]
fn what_is_refused_writes_nothing() {
    let home = Home::new("refused");
    for args in [
        &["drpo"][..],
        &["a note", "--keep", "7d"],
        &["a note", "--for", "0d"],
        &["a note", "--for", "soon"],
        &["a note", "--at", "a.rs", "fn three()"],
        &["a note", "--at", "a.rs"],
        &["a note", "--at", "/etc/hosts", "localhost"],
        &["drop", ""],
        &["drop", "ff"],
    ] {
        assert!(!home.run(&home.repo(), args).status.success(), "{args:?}");
    }
    assert_eq!(home.ok(&home.repo(), &["find", "a"]), "");
}

#[test]
fn many_write_at_once() {
    let home = Home::new("many");
    let repo = home.repo();
    thread::scope(|s| {
        for t in 0..8 {
            let (home, repo) = (&home, &repo);
            s.spawn(move || {
                for n in 0..12 {
                    let id = home.ok(repo, &[&format!("planted {t} {n}")]);
                    if n % 2 == 0 {
                        home.ok(repo, &["drop", id.trim()]);
                    }
                }
            });
        }
    });
    assert_eq!(
        home.ok(&repo, &["find", "planted"])
            .matches("planted")
            .count(),
        48
    );
}

struct Serving(Child);

impl Serving {
    fn new(home: &Home, here: &str, peer: &str) -> Self {
        Self(
            Command::new(env!("CARGO_BIN_EXE_memo"))
                .args(["serve", here, peer])
                .env("XDG_STATE_HOME", &home.0)
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

fn free() -> String {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    taken.local_addr().unwrap().to_string()
}

fn soon(what: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if what() {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}

#[test]
fn peers_share_notes_and_forgetting() {
    let (a, b) = (Home::new("peer-a"), Home::new("peer-b"));
    let (at_a, at_b) = (free(), free());
    let sees = |home: &Home, word| home.ok(&home.0, &["find", word]).contains(word);
    let early = a.ok(&a.0, &["written before either was up"]);
    let _a = Serving::new(&a, &at_a, &at_b);
    let _b = Serving::new(&b, &at_b, &at_a);
    assert!(soon(|| sees(&b, "before")));
    b.ok(&b.0, &["written on the other"]);
    assert!(soon(|| sees(&a, "other")));
    b.ok(&b.0, &["drop", early.trim()]);
    assert!(soon(|| !sees(&a, "before")));

    // Once both agree, neither writes: each would set the other off for ever.
    let changed = || {
        [&a, &b].map(|h| {
            fs::metadata(h.0.join("memo/memo.db"))
                .unwrap()
                .modified()
                .unwrap()
        })
    };
    thread::sleep(Duration::from_secs(3));
    let settled = changed();
    thread::sleep(Duration::from_secs(3));
    assert_eq!(changed(), settled);
}

#[test]
fn a_stranger_gets_nothing() {
    let home = Home::new("stranger");
    home.ok(&home.0, &["a secret note"]);
    let here = free();
    let _serving = Serving::new(&home, &here, "192.0.2.1:9");
    assert!(soon(|| TcpStream::connect(&here).is_ok()));
    let mut stream = TcpStream::connect(&here).unwrap();
    let own = Home::new("stranger-own");
    own.ok(&own.0, &["a planted note"]);
    let store = fs::read(own.0.join("memo/memo.db")).unwrap();
    stream.write_all(&(store.len() as u32).to_be_bytes()).ok();
    stream.write_all(&store).ok();
    let mut got = Vec::new();
    stream.read_to_end(&mut got).ok();
    assert!(got.is_empty());
    assert!(!home.ok(&home.0, &["find", "note"]).contains("planted"));
}
