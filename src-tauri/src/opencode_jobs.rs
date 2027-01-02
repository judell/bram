//! Whether OpenCode's database can say when a subagent's commands finish.
//! An older OpenCode (2.2.0) has no `job` table, so Bram can't free a
//! subagent's item by itself and tells the user to update
//! (first-opencode-session-claims-its-name). OpenCode only: no other agent's
//! hold is released from a database.
use rusqlite::Connection;

pub(crate) const UPDATE_ACTION: &str = "Update OpenCode";

/// True only for a database that was read, has tables, and has no `job` among
/// them. One that is busy, unreadable or still empty isn't evidence of an old
/// OpenCode.
pub(crate) fn lacks_job_table(db: &Connection) -> bool {
    db.query_row(
        "SELECT COUNT(*) > 0 AND SUM(name = 'job') = 0 FROM sqlite_master WHERE type = 'table'",
        [],
        |r| r.get::<_, Option<bool>>(0),
    )
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// The Status tab's row, or None when there is nothing to say.
pub(crate) fn status_row(db: Option<&Connection>) -> Option<serde_json::Value> {
    db.is_some_and(lacks_job_table).then(|| {
        serde_json::json!({
            "signal": "OpenCode version",
            "level": "warn",
            "state": "too old",
            "detail": "This OpenCode is too old for Bram to see when its subagents finish, so their Worklist items stay held until you click Release.",
            "seen": "",
            "action": UPDATE_ACTION,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(sql: &str) -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(sql).unwrap();
        db
    }

    #[test]
    fn a_database_without_the_table_asks_for_an_update() {
        let old = db("CREATE TABLE session_v2(id)");
        assert!(lacks_job_table(&old));
        let row = status_row(Some(&old)).unwrap();
        assert_eq!(row["level"], "warn");
        assert_eq!(row["action"], "Update OpenCode");
    }

    #[test]
    fn a_database_with_the_table_says_nothing() {
        let new = db("CREATE TABLE session_v2(id); CREATE TABLE job(session_id, status)");
        assert!(!lacks_job_table(&new));
        assert!(status_row(Some(&new)).is_none());
    }

    #[test]
    fn no_database_an_empty_one_and_an_unreadable_one_say_nothing() {
        assert!(status_row(None).is_none());
        assert!(!lacks_job_table(&db("")));
        let path = std::env::temp_dir().join(format!("bram-opencode-jobs-{}", std::process::id()));
        std::fs::write(&path, [b'x'; 4096]).unwrap();
        let unreadable = Connection::open(&path).unwrap();
        assert!(!lacks_job_table(&unreadable));
        drop(unreadable);
        let _ = std::fs::remove_file(&path);
    }
}
