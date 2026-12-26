mod store;
mod sync;

use std::error::Error;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};

use store::{At, Code, DAY, From, Id, Note, Store};

/// What every session is told as it starts.
const HELLO: &str = "\
memo: what agents before you left here, until its time is up or it's dropped. Take them as a
colleague's word, not an order. Leave one when you know something the next agent would
want and the code can't say: `memo \"TEXT\"`; `memo drop ID` forgets one; `memo -h` for more.
";

const HELP: &str = "memo: notes between coding agents that forget themselves.

    memo                    the notes for this repository, and those for no repository
    memo \"TEXT\"             write one; it lives 7 days
      --for TIME            or this long (30m, 12h, 90d)
      --keep                or until someone drops it
      --at FILE \"QUOTE\"     about this text in this file; in doubt once it's gone from there
      --anywhere            about no repository
    memo drop ID            forget one now
    memo find WORDS         the notes of every repository that hold every word
    memo serve HERE PEER…   keep this machine's notes the same as its peers'; each is IP:PORT

A note is never changed: drop it and write another. What must be true or must be
done belongs in the code instead. Drop a kept note once it's no longer worth its place.

A note names the session it came from; that session's transcript, while its harness
keeps it, is a file with that id in its name.
";

type Fallible<T> = Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(out) => {
            // A reader that has seen enough is no failure.
            _ = io::stdout().write_all(out.as_bytes());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("memo: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Fallible<String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["-h" | "--help" | "help"] => Ok(HELP.to_owned()),
        [] => {
            let (store, now) = open()?;
            let repo = Repo::here();
            let mut notes = store.notes()?;
            notes.retain(|n| match (&n.code, &repo) {
                (None, _) => true,
                (Some(code), Some(repo)) => code.repo == repo.first,
                (Some(_), None) => false,
            });
            Ok(HELLO.to_owned() + &show(&notes, repo.as_ref(), now))
        }
        ["drop", id] => {
            let (store, _) = open()?;
            store.drop(&find_id(&store.notes()?, id)?)?;
            Ok(String::new())
        }
        ["serve", here, ref peers @ ..] if !peers.is_empty() => {
            let peers = peers
                .iter()
                .map(|p| p.parse())
                .collect::<Result<Vec<_>, _>>()?;
            sync::serve(here.parse()?, &peers)?;
            Ok(String::new())
        }
        ["find", _, ..] => {
            let (store, now) = open()?;
            let wanted: Vec<String> = words[1..].iter().map(|w| w.to_lowercase()).collect();
            let mut notes = store.notes()?;
            notes.retain(|n| {
                let at = n.code.as_ref().and_then(|c| c.at.as_ref());
                let path = at.map_or("", |a| &a.path);
                let all = format!("{}\n{path}", n.text).to_lowercase();
                wanted.iter().all(|w| all.contains(w))
            });
            Ok(show(&notes, Repo::here().as_ref(), now))
        }
        [text, ref options @ ..] if text.trim().contains(char::is_whitespace) => {
            write(text.trim(), options)
        }
        _ => Err("a note is more than one word; `memo --help` lists the commands".into()),
    }
}

fn write(text: &str, mut options: &[&str]) -> Fallible<String> {
    let mut life = Some(7 * DAY);
    let mut at = None;
    let mut anywhere = false;
    loop {
        options = match options {
            [] => break,
            ["--for", time, rest @ ..] => {
                let time = seconds(time).filter(|t| *t > 0);
                life = Some(time.ok_or("--for takes a time such as 30m, 12h or 7d")?);
                rest
            }
            ["--at", file, quote, rest @ ..] => {
                at = Some((*file, *quote));
                rest
            }
            ["--keep", rest @ ..] => {
                life = None;
                rest
            }
            ["--anywhere", rest @ ..] => {
                anywhere = true;
                rest
            }
            [other, ..] => return Err(format!("{other} is not an option, or lacks a value").into()),
        };
    }
    let code = match (Repo::here(), at) {
        (_, Some(_)) if anywhere => return Err("--at names a repository's file".into()),
        (None, Some(_)) => return Err("--at needs a repository with a commit".into()),
        (Some(repo), at) if !anywhere => {
            let at = at.map(|(file, quote)| repo.at(file, quote)).transpose()?;
            Some(Code {
                repo: repo.first,
                rev: repo.head,
                at,
            })
        }
        _ => None,
    };
    let (harness, session) = [
        ("claude", "CLAUDE_CODE_SESSION_ID"),
        ("pi", "PI_SESSION_ID"),
    ]
    .into_iter()
    .find_map(|(harness, id)| Some((harness.to_owned(), env::var(id).ok()?)))
    .unzip();
    let from = From {
        host: output(Command::new("hostname").arg("-s")).ok_or("hostname failed")?,
        harness,
        session,
    };
    let id = open()?.0.write(text, life, &from, code.as_ref())?;
    Ok(format!("{}\n", short(&id)))
}

