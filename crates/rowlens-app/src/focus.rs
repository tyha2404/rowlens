//! Which database each connection's explorer tree is narrowed to.
//!
//! Every connection keeps its own focus, so working on two servers at once
//! never resets the other one: switching tabs, clicking a connection row or
//! picking a database elsewhere leaves each connection's tree as it was.
//!
//! A connection starts on [`Focus::All`] (every database listed). Picking a
//! database narrows it; from then on its tree follows the database of the
//! console working on it, until the user picks "All databases" again.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Focus {
    /// Every database is listed.
    All,
    /// Narrowed to one database (`None`: the connection's default).
    Db(Option<String>),
}

const ALL: Focus = Focus::All;

#[derive(Debug, Default)]
pub struct FocusMap {
    by_conn: HashMap<String, Focus>,
    /// The database each connection was last narrowed to. Survives a
    /// disconnect (and the app), so reconnecting brings the focus back.
    remembered: HashMap<String, String>,
}

impl FocusMap {
    pub fn get(&self, conn_id: &str) -> &Focus {
        self.by_conn.get(conn_id).unwrap_or(&ALL)
    }

    /// The user picked `database` on `conn_id`.
    pub fn pick(&mut self, conn_id: &str, database: String) {
        self.remembered.insert(conn_id.to_owned(), database.clone());
        self.by_conn
            .insert(conn_id.to_owned(), Focus::Db(Some(database)));
    }

    /// The user asked to see every database of `conn_id`.
    pub fn show_all(&mut self, conn_id: &str) {
        self.by_conn.remove(conn_id);
        self.remembered.remove(conn_id);
    }

    /// Databases remembered from an earlier run.
    pub fn load(&mut self, remembered: impl IntoIterator<Item = (String, String)>) {
        self.remembered.extend(remembered);
    }

    /// `conn_id` connected: narrow it again to the database it was last on.
    pub fn restore(&mut self, conn_id: &str) {
        if let (Some(db), false) = (
            self.remembered.get(conn_id),
            self.by_conn.contains_key(conn_id),
        ) {
            self.by_conn
                .insert(conn_id.to_owned(), Focus::Db(Some(db.clone())));
        }
    }

    /// What to keep for the next run: connection id → database.
    pub fn remembered(&self) -> &HashMap<String, String> {
        &self.remembered
    }

    /// The console on `conn_id` now works in `database`: a narrowed tree
    /// follows it, one showing every database stays as it is.
    pub fn follow(&mut self, conn_id: &str, database: Option<String>) {
        if let Some(focus @ Focus::Db(_)) = self.by_conn.get_mut(conn_id) {
            if let Some(db) = &database {
                self.remembered.insert(conn_id.to_owned(), db.clone());
            }
            *focus = Focus::Db(database);
        }
    }

    /// `conn_id` was disconnected: its tree is not narrowed any more, but the
    /// database is remembered for the next connect.
    pub fn forget(&mut self, conn_id: &str) {
        self.by_conn.remove(conn_id);
    }

    /// `old` was saved under the id `new`.
    pub fn rename(&mut self, old: &str, new: &str) {
        if let Some(focus) = self.by_conn.remove(old) {
            self.by_conn.insert(new.to_owned(), focus);
        }
        if let Some(db) = self.remembered.remove(old) {
            self.remembered.insert(new.to_owned(), db);
        }
    }

