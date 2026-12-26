use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, Result, Row, params};

pub(crate) const DAY: i64 = 86_400;
/// The longest a note may live. The schema refuses one that would outlive it.
pub(crate) const LONGEST: i64 = 30 * DAY;

/// The schema's, which a peer must share.
const VERSION: i64 = 1;

pub(crate) type Id = [u8; 16];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) id: Id,
    pub(crate) text: String,
    pub(crate) born: i64,
    pub(crate) dies: i64,
    pub(crate) from: From,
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
    pub(crate) rev: String,
    pub(crate) at: Option<At>,
}

/// A file, from the root of its repository, and text it held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct At {
    pub(crate) path: String,
    pub(crate) quote: String,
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
        if t.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 0 {
            t.execute_batch(include_str!("schema.sql"))?;
            t.pragma_update(None, "user_version", VERSION)?;
        }
        t.execute("DELETE FROM note WHERE dies <= ?", [now])?;
        t.execute("DELETE FROM gone WHERE dies <= ?", [now])?;
        t.commit()?;
        Ok(Self { db, now })
    }

    pub(crate) fn write(
        &self,
        text: &str,
        life: i64,
        from: &From,
        code: Option<&Code>,
    ) -> Result<Id> {
        let id = self
            .db
            .query_row("SELECT randomblob(16)", [], |r| r.get(0))?;
        let note = Note {
            id,
            text: text.to_owned(),
            born: self.now,
            dies: self.now.saturating_add(life),
            from: from.clone(),
            code: code.cloned(),
        };
        insert(&self.db, "INSERT", &note)?;
        Ok(id)
    }

    /// Forgets a note here at once, and elsewhere at the next swap. False when
    /// there is no such note.
    pub(crate) fn drop(&self, id: &Id) -> Result<bool> {
        let dropped = self.db.execute(
            "INSERT INTO gone SELECT id, dies FROM note WHERE id = ?",
            [id],
        )?;
        Ok(dropped != 0)
    }

    /// Oldest first.
    pub(crate) fn notes(&self) -> Result<Vec<Note>> {
        self.db
            .prepare("SELECT * FROM note ORDER BY born, id")?
            .query_map([], read)?
            .collect()
    }

    /// The whole store, as another machine takes it in.
    pub(crate) fn bytes(&mut self) -> Result<Vec<u8>> {
        Ok(self.db.serialize("main")?.to_vec())
    }

    /// Takes in another store. What has died by this clock is left out, and so
    /// is what this clock says is not born yet: a peer's fast clock would
    /// otherwise stretch a life past [`LONGEST`].
    pub(crate) fn merge(&mut self, theirs: &[u8]) -> Result<()> {
        // Opened apart from ours, which a broken one would otherwise break too.
        let mut peer = Connection::open_in_memory()?;
        peer.execute_batch("PRAGMA trusted_schema = OFF;")?;
        peer.deserialize_read_exact("main", theirs, theirs.len(), true)?;
        let version = peer.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != VERSION {
            return Err(rusqlite::Error::IntegralValueOutOfRange(0, version));
        }
        let gone: Vec<(Id, i64)> = peer
            .prepare("SELECT id, dies FROM gone WHERE dies > ?1 AND dies <= ?1 + ?2")?
            .query_map([self.now, LONGEST], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        let notes: Vec<Note> = peer
            .prepare("SELECT * FROM note WHERE dies > ?1 AND born <= ?1")?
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

fn insert(db: &Connection, verb: &str, n: &Note) -> Result<usize> {
    let at = n.code.as_ref().and_then(|c| c.at.as_ref());
    db.execute(
        &format!("{verb} INTO note VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"),
        params![
            n.id,
            n.text,
            n.born,
            n.dies,
            n.from.host,
            n.from.harness,
            n.from.session,
            n.code.as_ref().map(|c| &c.repo),
            n.code.as_ref().map(|c| &c.rev),
            at.map(|a| &a.path),
            at.map(|a| &a.quote),
        ],
    )
}

fn read(r: &Row<'_>) -> Result<Note> {
    let at = match (r.get("path")?, r.get("quote")?) {
        (Some(path), Some(quote)) => Some(At { path, quote }),
        _ => None,
    };
    let code = match (r.get("repo")?, r.get("rev")?) {
        (Some(repo), Some(rev)) => Some(Code { repo, rev, at }),
        _ => None,
    };
    Ok(Note {
        id: r.get("id")?,
        text: r.get("text")?,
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
