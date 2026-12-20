# KeptDB file format, version 1

A KeptDB store is one SQLite database file, plus an optional directory of
vector files beside it. This document describes both, so that the data can be
read, checked or repaired without KeptDB.

| Path | What it holds | If lost |
|---|---|---|
| `memory.db` | Everything: the log, the facts, the documents | The data is gone |
| `memory.db-wal`, `memory.db-shm` | SQLite's write-ahead log and its index | Recent writes are gone; copy all three files together |
| `memory.db.vectors/<embedder>/` | Vectors for search by meaning | Rebuilt on the next open |

The format version is the row `('format', '1')` in the `meta` table. A reader
that finds a higher number should refuse to write.

## 1. Principles

- **The log is the truth.** The `ops` table records every write in order.
  The fact tables (`facts`, `conflicts`, `restated`, `aliases`) are derived
  from it and can be dropped and replayed. `keptdb check` does this replay and
  compares.
- **Nothing is overwritten.** A fact that stops being true gets an end time;
  a document that changes gets a new version.
- **The exception is `forget`.** It removes rows for good, including from the
  log, and leaves a `forget` entry saying that something was removed.
- **Text is stored once.** A passage is stored under the hash of its text;
  versions of documents are lists of hashes.

Times are 64-bit integers. KeptDB's own tools use milliseconds since
1970-01-01 UTC, but the store only compares them, so a caller may use any
unit as long as it uses one throughout. A "write number" is `ops.seq`.

Subject names are compared by their key: the name in lower case with runs of
white space collapsed to one space.

## 2. The log

```sql
CREATE TABLE ops (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,  -- the write number
    kind TEXT NOT NULL,      -- put, retract, content, alias, undo, resolve, forget
    subject TEXT NOT NULL,
    attribute TEXT NOT NULL,
    value TEXT NOT NULL,
    valid_at INTEGER NOT NULL,
    trust TEXT NOT NULL,     -- user, document, tool, web, agent
    source TEXT NOT NULL,
    wall_ms INTEGER NOT NULL -- when it was written, ms since 1970
);
```

| `kind` | `subject` | `attribute` | `value` | `valid_at` | `source` |
|---|---|---|---|---|---|
| `put` | subject as written | attribute | value | when it became true | where it came from |
| `retract` | subject | attribute | value that stopped being true | when it stopped | |
| `alias` | the other name | | the name it is filed under | | |
| `undo` | | | write number taken back | | |
| `resolve` | subject | attribute | the held value | its valid time | `accept` or `keep` |
| `content` | document name | | `version N` | | where it came from |
| `forget` | | | what kind of thing was removed | | |

A `put`, `retract` or `alias` named by a later `undo` is skipped when the
facts are derived.

## 3. Facts (derived)

```sql
CREATE TABLE attributes (name TEXT PRIMARY KEY, cardinality TEXT NOT NULL, definition TEXT NOT NULL DEFAULT '');
-- Files a note describes, with a BLAKE3 hash of each file's content when it was linked. Not derived from the log.
CREATE TABLE file_links (item TEXT NOT NULL, path TEXT NOT NULL, hash TEXT NOT NULL, explicit INTEGER NOT NULL DEFAULT 0, linked_at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (item, path));
-- Where a fact can be read from: a file and a pattern whose first group is the value. Not derived from the log.
CREATE TABLE probes (subject_key TEXT NOT NULL, subject TEXT NOT NULL, attribute TEXT NOT NULL, path TEXT NOT NULL, pattern TEXT NOT NULL, trust TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'ok', last_hash TEXT NOT NULL DEFAULT '', checked_at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (subject_key, attribute));
-- What a pattern read from one version of a file, by the BLAKE3 hash of its content. A NULL value means no match. A cache; safe to delete.
CREATE TABLE probe_seen (path TEXT NOT NULL, pattern TEXT NOT NULL, hash TEXT NOT NULL, value TEXT, PRIMARY KEY (path, pattern, hash));
-- Words taught for an attribute ('boss' for manager), used by ask. Not derived from the log.
CREATE TABLE wordings (phrase TEXT PRIMARY KEY, attribute TEXT NOT NULL, source TEXT NOT NULL DEFAULT '', learned_at INTEGER NOT NULL DEFAULT 0);
```

`cardinality` is `one` (a new value ends the old one) or `many` (values
accumulate). The catalogue is not derived; it is set by the caller.

```sql
CREATE TABLE facts (
    id INTEGER PRIMARY KEY,
    subject_key TEXT NOT NULL,   -- the key of the subject it is filed under
    subject TEXT NOT NULL,       -- the subject as written
    attribute TEXT NOT NULL,
    value TEXT NOT NULL,
    value_norm TEXT NOT NULL,    -- the value's key, for comparing
    valid_from INTEGER NOT NULL, -- when it became true
    valid_to INTEGER,            -- when it stopped; NULL if still true
    recorded_at INTEGER NOT NULL,-- write number that created it
    trust TEXT NOT NULL,
    source TEXT NOT NULL,
    held INTEGER NOT NULL DEFAULT 0, -- 1: recorded but not believed
    ended_by INTEGER,            -- id of the fact that ended it
    ended_at_seq INTEGER,        -- write number at which it was first ended
    rule TEXT NOT NULL           -- which rule produced this row, in words
);
```

