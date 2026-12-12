//! Statements of databases that are not SQL.
//!
//! MongoDB takes command documents (`{"find": "users", "limit": 20}`) and
//! Redis takes commands (`GET key`). The editor still needs to know where one
//! statement ends, which one the cursor is in, and whether a statement changes
//! data (to confirm it on Production). Like the SQL tools these never fail and
//! work on half-typed text.

use std::ops::Range;

use crate::analyze::{Analysis, StatementKind};
use crate::split::Statement;

/// How a non-SQL database writes its statements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandStyle {
    /// One JSON object per statement; it may span lines (MongoDB).
    Json,
    /// One command per line (Redis).
    Lines,
}

/// Split `text` into statements.
pub fn split_commands(text: &str, style: CommandStyle) -> Vec<Statement> {
    let ranges = match style {
        CommandStyle::Json => json_objects(text),
        CommandStyle::Lines => command_lines(text),
    };
    ranges
        .into_iter()
        .map(|range| Statement {
            text: text[range.clone()].to_owned(),
            range,
        })
        .collect()
}

/// The statement the cursor is in, else the nearest one above it, else the
/// first one below.
pub fn command_at(text: &str, offset: usize, style: CommandStyle) -> Option<Statement> {
    let all = split_commands(text, style);
    all.iter()
        .find(|s| s.range.start <= offset && offset <= s.range.end)
        .or_else(|| all.iter().rev().find(|s| s.range.end <= offset))
        .or_else(|| all.first())
        .cloned()
}

/// A statement that shows the contents of `name` (a collection or a key).
pub fn browse_command(style: CommandStyle, name: &str, limit: usize) -> String {
    match style {
        CommandStyle::Json => format!("{{\"find\": {}, \"limit\": {limit}}}", json_string(name)),
        CommandStyle::Lines => format!("VIEW {} {limit}", redis_arg(name)),
    }
}

/// A statement that counts the documents of a collection, or reads the type of
/// a key.
pub fn count_command(style: CommandStyle, name: &str) -> String {
    match style {
        CommandStyle::Json => format!("{{\"count\": {}}}", json_string(name)),
        CommandStyle::Lines => format!("TYPE {}", redis_arg(name)),
    }
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn redis_arg(s: &str) -> String {
    if !s.is_empty() && !s.contains(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '\\')) {
        return s.to_owned();
    }
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Byte ranges of the top-level `{ … }` objects, ignoring strings and `//`
/// comment lines between them. An object that is not closed yet runs to the
/// end of the text, so a half-typed statement can still be run (and rejected
/// by the server with its own message).
fn json_objects(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let (mut in_string, mut escaped) = (false, false);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else if depth == 0 && b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        } else {
            match b {
                b'"' => in_string = true,
                b'{' | b'[' => {
                    if depth == 0 {
                        start = i;
                    }
                    depth += 1;
                }
                b'}' | b']' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        out.push(start..i + 1);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    if depth > 0 {
        out.push(start..text.len());
    }
    out
}

/// Byte ranges of the non-empty lines, without surrounding whitespace.
fn command_lines(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut pos = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            let lead = line.len() - line.trim_start().len();
            let start = pos + lead;
            out.push(start..start + trimmed.len());
        }
        pos += line.len();
    }
    out
}

/// Commands that only read, in `redis-cli` spelling. Anything else is treated
/// as a change.
const REDIS_READS: &[&str] = &[
    "GET",
    "MGET",
    "GETRANGE",
    "STRLEN",
    "EXISTS",
    "TYPE",
    "TTL",
    "PTTL",
    "EXPIRETIME",
    "KEYS",
    "SCAN",
    "RANDOMKEY",
    "DBSIZE",
    "OBJECT",
    "DUMP",
    "HGET",
    "HMGET",
    "HGETALL",
    "HKEYS",
    "HVALS",
    "HLEN",
    "HEXISTS",
    "HSCAN",
    "HSTRLEN",
    "LRANGE",
    "LLEN",
    "LINDEX",
    "LPOS",
    "SMEMBERS",
    "SCARD",
    "SISMEMBER",
    "SMISMEMBER",
    "SRANDMEMBER",
    "SSCAN",
    "SINTER",
    "SUNION",
    "SDIFF",
    "ZRANGE",
    "ZRANGEBYSCORE",
    "ZREVRANGE",
    "ZREVRANGEBYSCORE",
    "ZRANGEBYLEX",
    "ZCARD",
    "ZCOUNT",
    "ZSCORE",
    "ZRANK",
    "ZREVRANK",
    "ZSCAN",
    "XRANGE",
    "XREVRANGE",
    "XLEN",
    "XINFO",
    "XREAD",
    "PFCOUNT",
    "GEOPOS",
    "GEODIST",
    "GEOSEARCH",
    "BITCOUNT",
    "BITPOS",
    "GETBIT",
    "INFO",
    "PING",
    "ECHO",
    "TIME",
    "LASTSAVE",
    "SLOWLOG",
    "CLIENT",
    "COMMAND",
    "MEMORY",
    "LATENCY",
    "CONFIG",
    "ROLE",
    "VIEW",
];

