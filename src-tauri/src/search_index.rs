//! issue-230 unified search: embedded SQLite (via `rusqlite` `bundled`, which
//! statically links SQLite and compiles FTS5 in by default) + the combined
//! full-text index for the unified search in #230.
//!
//! This module is the DB layer only: schema, per-file bookkeeping, upsert, and
//! query. The indexer driver (session discovery + text extraction) and the
//! `/__search` route live in `lib.rs`. The combined table generalizes the Go
//! prior art's `quick_search_fts(id, source_type, all_text)` gating index
//! (jonudell/xmlui-mastodon) to the #230 common schema.

use crate::{redact_display_json, redact_display_text, redact_sensitive_text};
use rusqlite::types::Value;
use rusqlite::{
    params, params_from_iter, Connection, OptionalExtension, Result, Transaction,
    TransactionBehavior,
};

/// **The FTS table's shape, or the semantics of the content stored in it.
/// Bumping this REBUILDS THE WHOLE INDEX — measured at ~50 minutes over 440 MB
/// of session JSONL, with Search, History, Commits and Issues all serving from
/// a partly-empty index throughout.**
///
/// Bump it when `search_index`'s columns change, or when the MEANING of what is
/// stored there changes and old rows must be purged (#379's redaction is the
/// type case: not a shape change, and still correctly a rebuild).
///
/// Do NOT bump it for a change confined to `indexed_files` or `session_tools`.
/// Those are ordinary tables; `BOOKKEEPING_VERSION` exists so that case costs
/// nothing (schema-version-stops-being-the-only-knob). Before this split there
/// was one knob, so the destructive path was not a choice — this comment is
/// most of the point of the change.
///
/// One thing a rebuild can't read again: a session whose source file is gone.
/// `stash_gone_sources` sets those rows aside and `restore_gone_sources`
/// indexes them again, redacted afresh but otherwise as they were stored. A
/// bump that renames a `search_index` column must update the stash's SELECT.
///
/// The cost is tokenization, not reading: across eight real indexing passes,
/// extraction ran 23-66 ms against FTS writes of 17.9-73.5 s, roughly 1000:1.
/// That is why the FTS table has no cheap path and a content-preserving copy
/// would not help.
///
/// The meaning counts because an unchanged doc is never re-read (the pass is
/// gated on mtime and size): without a bump, rows already stored keep their
/// old values.
const SCHEMA_VERSION: i64 = 15;

/// The kinds a search returns. The other rows are lists the pane or a poll
/// reads back by key (`put_cached_extra` in lib.rs); their text columns are
/// empty, but `type` is tokenized too, so a search for "issue" matches them.
const SEARCHED_KINDS: [&str; 4] = ["session", "commit", "issue", "worklist-history"];

/// The row that keeps the issue poll's memory (`IssuePollState`).
pub const ISSUE_POLL_KIND: &str = "issue-poll-state";

/// A row to index. `content` is the searchable text; `file` is the source
/// file's absolute path (the reindex key); the rest are the #230 common-schema
/// display columns.
#[derive(Debug, Clone)]
pub struct IndexRow {
    /// The `type` column: session | commit | issue | worklist-history.
    pub kind: String,
    pub source: String,
    pub date: String,
    pub link: String,
    pub content: String,
    /// Supplemental generated intent text, weighted below primary content.
    pub intent: String,
    pub file: String,
    /// Tool-call ids found in this session. `None` preserves an existing
    /// mapping during an intent-only refresh; non-session rows also use None.
    pub tool_ids: Option<Vec<String>>,
    /// Self-contained structured detail for the hit (e.g. the serialized
    /// WorklistHistoryGroup), so the expander needs no re-fetch. Empty for
    /// buckets whose detail is fetched live.
    pub extra: String,
}

/// A unified search hit: the common-schema display columns plus the FTS5
/// `snippet()` excerpt and `bm25` relevance rank (lower = better).
#[derive(Debug, Clone)]
pub struct Hit {
    pub kind: String,
    pub source: String,
    pub date: String,
    pub link: String,
    pub snippet: String,
    pub rank: f64,
    /// The doc key (the `file` column) — lets the inline expander fetch the
    /// full stored content via get_doc / the /__search/doc route.
    pub key: String,
    /// Self-contained structured detail (serialized JSON), empty when the
    /// bucket fetches detail live. History rows carry the WorklistHistoryGroup.
    pub extra: String,
    /// Epoch seconds when the scan noticed the original source file was gone;
    /// None while it exists (or for synthetic keys). The row keeps its text.
    pub source_gone_at: Option<i64>,
}

/// Open (or create) the index at `path`, in WAL mode, with the current schema.
pub fn open(path: &str) -> Result<Connection> {
    let conn = Connection::open(path)?;
    // WAL lets the future read route run while the indexer writes. No-op on
    // :memory:, so we ignore the result.
    let _ = conn.pragma_update(None, "journal_mode", "WAL");
    ensure_schema(&conn)?;
    Ok(conn)
}

/// In-memory index — used by tests.
#[cfg(test)]
pub fn open_in_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    ensure_schema(&conn)?;
    Ok(conn)
}

/// The ordinary bookkeeping tables' shape: `indexed_files` and `session_tools`.
///
/// schema-version-stops-being-the-only-knob. Bumping THIS runs a hand-written
/// `ALTER` and touches nothing else -- no rebuild, no re-index, the FTS table
/// never opened. That is possible because these two are ordinary tables and
/// SQLite adapts those in place (`ADD COLUMN`, `DROP COLUMN` since 3.35,
/// `RENAME COLUMN` since 3.25; the bundled engine is well past both). An
/// `ALTER` preserves every row INCLUDING the `mtime`/`size` change tokens, so
/// nothing looks stale afterwards and nothing re-indexes.
///
/// Two approaches that look cheaper and are not, recorded so they are not
/// re-attempted: dropping just one of the three tables is wrong because they
/// are coupled (`indexed_files.rowid_ref` points into `search_index`, and
/// `session_tools` is filled only while a session row is written), and
/// dropping plus re-deriving from `search_index` loses the change tokens --
/// `commit:<sha>` and `issue:<n>` rows have no file to stat, so every doc then
/// looks changed and the full re-index happens anyway. `ALTER` sidesteps both
/// by never dropping.
///
/// When you bump this, add the matching arm to `apply_bookkeeping_migration`
/// in the same change.
const BOOKKEEPING_VERSION: i64 = 2;

const BOOKKEEPING_VERSION_KEY: &str = "bookkeeping_version";

