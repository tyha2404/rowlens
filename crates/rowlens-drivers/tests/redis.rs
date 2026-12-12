//! Redis integration tests.
//!
//! Start a server (`scripts/test-db.sh nosql`) and set `ROWLENS_TEST_REDIS_URL`,
//! e.g. `redis://:rowlens@127.0.0.1:63799/0`. The tests use keys prefixed
//! `rl:` in database 0 and clean them up. Without the variable they print a
//! notice and pass.

mod common;

use std::time::{Duration, Instant};

use common::*;
use rowlens_core::{ConnectionConfig, Error, Value};

const VAR: &str = "ROWLENS_TEST_REDIS_URL";

fn text(v: &Value) -> String {
    match v {
        Value::Text(s) | Value::Json(s) => s.clone(),
        other => other.display().into_owned(),
    }
}

#[tokio::test]
async fn connects_and_reports_its_version() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    conn.ping().await.unwrap();
    let v = conn.server_version().await.unwrap();
    assert!(v.starts_with("Redis 7") || v.starts_with("Valkey"), "{v}");
    assert_eq!(conn.current_database().await.unwrap().as_deref(), Some("0"));
    assert!(
        conn.list_databases()
            .await
            .unwrap()
            .contains(&"0".to_string())
    );
}

#[tokio::test]
async fn a_wrong_password_is_a_connection_error() {
    let Ok(url) = std::env::var(VAR) else {
        eprintln!("{VAR} not set; skipping integration test");
        return;
    };
    let mut config = ConnectionConfig::from_url(&url).unwrap();
    config.password = Some("nope".into());
    let err = connect(&config).await.err().expect("must fail");
    assert!(matches!(err, Error::Connect(_)), "{err:?}");
}

#[tokio::test]
async fn commands_run_and_replies_become_rows() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    run(&*conn, r#"SET rl:s "two words""#, 10).await.unwrap();
    assert_eq!(text(&scalar(&*conn, "GET rl:s").await), "two words");
    assert_eq!(scalar(&*conn, "INCR rl:n").await, Value::Int(1));
    assert_eq!(scalar(&*conn, "INCR rl:n").await, Value::Int(2));
    // A missing key is NULL, not an error.
    assert_eq!(scalar(&*conn, "GET rl:missing").await, Value::Null);

    run(&*conn, "RPUSH rl:l a b c", 10).await.unwrap();
    let events = run(&*conn, "LRANGE rl:l 0 -1", 10).await.unwrap();
    let out = rows(&events);
    assert_eq!(out.len(), 3);
    assert_eq!(out[2], vec![Value::Int(2), Value::Text("c".into())]);
    assert_eq!(rows_affected(&events), Some(3));
    run(&*conn, "DEL rl:s rl:n rl:l", 10).await.unwrap();
}

#[tokio::test]
async fn view_reads_every_key_type() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    run(
        &*conn,
        "DEL rl:v:str rl:v:hash rl:v:list rl:v:set rl:v:zset rl:v:stream",
        10,
    )
    .await
    .unwrap();
    run(&*conn, "SET rl:v:str hello", 10).await.unwrap();
    run(&*conn, "HSET rl:v:hash f1 v1 f2 v2", 10).await.unwrap();
    run(&*conn, "RPUSH rl:v:list x y", 10).await.unwrap();
    run(&*conn, "SADD rl:v:set m1 m2 m3", 10).await.unwrap();
    run(&*conn, "ZADD rl:v:zset 1.5 low 9 high", 10)
        .await
        .unwrap();
    run(&*conn, "XADD rl:v:stream * temp 21 unit c", 10)
        .await
        .unwrap();

    let r = rows(&run(&*conn, "VIEW rl:v:str", 10).await.unwrap());
    assert_eq!(r, vec![vec![Value::Text("hello".into())]]);

    let r = rows(&run(&*conn, "VIEW rl:v:hash", 10).await.unwrap());
    assert_eq!(r.len(), 2);
    assert!(r.contains(&vec![Value::Text("f2".into()), Value::Text("v2".into())]));

    let r = rows(&run(&*conn, "VIEW rl:v:list", 10).await.unwrap());
    assert_eq!(r[1], vec![Value::Int(1), Value::Text("y".into())]);

    let r = rows(&run(&*conn, "VIEW rl:v:set", 10).await.unwrap());
    assert_eq!(r.len(), 3);

    let r = rows(&run(&*conn, "VIEW rl:v:zset", 10).await.unwrap());
    assert_eq!(r[0], vec![Value::Text("low".into()), Value::Float(1.5)]);
    assert_eq!(r[1][1], Value::Float(9.0));

    let r = rows(&run(&*conn, "VIEW rl:v:stream", 10).await.unwrap());
    assert_eq!(r.len(), 1);
    let fields = text(&r[0][1]);
    assert!(
        fields.contains("\"temp\":\"21\"") && fields.contains("\"unit\":\"c\""),
        "{fields}"
    );

    // A limit caps the rows.
    let r = rows(&run(&*conn, "VIEW rl:v:set 2", 10).await.unwrap());
    assert_eq!(r.len(), 2);

    let err = run(&*conn, "VIEW rl:v:nothing", 10).await.unwrap_err();
    assert!(err.to_string().contains("does not exist"), "{err}");
    run(
        &*conn,
        "DEL rl:v:str rl:v:hash rl:v:list rl:v:set rl:v:zset rl:v:stream",
        10,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn errors_carry_the_server_message() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let err = run(&*conn, "NOSUCHCOMMAND x", 10).await.unwrap_err();
    assert!(matches!(err, Error::Query(_)), "{err:?}");
    assert!(
        err.to_string().to_lowercase().contains("unknown command"),
        "{err}"
    );
    run(&*conn, "SET rl:t x", 10).await.unwrap();
    let err = run(&*conn, "LPUSH rl:t y", 10).await.unwrap_err();
    assert!(err.to_string().contains("WRONGTYPE"), "{err}");
    run(&*conn, "DEL rl:t", 10).await.unwrap();
    assert!(run(&*conn, "", 10).await.is_err());
}

