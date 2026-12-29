use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, Result, Row, params};

pub(crate) const DAY: i64 = 86_400;

/// The schema's, which a peer must share.
const VERSION: i64 = 2;

/// How many loud notes that outlast a day one place may have.
pub(crate) const LOUD: i64 = 5;

pub(crate) type Id = [u8; 16];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) id: Id,
    /// Its first line stands alone.
    pub(crate) text: String,
    /// Whether that line is shown to every session that starts in its place.
    pub(crate) loud: bool,
    pub(crate) born: i64,
    /// None for a note kept until it is dropped.
    pub(crate) dies: Option<i64>,
    pub(crate) from: From,
    /// None for a note about everywhere.
    pub(crate) code: Option<Code>,
}

/// The transcript a note came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct From {
    pub(crate) host: String,
    pub(crate) harness: Option<String>,
    pub(crate) session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Code {
    /// The repository's first commit.
    pub(crate) repo: String,
    /// What people call it.
    pub(crate) name: String,
    pub(crate) rev: String,
    /// A file or directory, from the root.
    pub(crate) path: Option<String>,
}

/// The notes alive at one moment. Opening it deletes what has died by then, so
/// nothing past its date can be read from it.
pub(crate) struct Store {
    db: Connection,
    now: i64,
}

impl Store {
    pub(crate) fn open(path: &Path, now: i64) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        // Deleted text is overwritten where it lay, and no log is kept beside
        // the file for it to linger in.
        db.execute_batch(
            "PRAGMA secure_delete = ON; PRAGMA journal_mode = DELETE; PRAGMA temp_store = MEMORY;
             PRAGMA trusted_schema = OFF;",
        )?;
        let t = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        match t.pragma_query_value(None, "user_version", |r| r.get(0))? {
            VERSION => {}
            old @ (0 | 1) => {
                if old == 1 {
                    t.execute_batch(
                        "CREATE TEMP TABLE old_note AS SELECT * FROM note;
                         CREATE TEMP TABLE old_gone AS SELECT * FROM gone;
                         DROP TABLE note; DROP TABLE gone;",
                    )?;
                }
                t.execute_batch(include_str!("schema.sql"))?;
                if old == 1 {
                    t.execute_batch(
                        "INSERT INTO note SELECT id, text, 0, born, dies, host, harness, session,
                           repo, substr(repo, 1, 8), rev, path FROM old_note;
                         INSERT INTO gone SELECT * FROM old_gone;
                         DROP TABLE old_note; DROP TABLE old_gone;",
                    )?;
                }
                t.pragma_update(None, "user_version", VERSION)?;
            }
            newer => return Err(rusqlite::Error::IntegralValueOutOfRange(0, newer)),
        }
        t.execute("DELETE FROM note WHERE dies <= ?", [now])?;
        t.execute("DELETE FROM gone WHERE dies <= ?", [now])?;
        t.commit()?;
        Ok(Self { db, now })
    }

    pub(crate) fn id(&self) -> Result<Id> {
        self.db.query_row("SELECT randomblob(16)", [], |r| r.get(0))
    }

    /// Writes a note, in place of another if one is named. False, and nothing
    /// is changed, when its place has all the lasting loud notes it may.
    pub(crate) fn write(&mut self, note: &Note, old: Option<&Id>) -> Result<bool> {
        let t = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some(old) = old {
            forget(&t, old)?;
        }
        let tomorrow = self.now + DAY;
        if note.loud && note.dies.is_none_or(|dies| dies > tomorrow) {
            let loud: i64 = t.query_row(
                "SELECT count(*) FROM note
                 WHERE loud AND repo IS ? AND (dies IS NULL OR dies > ?)",
                params![note.code.as_ref().map(|c| &c.repo), tomorrow],
                |r| r.get(0),
            )?;
            if loud >= LOUD {
                return Ok(false);
            }
        }
        insert(&t, "INSERT", note)?;
        t.commit()?;
        Ok(true)
    }

    /// Forgets a note here at once, and elsewhere at the next swap. False when
    /// there is no such note.
    pub(crate) fn drop(&self, id: &Id) -> Result<bool> {
        forget(&self.db, id)
    }

    /// Newest first.
    pub(crate) fn notes(&self) -> Result<Vec<Note>> {
        self.db
            .prepare("SELECT * FROM note ORDER BY born DESC, id")?
            .query_map([], read)?
            .collect()
    }

    /// The whole store, as another machine takes it in.
    pub(crate) fn bytes(&mut self) -> Result<Vec<u8>> {
        Ok(self.db.serialize("main")?.to_vec())
    }

    /// Takes in another store. What has died by this clock is left out, and so
    /// is what this clock says is not born yet, until it is.
    pub(crate) fn merge(&mut self, theirs: &[u8]) -> Result<()> {
        // Opened apart from ours, which a broken one would otherwise break too.
        let mut peer = Connection::open_in_memory()?;
        peer.execute_batch("PRAGMA trusted_schema = OFF;")?;
        peer.deserialize_read_exact("main", theirs, theirs.len(), true)?;
        let version = peer.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != VERSION {
            return Err(rusqlite::Error::IntegralValueOutOfRange(0, version));
        }
        let gone: Vec<(Id, Option<i64>)> = peer
            .prepare("SELECT id, dies FROM gone WHERE dies IS NULL OR dies > ?1")?
            .query_map([self.now], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        let notes: Vec<Note> = peer
            .prepare("SELECT * FROM note WHERE (dies IS NULL OR dies > ?1) AND born <= ?1")?
            .query_map([self.now], read)?
            .collect::<Result<_>>()?;

        let t = self.db.transaction()?;
        for g in gone {
            t.execute("INSERT OR IGNORE INTO gone VALUES (?, ?)", g)?;
        }
        for n in &notes {
            insert(&t, "INSERT OR IGNORE", n)?;
        }
        t.commit()
    }
}

fn forget(db: &Connection, id: &Id) -> Result<bool> {
    let dropped = db.execute(
        "INSERT INTO gone SELECT id, dies FROM note WHERE id = ?",
        [id],
    )?;
    Ok(dropped != 0)
}

fn insert(db: &Connection, verb: &str, n: &Note) -> Result<usize> {
    let code = n.code.as_ref();
    db.execute(
        &format!("{verb} INTO note VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"),
        params![
            n.id,
            n.text,
            n.loud,
            n.born,
            n.dies,
            n.from.host,
            n.from.harness,
            n.from.session,
            code.map(|c| &c.repo),
            code.map(|c| &c.name),
            code.map(|c| &c.rev),
            code.and_then(|c| c.path.as_ref()),
        ],
    )
}

fn read(r: &Row<'_>) -> Result<Note> {
    let code = match (r.get("repo")?, r.get("name")?, r.get("rev")?) {
        (Some(repo), Some(name), Some(rev)) => Some(Code {
            repo,
            name,
            rev,
            path: r.get("path")?,
        }),
        _ => None,
    };
    Ok(Note {
        id: r.get("id")?,
        text: r.get("text")?,
        loud: r.get("loud")?,
        born: r.get("born")?,
        dies: r.get("dies")?,
        from: From {
            host: r.get("host")?,
            harness: r.get("harness")?,
            session: r.get("session")?,
        },
        code,
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
