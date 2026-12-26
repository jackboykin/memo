use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;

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
    home.ok(&repo, &["the disk is loud", "--anywhere"]);
    let here = home.ok(&repo, &[]);
    assert!(
        here.contains("one is slow") && here.contains("the disk") && !here.contains("in doubt")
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
        &["a note", "--for", "31d"],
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
