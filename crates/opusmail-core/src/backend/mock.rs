use crate::backend::traits::{ImapBackend, MailBackendFactory};
use crate::error::{Error, Result};
use crate::model::{new_id, AccountConfig, FolderRole, MessageFlags, RemoteFolder, RemoteMessage};
use async_trait::async_trait;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone)]
struct FolderState {
    role: FolderRole,
    messages: Vec<RemoteMessage>,
    next_uid: u32,
}

/// In-memory IMAP mailbox used for demos and automated tests.
#[derive(Debug, Default)]
pub struct MockMailbox {
    folders: HashMap<String, FolderState>,
}

impl MockMailbox {
    pub fn new_with_demo_mail(owner_email: &str) -> Self {
        let mut mb = Self::default();
        for (path, role) in [
            ("INBOX", FolderRole::Inbox),
            ("Drafts", FolderRole::Drafts),
            ("Sent", FolderRole::Sent),
            ("Trash", FolderRole::Trash),
        ] {
            mb.folders.insert(
                path.to_string(),
                FolderState {
                    role,
                    messages: Vec::new(),
                    next_uid: 1,
                },
            );
        }

        let samples = demo_messages(owner_email);
        for (raw, seen) in samples {
            let uid = mb.folders.get("INBOX").map(|f| f.next_uid).unwrap_or(1);
            if let Some(folder) = mb.folders.get_mut("INBOX") {
                folder.messages.push(RemoteMessage {
                    uid,
                    flags: MessageFlags {
                        seen,
                        ..Default::default()
                    },
                    raw,
                });
                folder.next_uid = uid + 1;
            }
        }
        mb
    }

    fn folder_mut(&mut self, path: &str) -> Result<&mut FolderState> {
        self.folders
            .get_mut(path)
            .ok_or_else(|| Error::Imap(format!("mailbox not found: {path}")))
    }
}

pub struct MockImapBackend {
    mailbox: Arc<RwLock<MockMailbox>>,
}

impl MockImapBackend {
    pub fn new(mailbox: Arc<RwLock<MockMailbox>>) -> Self {
        Self { mailbox }
    }

    pub fn shared_demo(owner_email: &str) -> (Arc<RwLock<MockMailbox>>, Self) {
        let mailbox = Arc::new(RwLock::new(MockMailbox::new_with_demo_mail(owner_email)));
        let backend = Self::new(Arc::clone(&mailbox));
        (mailbox, backend)
    }
}

#[async_trait]
impl ImapBackend for MockImapBackend {
    async fn list_folders(&self) -> Result<Vec<RemoteFolder>> {
        let mb = self.mailbox.read();
        let mut folders: Vec<_> = mb
            .folders
            .iter()
            .map(|(path, state)| RemoteFolder {
                name: path.clone(),
                full_path: path.clone(),
                role: state.role,
            })
            .collect();
        folders.sort_by(|a, b| a.full_path.cmp(&b.full_path));
        Ok(folders)
    }

    async fn fetch_messages(&self, folder_path: &str) -> Result<Vec<RemoteMessage>> {
        let mb = self.mailbox.read();
        let folder = mb
            .folders
            .get(folder_path)
            .ok_or_else(|| Error::Imap(format!("mailbox not found: {folder_path}")))?;
        Ok(folder.messages.clone())
    }

    async fn append_message(&self, folder_path: &str, raw: &[u8], draft: bool) -> Result<u32> {
        let mut mb = self.mailbox.write();
        let folder = mb.folder_mut(folder_path)?;
        let uid = folder.next_uid;
        folder.next_uid += 1;
        folder.messages.push(RemoteMessage {
            uid,
            flags: MessageFlags {
                seen: true,
                draft,
                ..Default::default()
            },
            raw: raw.to_vec(),
        });
        Ok(uid)
    }

    async fn set_seen(&self, folder_path: &str, uid: u32, seen: bool) -> Result<()> {
        let mut mb = self.mailbox.write();
        let folder = mb.folder_mut(folder_path)?;
        let msg = folder
            .messages
            .iter_mut()
            .find(|m| m.uid == uid)
            .ok_or_else(|| Error::Imap(format!("uid {uid} not found")))?;
        msg.flags.seen = seen;
        Ok(())
    }
}

/// Factory that always returns backends sharing the same in-memory mailboxes keyed by account id.
pub struct MockBackendFactory {
    mailboxes: RwLock<HashMap<String, Arc<RwLock<MockMailbox>>>>,
}