#[tokio::test]
async fn keys_are_listed_as_tables() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    run(&*conn, "SET rl:k1 1", 10).await.unwrap();
    run(&*conn, "SET rl:k2 2", 10).await.unwrap();
    let schema = conn.current_schema().await.unwrap().unwrap();
    let tables = conn.list_tables(&schema).await.unwrap();
    let names: Vec<_> = tables.iter().map(|t| t.name.as_str()).collect();
    assert!(
        names.contains(&"rl:k1") && names.contains(&"rl:k2"),
        "{names:?}"
    );
    run(&*conn, "DEL rl:k1 rl:k2", 10).await.unwrap();
}

#[tokio::test]
async fn a_database_number_selects_its_own_keyspace() {
    let Ok(url) = std::env::var(VAR) else {
        eprintln!("{VAR} not set; skipping integration test");
        return;
    };
    let mut config = ConnectionConfig::from_url(&url).unwrap();
    config.database = Some("5".into());
    let five = connect(&config).await.unwrap();
    run(&*five, "SET rl:only5 yes", 10).await.unwrap();
    assert_eq!(five.current_database().await.unwrap().as_deref(), Some("5"));
    assert!(
        five.list_databases()
            .await
            .unwrap()
            .contains(&"5".to_string())
    );
    let zero = connect_env(VAR).await.unwrap();
    assert_eq!(scalar(&*zero, "GET rl:only5").await, Value::Null);
    run(&*five, "DEL rl:only5", 10).await.unwrap();
    config.database = Some("not-a-number".into());
    assert!(matches!(connect(&config).await, Err(Error::Config(_))));
}

#[tokio::test]
async fn a_read_only_connection_refuses_writes() {
    let Ok(url) = std::env::var(VAR) else {
        eprintln!("{VAR} not set; skipping integration test");
        return;
    };
    let mut config = ConnectionConfig::from_url(&url).unwrap();
    config.read_only = true;
    let conn = connect(&config).await.unwrap();
    for write in ["SET rl:ro 1", "DEL rl:ro", "FLUSHDB", "EVAL \"return 1\" 0"] {
        let err = run(&*conn, write, 10).await.unwrap_err();
        assert!(err.to_string().contains("read-only"), "{write}: {err}");
    }
    assert_eq!(scalar(&*conn, "GET rl:ro").await, Value::Null);
    run(&*conn, "VIEW rl:nothing", 10).await.ok();
}

#[tokio::test]
async fn cancel_unblocks_a_blocking_command_and_the_session_keeps_working() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let handle = conn.cancel_handle();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        handle.cancel().await.unwrap();
    });
    let started = Instant::now();
    let result = run(&*conn, "BLPOP rl:never-pushed 30", 10).await;
    canceller.await.unwrap();
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    // The unblocked command's error reply must not answer the next one.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(text(&scalar(&*conn, "PING").await), "PONG");
}

#[tokio::test]
async fn terminate_ends_the_session_from_another_connection() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    conn.cancel_handle().terminate().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(conn.ping().await.is_err());
}