- **What is true now** for a key: rows with `held = 0` and `valid_to IS NULL`.
- **What was true at time T:** `held = 0 AND valid_from <= T AND (valid_to IS NULL OR valid_to > T)`.
- **What was believed after write N:** the same, restricted to
  `recorded_at <= N`, treating a row as still open if `ended_at_seq > N`.

Other derived tables:

| Table | Row means |
|---|---|
| `conflicts (current_id, held_id, recorded_at, resolved_at)` | fact `held_id` disputes fact `current_id`; open while `resolved_at` is NULL |
| `restated (subject_key, attribute, at, seq)` | the current value was stated again at time `at`, without creating a fact |
| `aliases (alias_key, subject_key)` | facts written under `alias_key` are filed under `subject_key` |
| `facts_fts` | full-text index over current facts |

## 4. Documents

```sql
CREATE TABLE items    (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE, current_version INTEGER NOT NULL DEFAULT 0);
CREATE TABLE passages (id INTEGER PRIMARY KEY AUTOINCREMENT, hash TEXT NOT NULL UNIQUE, text TEXT NOT NULL);
CREATE TABLE versions (id INTEGER PRIMARY KEY, item_id INTEGER NOT NULL, number INTEGER NOT NULL,
                       recorded_at INTEGER NOT NULL, wall_ms INTEGER NOT NULL,
                       trust TEXT NOT NULL, source TEXT NOT NULL, note TEXT NOT NULL, UNIQUE (item_id, number));
CREATE TABLE manifest (version_id INTEGER NOT NULL, position INTEGER NOT NULL, hash TEXT NOT NULL,
                       separator TEXT NOT NULL, PRIMARY KEY (version_id, position)) WITHOUT ROWID;
CREATE TABLE snapshots (name TEXT PRIMARY KEY, seq INTEGER NOT NULL, wall_ms INTEGER NOT NULL);
```

- A document's text is split at every run of two or more newline characters,
  and at every form feed (U+000C) with the newlines around it. Each piece is
  a passage; the run after it is its `separator`.
- A form feed ends a page, as in the text of a PDF. The page of a passage is
  one more than the number of form feeds in the separators of the passages
  before it in that version. A document with no form feed has no pages.
- `passages.hash` is the BLAKE3 hash of the passage's UTF-8 bytes, as 64 lower
  case hexadecimal digits. Identical passages in any documents share one row.
- A version's text is its manifest rows in `position` order, each passage
  followed by its separator. This reproduces the stored text byte for byte.
- Passage ids only grow. `passages_fts` is an FTS5 index over `passages.text`
  with `content='passages'`; an optional `passages_trigram` index does the
  same with the trigram tokenizer.
- A snapshot is a name for a write number. Reading a document "as of" a
  snapshot takes its newest version with `recorded_at <= seq`.

To read the current text of a document with only the `sqlite3` tool:

```sql
SELECT group_concat(p.text || m.separator, '')
FROM items i
JOIN versions v ON v.item_id = i.id AND v.number = i.current_version
JOIN manifest m ON m.version_id = v.id
JOIN passages p ON p.hash = m.hash
WHERE i.name = 'notes'
ORDER BY m.position;
```

## 5. Other rows

`meta (key, value)` holds:

| Key | Value |
|---|---|
| `format` | `1` |
| `extract.cursor` | the write number of the last document version read for facts |

## 6. Vector files

`<database>.vectors/<embedder>/` holds four files. The three data files have
one fixed-size record per passage, in the same order, with no header.

| File | Record | Content |
|---|---|---|
| `meta` | text | three lines: `keptdb-vectors 1`, `model <name>`, `dim <D>` |
| `ids.bin` | 8 bytes | the passage id, little-endian signed integer |
| `scan.bin` | ceil(D / 8) bytes | bit `i` (bit `i % 8` of byte `i / 8`) is 1 when dimension `i` is positive |
| `rescore.bin` | D bytes | each dimension as a signed byte: `round(127 * x / max(abs(x)))` |

- Records are appended in passage-id order: `rescore.bin` first, then
  `scan.bin`, then `ids.bin`. A record counts only when it is complete in all
  three. On open, each file is cut back to the smallest complete record count.
- A search compares the query's bits with every `scan.bin` record by Hamming
  distance, keeps the closest candidates, and ranks those by cosine similarity
  against their `rescore.bin` records.
- A vector may belong to a passage that no current document uses, or that has
  been forgotten. Results are always checked against the database, so such a
  vector is never returned.
- Vectors made by different embedders are not comparable, which is why each
  embedder has its own directory.

## 7. Durability

The database runs in SQLite's WAL mode. By default each write is flushed with
`synchronous = FULL`, and on macOS with `fullfsync` so that the drive's own
cache is flushed too. Every write is one transaction that takes the write lock
when it begins, so several connections may write to one file; they queue.

## 8. Compatibility

Version 1 is the format of KeptDB 0.1. Before 1.0 the format may change
between minor releases; a change will raise the `format` number and come with
a migration. Because the log holds every write, a migration can always
rebuild the derived tables.
