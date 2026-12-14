use crate::error::Result;
use crate::model::{AccountConfig, RemoteFolder, RemoteMessage};
use async_trait::async_trait;

/// Abstraction over IMAP so tests can run against an in-memory mailbox.
#[async_trait]
pub trait ImapBackend: Send + Sync {
    async fn list_folders(&self) -> Result<Vec<RemoteFolder>>;
    async fn fetch_messages(&self, folder_path: &str) -> Result<Vec<RemoteMessage>>;
    async fn append_message(&self, folder_path: &str, raw: &[u8], draft: bool) -> Result<u32>;
    async fn set_seen(&self, folder_path: &str, uid: u32, seen: bool) -> Result<()>;
}

pub trait MailBackendFactory: Send + Sync {
    fn imap_for(&self, account: &AccountConfig) -> Result<Box<dyn ImapBackend>>;
}
