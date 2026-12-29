mod store;
mod sync;

use std::error::Error;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};

use store::{Code, DAY, From, Id, LOUD, Note, Store};

/// How long a first line may be.
const LINE: usize = 100;

/// What every session is told as it starts.
const HELLO: &str = "\
memo: notes from other agents, and a message board for those at work now. Loud notes for
this place are listed below by their first line. A line only points: open a note before you
rely on it, since the code may have moved on.

    memo                   this again; look before you touch what others may be using
    memo ID                a whole note, and what changed in its place since
    memo find [WORDS]      the first lines of all that is filed here
    memo \"LINE\"            file what the next agent would want and the code can't say
    memo \"LINE\" --loud     tell whoever comes here today, such as \"card in use until 15:00\"
    memo drop ID           when it is over, or wrong
    memo -h                bodies, places, lifetimes, changing a note
";

const HELP: &str = "memo: notes between coding agents that forget themselves.

    memo                   how to use it, and the loud notes for here
    memo ID                a whole note, and what changed in its place since
    memo find [WORDS]      the notes here that hold every word
    memo TEXT              write one
    memo ID [TEXT]         change one: its text, or only what the options say
    memo drop ID           forget one now
    memo serve HERE PEER…  keep this machine's notes the same as its peers'; each is IP:PORT

TEXT is a line of up to 100 characters that stands alone, then any lines of detail.
As - it is read from stdin, which spares the quoting: memo - <<'EOF'

    --loud, --quiet        shown to every session that starts here, or only when looked for
    --for TIME, --keep     lives this long (30m, 12h, 90d), or until dropped
                           otherwise a loud note lives a day and a quiet one 90
    --at PATH              about this file or directory; with find, only what is filed there
    --anywhere             about no repository; with find, in every repository

Be loud when someone would be hurt by not knowing to ask. A place holds 5 loud notes that
outlast a day. What must be true or must be done belongs in the code instead.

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
    if matches!(args, [a] if ["-h", "--help", "help"].contains(&a.as_str())) {
        return Ok(HELP.to_owned());
    }
    let (words, options) = parse(args)?;
    let plain = options == Options::default();
    match words[..] {
        [] if plain => {
            let (store, now) = open()?;
            let repo = Repo::here();
            let mut notes = store.notes()?;
            notes.retain(|n| is_here(n, repo.as_ref()));
            let (loud, filed): (Vec<_>, Vec<_>) = notes.into_iter().partition(|n| n.loud);
            let mut out = HELLO.to_owned();
            if !loud.is_empty() {
                out += "\n";
                out += &list(&loud, repo.as_ref(), now);
            }
            if !filed.is_empty() {
                let more = if loud.is_empty() { "" } else { " more" };
                _ = writeln!(out, "\n{}{more} filed here: memo find", filed.len());
            }
            Ok(out)
        }
        ["drop", id] if plain => {
            let (store, _) = open()?;
            store.drop(&pick(store.notes()?, id)?.id)?;
            Ok(String::new())
        }
        ["serve", here, ref peers @ ..] if plain && !peers.is_empty() => {
            let peers = peers
                .iter()
                .map(|p| p.parse())
                .collect::<Result<Vec<_>, _>>()?;
            sync::serve(here.parse()?, &peers)?;
            Ok(String::new())
        }
        ["find", ref wanted @ ..] => find(wanted, &options),
        [id] if plain && is_word(id) => {
            let (store, now) = open()?;
            let note = pick(store.notes()?, id)?;
            Ok(whole(&note, Repo::here().as_ref(), now))
        }
        [id] if is_word(id) => change(id, None, &options),
        [text] => write(&content(text)?, &options),
        [id, text] if is_word(id) => change(id, Some(content(text)?), &options),
        _ => Err(
            "that is no command; `memo -h` lists them, and a note's text is one argument".into(),
        ),
    }
}

/// Whether this can only name a note, as a note's text is more than a word.
fn is_word(s: &str) -> bool {
    s != "-" && !s.trim().contains(char::is_whitespace)
}

#[derive(Debug, Default, PartialEq)]
struct Options<'a> {
    loud: Option<bool>,
    life: Option<Life>,
    place: Option<Place<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Life {
    For(i64),
    Kept,
}

