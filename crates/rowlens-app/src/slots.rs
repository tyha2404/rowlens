//! Multi-connection slot state shared between the workspace and the explorer.

use std::sync::Arc;

use gpui_kit::Entity;
use rowlens_core::{Connection, ConnectionConfig};

use crate::connections::Source;
use crate::databases::Databases;

/// Stable key for a connection slot in the workspace.
///
/// Saved connections use their `id`; ad-hoc connections (e.g. from
/// `ROWLENS_DATABASE_URL`) use a deterministic prefix with their identity.
pub fn slot_id(config: &ConnectionConfig) -> String {
    if !config.id.is_empty() {
        config.id.clone()
    } else {
        format!("adhoc:{}", config.identity())
    }
}

/// Live connection state of one workspace slot.
pub enum SourceState {
    Disconnected,
    Connecting(String),
    Connected {
        /// Configuration with secrets and the SSH tunnel, shared with consoles.
        source: Arc<Source>,
        version: String,
        /// Session used by the explorer.
        meta: Arc<dyn Connection>,
    },
    Failed(String),
}

/// One connection slot managed by the workspace.
pub struct ConnectionSlot {
    pub id: String,
    pub config: ConnectionConfig,
    pub state: SourceState,
    pub databases: Entity<Databases>,
    /// Bumped on every connect / disconnect so stale watchers stop.
    pub generation: u64,
}

impl ConnectionSlot {
    pub fn is_connected(&self) -> bool {
        matches!(self.state, SourceState::Connected { .. })
    }

    pub fn source(&self) -> Option<&Arc<Source>> {
        match &self.state {
            SourceState::Connected { source, .. } => Some(source),
            _ => None,
        }
    }

    pub fn config(&self) -> &ConnectionConfig {
        match &self.state {
            SourceState::Connected { source, .. } => source,
            _ => &self.config,
        }
    }
}

/// Summary of a slot's state for the explorer tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplorerSlotState {
    Disconnected,
    Connecting,
    Connected { version: String },
    Failed(String),
}

/// Snapshot of one connection slot passed to the explorer.
#[derive(Clone)]
pub struct ExplorerSlot {
    pub id: String,
    pub config: ConnectionConfig,
    pub state: ExplorerSlotState,
    pub databases: Entity<Databases>,
    pub adhoc: bool,
}

impl ExplorerSlot {
    pub fn is_connected(&self) -> bool {
        matches!(self.state, ExplorerSlotState::Connected { .. })
    }

    pub fn is_connecting(&self) -> bool {
        matches!(self.state, ExplorerSlotState::Connecting)
    }
}
