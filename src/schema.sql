-- A note is written once. Changing one is dropping it and writing another.
CREATE TABLE note (
  id      BLOB    PRIMARY KEY CHECK (length(id) = 16),
  -- its first line stands alone; the rest is read only when it is opened
  text    TEXT    NOT NULL CHECK (trim(text) LIKE '% %'),
  -- whether that line is shown to every session that starts in its place
  loud    INTEGER NOT NULL CHECK (loud IN (0, 1)),
  born    INTEGER NOT NULL,
  -- null for one kept until it is dropped
  dies    INTEGER CHECK (dies > born),
  -- the transcript it came from, which its harness may have cleaned up since
  host    TEXT    NOT NULL,
  harness TEXT,
  session TEXT,
  -- its place, null for everywhere: a repository goes by its first commit
  repo    TEXT,
  name    TEXT,
  rev     TEXT,
  path    TEXT,
  CHECK ((repo IS NULL) = (rev IS NULL)),
  CHECK ((repo IS NULL) = (name IS NULL)),
  CHECK (path IS NULL OR repo IS NOT NULL)
) STRICT, WITHOUT ROWID;

-- A dropped note's id, kept until the day the note would have died, so that a
-- machine that still holds the note cannot bring it back: for good, if it was
-- to be kept.
CREATE TABLE gone (
  id   BLOB    PRIMARY KEY CHECK (length(id) = 16),
  dies INTEGER
) STRICT, WITHOUT ROWID;

CREATE TRIGGER written_once BEFORE UPDATE ON note
BEGIN SELECT RAISE(ABORT, 'a note is never changed'); END;

CREATE TRIGGER forget AFTER INSERT ON gone
BEGIN DELETE FROM note WHERE id = NEW.id; END;

CREATE TRIGGER stay_gone BEFORE INSERT ON note
WHEN EXISTS (SELECT 1 FROM gone WHERE id = NEW.id)
BEGIN SELECT RAISE(IGNORE); END;
