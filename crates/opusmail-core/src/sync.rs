use crate::backend::{send_smtp, ImapBackend, MailBackendFactory};
use crate::compose::{compose_from_draft, draft_from_compose};
use crate::error::{Error, Result};
use crate::mime_util::{build_summary_from_parsed, parse_raw_message, resolve_thread_id};
use crate::model::{
    new_id, AccountConfig, ComposeRequest, Draft, Folder, FolderRole, MessageDetail,
    MessageSummary, Thread,
};
use crate::storage::Store;
use parking_lot::Mutex;
use std::sync::Arc;
use tracing::info;

/// High-level mail session: local cache + pluggable IMAP/SMTP backends.
pub struct Session {
    store: Mutex<Store>,
    backends: Arc<dyn MailBackendFactory>,
}

impl Session {
    pub fn new(store: Store, backends: Arc<dyn MailBackendFactory>) -> Self {
        Self {
            store: Mutex::new(store),
            backends,
        }
    }

    pub fn store(&self) -> parking_lot::MutexGuard<'_, Store> {
        self.store.lock()
    }

    pub fn add_account(&self, account: AccountConfig) -> Result<()> {
        self.store.lock().upsert_account(&account)
    }

    pub fn list_accounts(&self) -> Result<Vec<AccountConfig>> {
        self.store.lock().list_accounts()
    }

    pub async fn sync_account(&self, account_id: &str) -> Result<()> {
        let account = self.store.lock().get_account(account_id)?;
        let imap = self.backends.imap_for(&account)?;
        let remote_folders = imap.list_folders().await?;

        for remote in remote_folders {
            let folder = {
                let store = self.store.lock();
                let existing = store
                    .list_folders(account_id)?
                    .into_iter()
                    .find(|f| f.full_path == remote.full_path);

                let folder = Folder {
                    id: existing.map(|f| f.id).unwrap_or_else(new_id),
                    account_id: account_id.to_string(),
                    name: remote.name.clone(),
                    full_path: remote.full_path.clone(),
                    role: remote.role,
                    unread_count: 0,
                    total_count: 0,
                };
                store.upsert_folder(&folder)?;
                store
                    .list_folders(account_id)?
                    .into_iter()
                    .find(|f| f.full_path == remote.full_path)
                    .ok_or_else(|| Error::NotFound(format!("folder {}", remote.full_path)))?
            };

            self.sync_folder(&account, imap.as_ref(), &folder).await?;
        }
        info!(account = %account.email, "sync complete");
        Ok(())
    }

    async fn sync_folder(
        &self,
        account: &AccountConfig,
        imap: &dyn ImapBackend,
        folder: &Folder,
    ) -> Result<()> {
        let remote_msgs = imap.fetch_messages(&folder.full_path).await?;
        let mut known = self.store.lock().known_rfc_message_ids(&account.id)?;

        for remote in remote_msgs {
            let parsed = parse_raw_message(&remote.raw)?;
            let thread_id = resolve_thread_id(
                parsed.summary_fields.rfc_message_id.as_deref(),
                parsed.summary_fields.in_reply_to.as_deref(),
                &parsed.summary_fields.references,
                &known,
            );
            if let Some(rfc) = &parsed.summary_fields.rfc_message_id {
                known.insert(rfc.clone(), thread_id.clone());
            }

            let summary = build_summary_from_parsed(
                &account.id,
                &folder.id,
                remote.uid,
                remote.flags.clone(),
                &thread_id,
                &parsed,
                remote.flags.draft || folder.role == FolderRole::Drafts,
            );
            let attachments: Vec<_> = parsed.attachments.clone();
            self.store
                .lock()
                .upsert_message(&summary, &parsed.body, &attachments)?;
        }
        self.store.lock().refresh_folder_counts(&folder.id)?;
        Ok(())
    }

    pub fn list_folders(&self, account_id: &str) -> Result<Vec<Folder>> {
        self.store.lock().list_folders(account_id)
    }

    pub fn list_messages(
        &self,
        folder_id: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<MessageSummary>> {
        self.store.lock().list_messages(folder_id, limit, offset)
    }

    pub fn list_threads(&self, folder_id: &str, limit: usize) -> Result<Vec<Thread>> {
        self.store.lock().list_threads(folder_id, limit)
    }

    pub fn get_message(&self, id: &str) -> Result<MessageDetail> {
        self.store.lock().get_message(id)
    }

    pub fn search(
        &self,
        account_id: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<MessageSummary>> {
        self.store.lock().search_messages(account_id, query, limit)
    }

    pub fn save_draft(&self, req: ComposeRequest) -> Result<Draft> {
        let store = self.store.lock();
        let drafts_folder = store.folder_by_role(&req.account_id, FolderRole::Drafts)?;
        let draft = draft_from_compose(req, drafts_folder.map(|f| f.id));
        store.save_draft(&draft)?;
        Ok(draft)
    }

    pub fn update_draft(&self, mut draft: Draft) -> Result<Draft> {
        draft.updated_at = chrono::Utc::now();
        self.store.lock().save_draft(&draft)?;
        Ok(draft)
    }

    pub fn list_drafts(&self, account_id: Option<&str>) -> Result<Vec<Draft>> {
        self.store.lock().list_drafts(account_id)
    }

    pub fn delete_draft(&self, id: &str) -> Result<()> {
        self.store.lock().delete_draft(id)
    }

    pub async fn send_message(&self, req: ComposeRequest) -> Result<MessageSummary> {
        let account = self.store.lock().get_account(&req.account_id)?;
        let result = send_smtp(&account, &req).await?;

        let imap = self.backends.imap_for(&account)?;
        let sent_folder = self
            .store
            .lock()
            .folder_by_role(&account.id, FolderRole::Sent)?
            .ok_or_else(|| Error::NotFound("Sent folder".into()))?;

        let uid = imap
            .append_message(&sent_folder.full_path, &result.raw, false)
            .await?;

        let parsed = parse_raw_message(&result.raw)?;
        let store = self.store.lock();
        let mut known = store.known_rfc_message_ids(&account.id)?;
        let thread_id = resolve_thread_id(
            parsed.summary_fields.rfc_message_id.as_deref(),
            parsed.summary_fields.in_reply_to.as_deref(),
            &parsed.summary_fields.references,
            &known,
        );
        if let Some(rfc) = &parsed.summary_fields.rfc_message_id {
            known.insert(rfc.clone(), thread_id.clone());
        }
        let summary = build_summary_from_parsed(
            &account.id,
            &sent_folder.id,
            uid,
            crate::model::MessageFlags {
                seen: true,
                ..Default::default()
            },
            &thread_id,
            &parsed,
            false,
        );
        store.upsert_message(&summary, &parsed.body, &parsed.attachments)?;

        Ok(summary)
    }

    pub async fn send_draft(&self, draft_id: &str) -> Result<MessageSummary> {
        let draft = self.store.lock().get_draft(draft_id)?;
        let req = compose_from_draft(&draft);
        let summary = self.send_message(req).await?;
        let _ = self.store.lock().delete_draft(draft_id);
        Ok(summary)
    }
}

/// Create a demo account + mock backend factory for first-run / tests.
pub fn bootstrap_demo(store: Store) -> Result<(Session, Arc<crate::backend::MockBackendFactory>)> {
    let factory = Arc::new(crate::backend::MockBackendFactory::new());
    let account = AccountConfig {
        id: new_id(),
        display_name: "Demo User".into(),
        email: "demo@opusmail.local".into(),
        imap: crate::model::ImapSettings {
            host: "mock".into(),
            port: 993,
            username: "demo@opusmail.local".into(),
            password: "mock".into(),
            use_tls: true,
        },
        smtp: crate::model::SmtpSettings {
            host: "mock".into(),
            port: 465,
            username: "demo@opusmail.local".into(),
            password: "mock".into(),
            use_tls: true,
        },
    };
    factory.seed_demo_account(&account);
    store.upsert_account(&account)?;

    // Second account demonstrates multi-account support without live credentials.
    let work = AccountConfig {
        id: new_id(),
        display_name: "Work Demo".into(),
        email: "work@opusmail.local".into(),
        imap: crate::model::ImapSettings {
            host: "mock".into(),
            port: 993,
            username: "work@opusmail.local".into(),
            password: "mock".into(),
            use_tls: true,
        },
        smtp: crate::model::SmtpSettings {
            host: "mock".into(),
            port: 465,
            username: "work@opusmail.local".into(),
            password: "mock".into(),
            use_tls: true,
        },
    };
    factory.seed_demo_account(&work);
    store.upsert_account(&work)?;

    let session = Session::new(store, factory.clone());
    Ok((session, factory))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::{forward, reply_to};
    use crate::model::{Address, DraftAttachment};

    #[tokio::test]
    async fn end_to_end_sync_search_compose_drafts() {
        let store = Store::open_in_memory().unwrap();
        let (session, _factory) = bootstrap_demo(store).unwrap();
        let account = session.list_accounts().unwrap().remove(0);
        session.sync_account(&account.id).await.unwrap();

        let folders = session.list_folders(&account.id).unwrap();
        let inbox = folders
            .iter()
            .find(|f| f.role == FolderRole::Inbox)
            .unwrap();
        let threads = session.list_threads(&inbox.id, 50).unwrap();
        assert!(threads.len() >= 2, "expected threaded conversations");
        let welcome = threads
            .iter()
            .find(|t| t.subject.to_lowercase().contains("welcome"))
            .expect("welcome thread");
        assert!(welcome.message_count >= 2);

        let hits = session.search(Some(&account.id), "Quarterly", 10).unwrap();
        assert_eq!(hits.len(), 1);
        let detail = session.get_message(&hits[0].id).unwrap();
        assert!(detail.summary.has_attachments);
        assert_eq!(detail.attachments[0].filename, "zebra-notes.txt");
        let zebra_hits = session.search(Some(&account.id), "zebra", 10).unwrap();
        assert!(!zebra_hits.is_empty());

        let welcome_msg = session
            .list_messages(&inbox.id, 50, 0)
            .unwrap()
            .into_iter()
            .find(|m| m.subject.contains("Welcome") && !m.subject.starts_with("Re:"))
            .unwrap();
        let welcome_detail = session.get_message(&welcome_msg.id).unwrap();
        assert!(welcome_detail
            .body
            .html_sanitized
            .as_ref()
            .unwrap()
            .to_lowercase()
            .contains("opusmail"));
        assert!(!welcome_detail
            .body
            .html_sanitized
            .as_ref()
            .unwrap()
            .to_lowercase()
            .contains("script"));

        let mut reply = reply_to(&welcome_detail, &account.id, true);
        reply.body_plain = format!("Thanks!\n{}", reply.body_plain);
        let draft = session.save_draft(reply.clone()).unwrap();
        assert_eq!(session.list_drafts(Some(&account.id)).unwrap().len(), 1);

        reply.attachments.push(DraftAttachment {
            id: new_id(),
            filename: "note.txt".into(),
            content_type: "text/plain".into(),
            data: b"attachment body".to_vec(),
        });
        let sent = session.send_message(reply).await.unwrap();
        assert!(!sent.subject.is_empty());

        let fwd = forward(&detail, &account.id);
        assert!(fwd.subject.starts_with("Fwd:"));
        let _ = session
            .send_message(ComposeRequest {
                to: vec![Address::new("friend@example.com")],
                ..fwd
            })
            .await
            .unwrap();

        session.send_draft(&draft.id).await.unwrap();
        assert!(session.list_drafts(Some(&account.id)).unwrap().is_empty());
    }
}