    /// The database `conn_id`'s tree is narrowed to (`None`: all of them).
    ///
    /// `names` are the server's databases (empty while still loading) and
    /// `default` the main session's one. A focused database that is no
    /// longer listed (dropped) falls back to the default.
    pub fn resolve(
        &self,
        conn_id: &str,
        names: &[String],
        default: Option<&str>,
    ) -> Option<String> {
        let fallback = || {
            default
                .map(str::to_owned)
                .or_else(|| names.first().cloned())
        };
        match self.get(conn_id) {
            Focus::All => None,
            Focus::Db(Some(db)) if names.is_empty() || names.contains(db) => Some(db.clone()),
            Focus::Db(_) => fallback(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Focus, FocusMap};

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn connections_start_on_every_database() {
        let f = FocusMap::default();
        assert_eq!(f.get("a"), &Focus::All);
        assert_eq!(f.resolve("a", &names(&["x", "y"]), Some("x")), None);
    }

    #[test]
    fn each_connection_keeps_its_own_focus() {
        let mut f = FocusMap::default();
        f.pick("a", "orders".into());
        f.pick("b", "shop".into());
        f.follow("a", Some("billing".into()));
        assert_eq!(
            f.resolve("a", &names(&["orders", "billing"]), None)
                .as_deref(),
            Some("billing")
        );
        assert_eq!(
            f.resolve("b", &names(&["shop"]), None).as_deref(),
            Some("shop")
        );
    }

    #[test]
    fn following_a_console_does_not_narrow_an_all_tree() {
        let mut f = FocusMap::default();
        f.follow("a", Some("orders".into()));
        assert_eq!(f.get("a"), &Focus::All);
        f.pick("a", "orders".into());
        f.show_all("a");
        f.follow("a", Some("billing".into()));
        assert_eq!(f.get("a"), &Focus::All);
    }

    #[test]
    fn a_console_on_the_default_database_focuses_the_default() {
        let mut f = FocusMap::default();
        f.pick("a", "orders".into());
        f.follow("a", None);
        assert_eq!(
            f.resolve("a", &names(&["main", "orders"]), Some("main"))
                .as_deref(),
            Some("main")
        );
    }

    #[test]
    fn a_dropped_database_falls_back_to_the_default() {
        let mut f = FocusMap::default();
        f.pick("a", "gone".into());
        let list = names(&["main", "orders"]);
        assert_eq!(f.resolve("a", &list, Some("main")).as_deref(), Some("main"));
        assert_eq!(f.resolve("a", &list, None).as_deref(), Some("main"));
        // Still loading: the pick is trusted.
        assert_eq!(f.resolve("a", &[], Some("main")).as_deref(), Some("gone"));
    }

    #[test]
    fn disconnect_and_rename() {
        let mut f = FocusMap::default();
        f.pick("tmp", "orders".into());
        f.rename("tmp", "saved");
        assert_eq!(f.get("tmp"), &Focus::All);
        assert_eq!(f.get("saved"), &Focus::Db(Some("orders".into())));
        f.forget("saved");
        assert_eq!(f.get("saved"), &Focus::All);
    }

    #[test]
    fn a_reconnect_restores_the_remembered_database() {
        let mut m = FocusMap::default();
        m.pick("a", "shop".into());
        m.forget("a"); // disconnect
        assert_eq!(m.get("a"), &Focus::All);
        m.restore("a"); // connect again
        assert_eq!(m.get("a"), &Focus::Db(Some("shop".into())));
    }

    #[test]
    fn all_databases_is_not_restored_and_a_live_focus_is_kept() {
        let mut m = FocusMap::default();
        m.pick("a", "shop".into());
        m.show_all("a");
        m.forget("a");
        m.restore("a");
        assert_eq!(m.get("a"), &Focus::All);

        m.load([("b".to_owned(), "crm".to_owned())]);
        m.pick("b", "billing".into());
        m.restore("b");
        assert_eq!(m.get("b"), &Focus::Db(Some("billing".into())));
    }

    #[test]
    fn a_console_moving_updates_what_is_remembered() {
        let mut m = FocusMap::default();
        m.pick("a", "shop".into());
        m.follow("a", Some("crm".into()));
        assert_eq!(m.remembered().get("a").map(String::as_str), Some("crm"));
        m.rename("a", "z");
        assert_eq!(m.remembered().get("z").map(String::as_str), Some("crm"));
        assert!(m.remembered().get("a").is_none());
    }
}
