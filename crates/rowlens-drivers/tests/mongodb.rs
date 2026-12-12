//! MongoDB integration tests.
//!
//! Start a server (`scripts/test-db.sh nosql`) and set
//! `ROWLENS_TEST_MONGO_URL`, e.g. `mongodb://rowlens:rowlens@127.0.0.1:27018/rowlens`.
//! Without it the tests print a notice and pass.

mod common;

use std::time::{Duration, Instant};

use common::*;
use rowlens_core::{ConnectionConfig, Error, TableKind, Value};

const VAR: &str = "ROWLENS_TEST_MONGO_URL";

/// A collection name no other test uses.
fn coll(name: &str) -> String {
    format!("rl_{name}")
}

async fn reset(conn: &dyn rowlens_core::Connection, name: &str) {
    run(conn, &format!(r#"{{"drop": "{name}"}}"#), 10)
        .await
        .ok();
}

#[tokio::test]
async fn connects_and_reports_its_version() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    conn.ping().await.unwrap();
    assert!(
        conn.server_version()
            .await
            .unwrap()
            .starts_with("MongoDB 7")
    );
    assert_eq!(
        conn.current_database().await.unwrap().as_deref(),
        Some("rowlens")
    );
    assert!(
        conn.list_databases()
            .await
            .unwrap()
            .contains(&"admin".to_string())
    );
}

#[tokio::test]
async fn a_wrong_password_is_a_connection_error() {
    let Ok(url) = std::env::var(VAR) else {
        eprintln!("{VAR} not set; skipping integration test");
        return;
    };
    let mut config = ConnectionConfig::from_url(&url).unwrap();
    config.password = Some("not-the-password".into());
    let err = connect(&config).await.err().expect("must fail");
    assert!(matches!(err, Error::Connect(_)), "{err:?}");
}

#[tokio::test]
async fn documents_are_inserted_found_updated_and_deleted() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let c = coll("crud");
    reset(&*conn, &c).await;

    let events = run(
        &*conn,
        &format!(
            r#"{{"insert": "{c}", "documents": [
                {{"_id": 1, "name": "ada", "age": 36}},
                {{"_id": 2, "name": "grace", "age": 45}},
                {{"_id": 3, "name": "linus", "age": 28}}]}}"#
        ),
        10,
    )
    .await
    .unwrap();
    assert_eq!(rows_affected(&events), Some(3), "{events:?}");

    let events = run(
        &*conn,
        &format!(r#"{{"find": "{c}", "filter": {{"age": {{"$gt": 30}}}}, "sort": {{"_id": 1}}}}"#),
        10,
    )
    .await
    .unwrap();
    let found = rows(&events);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0][0], Value::Int(1));
    let Value::Json(doc) = &found[0][1] else {
        panic!("document column is JSON: {:?}", found[0][1]);
    };
    assert!(doc.contains("\"ada\""), "{doc}");

    run(
        &*conn,
        &format!(
            r#"{{"update": "{c}", "updates": [{{"q": {{"_id": 3}}, "u": {{"$set": {{"age": 29}}}}}}]}}"#
        ),
        10,
    )
    .await
    .unwrap();
    let events = run(
        &*conn,
        &format!(r#"{{"find": "{c}", "filter": {{"age": 29}}}}"#),
        10,
    )
    .await
    .unwrap();
    assert_eq!(rows(&events).len(), 1);

    run(
        &*conn,
        &format!(r#"{{"delete": "{c}", "deletes": [{{"q": {{"_id": 1}}, "limit": 1}}]}}"#),
        10,
    )
    .await
    .unwrap();
    let events = run(&*conn, &format!(r#"{{"count": "{c}"}}"#), 10)
        .await
        .unwrap();
    assert!(format!("{:?}", rows(&events)).contains("2"), "{events:?}");
    reset(&*conn, &c).await;
}

#[tokio::test]
async fn object_ids_show_as_hex_text() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let c = coll("oid");
    reset(&*conn, &c).await;
    run(
        &*conn,
        &format!(r#"{{"insert": "{c}", "documents": [{{"x": 1}}]}}"#),
        10,
    )
    .await
    .unwrap();
    let events = run(&*conn, &format!(r#"{{"find": "{c}"}}"#), 10)
        .await
        .unwrap();
    let Value::Text(id) = &rows(&events)[0][0] else {
        panic!("_id of an ObjectId is text");
    };
    assert_eq!(id.len(), 24);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit()), "{id}");
    reset(&*conn, &c).await;
}

#[tokio::test]
async fn cursors_stream_in_batches_across_getmore() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let c = coll("many");
    reset(&*conn, &c).await;
    let docs: Vec<String> = (0..450)
        .map(|i| format!(r#"{{"_id": {i}, "v": {i}}}"#))
        .collect();
    run(
        &*conn,
        &format!(r#"{{"insert": "{c}", "documents": [{}]}}"#, docs.join(",")),
        100,
    )
    .await
    .unwrap();
    let events = run(
        &*conn,
        &format!(r#"{{"find": "{c}", "sort": {{"_id": 1}}}}"#),
        100,
    )
    .await
    .unwrap();
    let all = rows(&events);
    assert_eq!(all.len(), 450);
    assert_eq!(all[449][0], Value::Int(449));
    assert!(
        batch_sizes(&events).iter().all(|&n| n <= 100),
        "{:?}",
        batch_sizes(&events)
    );
    assert_eq!(rows_affected(&events), Some(450));
    reset(&*conn, &c).await;
}

#[tokio::test]
async fn aggregation_and_other_databases_work() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let c = coll("agg");
    reset(&*conn, &c).await;
    run(
        &*conn,
        &format!(
            r#"{{"insert": "{c}", "documents": [{{"k": "a", "n": 1}}, {{"k": "a", "n": 2}}, {{"k": "b", "n": 5}}]}}"#
        ),
        10,
    )
    .await
    .unwrap();
    let events = run(
        &*conn,
        &format!(
            r#"{{"aggregate": "{c}", "pipeline": [{{"$group": {{"_id": "$k", "total": {{"$sum": "$n"}}}}}}, {{"$sort": {{"_id": 1}}}}]}}"#
        ),
        10,
    )
    .await
    .unwrap();
    let out = rows(&events);
    assert_eq!(out.len(), 2);
    assert!(
        format!("{:?}", out[0]).contains("\\\"total\\\":3"),
        "{:?}",
        out[0]
    );
    reset(&*conn, &c).await;

    // `$db` addresses another database for one statement.
    let events = run(&*conn, r#"{"listCollections": 1, "$db": "admin"}"#, 10)
        .await
        .unwrap();
    assert!(!rows(&events).is_empty());
}

#[tokio::test]
async fn collections_are_listed_as_tables() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let c = coll("listed");
    reset(&*conn, &c).await;
    run(
        &*conn,
        &format!(r#"{{"insert": "{c}", "documents": [{{"x": 1}}]}}"#),
        10,
    )
    .await
    .unwrap();
    let schema = conn.current_schema().await.unwrap().unwrap();
    assert_eq!(conn.list_schemas().await.unwrap(), vec![schema.clone()]);
    let tables = conn.list_tables(&schema).await.unwrap();
    let t = tables
        .iter()
        .find(|t| t.name == c)
        .expect("collection listed");
    assert_eq!(t.kind, TableKind::Table);
    let cols = conn.list_columns(&schema).await.unwrap();
    assert!(
        cols.iter()
            .any(|col| col.table == c && col.name == "_id" && col.primary_key)
    );
    reset(&*conn, &c).await;
}

#[tokio::test]
async fn server_errors_carry_the_server_message() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let err = run(&*conn, r#"{"notACommand": 1}"#, 10).await.unwrap_err();
    let Error::Query(q) = err else {
        panic!("a command error is a query error");
    };
    assert!(
        q.message.to_lowercase().contains("no such command"),
        "{}",
        q.message
    );
    assert!(q.code.is_some());
    // Not JSON at all.
    assert!(matches!(
        run(&*conn, "SELECT 1", 10).await,
        Err(Error::Query(_))
    ));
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
    let c = coll("ro");
    let err = run(
        &*conn,
        &format!(r#"{{"insert": "{c}", "documents": [{{"x": 1}}]}}"#),
        10,
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("read-only"), "{err}");
    let err = run(
        &*conn,
        &format!(
            r#"{{"aggregate": "{c}", "pipeline": [{{"$out": "elsewhere"}}], "cursor": {{}}}}"#
        ),
        10,
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("read-only"), "{err}");
    // Reads still work.
    run(&*conn, &format!(r#"{{"find": "{c}"}}"#), 10)
        .await
        .unwrap();
}

#[tokio::test]
async fn cancel_stops_waiting_and_the_session_keeps_working() {
    let Some(conn) = connect_env(VAR).await else {
        return;
    };
    let handle = conn.cancel_handle();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        handle.cancel().await.unwrap();
    });
    let started = Instant::now();
    // A server-side JavaScript sleep keeps the command busy.
    let result = run(
        &*conn,
        r#"{"aggregate": 1, "pipeline": [{"$documents": [{"a": 1}]}, {"$set": {"s": {"$function": {"body": "function() { sleep(20000); return 1; }", "args": [], "lang": "js"}}}}], "cursor": {}}"#,
        10,
    )
    .await;
    canceller.await.unwrap();
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    conn.ping().await.unwrap();
}