impl Life {
    fn end(self, now: i64) -> Option<i64> {
        match self {
            Self::For(life) => Some(now.saturating_add(life)),
            Self::Kept => None,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Place<'a> {
    Anywhere,
    At(&'a str),
}

/// Options may stand anywhere among the words.
fn parse(args: &[String]) -> Fallible<(Vec<&str>, Options<'_>)> {
    let (mut words, mut options) = (Vec::new(), Options::default());
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--loud" => options.loud = Some(true),
            "--quiet" => options.loud = Some(false),
            "--keep" => options.life = Some(Life::Kept),
            "--for" => {
                let life = args.next().and_then(seconds).filter(|t| *t > 0);
                options.life = Some(Life::For(
                    life.ok_or("--for takes a time such as 30m, 12h or 7d")?,
                ));
            }
            "--anywhere" => options.place = Some(Place::Anywhere),
            "--at" => {
                options.place = Some(Place::At(args.next().ok_or("--at takes a path")?));
            }
            _ if arg.starts_with("--") && is_word(arg) => {
                return Err(format!("{arg} is not an option").into());
            }
            _ => words.push(arg),
        }
    }
    Ok((words, options))
}

fn content(text: &str) -> Fallible<String> {
    let text = match text {
        "-" => io::read_to_string(io::stdin())?,
        _ => text.to_owned(),
    };
    let text = text.trim();
    if is_word(text) {
        return Err("a note is more than one word".into());
    }
    let line = first_line(text).chars().count();
    if line > LINE {
        return Err(format!(
            "the first line is {line} characters; keep it to {LINE} and put the rest on lines below it"
        )
        .into());
    }
    Ok(text.to_owned())
}

fn write(text: &str, options: &Options<'_>) -> Fallible<String> {
    let repo = Repo::here();
    let code = match &options.place {
        Some(place) => place_code(place, repo.as_ref())?,
        None => repo.map(|r| r.code(None)),
    };
    let loud = options.loud.unwrap_or(false);
    let life = Life::For(if loud { DAY } else { 90 * DAY });
    let (mut store, now) = open()?;
    let note = Note {
        id: store.id()?,
        text: text.to_owned(),
        loud,
        born: now,
        dies: options.life.unwrap_or(life).end(now),
        from: from()?,
        code,
    };
    save(&mut store, &note, None)
}

/// A new text is known to be true now; anything else says nothing about that,
/// so the note keeps its age and author.
fn change(id: &str, text: Option<String>, options: &Options<'_>) -> Fallible<String> {
    let repo = Repo::here();
    let (mut store, now) = open()?;
    let old = pick(store.notes()?, id)?;
    let mut note = Note {
        id: store.id()?,
        ..old.clone()
    };
    if let Some(text) = text {
        note.text = text;
        note.born = now;
        note.from = from()?;
        if let (Some(code), Some(repo)) = (&mut note.code, &repo)
            && code.repo == repo.first
        {
            *code = repo.code(code.path.take());
        }
    }
    if let Some(place) = &options.place {
        note.code = place_code(place, repo.as_ref())?;
    }
    if let Some(loud) = options.loud {
        note.loud = loud;
    }
    if let Some(life) = options.life {
        note.dies = life.end(now);
    }
    save(&mut store, &note, Some(&old.id))
}

fn save(store: &mut Store, note: &Note, old: Option<&Id>) -> Fallible<String> {
    if store.write(note, old)? {
        return Ok(format!("{}\n", short(&note.id)));
    }
    Err(format!(
        "{LOUD} loud notes here already outlast a day; `memo` lists them. Drop one, make one \
         --quiet, or let this one live a day"
    )
    .into())
}

fn place_code(place: &Place<'_>, repo: Option<&Repo>) -> Fallible<Option<Code>> {
    let Place::At(path) = place else {
        return Ok(None);
    };
    let repo = repo.ok_or("--at needs a repository with a commit")?;
    let path = repo.path(path)?;
    if !repo.root.join(&path).exists() {
        return Err(format!("{path} does not exist").into());
    }
    Ok(Some(repo.code(Some(path).filter(|p| !p.is_empty()))))
}

fn from() -> Fallible<From> {
    let (harness, session) = [
        ("claude", "CLAUDE_CODE_SESSION_ID"),
        ("pi", "PI_SESSION_ID"),
    ]
    .into_iter()
    .find_map(|(harness, id)| Some((harness.to_owned(), env::var(id).ok()?)))
    .unzip();
    Ok(From {
        host: output(Command::new("hostname").arg("-s")).ok_or("hostname failed")?,
        harness,
        session,
    })
}

fn find(wanted: &[&str], options: &Options<'_>) -> Fallible<String> {
    if options.loud.is_some() || options.life.is_some() {
        return Err("find takes only --at PATH or --anywhere".into());
    }
    let repo = Repo::here();
    let under = match (&options.place, &repo) {
        (Some(Place::At(path)), Some(repo)) => Some(repo.path(path)?),
        (Some(Place::At(_)), None) => return Err("--at needs a repository with a commit".into()),
        _ => None,
    };
    let anywhere = options.place == Some(Place::Anywhere);
    let wanted: Vec<String> = wanted.iter().map(|w| w.to_lowercase()).collect();
    let (store, now) = open()?;
    let mut notes = store.notes()?;
    notes.retain(|n| {
        let path = n.code.as_ref().and_then(|c| c.path.as_deref());
        let near = under.as_ref().is_none_or(|under| {
            path.is_some_and(|p| Path::new(p).starts_with(under) || Path::new(under).starts_with(p))
        });
        let all = format!("{}{}", label(n, None), n.text).to_lowercase();
        (anywhere || is_here(n, repo.as_ref())) && near && wanted.iter().all(|w| all.contains(w))
    });
    Ok(list(&notes, repo.as_ref(), now))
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
    /// The working directory, from the root.
    prefix: String,
    name: String,
    first: String,
    head: String,
}

impl Repo {
    /// The repository around the working directory, once it has a commit.
    fn here() -> Option<Self> {
        let git = |args: &[&str]| output(Command::new("git").args(args));
        let about = git(&[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--show-prefix",
            "--git-common-dir",
            "HEAD",
        ])?;
        let [root, prefix, common, head] = about.lines().collect::<Vec<_>>()[..] else {
            return None;
        };
        // A worktree goes by the name of the repository it is of.
        let common = Path::new(common);
        let named = match common.file_name()?.to_str()? {
            ".git" => common.parent()?,
            _ => common,
        };
        Some(Self {
            root: root.into(),
            prefix: prefix.to_owned(),
            name: named.file_stem()?.to_str()?.to_owned(),
            first: git(&["rev-list", "--max-parents=0", "HEAD"])?
                .lines()
                .last()?
                .to_owned(),
            head: head.to_owned(),
        })
    }

