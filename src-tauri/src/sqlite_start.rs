//! Opening an SQLite file that other programs may be opening at the same moment.
//!
//! The app, the background service and every `monkey` command use the same files,
//! and any of them can be the first. Any of them can also be ended at any point,
//! because somebody closes the app or the computer loses power.

use std::time::{Duration, Instant};

use rusqlite::{Connection, ErrorCode};

const WAL_DEADLINE: Duration = Duration::from_secs(12);
const WAL_PAUSE: Duration = Duration::from_millis(45);

/// Switches the file to write-ahead logging.
///
/// When two programs open a new file together, SQLite answers the second one with
/// "database is locked" at once: the busy timeout does not cover this switch. So a
/// busy file is tried again, and any other failure is returned.
pub fn use_wal(connection: &Connection) -> rusqlite::Result<()> {
    let deadline = Instant::now() + WAL_DEADLINE;
    loop {
        match connection.execute_batch("PRAGMA journal_mode = WAL;") {
            Err(rusqlite::Error::SqliteFailure(ref cause, _))
                if matches!(
                    cause.code,
                    ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked
                ) && Instant::now() < deadline =>
            {
                std::thread::sleep(WAL_PAUSE);
            }
            answer => return answer,
        }
    }
}

/// Runs an update of the tables that an earlier try may have left halfway.
///
/// Up to 1.14.0 every statement of an update was saved on its own. If the program
/// was ended between two of them, the next start ran the whole update again, failed
/// at the first column or table that was there already, and so did every start after
/// it. This runs one statement after the other, without those whose column, table or
/// index exists.
///
/// Only for updates that were released before they ran in a transaction: later ones
/// cannot be left halfway, and there a column that exists already is a mistake. The
/// statements are ours, and none of them has a semicolon inside.
pub fn finish_interrupted_update(connection: &Connection, sql: &str) -> rusqlite::Result<()> {
    for statement in sql.split(';').filter(|text| !text.trim().is_empty()) {
        if !is_done(connection, statement)? {
            connection.execute_batch(statement)?;
        }
    }
    Ok(())
}

fn is_done(connection: &Connection, statement: &str) -> rusqlite::Result<bool> {
    let words: Vec<&str> = statement.split_whitespace().collect();
    match words[..] {
        ["ALTER", "TABLE", table, "ADD", "COLUMN", column, ..] => connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
            [table, column],
            |row| row.get(0),
        ),
        ["CREATE", "TABLE" | "INDEX", name, ..] => connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = ?1)",
            [name],
            |row| row.get(0),
        ),
        _ => Ok(false),
    }
}