/// Commands that deserve a confirmation however they are used.
const REDIS_DANGEROUS: &[(&str, &str)] = &[
    ("FLUSHALL", "FLUSHALL deletes every key in every database"),
    ("FLUSHDB", "FLUSHDB deletes every key in the database"),
    ("SHUTDOWN", "SHUTDOWN stops the server"),
    ("DEBUG", "DEBUG can crash or stall the server"),
    ("REPLICAOF", "REPLICAOF changes the server's replication"),
    ("SLAVEOF", "SLAVEOF changes the server's replication"),
    ("MIGRATE", "MIGRATE moves keys to another server"),
];

/// Classify one statement.
pub fn analyze_command(text: &str, style: CommandStyle) -> Analysis {
    match style {
        CommandStyle::Json => analyze_json(text),
        CommandStyle::Lines => analyze_line(text),
    }
}

fn analysis(keyword: String, modifies: bool, danger: Option<String>) -> Analysis {
    Analysis {
        kind: if modifies {
            StatementKind::Dml
        } else {
            StatementKind::Query
        },
        keyword,
        modifies,
        danger,
        implicit_commit: false,
    }
}

fn analyze_line(text: &str) -> Analysis {
    let mut words = text.split_whitespace();
    let name = words.next().unwrap_or("").to_ascii_uppercase();
    let second = words.next().unwrap_or("").to_ascii_uppercase();
    // `CONFIG GET` reads, `CONFIG SET` writes; `CLIENT LIST` reads, `CLIENT KILL`
    // changes the server.
    let modifies = match name.as_str() {
        "CONFIG" => second != "GET",
        "CLIENT" => !matches!(second.as_str(), "LIST" | "ID" | "INFO" | "GETNAME"),
        "COMMAND" | "MEMORY" | "LATENCY" | "SLOWLOG" => {
            matches!(second.as_str(), "RESET" | "PURGE")
        }
        _ => !REDIS_READS.contains(&name.as_str()),
    };
    let danger = REDIS_DANGEROUS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, why)| (*why).to_owned())
        .or_else(|| {
            (name == "CONFIG" && modifies)
                .then(|| "CONFIG changes the server's settings".to_owned())
        });
    analysis(name, modifies, danger)
}

/// First key of the JSON object, which names the command.
fn json_command_name(text: &str) -> String {
    let t = text
        .trim_start()
        .strip_prefix('{')
        .unwrap_or("")
        .trim_start();
    let Some(t) = t.strip_prefix('"') else {
        return String::new();
    };
    t.split('"').next().unwrap_or("").to_owned()
}

const MONGO_READS: &[&str] = &[
    "find",
    "aggregate",
    "count",
    "distinct",
    "getmore",
    "listcollections",
    "listdatabases",
    "listindexes",
    "ping",
    "buildinfo",
    "collstats",
    "dbstats",
    "hello",
    "ismaster",
    "serverstatus",
    "hostinfo",
    "connectionstatus",
    "whatsmyuri",
    "explain",
    "currentop",
];

fn analyze_json(text: &str) -> Analysis {
    let name = json_command_name(text);
    let lower = name.to_ascii_lowercase();
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let writes_out =
        lower == "aggregate" && (compact.contains("\"$out\"") || compact.contains("\"$merge\""));
    let modifies = writes_out || !MONGO_READS.contains(&lower.as_str());
    let danger = match lower.as_str() {
        "drop" => Some("drop deletes the collection and its documents".to_owned()),
        "dropdatabase" => Some("dropDatabase deletes the whole database".to_owned()),
        "dropindexes" => Some("dropIndexes removes indexes".to_owned()),
        "delete" if compact.contains("\"q\":{}") => {
            Some("delete with an empty filter removes every document".to_owned())
        }
        "update" if compact.contains("\"q\":{}") => {
            Some("update with an empty filter changes every document".to_owned())
        }
        _ if writes_out => Some("this pipeline writes its result into a collection".to_owned()),
        _ => None,
    };
    analysis(name.to_ascii_uppercase(), modifies, danger)
}

#[cfg(test)]
mod tests {
    use super::*;

    const J: CommandStyle = CommandStyle::Json;
    const L: CommandStyle = CommandStyle::Lines;

    fn texts(s: &str, style: CommandStyle) -> Vec<String> {
        split_commands(s, style)
            .into_iter()
            .map(|s| s.text)
            .collect()
    }