    fn code(&self, path: Option<String>) -> Code {
        Code {
            repo: self.first.clone(),
            name: self.name.clone(),
            rev: self.head.clone(),
            path,
        }
    }

    /// A path from the root, which need not exist.
    fn path(&self, given: &str) -> Fallible<String> {
        let outside = || format!("{given} is outside this repository");
        let full = self.root.join(&self.prefix).join(given);
        let mut path = PathBuf::new();
        for part in full.components() {
            match part {
                Component::ParentDir => _ = path.pop(),
                Component::CurDir => {}
                part => path.push(part),
            }
        }
        let path = path.strip_prefix(&self.root).map_err(|_| outside())?;
        Ok(path.to_str().ok_or("the path is not UTF-8")?.to_owned())
    }

    /// How the note's place differs now from the commit it was written at.
    fn since(&self, code: &Code) -> String {
        let path = code.path.as_deref().unwrap_or(".");
        let rev = code.rev.get(..12).unwrap_or(&code.rev);
        let diff = output(
            Command::new("git")
                .args(["--no-optional-locks", "--literal-pathspecs", "-C"])
                .arg(&self.root)
                .args(["diff", "--shortstat", &code.rev, "--", path]),
        );
        match diff.as_deref().map(str::trim) {
            None => format!("since then: unknown, {rev} is not in this clone"),
            Some("") => "since then: nothing changed here".to_owned(),
            Some(stat) => format!("since then: {stat}; git diff {rev} -- :/{path}"),
        }
    }
}

fn is_here(note: &Note, repo: Option<&Repo>) -> bool {
    note.code
        .as_ref()
        .is_none_or(|code| repo.is_some_and(|r| r.first == code.repo))
}

/// A note's place, as far as it is not plain from where the reader is.
fn label(note: &Note, repo: Option<&Repo>) -> String {
    let Some(code) = &note.code else {
        return String::new();
    };
    match (&code.path, repo.is_some() && is_here(note, repo)) {
        (None, true) => String::new(),
        (Some(path), true) => format!("{path}: "),
        (None, false) => format!("{}: ", code.name),
        (Some(path), false) => format!("{}/{path}: ", code.name),
    }
}

/// How old a note is and how long it has left.
fn times(n: &Note, now: i64) -> String {
    let left = n
        .dies
        .map_or("kept".to_owned(), |dies| span(dies - now) + " left");
    format!("{} ago, {left}", span(now - n.born))
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

fn list(notes: &[Note], repo: Option<&Repo>, now: i64) -> String {
    notes.iter().fold(String::new(), |mut out, n| {
        let line = first_line(&n.text);
        let more = if line.len() < n.text.len() {
            ", more inside"
        } else {
            ""
        };
        // Writing to a string cannot fail.
        _ = writeln!(
            out,
            "{}  {}{line} ({}{more})",
            short(&n.id),
            label(n, repo),
            times(n, now)
        );
        out
    })
}

fn whole(n: &Note, repo: Option<&Repo>, now: i64) -> String {
    let loud = if n.loud { "loud" } else { "quiet" };
    let who = n.from.harness.as_deref().unwrap_or("someone");
    let mut out = format!(
        "{}\n\n{loud}, {}, by {who} on {}",
        n.text,
        times(n, now),
        n.from.host
    );
    if let Some(session) = &n.from.session {
        _ = write!(out, ", session {session}");
    }
    out += "\n";
    match (&n.code, repo.filter(|_| is_here(n, repo))) {
        (None, _) => out += "about no repository\n",
        (Some(code), here) => {
            let path = code.path.as_deref().unwrap_or("the whole repository");
            _ = writeln!(out, "about {}: {path}", code.name);
            if let Some(repo) = here {
                _ = writeln!(out, "{}", repo.since(code));
            }
        }
    }
    out
}

fn pick(notes: Vec<Note>, prefix: &str) -> Fallible<Note> {
    let mut found = notes.into_iter().filter(|n| hex(&n.id).starts_with(prefix));
    match (found.next(), found.next()) {
        (Some(n), None) if !prefix.is_empty() => Ok(n),
        (Some(_), _) => Err(format!("{prefix:?} is more than one note").into()),
        (None, _) => Err(format!("no note is {prefix:?}; `memo -h` lists the commands").into()),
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