/// Ensure the schema exists at the current version.
///
/// Another `SCHEMA_VERSION` drops and recreates everything; see its comment for
/// what that costs and when to bump it.
fn ensure_schema(conn: &Connection) -> Result<()> {
    let stored_version = || conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    let mut rebuilding = stored_version()? != SCHEMA_VERSION;
    // One transaction, so a rebuild that stops partway has dropped nothing.
    let mut tx = None;
    if rebuilding {
        tx = Some(Transaction::new_unchecked(
            conn,
            TransactionBehavior::Immediate,
        )?);
        // Another connection may have rebuilt while this one waited.
        rebuilding = stored_version()? != SCHEMA_VERSION;
    }
    if rebuilding {
        stash_gone_sources(conn)?;
        conn.execute_batch(
            "DROP TABLE IF EXISTS search_index; \
             DROP TABLE IF EXISTS indexed_files; \
             DROP TABLE IF EXISTS session_tools; \
             DROP TABLE IF EXISTS schema_meta;",
        )?;
    }
    // `file` is UNINDEXED: stored (so we could show/debug it) but not
    // tokenized. `CREATE VIRTUAL TABLE … USING fts5` fails unless FTS5 is
    // compiled in — which the smoke test relies on.
    conn.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS search_index \
           USING fts5(type, source, date, link, content, intent, file UNINDEXED, extra UNINDEXED, tokenize='unicode61'); \
         CREATE TABLE IF NOT EXISTS indexed_files( \
           path TEXT PRIMARY KEY, mtime INTEGER, size INTEGER, \
           rowid_ref INTEGER, indexed_at INTEGER, source_gone_at INTEGER); \
         CREATE TABLE IF NOT EXISTS session_tools( \
           tool_id TEXT NOT NULL, session_path TEXT NOT NULL, \
           PRIMARY KEY(tool_id, session_path)); \
         CREATE INDEX IF NOT EXISTS session_tools_path \
           ON session_tools(session_path); \
         CREATE TABLE IF NOT EXISTS schema_meta( \
           key TEXT PRIMARY KEY, value INTEGER);",
    )?;
    if rebuilding {
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;
    }
    if let Some(tx) = tx {
        tx.commit()?;
    }
    migrate_bookkeeping(conn, rebuilding);
    Ok(())
}

/// Before a rebuild drops the tables: copy the rows whose source file is gone
/// into an ordinary table, which costs no tokenizing. An index with no
/// `source_gone_at` column (or a new file) has none to keep. An error stops
/// the rebuild rather than losing them.
fn stash_gone_sources(conn: &Connection) -> Result<()> {
    if !has_column(conn, "indexed_files", "source_gone_at")? {
        return Ok(());
    }
    // Files that went since the last pass count too.
    mark_missing_sources(conn)?;
    conn.execute_batch(&format!(
        "{GONE_SOURCES_TABLE} \
         INSERT OR REPLACE INTO gone_sources \
         SELECT f.path, f.mtime, f.size, f.source_gone_at, \
                s.type, s.source, s.date, s.link, s.content, s.intent, s.extra \
         FROM indexed_files f JOIN search_index s ON s.rowid = f.rowid_ref \
         WHERE f.source_gone_at IS NOT NULL;"
    ))
}

const GONE_SOURCES_TABLE: &str = "CREATE TABLE IF NOT EXISTS gone_sources( \
     path TEXT PRIMARY KEY, mtime INTEGER, size INTEGER, source_gone_at INTEGER, \
     type TEXT, source TEXT, date TEXT, link TEXT, content TEXT, intent TEXT, extra TEXT);";

/// Index again what `stash_gone_sources` set aside, one document at a time;
/// the indexer's session pass calls it. A source that came back and was
/// indexed from its file keeps that row. Returns how many were restored.
pub fn restore_gone_sources(conn: &Connection) -> Result<usize> {
    if !has_column(conn, "gone_sources", "path")? {
        return Ok(0);
    }
    let mut stmt = conn.prepare("SELECT path FROM gone_sources")?;
    let paths = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>>>()?;
    drop(stmt);
    let mut restored = 0;
    for path in &paths {
        if indexed_meta(conn, path)?.is_none() {
            let (row, mtime, size, gone_at) = conn.query_row(
                "SELECT type, source, date, link, content, intent, extra, mtime, size, \
                        source_gone_at FROM gone_sources WHERE path = ?1",
                params![path],
                |r| {
                    let row = IndexRow {
                        kind: r.get(0)?,
                        source: r.get(1)?,
                        date: r.get(2)?,
                        link: r.get(3)?,
                        content: r.get(4)?,
                        intent: r.get(5)?,
                        file: path.clone(),
                        tool_ids: None,
                        extra: r.get(6)?,
                    };
                    Ok((row, r.get(7)?, r.get(8)?, r.get::<_, i64>(9)?))
                },
            )?;
            index_doc(conn, &row, mtime, size)?;
            conn.execute(
                "UPDATE indexed_files SET source_gone_at = ?2 WHERE path = ?1",
                params![path, gone_at],
            )?;
            restored += 1;
        }
        conn.execute("DELETE FROM gone_sources WHERE path = ?1", params![path])?;
    }
    Ok(restored)
}

/// False when the table doesn't exist either.
fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    conn.query_row(
        "SELECT count(*) > 0 FROM pragma_table_info(?1) WHERE name = ?2",
        params![table, column],
        |r| r.get(0),
    )
}

/// Bring the ordinary tables to `BOOKKEEPING_VERSION` without touching the FTS
/// table.
///
/// The FIRST deployment of this code must not wipe a working index -- the same
/// trap `search-index-leaves-the-cache-directory` names, and the riskiest thing
/// here. An index built before `schema_meta` existed has no stored bookkeeping
/// version, and the correct reading is "current", not "unknown": the ordinary
/// tables have not changed shape since they were created, so an existing DB at
/// the live `SCHEMA_VERSION` is by definition already at bookkeeping version 1.
/// That case therefore SEEDS and alters nothing.
/// NOTHING HERE MAY FAIL AN INDEX OPEN.
///
/// This path introduced a WRITE on open where a current-version index
/// previously did none, and the index sets no `busy_timeout`, so a second
/// instance on the same project could return `SQLITE_BUSY`. Propagating that
/// would make `ensure_schema` fail, `open()` fail, and every caller doing
/// `if let Ok(conn)` silently skip its pass — a new and silent failure surface
/// in exchange for bookkeeping that is, by construction, optional.
///
/// So every error here is logged and swallowed. The cost of a failed seed or
/// migration is that it is retried on the next open; the cost of a failed open
/// is a dead index. The FTS table is untouched by anything in here, which is
/// what makes swallowing correct rather than merely convenient.
fn migrate_bookkeeping(conn: &Connection, freshly_built: bool) {
    // An index adopted without a stored version (the seed path) is never
    // altered by a step arm, so the column is also ensured here. Idempotent.
    if let Err(e) = ensure_source_gone_column(conn) {
        eprintln!(
            "[search-index] op=bookkeeping-failed detail={e} (source_gone_at; retried next open)"
        );
    }
    if let Err(e) = migrate_bookkeeping_inner(conn, freshly_built) {
        eprintln!(
            "[search-index] op=bookkeeping-failed detail={} (index opened anyway; retried next open)",
            e
        );
    }
}