    #[test]
    fn json_statements_may_span_lines_and_hold_semicolons() {
        let src =
            "{\"find\": \"a\",\n \"filter\": {\"t\": \"x; y {\"}}\n\n// next\n{\"count\": \"a\"}";
        let t = texts(src, J);
        assert_eq!(t.len(), 2);
        assert!(t[0].contains("x; y {") && t[0].ends_with("}}"));
        assert_eq!(t[1], "{\"count\": \"a\"}");
    }

    #[test]
    fn an_unclosed_object_runs_to_the_end() {
        assert_eq!(texts("{\"find\": \"a\"", J), vec!["{\"find\": \"a\""]);
        assert!(texts("   ", J).is_empty());
    }

    #[test]
    fn escaped_quotes_do_not_end_a_string() {
        let t = texts(r#"{"a": "q\"}"} {"b": 1}"#, J);
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn redis_statements_are_lines() {
        let src = "GET a\n\n  SET b 1  \n# note\nDEL b";
        assert_eq!(texts(src, L), ["GET a", "SET b 1", "DEL b"]);
        let all = split_commands(src, L);
        assert_eq!(&src[all[1].range.clone()], "SET b 1");
    }

    #[test]
    fn the_statement_at_the_cursor_is_found() {
        let src = "GET a\nSET b 1\nDEL b";
        assert_eq!(command_at(src, 8, L).unwrap().text, "SET b 1");
        // On an empty line: the nearest above.
        let src = "GET a\n\nDEL b";
        assert_eq!(command_at(src, 6, L).unwrap().text, "GET a");
        let src = "{\"find\": \"a\"}\n{\"count\": \"a\"}";
        assert_eq!(command_at(src, 20, J).unwrap().text, "{\"count\": \"a\"}");
        assert!(command_at("", 0, J).is_none());
    }

    #[test]
    fn redis_writes_and_dangers_are_classified() {
        let a = |s: &str| analyze_command(s, L);
        assert!(!a("GET k").modifies && !a("hgetall h").modifies && !a("VIEW k").modifies);
        assert!(a("SET k v").modifies && a("del k").modifies && a("EXPIRE k 5").modifies);
        assert!(!a("CONFIG GET maxmemory").modifies && a("CONFIG SET maxmemory 1").modifies);
        assert!(a("CONFIG SET x y").danger.is_some());
        assert!(!a("CLIENT LIST").modifies && a("CLIENT KILL ID 3").modifies);
        assert!(a("FLUSHALL").danger.is_some() && a("flushdb").danger.is_some());
        assert!(a("SET k v").danger.is_none());
        assert_eq!(a("get k").keyword, "GET");
    }

    #[test]
    fn mongo_writes_and_dangers_are_classified() {
        let a = |s: &str| analyze_command(s, J);
        assert!(!a(r#"{"find": "u"}"#).modifies);
        assert!(!a(r#"{"aggregate": "u", "pipeline": [{"$match": {}}]}"#).modifies);
        assert!(a(r#"{"aggregate": "u", "pipeline": [{"$out": "x"}]}"#).modifies);
        assert!(
            a(r#"{"aggregate": "u", "pipeline": [{"$out": "x"}]}"#)
                .danger
                .is_some()
        );
        assert!(a(r#"{"insert": "u", "documents": []}"#).modifies);
        assert!(a(r#"{"insert": "u", "documents": []}"#).danger.is_none());
        assert!(a(r#"{"drop": "u"}"#).danger.is_some());
        assert!(a(r#"{"dropDatabase": 1}"#).danger.is_some());
        assert!(
            a(r#"{"delete": "u", "deletes": [{"q": {}, "limit": 0}]}"#)
                .danger
                .is_some()
        );
        assert!(
            a(r#"{"delete": "u", "deletes": [{"q": {"a": 1}, "limit": 1}]}"#)
                .danger
                .is_none()
        );
        assert_eq!(a(r#"{"find": "u"}"#).keyword, "FIND");
        assert!(a("not json").modifies, "unknown commands count as changes");
    }

    #[test]
    fn browse_statements_quote_the_name() {
        assert_eq!(
            browse_command(J, "users", 50),
            r#"{"find": "users", "limit": 50}"#
        );
        assert_eq!(
            browse_command(J, "we\"ird", 5),
            r#"{"find": "we\"ird", "limit": 5}"#
        );
        assert_eq!(browse_command(L, "user:1", 50), "VIEW user:1 50");
        assert_eq!(browse_command(L, "two words", 50), r#"VIEW "two words" 50"#);
        assert_eq!(count_command(J, "users"), r#"{"count": "users"}"#);
        assert_eq!(count_command(L, "k"), "TYPE k");
    }
}