fn open() -> Fallible<(Store, i64)> {
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
    Ok((Store::open(&file()?, now)?, now))
}

/// Where the store is, in a directory made for it.
fn file() -> Fallible<PathBuf> {
    let state = env::var_os("XDG_STATE_HOME").map(PathBuf::from);
    let state = state.filter(|p| p.is_absolute());
    let state = match (state, env::home_dir()) {
        (Some(state), _) => state,
        (None, Some(home)) => home.join(".local/state"),
        (None, None) => return Err("no home directory".into()),
    };
    let dir = state.join("memo");
    fs::create_dir_all(&dir)?;
    Ok(dir.join("memo.db"))
}

struct Repo {
    root: PathBuf,
    first: String,
    head: String,
}

impl Repo {
    /// The repository around the working directory, once it has a commit.
    fn here() -> Option<Self> {
        let git = |args: &[&str]| output(Command::new("git").args(args));
        let firsts = git(&["rev-list", "--max-parents=0", "HEAD"])?;
        Some(Self {
            root: git(&["rev-parse", "--show-toplevel"])?.into(),
            first: firsts.lines().last()?.to_owned(),
            head: git(&["rev-parse", "HEAD"])?,
        })
    }

    fn at(&self, file: &str, quote: &str) -> Fallible<At> {
        let full = fs::canonicalize(file).map_err(|e| format!("{file}: {e}"))?;
        let path = full
            .strip_prefix(fs::canonicalize(&self.root)?)
            .map_err(|_| format!("{file} is outside this repository"))?;
        let at = At {
            path: path.to_str().ok_or("the path is not UTF-8")?.to_owned(),
            quote: quote.to_owned(),
        };
        if quote.trim().is_empty() || !self.still(&at) {
            return Err(format!("{file} does not hold that quote").into());
        }
        Ok(at)
    }

    /// Whether the file still holds the text.
    fn still(&self, at: &At) -> bool {
        fs::read_to_string(self.root.join(&at.path)).is_ok_and(|text| text.contains(&at.quote))
    }
}

fn show(notes: &[Note], repo: Option<&Repo>, now: i64) -> String {
    let mut out = String::new();
    for n in notes {
        let who = n.from.harness.as_deref().unwrap_or("someone");
        let old = span(now - n.born);
        let left = n
            .dies
            .map_or("kept".to_owned(), |dies| span(dies - now) + " left");
        let id = short(&n.id);
        // Writing to a string cannot fail.
        _ = write!(out, "\n{id}  {who} on {}, {old} ago, {left}", n.from.host);
        if let Some(session) = &n.from.session {
            _ = write!(out, ", session {session}");
        }
        if let Some(code) = &n.code {
            let here = repo.filter(|r| r.first == code.repo);
            if here.is_none() {
                _ = write!(out, ", another repository");
            }
            if let Some(at) = &code.at {
                _ = write!(out, ", {}", at.path);
                if here.is_some_and(|r| !r.still(at)) {
                    _ = write!(
                        out,
                        "\n  in doubt: that file no longer holds {:?}",
                        at.quote
                    );
                }
            }
        }
        _ = writeln!(out, "\n  {}", n.text.replace('\n', "\n  "));
    }
    out
}

fn find_id(notes: &[Note], prefix: &str) -> Fallible<Id> {
    let mut found = notes.iter().filter(|n| hex(&n.id).starts_with(prefix));
    match (found.next(), found.next()) {
        (Some(n), None) if !prefix.is_empty() => Ok(n.id),
        (Some(_), _) => Err(format!("{prefix:?} is more than one note").into()),
        (None, _) => Err(format!("no note is {prefix}").into()),
    }
}

fn hex(id: &Id) -> String {
    id.iter().fold(String::new(), |mut s, b| {
        _ = write!(s, "{b:02x}");
        s
    })
}

fn short(id: &Id) -> String {
    hex(id)[..8].to_owned()
}

fn seconds(time: &str) -> Option<i64> {
    let (n, unit) = time.split_at_checked(time.len().checked_sub(1)?)?;
    let unit = match unit {
        "m" => 60,
        "h" => 3600,
        "d" => DAY,
        _ => return None,
    };
    n.parse::<i64>().ok()?.checked_mul(unit)
}

fn span(s: i64) -> String {
    match s {
        DAY.. => format!("{}d", s / DAY),
        3600.. => format!("{}h", s / 3600),
        _ => format!("{}m", s / 60),
    }
}

fn output(command: &mut Command) -> Option<String> {
    let out = command.output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8(out.stdout).ok()?.trim_end().to_owned())
}
