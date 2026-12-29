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

/// What `memo` says after the usage, which holds example notes of its own.
fn loud(home: &Home, dir: &Path) -> String {
    let out = home.ok(dir, &[]);
    let (_, after) = out.split_once("changing a note\n").unwrap_or_default();
    after.to_owned()
}

#[test]
fn only_loud_lines_are_shown_unasked() {
    let home = Home::new("loud");
    let (repo, out) = (home.repo(), home.0.clone());
    home.ok(&repo, &["the cache is cold\nbecause of planted reasons"]);
    home.ok(
        &repo,
        &["the card is mine\nuntil planted o'clock", "--loud"],
    );
    home.ok(
        &repo,
        &["the disk is loud", "--anywhere", "--keep", "--loud"],
    );
    let here = loud(&home, &repo);
    assert!(here.contains("the card is mine (0m ago, 1d left, more inside)"));
    assert!(here.contains("the disk is loud (0m ago, kept)"));
    assert!(here.contains("1 more filed here"));
    assert!(!here.contains("cache") && !here.contains("planted"));
    let there = loud(&home, &out);
    assert!(there.contains("the disk") && !there.contains("card") && !there.contains("filed"));
}

#[test]
fn what_is_filed_is_found_by_word_and_place() {
    let home = Home::new("find");
    let (repo, out) = (home.repo(), home.0.clone());
    let sub = repo.join("src");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("b.rs"), "").unwrap();
    home.ok(&repo, &["one is slow\nwhen Cold", "--at", "a.rs"]);
    home.ok(&sub, &["two is fast", "--at", "b.rs"]);
    home.ok(&repo, &["both are odd"]);
    let find = |dir: &Path, args: &[&str]| home.ok(dir, &[&["find"], args].concat());
    assert_eq!(find(&repo, &[]).lines().count(), 3);
    assert!(find(&repo, &["COLD", "slow"]).contains("a.rs: one is slow ("));
    assert_eq!(find(&repo, &["cold", "fast"]), "");
    for (dir, at) in [
        (&repo, "src"),
        (&repo, "src/b.rs"),
        (&sub, "."),
        (&sub, "b.rs"),
    ] {
        let found = find(dir, &["--at", at]);
        assert!(
            found.contains("src/b.rs: two") && found.lines().count() == 1,
            "{at}"
        );
    }
    assert_eq!(find(&out, &["slow"]), "");
    assert!(find(&out, &["slow", "--anywhere"]).contains("repo/a.rs: one is slow"));
}

#[test]
fn an_opened_note_says_what_changed_since() {
    let home = Home::new("open");
    let repo = home.repo();
    let id = home.ok(&repo, &["one is slow\nwhen cold", "--at", "a.rs"]);
    let open = || home.ok(&repo, &[id.trim()]);
    assert!(open().contains("when cold") && open().contains("session s"));
    assert!(open().contains("nothing changed here"));
    fs::write(repo.join("other.rs"), "").unwrap();
    assert!(open().contains("nothing changed here"));
    fs::write(repo.join("a.rs"), "fn two() {}\n").unwrap();
    assert!(open().contains("1 deletion"));
}

#[test]
fn a_note_is_changed_in_place() {
    let home = Home::new("change");
    let repo = home.repo();
    let old = home.ok(&repo, &["one is slow", "--at", "a.rs", "--keep"]);
    let new = home.ok(&repo, &[old.trim(), "one is quick"]);
    let all = home.ok(&repo, &["find"]);
    assert!(all.contains("a.rs: one is quick (0m ago, kept)") && all.lines().count() == 1);
    assert!(!home.run(&repo, &[old.trim()]).status.success());
    let new = home.ok(&repo, &[new.trim(), "--loud", "--for", "2h"]);
    assert!(loud(&home, &repo).contains("a.rs: one is quick (0m ago, 2h left)"));
    home.ok(&repo, &[new.trim(), "--quiet", "--anywhere"]);
    assert!(!loud(&home, &repo).contains("quick"));
    assert!(home.ok(&home.0, &["find"]).contains("one is quick"));
}

#[test]
fn a_worktree_shares_the_notes_and_the_name() {
    let home = Home::new("worktree");
    home.ok(&home.repo(), &["one is slow"]);
    let status = Command::new("git")
        .args(["worktree", "add", "-q", "../side"])
        .current_dir(home.repo())
        .status();
    assert!(status.unwrap().success());
    let side = home.0.join("side");
    home.ok(&side, &["two is slow"]);
    assert_eq!(home.ok(&side, &["find"]).lines().count(), 2);
    let all = home.ok(&home.0, &["find", "--anywhere"]);
    assert_eq!(all.matches("repo: ").count(), 2);
}

#[test]
fn a_note_is_read_from_stdin() {
    let home = Home::new("stdin");
    let mut child = Command::new(env!("CARGO_BIN_EXE_memo"))
        .args(["-", "--anywhere"])
        .env("XDG_STATE_HOME", &home.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"run `it` twice\nor $not\n").unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
    assert!(
        home.ok(&home.0, &["find", "$not"])
            .contains("run `it` twice")
    );
}

#[test]
fn what_is_refused_writes_nothing() {
    let home = Home::new("refused");
    let long = "a ".repeat(60);
    for args in [
        &["drpo"][..],
        &["a", "note", "unquoted"],
        &[&long],
        &["a note", "--keep", "7d"],
        &["a note", "--luod"],
        &["a note", "--for", "0d"],
        &["a note", "--for", "soon"],
        &["a note", "--at", "gone.rs"],
        &["a note", "--at"],
        &["a note", "--at", "/etc/hosts"],
        &["a note", "--at", "../../x"],
        &["--loud"],
        &["find", "a", "--loud"],
        &["drop", ""],
        &["drop", "ff"],
    ] {
        assert!(!home.run(&home.repo(), args).status.success(), "{args:?}");
    }
    assert_eq!(home.ok(&home.repo(), &["find", "--anywhere"]), "");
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