fn migrate_bookkeeping_inner(conn: &Connection, freshly_built: bool) -> Result<()> {
    let stored: Option<i64> = conn
        .query_row(
            "SELECT value FROM schema_meta WHERE key = ?1",
            params![BOOKKEEPING_VERSION_KEY],
            |r| r.get(0),
        )
        .optional()?;
    let Some(from) = stored else {
        set_bookkeeping_version(conn, BOOKKEEPING_VERSION)?;
        if !freshly_built {
            // Worth one line: it happens exactly once per existing index, and
            // its absence during an upgrade would mean the seed did not run.
            eprintln!(
                "[search-index] op=bookkeeping-seeded version={} (existing index adopted, nothing altered)",
                BOOKKEEPING_VERSION
            );
        }
        return Ok(());
    };
    if from == BOOKKEEPING_VERSION {
        return Ok(());
    }
    if from > BOOKKEEPING_VERSION {
        // A newer build wrote this index and an older one opened it. Altering
        // backwards is not defined, and the FTS table is untouched either way,
        // so say so and leave it alone rather than guess.
        eprintln!(
            "[search-index] op=bookkeeping-ahead stored={} expected={}",
            from, BOOKKEEPING_VERSION
        );
        return Ok(());
    }
    for step in from..BOOKKEEPING_VERSION {
        apply_bookkeeping_migration(conn, step)?;
    }
    set_bookkeeping_version(conn, BOOKKEEPING_VERSION)?;
    eprintln!(
        "[search-index] op=bookkeeping-migrated from={} to={}",
        from, BOOKKEEPING_VERSION
    );
    Ok(())
}

/// One arm per version step, added in the same change that bumps
/// `BOOKKEEPING_VERSION`. Each arm is an `ALTER` on `indexed_files` or
/// `session_tools` and must not touch `search_index` -- if a change needs the
/// FTS table, it is a `SCHEMA_VERSION` bump instead and belongs nowhere near
/// here.
///
/// There are no arms yet: no bump in 13 schema versions has been confined to
/// the bookkeeping tables. This exists so the next one can be.
fn apply_bookkeeping_migration(conn: &Connection, step: i64) -> Result<()> {
    match step {
        // The shape an arm takes:
        //   1 => conn.execute_batch("ALTER TABLE indexed_files ADD COLUMN bucket TEXT")?,
        // 1 -> 2: `source_gone_at`, when the scan noticed a session's original
        // file was gone (search-index-keeps-sessions-whose-source-is-gone).
        1 => ensure_source_gone_column(conn)?,
        other => {
            // A gap in this match is a programming error (someone bumped the
            // constant without adding the arm), not a data condition, so it is
            // loud. It is not fatal: the tables still work at their old shape,
            // and failing the whole index open would be a far worse outcome
            // than a missing column.
            let _ = conn;
            eprintln!("[search-index] op=bookkeeping-migration-missing step={other}");
        }
    }
    Ok(())
}

/// `ALTER TABLE indexed_files ADD COLUMN source_gone_at`, only when absent, so
/// the migration arm, the seed path and a fresh build all converge.
fn ensure_source_gone_column(conn: &Connection) -> Result<()> {
    if !has_column(conn, "indexed_files", "source_gone_at")? {
        conn.execute_batch("ALTER TABLE indexed_files ADD COLUMN source_gone_at INTEGER")?;
    }
    Ok(())
}

fn set_bookkeeping_version(conn: &Connection, version: i64) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO schema_meta(key, value) VALUES (?1, ?2)",
        params![BOOKKEEPING_VERSION_KEY, version],
    )?;
    Ok(())
}

#[cfg(test)]
mod schema_version_split_tests {
    use super::*;

    fn stored_bookkeeping(conn: &Connection) -> Option<i64> {
        conn.query_row(
            "SELECT value FROM schema_meta WHERE key = ?1",
            params![BOOKKEEPING_VERSION_KEY],
            |r| r.get(0),
        )
        .optional()
        .unwrap()
    }

    fn row_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT count(*) FROM search_index", [], |r| r.get(0))
            .unwrap()
    }

    fn seed_a_row(conn: &Connection) {
        conn.execute(
            "INSERT INTO search_index(type, source, date, link, content, intent, file, extra) \
             VALUES ('session','s','d','l','hello world','','/tmp/s.jsonl','')",
            [],
        )
        .unwrap();
        let rowid = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO indexed_files(path, mtime, size, rowid_ref, indexed_at) \
             VALUES ('/tmp/s.jsonl', 111, 222, ?1, 333)",
            params![rowid],
        )
        .unwrap();
    }

    #[test]
    fn fresh_index_is_stamped_with_both_versions() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        let fts: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fts, SCHEMA_VERSION);
        assert_eq!(stored_bookkeeping(&conn), Some(BOOKKEEPING_VERSION));
    }

    // THE test. An index built before schema_meta existed must be ADOPTED, not
    // rebuilt: its rows and, critically, its mtime/size change tokens survive,
    // so nothing re-indexes afterwards. Getting this wrong would make the
    // change that prevents needless rebuilds cause one immediately.
    #[test]
    fn upgrading_an_existing_index_adopts_it_without_wiping() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        seed_a_row(&conn);
        assert_eq!(row_count(&conn), 1);

        // Simulate the pre-upgrade world: the bookkeeping table did not exist.
        conn.execute_batch("DROP TABLE schema_meta;").unwrap();

        ensure_schema(&conn).unwrap();

        assert_eq!(row_count(&conn), 1, "the FTS row must survive the upgrade");
        assert_eq!(stored_bookkeeping(&conn), Some(BOOKKEEPING_VERSION));
        // The change tokens are the half whose loss would silently force a
        // full re-index on the next pass.
        let (mtime, size): (i64, i64) = conn
            .query_row(
                "SELECT mtime, size FROM indexed_files WHERE path = '/tmp/s.jsonl'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((mtime, size), (111, 222));
    }

    // A SCHEMA_VERSION mismatch is still a full rebuild — the one case that has
    // ever actually happened, and the one with no cheap path.
    #[test]
    fn an_fts_version_mismatch_still_rebuilds() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        seed_a_row(&conn);
        assert_eq!(row_count(&conn), 1);

        conn.execute_batch(&format!("PRAGMA user_version = {};", SCHEMA_VERSION - 1))
            .unwrap();
        ensure_schema(&conn).unwrap();

        assert_eq!(row_count(&conn), 0, "an FTS bump must purge");
        assert_eq!(stored_bookkeeping(&conn), Some(BOOKKEEPING_VERSION));
    }

    // Re-opening is a no-op: no repeated seeding, no repeated migration.
    #[test]
    fn reopening_is_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        seed_a_row(&conn);
        for _ in 0..3 {
            ensure_schema(&conn).unwrap();
        }
        assert_eq!(row_count(&conn), 1);
        assert_eq!(stored_bookkeeping(&conn), Some(BOOKKEEPING_VERSION));
    }

    // The safety property, fired rather than asserted: a bookkeeping write that
    // FAILS must not fail the index open. A `schema_meta` whose CHECK rejects
    // our value makes the seed error deterministically; the index must still
    // open and still hold its rows.
    #[test]
    fn a_failing_bookkeeping_write_does_not_fail_the_open() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        seed_a_row(&conn);
        conn.execute_batch(
            "DROP TABLE schema_meta; \
             CREATE TABLE schema_meta(key TEXT PRIMARY KEY, \
               value INTEGER NOT NULL CHECK(value < 0));",
        )
        .unwrap();

        // Must not return Err, and must not lose anything.
        ensure_schema(&conn).unwrap();

        assert_eq!(row_count(&conn), 1);
        assert_eq!(stored_bookkeeping(&conn), None, "the seed did fail");
        let (mtime, size): (i64, i64) = conn
            .query_row(
                "SELECT mtime, size FROM indexed_files WHERE path = '/tmp/s.jsonl'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((mtime, size), (111, 222));
    }

    // An index written by a NEWER build must not be altered backwards, and the
    // FTS table must be left alone either way.
    #[test]
    fn a_newer_bookkeeping_version_is_left_alone() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        seed_a_row(&conn);
        set_bookkeeping_version(&conn, BOOKKEEPING_VERSION + 5).unwrap();

        ensure_schema(&conn).unwrap();

        assert_eq!(stored_bookkeeping(&conn), Some(BOOKKEEPING_VERSION + 5));
        assert_eq!(row_count(&conn), 1);
    }
}