impl MockBackendFactory {
    pub fn new() -> Self {
        Self {
            mailboxes: RwLock::new(HashMap::new()),
        }
    }

    pub fn seed_demo_account(&self, account: &AccountConfig) {
        let mb = Arc::new(RwLock::new(MockMailbox::new_with_demo_mail(&account.email)));
        self.mailboxes.write().insert(account.id.clone(), mb);
    }

    pub fn mailbox(&self, account_id: &str) -> Option<Arc<RwLock<MockMailbox>>> {
        self.mailboxes.read().get(account_id).cloned()
    }
}

impl Default for MockBackendFactory {
    fn default() -> Self {
        Self::new()
    }
}

impl MailBackendFactory for MockBackendFactory {
    fn imap_for(&self, account: &AccountConfig) -> Result<Box<dyn ImapBackend>> {
        let mut map = self.mailboxes.write();
        let mb = map.entry(account.id.clone()).or_insert_with(|| {
            Arc::new(RwLock::new(MockMailbox::new_with_demo_mail(&account.email)))
        });
        Ok(Box::new(MockImapBackend::new(Arc::clone(mb))))
    }
}

fn demo_messages(owner_email: &str) -> Vec<(Vec<u8>, bool)> {
    let m1 = format!(
        "From: Alice Example <alice@example.com>\r\n\
         To: You <{owner_email}>\r\n\
         Subject: Welcome to OpusMail\r\n\
         Message-ID: <welcome-1@opusmail.local>\r\n\
         Date: Mon, 1 Dec 2025 09:00:00 +0000\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/alternative; boundary=\"b1\"\r\n\
         \r\n\
         --b1\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         \r\n\
         Welcome to OpusMail — the fast local-first mail client.\r\n\
         Try search for 'welcome' or 'zebra'.\r\n\
         --b1\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         \r\n\
         <p>Welcome to <b>OpusMail</b> — the fast local-first mail client.</p>\
         <p>Try search for <i>welcome</i> or <i>zebra</i>.</p>\
         <script>alert('should be stripped')</script>\r\n\
         --b1--\r\n"
    );

    let m2 = format!(
        "From: Bob Builder <bob@example.com>\r\n\
         To: You <{owner_email}>\r\n\
         Cc: Alice Example <alice@example.com>\r\n\
         Subject: Re: Welcome to OpusMail\r\n\
         Message-ID: <welcome-2@opusmail.local>\r\n\
         In-Reply-To: <welcome-1@opusmail.local>\r\n\
         References: <welcome-1@opusmail.local>\r\n\
         Date: Mon, 1 Dec 2025 10:15:00 +0000\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         \r\n\
         Glad you are trying OpusMail. Threading should group this under Welcome.\r\n"
    );

    let boundary = format!("bound-{}", &new_id()[..8]);
    let attachment = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        b"zebra migration notes",
    );
    let m3 = format!(
        "From: Carol Science <carol@example.com>\r\n\
         To: You <{owner_email}>\r\n\
         Subject: Quarterly zebra report\r\n\
         Message-ID: <zebra-1@opusmail.local>\r\n\
         Date: Tue, 2 Dec 2025 14:30:00 +0000\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\
         \r\n\
         --{boundary}\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         \r\n\
         Attached are the zebra migration notes for Q4.\r\n\
         --{boundary}\r\n\
         Content-Type: text/plain; name=\"zebra-notes.txt\"\r\n\
         Content-Disposition: attachment; filename=\"zebra-notes.txt\"\r\n\
         Content-Transfer-Encoding: base64\r\n\
         \r\n\
         {attachment}\r\n\
         --{boundary}--\r\n"
    );

    vec![
        (m1.into_bytes(), false),
        (m2.into_bytes(), true),
        (m3.into_bytes(), false),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mock_lists_and_fetches() {
        let (_mb, backend) = MockImapBackend::shared_demo("user@example.com");
        let folders = backend.list_folders().await.unwrap();
        assert!(folders.iter().any(|f| f.full_path == "INBOX"));
        let msgs = backend.fetch_messages("INBOX").await.unwrap();
        assert!(msgs.len() >= 3);
        let uid = backend
            .append_message(
                "Sent",
                b"From: a\r\nTo: b\r\nSubject: x\r\n\r\nHi\r\n",
                false,
            )
            .await
            .unwrap();
        assert!(uid >= 1);
    }
}
