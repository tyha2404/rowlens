//! Whether a T-SQL batch only reads. SQL Server has no read-only session (its
//! `ApplicationIntent=ReadOnly` is a routing hint), so the driver refuses
//! anything here that could write before it is sent.

use crate::Dialect;
use crate::lexer::{Lexer, Token, TokenKind};

/// Statements a batch may start with. Anything else is either a write or a
/// bare procedure name (`sp_rename ...` runs without `EXEC` when it is first).
const STARTS: [&str; 22] = [
    "SELECT",
    "WITH",
    "SET",
    "DECLARE",
    "BEGIN",
    "COMMIT",
    "ROLLBACK",
    "SAVE",
    "IF",
    "WHILE",
    "PRINT",
    "USE",
    "WAITFOR",
    "RAISERROR",
    "THROW",
    "RETURN",
    "GOTO",
    "OPEN",
    "FETCH",
    "CLOSE",
    "DEALLOCATE",
    "EXEC",
];

/// Reserved T-SQL words that write, change permissions or run something this
/// check cannot see into. Being reserved, they can only be identifiers when
/// quoted, and quoted identifiers are not words.
const WRITES: [&str; 25] = [
    "INSERT",
    "UPDATE",
    "DELETE",
    "MERGE",
    "TRUNCATE",
    "CREATE",
    "ALTER",
    "DROP",
    "GRANT",
    "REVOKE",
    "DENY",
    "BACKUP",
    "RESTORE",
    "DBCC",
    "KILL",
    "RECONFIGURE",
    "SHUTDOWN",
    "WRITETEXT",
    "UPDATETEXT",
    "OPENQUERY",
    "OPENROWSET",
    "SETUSER",
    "REVERT",
    "LOAD",
    "DUMP",
];

/// System procedures that only report.
const READ_PROCEDURES: [&str; 14] = [
    "SP_HELP",
    "SP_HELPTEXT",
    "SP_HELPINDEX",
    "SP_HELPCONSTRAINT",
    "SP_HELPDB",
    "SP_WHO",
    "SP_WHO2",
    "SP_LOCK",
    "SP_COLUMNS",
    "SP_TABLES",
    "SP_PKEYS",
    "SP_FKEYS",
    "SP_DATABASES",
    "SP_DEPENDS",
];

/// `Err` names the first thing in a T-SQL batch that is not known to be a
/// read. Errs on the side of refusing.
pub fn check_tsql_read_only(sql: &str) -> Result<(), String> {
    let tokens: Vec<Token> = Lexer::new(sql, Dialect::SqlServer)
        .filter(|t| !t.is_trivia())
        .collect();
    let word = |i: usize| -> Option<String> {
        let t = tokens.get(i)?;
        (t.kind == TokenKind::Word).then(|| t.text(sql).to_ascii_uppercase())
    };
    // Leading `;` and `(` may come before the first statement.
    let Some(first) = tokens
        .iter()
        .position(|t| t.kind != TokenKind::Punct || !matches!(t.text(sql), ";" | "("))
    else {
        return Ok(());
    };
    match word(first) {
        Some(w) if STARTS.contains(&w.as_str()) || w == "EXECUTE" => {}
        Some(w) => return Err(w),
        None => return Err(tokens[first].text(sql).to_owned()),
    }
    for i in first..tokens.len() {
        let Some(w) = word(i) else { continue };
        let next = word(i + 1);
        match w.as_str() {
            "EXEC" | "EXECUTE" => {
                // `EXEC [sys.]sp_help ...`; a string or a variable can be anything.
                let mut name = i + 1;
                while tokens
                    .get(name + 1)
                    .is_some_and(|t| t.kind == TokenKind::Punct && t.text(sql) == ".")
                {
                    name += 2;
                }
                if !word(name).is_some_and(|n| READ_PROCEDURES.contains(&n.as_str())) {
                    return Err("EXEC".into());
                }
            }
            // `FETCH ... INTO @x` fills variables; `SELECT ... INTO t` creates a table.
            "INTO"
                if !tokens
                    .get(i + 1)
                    .is_some_and(|t| t.text(sql).starts_with('@')) =>
            {
                return Err("SELECT INTO".into());
            }
            "ENABLE" | "DISABLE" if next.as_deref() == Some("TRIGGER") => {
                return Err(format!("{w} TRIGGER"));
            }
            // Sequences move on when read.
            "NEXT" if next.as_deref() == Some("VALUE") && word(i + 2).as_deref() == Some("FOR") => {
                return Err("NEXT VALUE FOR".into());
            }
            w if WRITES.contains(&w) => return Err(w.to_owned()),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check_tsql_read_only as check;

    #[test]
    fn reads_pass() {
        for sql in [
            "SELECT 1",
            "  -- DELETE FROM t\nSELECT 'DROP TABLE x', [update], \"delete\" FROM t",
            "WITH a AS (SELECT 1 AS n) SELECT * FROM a",
            "SELECT TOP 10 * FROM dbo.t WHERE updated_at > '2024' ORDER BY id",
            "SET SHOWPLAN_XML ON",
            "BEGIN TRANSACTION",
            "SAVE TRANSACTION x",
            "ROLLBACK",
            "DECLARE @n int; SELECT @n = count(*) FROM t; PRINT @n",
            "EXEC sp_help 'dbo.t'",
            "EXEC sys.sp_columns 't'",
            "FETCH NEXT FROM c INTO @a",
            "",
            ";",
        ] {
            assert_eq!(check(sql), Ok(()), "{sql}");
        }
    }

    #[test]
    fn writes_are_refused() {
        for sql in [
            "INSERT INTO t VALUES (1)",
            "delete from t",
            "SELECT 1; DELETE FROM t",
            "SELECT 1 DELETE FROM t",
            "WITH a AS (SELECT 1 AS n) UPDATE t SET x = 1",
            "SELECT * INTO copy FROM t",
            "SELECT * INTO [copy] FROM t",
            "IF 1 = 1 DROP TABLE t",
            "EXEC('DELETE FROM t')",
            "EXEC dbo.do_things",
            "EXECUTE sp_rename 'a', 'b'",
            "sp_rename 'a', 'b'",
            "[sp_rename] 'a', 'b'",
            "SELECT NEXT VALUE FOR s",
            "SELECT 1; DISABLE TRIGGER x ON t",
            "SELECT * FROM OPENQUERY(srv, 'DELETE FROM t')",
            "/* x */ TRUNCATE TABLE t",
            "(SELECT 1); MERGE t USING s ON 1 = 1 WHEN MATCHED THEN DELETE;",
        ] {
            assert!(check(sql).is_err(), "{sql}");
        }
    }
}