/// The stored size and index time for a path, for callers that need to reason
/// about HOW MUCH a file grew rather than merely whether it changed.
/// `needs_index` answers the boolean; the live-session gate needs the delta.
pub fn indexed_meta(conn: &Connection, path: &str) -> Result<Option<(i64, i64)>> {
    conn.query_row(
        "SELECT size, indexed_at FROM indexed_files WHERE path = ?1",
        params![path],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

/// Cheap check (no file read) — has this file changed since it was last
/// indexed? True when unseen or when mtime/size differ.
pub fn needs_index(conn: &Connection, path: &str, mtime: i64, size: i64) -> Result<bool> {
    let seen: Option<(i64, i64)> = conn
        .query_row(
            "SELECT mtime, size FROM indexed_files WHERE path = ?1",
            params![path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match seen {
        Some((m, s)) => m != mtime || s != size,
        None => true,
    })
}

/// Upsert one document as a single index row, keyed by `row.file` (a generic
/// doc key: a session file path, `commit:<sha>`, or `issue:<number>`). Deletes
/// the key's prior row (by stored rowid) before inserting, then records the
/// change token (`mtime`) + `size` so the next pass can skip it unchanged.
/// Store one document, **redacting credential spans first**.
///
/// issue-379: `bram-trace.log` has been redacted since #114; this index is the
/// surface whose whole purpose is feeding prior text back to a future agent,
/// and it had no equivalent. Worse than the on-disk transcript it draws from:
/// `content` is not merely indexed but STORED, and `/__search/doc` serves it
/// back whole, so an unredacted credential is copied into a SECOND artifact.
///
/// Redacting here -- at the single sink -- rather than at the four-and-growing
/// `IndexRow` construction sites is deliberate: call sites multiply and one
/// will eventually forget, which is exactly how the trace path and this path
/// came to disagree. `intent` is covered too; it is derived from the same
/// source text and is equally retrievable. So are `source` and `extra`, which
/// every search hit carries: a history or issue row's `extra` holds the same
/// text as its `content`. Those two keep commit SHAs, which their links need.
/// Only the issue poll's own memory is stored as given: its ETag must go back
/// to the forge exactly, and no search returns it.
///
/// Returns the number of spans masked, so a scan can report it.
///
/// Carries the same caveat the trace redactor does: defense in depth, not a
/// guarantee for arbitrary content. It also makes the index deliberately
/// LOSSY -- a masked span stops being findable, which is the intent, but the
/// index is therefore not a faithful transcript.
pub fn index_doc(conn: &Connection, row: &IndexRow, mtime: i64, size: i64) -> Result<usize> {
    let (safe_content, content_hits) = redact_sensitive_text(&row.content);
    let (safe_intent, intent_hits) = redact_sensitive_text(&row.intent);
    let (safe_source, source_hits) = redact_display_text(&row.source);
    let (safe_extra, extra_hits) = if row.kind == ISSUE_POLL_KIND {
        (row.extra.clone(), 0)
    } else {
        redact_display_json(&row.extra)
    };
    let redacted = content_hits + intent_hits + source_hits + extra_hits;
    // IMMEDIATE because this reads before it writes: a deferred transaction
    // fails at once, without the busy timeout, when another connection is
    // writing.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let existing: Option<i64> = tx
        .query_row(
            "SELECT rowid_ref FROM indexed_files WHERE path = ?1",
            params![row.file],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(old) = existing {
        tx.execute("DELETE FROM search_index WHERE rowid = ?1", params![old])?;
    }
    tx.execute(
        "INSERT INTO search_index(type, source, date, link, content, intent, file, extra) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            row.kind,
            safe_source,
            row.date,
            row.link,
            safe_content,
            safe_intent,
            row.file,
            safe_extra
        ],
    )?;
    let new_rowid = tx.last_insert_rowid();
    tx.execute(
        "INSERT OR REPLACE INTO indexed_files(path, mtime, size, rowid_ref, indexed_at) \
         VALUES (?1, ?2, ?3, ?4, CAST(strftime('%s','now') AS INTEGER))",
        params![row.file, mtime, size, new_rowid],
    )?;
    if row.kind == "session" {
        if let Some(tool_ids) = &row.tool_ids {
            tx.execute(
                "DELETE FROM session_tools WHERE session_path = ?1",
                params![row.file],
            )?;
            {
                let mut insert_tool = tx.prepare_cached(
                    "INSERT OR IGNORE INTO session_tools(tool_id, session_path) VALUES (?1, ?2)",
                )?;
                for tool_id in tool_ids {
                    insert_tool.execute(params![tool_id, row.file])?;
                }
            }
        }
    }
    tx.commit()?;
    Ok(redacted)
}

/// Resolve cached-description tool ids to the session documents that contain
/// them. This is read by the single indexer thread before a targeted refresh.
pub fn session_paths_for_tools(conn: &Connection, tool_ids: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT session_path FROM session_tools WHERE tool_id = ?1 ORDER BY session_path",
    )?;
    for tool_id in tool_ids {
        let paths = stmt
            .query_map(params![tool_id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>>>()?;
        for path in paths {
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    Ok(out)
}

/// Reconcile the index against the filesystem: note which file-backed sources
/// are gone, WITHOUT forgetting them. Only `indexed_files.path` values that are
/// absolute filesystem paths (start with '/', or a Windows drive like `C:\`)
/// are file-backed -- session transcripts and Bram's exports of other
/// providers' sessions. Synthetic keys (`commit:<sha>`, `issue:<n>`,
/// `history:<ts>`) are never absolute paths and are always exempt.
///
/// The index is where history lives. Upstream deletes sources (Claude Code's
/// `cleanupPeriodDays` sweep, a recreated `~/.local/share/opencode` or
/// `~/.gemini`); the indexed text survives, the row records `source_gone_at`,
/// and the pane says so. A path that exists again has its mark cleared (a
/// changed file is also re-indexed by the ordinary pass, whose upsert resets
/// the mark; this covers a file back unchanged). `session_tools` rows stay:
/// they map tool ids to the session. Returns (newly marked, cleared).
pub fn mark_missing_sources(conn: &Connection) -> Result<(usize, usize)> {
    let mut stmt = conn.prepare("SELECT path, source_gone_at FROM indexed_files")?;
    // Filesystem paths only: a leading '/' or, on Windows, a drive (`C:\...`).
    let candidates = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
        })?
        .collect::<Result<Vec<(String, Option<i64>)>>>()?
        .into_iter()
        .filter(|(p, _)| p.starts_with('/') || std::path::Path::new(p).is_absolute())
        .collect::<Vec<_>>();
    drop(stmt);
    let mut marked = 0usize;
    let mut cleared = 0usize;
    for (path, gone_at) in candidates {
        let exists = std::path::Path::new(&path).exists();
        if exists && gone_at.is_some() {
            conn.execute(
                "UPDATE indexed_files SET source_gone_at = NULL WHERE path = ?1",
                params![path],
            )?;
            cleared += 1;
        } else if !exists && gone_at.is_none() {
            conn.execute(
                "UPDATE indexed_files SET source_gone_at = CAST(strftime('%s','now') AS INTEGER) \
                 WHERE path = ?1",
                params![path],
            )?;
            marked += 1;
        }
    }
    Ok((marked, cleared))
}

/// Total indexed rows — for the scan trace.
/// Newest issue number present in the issues bucket (0 when none) — the
/// Search page's coverage line (issue #251): "issues through #N" tells a user
/// whether an absent result could be un-indexed vs. simply not a keyword
/// match. Keys are `issue:<number>`, so numeric max over the suffix.
pub fn newest_issue_number(conn: &Connection) -> Result<i64> {
    conn.query_row(
        "SELECT COALESCE(MAX(CAST(SUBSTR(file, 7) AS INTEGER)), 0) FROM search_index \
         WHERE file LIKE 'issue:%'",
        [],
        |r| r.get(0),
    )
}

pub fn row_count(conn: &Connection) -> Result<i64> {
    conn.query_row("SELECT count(*) FROM search_index", [], |r| r.get(0))
}

/// Indexed row count per `type` bucket, ordered by type. Powers the Status
/// tab's Search-indexer section.
pub fn counts_by_type(conn: &Connection) -> Result<Vec<(String, i64)>> {
    let mut stmt =
        conn.prepare("SELECT type, count(*) FROM search_index GROUP BY type ORDER BY type")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<Vec<_>>>()?;
    Ok(rows)
}

/// List rows of one `type` bucket, newest-first (no full-text match) — for a
/// reverse-chron browse like the History tab. `date` is epoch seconds stored as
/// text, so sort it numerically. Cheap: an indexed ORDER BY / LIMIT, not a file
/// scan. `snippet`/`rank` are unused here (empty / 0).
pub fn list_by_type(conn: &Connection, kind: &str, limit: usize) -> Result<Vec<Hit>> {
    let mut stmt = conn.prepare(
        "SELECT type, source, date, link, '', 0.0, file, extra, \
                (SELECT source_gone_at FROM indexed_files WHERE path = search_index.file) \
         FROM search_index WHERE type = ?1 \
         ORDER BY CAST(date AS INTEGER) DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![kind, limit as i64], |r| {
            Ok(Hit {
                kind: r.get(0)?,
                source: r.get(1)?,
                date: r.get(2)?,
                link: r.get(3)?,
                snippet: r.get(4)?,
                rank: r.get(5)?,
                key: r.get(6)?,
                extra: r.get(7)?,
                source_gone_at: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;
    Ok(rows)
}

/// Full-text query across buckets, `bm25`-ranked (best first), with a
/// highlighted `snippet()` from the best matching column. Existing columns
/// retain weight 1.0; generated intent is deliberately supplemental at 0.35.
/// `q` must be a valid FTS5 MATCH expression — callers sanitize raw user input.
/// Results are restricted to `types`, or to `SEARCHED_KINDS` when it is empty.
pub fn query(conn: &Connection, q: &str, limit: usize, types: &[String]) -> Result<Vec<Hit>> {
    let mut sql = String::from(
        "SELECT type, source, date, link, \
                snippet(search_index, -1, '[', ']', '…', 40), \
                bm25(search_index, 1.0, 1.0, 1.0, 1.0, 1.0, 0.35), file, extra, \
                (SELECT source_gone_at FROM indexed_files WHERE path = search_index.file) \
         FROM search_index WHERE search_index MATCH ?",
    );
    let mut args: Vec<Value> = vec![Value::Text(q.to_string())];
    let kinds: Vec<&str> = if types.is_empty() {
        SEARCHED_KINDS.to_vec()
    } else {
        types.iter().map(String::as_str).collect()
    };
    sql.push_str(" AND type IN (");
    sql.push_str(&vec!["?"; kinds.len()].join(","));
    sql.push(')');
    args.extend(kinds.iter().map(|k| Value::Text(k.to_string())));
    sql.push_str(" ORDER BY bm25(search_index, 1.0, 1.0, 1.0, 1.0, 1.0, 0.35) LIMIT ?");
    args.push(Value::Integer(limit as i64));

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(args.iter()), |r| {
        Ok(Hit {
            kind: r.get(0)?,
            source: r.get(1)?,
            date: r.get(2)?,
            link: r.get(3)?,
            snippet: r.get(4)?,
            rank: r.get(5)?,
            key: r.get(6)?,
            extra: r.get(7)?,
            source_gone_at: r.get(8)?,
        })
    })?;
    rows.collect()
}

/// Fetch one doc's full stored content by its key (the `file` column) — backs
/// the inline expander's /__search/doc route for commit/issue/history.
pub fn get_doc(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT content FROM search_index WHERE file = ?1 LIMIT 1",
        params![key],
        |r| r.get::<_, String>(0),
    )
    .optional()
}

/// When the scan noticed this doc's original source file was gone (epoch
/// seconds), or None when it exists, is unknown, or is a synthetic key.
pub fn get_source_gone(conn: &Connection, key: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT source_gone_at FROM indexed_files WHERE path = ?1",
            params![key],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten())
}

/// Read the `extra` column for a doc key (the cached structured payload).
pub fn get_extra(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT extra FROM search_index WHERE file = ?1 LIMIT 1",
        params![key],
        |r| r.get::<_, String>(0),
    )
    .optional()
}

// --- Bounded commit-patch capture (issue #250) ---------------------------
//
// The commit indexer feeds `git show` output through these types so that a
// commit's raw patch is sanitized WHILE it is read: retained bytes per commit
// are bounded by PATCH_MAX_TOTAL (+ one line buffer) no matter how large the
// raw patch is. The v0.3.14 cold rebuild accumulated every raw patch before
// sanitizing and drove Bram to ~6 GB RSS on a heavily rewritten repo; one
// commit's raw patch alone was 41.8 MB.

/// Lines longer than this collapse to a marker (minified vendor bumps ride on
/// one line).
pub const PATCH_MAX_LINE: usize = 2000;
/// Retained sanitized text per commit caps here.
pub const PATCH_MAX_TOTAL: usize = 256 * 1024;

/// Incremental, bounded sanitizer for one commit patch. Byte-feed; line
/// buffering stops at PATCH_MAX_LINE + 1 (enough to know the line is long), so
/// a multi-megabyte single line never materializes. Long lines become "[long
/// line elided]\n", retention stops at PATCH_MAX_TOTAL with dropped bytes
/// counted as stripped-line length + 1, and a final "[patch truncated]\n"
/// marker lands when anything was dropped.
pub struct PatchSanitizer {
    out: String,
    line: Vec<u8>,
    line_len: usize, // full length of the current line (bytes), even when not buffered
    last_byte_cr: bool,
    elided: usize,
    dropped: usize,
}

impl PatchSanitizer {
    pub fn new() -> Self {
        Self {
            out: String::new(),
            line: Vec::new(),
            line_len: 0,
            last_byte_cr: false,
            elided: 0,
            dropped: 0,
        }
    }

    fn end_line(&mut self) {
        // `str::lines()` parity: a trailing \r is part of the terminator.
        let mut len = self.line_len;
        if self.last_byte_cr {
            len -= 1;
            if self.line.len() == self.line_len {
                self.line.pop();
            }
        }
        if self.out.len() >= PATCH_MAX_TOTAL {
            self.dropped += len + 1;
        } else if len > PATCH_MAX_LINE {
            self.elided += 1;
            self.out.push_str("[long line elided]\n");
        } else {
            self.out.push_str(&String::from_utf8_lossy(
                &self.line[..len.min(self.line.len())],
            ));
            self.out.push('\n');
        }
        self.line.clear();
        self.line_len = 0;
        self.last_byte_cr = false;
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b == b'\n' {
                self.end_line();
                continue;
            }
            self.line_len += 1;
            self.last_byte_cr = b == b'\r';
            // Buffer one byte past the elision threshold so end_line can tell
            // long from short; the rest of a long line is counted, not stored.
            if self.line.len() <= PATCH_MAX_LINE {
                self.line.push(b);
            }
        }
    }

    pub fn finish(mut self) -> (String, usize, usize) {
        if self.line_len > 0 {
            self.end_line();
        }
        if self.dropped > 0 {
            self.out.push_str("[patch truncated]\n");
        }
        (self.out, self.elided, self.dropped)
    }
}

/// Streaming parser for `git show --format=%x1e%H%x1f --patch` output:
/// splits records on \x1e, the sha header on \x1f, and runs each record's
/// patch body through a PatchSanitizer as bytes arrive. Completed records
/// are returned from feed()/finish() as (sha, (sanitized, elided, dropped)).
pub struct PatchStream {
    header: Vec<u8>,
    in_body: bool,
    sanitizer: PatchSanitizer,
}

impl PatchStream {
    pub fn new() -> Self {
        Self {
            header: Vec::new(),
            in_body: false,
            sanitizer: PatchSanitizer::new(),
        }
    }

    fn take_record(&mut self) -> Option<(String, (String, usize, usize))> {
        let sha = String::from_utf8_lossy(&self.header).trim().to_string();
        self.header.clear();
        let sanitizer = std::mem::replace(&mut self.sanitizer, PatchSanitizer::new());
        self.in_body = false;
        if sha.is_empty() {
            return None;
        }
        Some((sha, sanitizer.finish()))
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Vec<(String, (String, usize, usize))> {
        let mut done = Vec::new();
        let mut rest = chunk;
        while !rest.is_empty() {
            if !self.in_body {
                // Header: bytes up to \x1f are the sha; \x1e closes a record
                // that had no body (or leading noise before the first record).
                match rest.iter().position(|&b| b == 0x1f || b == 0x1e) {
                    Some(pos) => {
                        self.header.extend_from_slice(&rest[..pos]);
                        let delim = rest[pos];
                        rest = &rest[pos + 1..];
                        if delim == 0x1f {
                            self.in_body = true;
                        } else if let Some(rec) = self.take_record() {
                            done.push(rec);
                        }
                    }
                    None => {
                        self.header.extend_from_slice(rest);
                        rest = &[];
                    }
                }
            } else {
                match rest.iter().position(|&b| b == 0x1e) {
                    Some(pos) => {
                        self.sanitizer.feed(&rest[..pos]);
                        rest = &rest[pos + 1..];
                        if let Some(rec) = self.take_record() {
                            done.push(rec);
                        }
                    }
                    None => {
                        self.sanitizer.feed(rest);
                        rest = &[];
                    }
                }
            }
        }
        done
    }

    pub fn finish(mut self) -> Vec<(String, (String, usize, usize))> {
        let mut done = Vec::new();
        if let Some(rec) = self.take_record() {
            done.push(rec);
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, file: &str, source: &str, content: &str) -> IndexRow {
        IndexRow {
            kind: kind.into(),
            source: source.into(),
            date: "2026-07-25".into(),
            link: format!("/{kind}"),
            content: content.into(),
            intent: String::new(),
            file: file.into(),
            tool_ids: None,
            extra: String::new(),
        }
    }

    // issue-379: the boundary this module exists on the wrong side of until
    // now. A credential reaching agent-visible text must not be searchable and
    // must not be retrievable in full from the stored `content`.
    #[test]
    fn a_credential_is_masked_before_it_is_stored_or_indexed() {
        let conn = open_in_memory().unwrap();
        let secret = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let content = format!("export ANTHROPIC_API_KEY={secret}\nand some ordinary prose");
        let r = row("session", "/s/leak.jsonl", "leak", &content);

        let masked = index_doc(&conn, &r, 1, 1).unwrap();
        assert!(masked > 0, "the redactor must report what it masked");

        // Stored content: /__search/doc serves this back verbatim, so the
        // secret must not survive here -- this is the second on-disk artifact
        // the issue is really about.
        let stored = get_doc(&conn, "/s/leak.jsonl").unwrap().unwrap();
        assert!(
            !stored.contains(secret),
            "credential survived into stored content: {stored}"
        );
        assert!(
            stored.contains("ordinary prose"),
            "redaction must not eat the surrounding text: {stored}"
        );

        // And it must not be findable by keyword, which is the incidental
        // retrieval path: nobody has to go looking for it.
        // Searched by a dash-free fragment: FTS5 treats `-` as syntax, so the
        // raw token is not a valid query and would fail for the wrong reason.
        let hits = query(&conn, "AAAAAAAAAAAAAAAAAAAAAAAA", 5, &[]).unwrap();
        assert!(hits.is_empty(), "credential was searchable: {hits:?}");
        // Control: the surrounding text IS still findable, so the assertion
        // above cannot pass merely because indexing failed.
        let ok = query(&conn, "ordinary prose", 5, &[]).unwrap();
        assert!(!ok.is_empty(), "the document must still be indexed");
    }

    // `extra` and `source` go out with every hit, so what `content` hides must
    // not come back beside it; a commit SHA in them is what links open.
    #[test]
    fn a_hits_extra_and_source_are_masked_but_keep_commit_shas() {
        let conn = open_in_memory().unwrap();
        let secret = &format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        let sha = "0a663cb6f1e2d3c4b5a697887766554433221100";
        let url = format!("https://github.com/judell/bram/commit/{sha}");
        let mut r = row(
            "worklist-history",
            "history:1",
            &format!("rotate {secret}"),
            "rotate the key",
        );
        r.extra = serde_json::json!({
            "commitSha": sha,
            "phases": [{ "body": format!("he said \"TOKEN=hunter2value\" and {secret}"),
                         "commitUrl": url }],
        })
        .to_string();
        index_doc(&conn, &r, 1, 1).unwrap();
        let read = || query(&conn, "rotate", 5, &[]).unwrap().remove(0);
        let hit = read();
        assert!(!hit.source.contains(secret), "{}", hit.source);
        assert!(!hit.extra.contains(secret), "{}", hit.extra);
        assert!(!hit.extra.contains("hunter2value"), "{}", hit.extra);
        let extra: serde_json::Value = serde_json::from_str(&hit.extra).expect("still JSON");
        assert_eq!(extra["commitSha"], sha);
        assert_eq!(extra["phases"][0]["commitUrl"], url);

        // A cached list is read back, changed and stored again.
        r.extra = hit.extra.clone();
        index_doc(&conn, &r, 2, 1).unwrap();
        assert_eq!(read().extra, hit.extra);
    }

    #[test]
    fn a_cached_list_is_not_a_search_hit() {
        let conn = open_in_memory().unwrap();
        let mut list = row("issue-list", "issues:list", "", "");
        list.extra = "[]".into();
        index_doc(&conn, &list, 0, 0).unwrap();
        index_doc(&conn, &row("issue", "issue:1", "#1 An issue", "body"), 1, 1).unwrap();
        let keys: Vec<String> = query(&conn, "issue", 5, &[])
            .unwrap()
            .into_iter()
            .map(|h| h.key)
            .collect();
        assert_eq!(keys, ["issue:1"]);
        assert!(query(&conn, "list", 5, &[]).unwrap().is_empty());
    }

    fn seed(conn: &Connection) {
        for (kind, file, source, content) in [
            (
                "session",
                "/s/1.jsonl",
                "Fix drag reorder",
                "the queue items are now drag reorderable via dnd-list",
            ),
            (
                "commit",
                "/c/abc",
                "abc123",
                "Make queue items drag-reorderable via vendored xmlui-dnd-list",
            ),
            (
                "issue",
                "/i/230",
                "#230",
                "unified full text search across sessions commits issues",
            ),
        ] {
            index_doc(conn, &row(kind, file, source, content), 1, 1).unwrap();
        }
    }

    #[test]
    fn fts5_is_compiled_in_and_matches() {
        // CREATE VIRTUAL TABLE … USING fts5 in ensure_schema() fails unless
        // FTS5 is compiled into the bundled SQLite — this is the guardrail.
        let conn = open_in_memory().expect("FTS5 must be compiled into bundled SQLite");
        seed(&conn);

        let hits = query(&conn, "drag", 10, &[]).unwrap();
        assert_eq!(hits.len(), 2, "two rows mention drag");
        assert!(
            hits.iter().all(|h| h.snippet.contains('[')),
            "snippet() highlights"
        );
        let ranks: Vec<f64> = hits.iter().map(|h| h.rank).collect();
        assert!(ranks.windows(2).all(|w| w[0] <= w[1]), "bm25-ordered");

        let issues = query(&conn, "unified", 10, &[]).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, "issue");

        // Facet filter restricts to the requested types.
        let only_commit = query(&conn, "queue", 10, &["commit".to_string()]).unwrap();
        assert!(
            only_commit.iter().all(|h| h.kind == "commit"),
            "types filter applied"
        );
        assert!(!only_commit.is_empty(), "commit row matches 'queue'");
    }

    #[test]
    fn skip_unchanged_and_reindex_changed() {
        let conn = open_in_memory().unwrap();
        index_doc(
            &conn,
            &row("session", "/s/1.jsonl", "t", "alpha content"),
            100,
            10,
        )
        .unwrap();
        assert_eq!(row_count(&conn).unwrap(), 1);

        // Same mtime/size → skip (no duplicate).
        assert!(!needs_index(&conn, "/s/1.jsonl", 100, 10).unwrap());

        // Changed mtime → reindex replaces the row, not duplicates it.
        assert!(needs_index(&conn, "/s/1.jsonl", 200, 12).unwrap());
        index_doc(
            &conn,
            &row("session", "/s/1.jsonl", "t", "beta content"),
            200,
            12,
        )
        .unwrap();
        assert_eq!(
            row_count(&conn).unwrap(),
            1,
            "reindex replaces, not appends"
        );
        assert_eq!(
            query(&conn, "alpha", 10, &[]).unwrap().len(),
            0,
            "old content gone"
        );
        assert_eq!(
            query(&conn, "beta", 10, &[]).unwrap().len(),
            1,
            "new content present"
        );
    }

    #[test]
    fn generated_intent_is_searchable_but_ranked_below_primary_content() {
        let conn = open_in_memory().unwrap();
        let raw = row("session", "/s/raw.jsonl", "raw", "inspect durable cache");
        index_doc(&conn, &raw, 1, 1).unwrap();
        let mut enriched = row(
            "session",
            "/s/intent.jsonl",
            "intent",
            "unrelated primary words",
        );
        enriched.intent = "inspect durable cache".to_string();
        index_doc(&conn, &enriched, 1, 1).unwrap();

        let hits = query(&conn, "inspect", 10, &["session".to_string()]).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits[0].key, "/s/raw.jsonl",
            "raw transcript text should rank first"
        );
        assert!(
            hits.iter()
                .find(|h| h.key == "/s/intent.jsonl")
                .unwrap()
                .snippet
                .contains("[inspect]"),
            "an intent-only match should provide a visible highlighted snippet"
        );
    }

    #[test]
    fn session_tool_mapping_tracks_replacement_and_supports_targeting() {
        let conn = open_in_memory().unwrap();
        let mut first = row("session", "/s/1.jsonl", "one", "alpha");
        first.tool_ids = Some(vec!["tool-a".into(), "tool-b".into()]);
        index_doc(&conn, &first, 1, 1).unwrap();
        assert_eq!(
            session_paths_for_tools(&conn, &["tool-b".into()]).unwrap(),
            vec!["/s/1.jsonl"]
        );

        let mut replacement = row("session", "/s/1.jsonl", "one", "beta");
        replacement.tool_ids = Some(vec!["tool-c".into()]);
        index_doc(&conn, &replacement, 2, 2).unwrap();
        assert!(session_paths_for_tools(&conn, &["tool-b".into()])
            .unwrap()
            .is_empty());
        assert_eq!(
            session_paths_for_tools(&conn, &["tool-c".into()]).unwrap(),
            vec!["/s/1.jsonl"]
        );

        let intent_only = row("session", "/s/1.jsonl", "one", "gamma");
        index_doc(&conn, &intent_only, 2, 2).unwrap();
        assert_eq!(
            session_paths_for_tools(&conn, &["tool-c".into()]).unwrap(),
            vec!["/s/1.jsonl"],
            "intent-only row replacement must preserve the routing map"
        );
    }

    // issue-250 regression: multi-megabyte historical patches must index with
    // truncation AND with bounded retained bytes during capture.
    #[test]
    fn patch_stream_bounds_retention_and_keeps_the_exact_text() {
        // Three commits: a 5 MB many-line patch, a single 4 MB line, a small one.
        let big_lines = format!("{}\n", "x".repeat(200));
        let big = big_lines.repeat(25_000); // ~5 MB
        let one_line = format!("diff --git a b\n{}\n", "y".repeat(4 * 1024 * 1024));
        let small = "diff --git a b\n+hello\n".to_string();
        let raw = format!(
            "\u{1e}aaa\u{1f}{}\u{1e}bbb\u{1f}{}\u{1e}ccc\u{1f}{}",
            big, one_line, small
        );

        let mut stream = PatchStream::new();
        let mut records = Vec::new();
        let mut max_retained = 0;
        for chunk in raw.as_bytes().chunks(8 * 1024) {
            records.extend(stream.feed(chunk));
            max_retained =
                max_retained.max(stream.sanitizer.out.len() + stream.sanitizer.line.len());
        }
        records.extend(stream.finish());

        assert_eq!(
            records
                .iter()
                .map(|(sha, _)| sha.as_str())
                .collect::<Vec<_>>(),
            vec!["aaa", "bbb", "ccc"]
        );
        // The exact text, so a byte lost or doubled at a chunk or record
        // boundary fails.
        let kept = PATCH_MAX_TOTAL.div_ceil(big_lines.len());
        let (text, elided, dropped) = &records[0].1;
        assert!(*text == big_lines.repeat(kept) + "[patch truncated]\n");
        assert_eq!((*elided, *dropped), (0, (25_000 - kept) * big_lines.len()));
        assert_eq!(
            records[1].1,
            ("diff --git a b\n[long line elided]\n".to_string(), 1, 0)
        );
        assert_eq!(records[2].1, (small, 0, 0));
        // …and capture never retained more than the cap + one line buffer.
        assert!(
            max_retained <= PATCH_MAX_TOTAL + PATCH_MAX_LINE + 2,
            "retained {} exceeds bound",
            max_retained
        );
    }

    #[test]
    fn missing_sources_are_marked_not_removed_and_clear_on_return() {
        use std::io::Write;
        let conn = open_in_memory().unwrap();
        let mut path = std::env::temp_dir();
        path.push(format!("bram-gone-{}.jsonl", std::process::id()));
        writeln!(std::fs::File::create(&path).unwrap(), "x").unwrap();
        let key = path.to_string_lossy().to_string();

        index_doc(&conn, &row("session", &key, "kept", "alpha"), 1, 1).unwrap();
        index_doc(&conn, &row("commit", "commit:abc123", "abc", "gamma"), 1, 1).unwrap();
        index_doc(
            &conn,
            &row("session", "/no/such/never-there.jsonl", "ghost", "beta"),
            1,
            1,
        )
        .unwrap();

        // Everything present or synthetic stays unmarked; the ghost is marked.
        assert_eq!(mark_missing_sources(&conn).unwrap(), (1, 0));
        assert_eq!(mark_missing_sources(&conn).unwrap(), (0, 0), "idempotent");
        assert_eq!(row_count(&conn).unwrap(), 3, "nothing is deleted");
        let ghost = query(&conn, "beta", 10, &[]).unwrap();
        assert_eq!(ghost.len(), 1, "gone transcript still searchable");
        assert!(ghost[0].source_gone_at.is_some());
        assert!(get_source_gone(&conn, "/no/such/never-there.jsonl")
            .unwrap()
            .is_some());
        assert!(get_doc(&conn, "/no/such/never-there.jsonl")
            .unwrap()
            .is_some());
        assert!(query(&conn, "alpha", 10, &[]).unwrap()[0]
            .source_gone_at
            .is_none());
        assert!(query(&conn, "gamma", 10, &[]).unwrap()[0]
            .source_gone_at
            .is_none());

        // The real file goes away, then comes back.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(mark_missing_sources(&conn).unwrap(), (1, 0));
        assert!(query(&conn, "alpha", 10, &[]).unwrap()[0]
            .source_gone_at
            .is_some());
        writeln!(std::fs::File::create(&path).unwrap(), "x").unwrap();
        // Back unchanged: the reconcile alone clears the mark.
        assert_eq!(mark_missing_sources(&conn).unwrap(), (0, 1));
        assert!(!needs_index(&conn, &key, 1, 1).unwrap());
        assert!(query(&conn, "alpha", 10, &[]).unwrap()[0]
            .source_gone_at
            .is_none());

        // Gone again, then back changed: the ordinary re-index replaces the
        // row (no duplicate) and its upsert drops the mark.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(mark_missing_sources(&conn).unwrap(), (1, 0));
        writeln!(std::fs::File::create(&path).unwrap(), "xy").unwrap();
        assert!(needs_index(&conn, &key, 2, 3).unwrap());
        index_doc(&conn, &row("session", &key, "kept", "alpha delta"), 2, 3).unwrap();
        assert_eq!(row_count(&conn).unwrap(), 3, "no duplicate row");
        let again = query(&conn, "delta", 10, &[]).unwrap();
        assert_eq!(again.len(), 1);
        assert!(again[0].source_gone_at.is_none(), "reindex clears the mark");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn source_gone_column_is_added_to_an_old_bookkeeping_table() {
        let conn = open_in_memory().unwrap();
        conn.execute_batch(
            "DROP TABLE indexed_files; \
             CREATE TABLE indexed_files(path TEXT PRIMARY KEY, mtime INTEGER, size INTEGER, \
               rowid_ref INTEGER, indexed_at INTEGER); \
             UPDATE schema_meta SET value = 1;",
        )
        .unwrap();
        migrate_bookkeeping(&conn, false);
        assert!(get_source_gone(&conn, "/x").unwrap().is_none());
        let has: i64 = conn
            .query_row(
                "SELECT count(*) FROM pragma_table_info('indexed_files') WHERE name='source_gone_at'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(has, 1);
    }

    #[test]
    fn index_doc_waits_for_another_writer() {
        let path = std::env::temp_dir().join(format!("bram-index-{}.db", uuid::Uuid::new_v4()));
        let p = path.to_string_lossy().to_string();
        let first = open(&p).unwrap();
        let second = open(&p).unwrap();
        first.execute_batch("BEGIN IMMEDIATE").unwrap();
        first
            .execute("INSERT INTO session_tools VALUES ('t', '/s.jsonl')", [])
            .unwrap();
        let writer = std::thread::spawn(move || {
            index_doc(&second, &row("commit", "commit:1", "c", "words"), 1, 0).map(|_| ())
        });
        std::thread::sleep(std::time::Duration::from_millis(80));
        first.execute_batch("COMMIT").unwrap();
        let got = writer.join().unwrap();
        drop(first);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{p}{ext}"));
        }
        got.unwrap();
    }

    #[test]
    fn a_rebuild_keeps_sessions_whose_source_is_gone() {
        let conn = open_in_memory().unwrap();
        let gone = std::env::temp_dir().join(format!("bram-gone-{}.jsonl", uuid::Uuid::new_v4()));
        let gone = gone.to_string_lossy().to_string();
        // Gone since the last pass, so not marked yet when the bump arrives.
        index_doc(
            &conn,
            &row("session", &gone, "gone", "the lost aardvark plan"),
            5,
            6,
        )
        .unwrap();
        index_doc(
            &conn,
            &row("commit", "commit:1", "c", "aardvark commit"),
            1,
            0,
        )
        .unwrap();
        let bump = || {
            conn.execute_batch(&format!("PRAGMA user_version = {};", SCHEMA_VERSION - 1))
                .unwrap();
            ensure_schema(&conn).unwrap();
        };
        bump();
        // A second bump before the indexer has put them back.
        bump();
        assert_eq!(row_count(&conn).unwrap(), 0, "the open tokenizes nothing");
        assert_eq!(restore_gone_sources(&conn).unwrap(), 1);
        let hits = query(&conn, "aardvark", 10, &[]).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].key, gone);
        assert!(hits[0].source_gone_at.is_some());
        assert!(!needs_index(&conn, &gone, 5, 6).unwrap());
        assert_eq!(restore_gone_sources(&conn).unwrap(), 0);
    }
}
