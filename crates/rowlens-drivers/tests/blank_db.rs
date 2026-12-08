//! A connection with the Database box left empty must still open.
mod common;
use rowlens_core::ConnectionConfig;

fn blank(url: &str) -> ConnectionConfig {
    let mut c = ConnectionConfig::from_url(url).unwrap();
    c.database = None;
    c
}

#[tokio::test]
async fn pg_without_database() {
    let Ok(url) = std::env::var("ROWLENS_TEST_PG_URL") else {
        return;
    };
    let conn = common::connect(&blank(&url)).await.expect("connect");
    assert!(conn.current_database().await.unwrap().is_some());
    assert!(!conn.list_databases().await.unwrap().is_empty());
}

#[tokio::test]
async fn mysql_without_database() {
    let Ok(url) = std::env::var("ROWLENS_TEST_MYSQL_URL") else {
        return;
    };
    let conn = common::connect(&blank(&url)).await.expect("connect");
    assert_eq!(conn.current_database().await.unwrap(), None);
    assert!(!conn.list_schemas().await.unwrap().is_empty());
}
