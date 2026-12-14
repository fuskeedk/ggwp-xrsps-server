//! OpusMail core library: accounts, IMAP/SMTP backends, SQLite cache, search, MIME, drafts.

pub mod backend;
pub mod compose;
pub mod error;
pub mod html_util;
pub mod mime_util;
pub mod model;
pub mod storage;
pub mod sync;
pub mod thread;
pub mod update;

pub use backend::{MockBackendFactory, MockImapBackend, MockMailbox};
pub use compose::{
    attachment_from_bytes, compose_from_draft, draft_from_compose, forward, parse_recipients,
    reply_to,
};
pub use error::{Error, Result};
pub use model::*;
pub use storage::Store;
pub use sync::{bootstrap_demo, Session};
pub use update::{
    apply_update_and_restart, check_for_update, current_version, download_update, update_now,
    UpdateConfig, UpdateInfo, CURRENT_VERSION,
};
