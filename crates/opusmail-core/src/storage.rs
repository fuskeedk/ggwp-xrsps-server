use crate::error::{Error, Result};
use crate::model::{
    AccountConfig, AccountId, Address, AttachmentId, AttachmentMeta, Draft, DraftAttachment,
    DraftId, Folder, FolderId, FolderRole, ImapSettings, MessageBody, MessageDetail, MessageFlags,
    MessageSummary, SmtpSettings, Thread, ThreadId,
};
use chrono::{TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

pub struct Store {
    conn: Connection,
    path: PathBuf,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        let store = Self { conn, path };
        store.migrate()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn,
            path: PathBuf::from(":memory:"),
        };
        store.migrate()?;
        Ok(store)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;

            CREATE TABLE IF NOT EXISTS accounts (
                id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                email TEXT NOT NULL,
                imap_host TEXT NOT NULL,
                imap_port INTEGER NOT NULL,
                imap_username TEXT NOT NULL,
                imap_password TEXT NOT NULL,
                imap_tls INTEGER NOT NULL,
                smtp_host TEXT NOT NULL,
                smtp_port INTEGER NOT NULL,
                smtp_username TEXT NOT NULL,
                smtp_password TEXT NOT NULL,
                smtp_tls INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS folders (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                full_path TEXT NOT NULL,
                role TEXT NOT NULL,
                unread_count INTEGER NOT NULL DEFAULT 0,
                total_count INTEGER NOT NULL DEFAULT 0,
                UNIQUE(account_id, full_path)
            );

            CREATE TABLE IF NOT EXISTS messages (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                folder_id TEXT NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
                uid INTEGER NOT NULL,
                rfc_message_id TEXT,
                subject TEXT NOT NULL,
                from_name TEXT,
                from_email TEXT NOT NULL,
                to_json TEXT NOT NULL,
                cc_json TEXT NOT NULL,
                date_unix INTEGER NOT NULL,
                flag_seen INTEGER NOT NULL DEFAULT 0,
                flag_answered INTEGER NOT NULL DEFAULT 0,
                flag_flagged INTEGER NOT NULL DEFAULT 0,
                flag_draft INTEGER NOT NULL DEFAULT 0,
                flag_deleted INTEGER NOT NULL DEFAULT 0,
                thread_id TEXT NOT NULL,
                in_reply_to TEXT,
                references_json TEXT NOT NULL,
                snippet TEXT NOT NULL,
                has_attachments INTEGER NOT NULL DEFAULT 0,
                is_draft INTEGER NOT NULL DEFAULT 0,
                UNIQUE(folder_id, uid)
            );

            CREATE INDEX IF NOT EXISTS idx_messages_folder_date
                ON messages(folder_id, date_unix DESC);
            CREATE INDEX IF NOT EXISTS idx_messages_thread
                ON messages(thread_id, date_unix);
            CREATE INDEX IF NOT EXISTS idx_messages_rfc_id
                ON messages(rfc_message_id);

            CREATE TABLE IF NOT EXISTS message_bodies (
                message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
                plain TEXT,
                html TEXT,
                html_sanitized TEXT,
                plain_from_html TEXT
            );

            CREATE TABLE IF NOT EXISTS attachments (
                id TEXT PRIMARY KEY,
                message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
                filename TEXT NOT NULL,
                content_type TEXT NOT NULL,
                size INTEGER NOT NULL,
                data BLOB NOT NULL
            );

            CREATE TABLE IF NOT EXISTS drafts (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                folder_id TEXT,
                to_json TEXT NOT NULL,
                cc_json TEXT NOT NULL,
                bcc_json TEXT NOT NULL,
                subject TEXT NOT NULL,
                body_plain TEXT NOT NULL,
                body_html TEXT,
                in_reply_to TEXT,
                references_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS draft_attachments (
                id TEXT PRIMARY KEY,
                draft_id TEXT NOT NULL REFERENCES drafts(id) ON DELETE CASCADE,
                filename TEXT NOT NULL,
                content_type TEXT NOT NULL,
                data BLOB NOT NULL
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                message_id UNINDEXED,
                subject,
                from_addr,
                to_addrs,
                snippet,
                body,
                tokenize = 'porter unicode61'
            );
            "#,
        )?;
        Ok(())
    }

    // --- Accounts ---

    pub fn upsert_account(&self, account: &AccountConfig) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO accounts (
                id, display_name, email,
                imap_host, imap_port, imap_username, imap_password, imap_tls,
                smtp_host, smtp_port, smtp_username, smtp_password, smtp_tls
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
            ON CONFLICT(id) DO UPDATE SET
                display_name=excluded.display_name,
                email=excluded.email,
                imap_host=excluded.imap_host,
                imap_port=excluded.imap_port,
                imap_username=excluded.imap_username,
                imap_password=excluded.imap_password,
                imap_tls=excluded.imap_tls,
                smtp_host=excluded.smtp_host,
                smtp_port=excluded.smtp_port,
                smtp_username=excluded.smtp_username,
                smtp_password=excluded.smtp_password,
                smtp_tls=excluded.smtp_tls
            "#,
            params![
                account.id,
                account.display_name,
                account.email,
                account.imap.host,
                account.imap.port,
                account.imap.username,
                account.imap.password,
                account.imap.use_tls as i64,
                account.smtp.host,
                account.smtp.port,
                account.smtp.username,
                account.smtp.password,
                account.smtp.use_tls as i64,
            ],
        )?;
        Ok(())
    }

    pub fn list_accounts(&self) -> Result<Vec<AccountConfig>> {
        let mut stmt = self.conn.prepare(
            r#"SELECT id, display_name, email,
                      imap_host, imap_port, imap_username, imap_password, imap_tls,
                      smtp_host, smtp_port, smtp_username, smtp_password, smtp_tls
               FROM accounts ORDER BY display_name"#,
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AccountConfig {
                id: row.get(0)?,
                display_name: row.get(1)?,
                email: row.get(2)?,
                imap: ImapSettings {
                    host: row.get(3)?,
                    port: row.get::<_, i64>(4)? as u16,
                    username: row.get(5)?,
                    password: row.get(6)?,
                    use_tls: row.get::<_, i64>(7)? != 0,
                },
                smtp: SmtpSettings {
                    host: row.get(8)?,
                    port: row.get::<_, i64>(9)? as u16,
                    username: row.get(10)?,
                    password: row.get(11)?,
                    use_tls: row.get::<_, i64>(12)? != 0,
                },
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn get_account(&self, id: &str) -> Result<AccountConfig> {
        self.list_accounts()?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| Error::NotFound(format!("account {id}")))
    }

    // --- Folders ---

    pub fn upsert_folder(&self, folder: &Folder) -> Result<()> {
        self.conn.execute(
            r#"
            INSERT INTO folders (id, account_id, name, full_path, role, unread_count, total_count)
            VALUES (?1,?2,?3,?4,?5,?6,?7)
            ON CONFLICT(account_id, full_path) DO UPDATE SET
                name=excluded.name,
                role=excluded.role,
                unread_count=excluded.unread_count,
                total_count=excluded.total_count
            "#,
            params![
                folder.id,
                folder.account_id,
                folder.name,
                folder.full_path,
                folder.role.as_str(),
                folder.unread_count,
                folder.total_count,
            ],
        )?;
        Ok(())
    }

    pub fn list_folders(&self, account_id: &str) -> Result<Vec<Folder>> {
        let mut stmt = self.conn.prepare(
            r#"SELECT id, account_id, name, full_path, role, unread_count, total_count
               FROM folders WHERE account_id=?1 ORDER BY
                 CASE role
                   WHEN 'inbox' THEN 0 WHEN 'drafts' THEN 1 WHEN 'sent' THEN 2
                   WHEN 'archive' THEN 3 WHEN 'junk' THEN 4 WHEN 'trash' THEN 5
                   ELSE 6 END, name"#,
        )?;
        let rows = stmt.query_map(params![account_id], |row| {
            Ok(Folder {
                id: row.get(0)?,
                account_id: row.get(1)?,
                name: row.get(2)?,
                full_path: row.get(3)?,
                role: FolderRole::parse(&row.get::<_, String>(4)?),
                unread_count: row.get::<_, i64>(5)? as u32,
                total_count: row.get::<_, i64>(6)? as u32,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn folder_by_role(&self, account_id: &str, role: FolderRole) -> Result<Option<Folder>> {
        Ok(self
            .list_folders(account_id)?
            .into_iter()
            .find(|f| f.role == role))
    }

    pub fn get_folder(&self, id: &str) -> Result<Folder> {
        self.conn
            .query_row(
                r#"SELECT id, account_id, name, full_path, role, unread_count, total_count
                   FROM folders WHERE id=?1"#,
                params![id],
                |row| {
                    Ok(Folder {
                        id: row.get(0)?,
                        account_id: row.get(1)?,
                        name: row.get(2)?,
                        full_path: row.get(3)?,
                        role: FolderRole::parse(&row.get::<_, String>(4)?),
                        unread_count: row.get::<_, i64>(5)? as u32,
                        total_count: row.get::<_, i64>(6)? as u32,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("folder {id}")))
    }

    pub fn refresh_folder_counts(&self, folder_id: &str) -> Result<()> {
        self.conn.execute(
            r#"
            UPDATE folders SET
              total_count = (SELECT COUNT(*) FROM messages WHERE folder_id=?1),
              unread_count = (SELECT COUNT(*) FROM messages WHERE folder_id=?1 AND flag_seen=0)
            WHERE id=?1
            "#,
            params![folder_id],
        )?;
        Ok(())
    }

    // --- Messages ---

    pub fn upsert_message(
        &self,
        summary: &MessageSummary,
        body: &MessageBody,
        attachments: &[(AttachmentMeta, Vec<u8>)],
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            r#"
            INSERT INTO messages (
                id, account_id, folder_id, uid, rfc_message_id, subject,
                from_name, from_email, to_json, cc_json, date_unix,
                flag_seen, flag_answered, flag_flagged, flag_draft, flag_deleted,
                thread_id, in_reply_to, references_json, snippet, has_attachments, is_draft
            ) VALUES (
                ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22
            )
            ON CONFLICT(folder_id, uid) DO UPDATE SET
                rfc_message_id=excluded.rfc_message_id,
                subject=excluded.subject,
                from_name=excluded.from_name,
                from_email=excluded.from_email,
                to_json=excluded.to_json,
                cc_json=excluded.cc_json,
                date_unix=excluded.date_unix,
                flag_seen=excluded.flag_seen,
                flag_answered=excluded.flag_answered,
                flag_flagged=excluded.flag_flagged,
                flag_draft=excluded.flag_draft,
                flag_deleted=excluded.flag_deleted,
                thread_id=excluded.thread_id,
                in_reply_to=excluded.in_reply_to,
                references_json=excluded.references_json,
                snippet=excluded.snippet,
                has_attachments=excluded.has_attachments,
                is_draft=excluded.is_draft
            "#,
            params![
                summary.id,
                summary.account_id,
                summary.folder_id,
                summary.uid,
                summary.rfc_message_id,
                summary.subject,
                summary.from.name,
                summary.from.email,
                serde_json::to_string(&summary.to).unwrap_or_else(|_| "[]".into()),
                serde_json::to_string(&summary.cc).unwrap_or_else(|_| "[]".into()),
                summary.date.timestamp(),
                summary.flags.seen as i64,
                summary.flags.answered as i64,
                summary.flags.flagged as i64,
                summary.flags.draft as i64,
                summary.flags.deleted as i64,
                summary.thread_id,
                summary.in_reply_to,
                serde_json::to_string(&summary.references).unwrap_or_else(|_| "[]".into()),
                summary.snippet,
                summary.has_attachments as i64,
                summary.is_draft as i64,
            ],
        )?;

        // Resolve actual message id after upsert (conflict may keep old id).
        let message_id: String = tx.query_row(
            "SELECT id FROM messages WHERE folder_id=?1 AND uid=?2",
            params![summary.folder_id, summary.uid],
            |r| r.get(0),
        )?;

        tx.execute(
            r#"
            INSERT INTO message_bodies (message_id, plain, html, html_sanitized, plain_from_html)
            VALUES (?1,?2,?3,?4,?5)
            ON CONFLICT(message_id) DO UPDATE SET
                plain=excluded.plain,
                html=excluded.html,
                html_sanitized=excluded.html_sanitized,
                plain_from_html=excluded.plain_from_html
            "#,
            params![
                message_id,
                body.plain,
                body.html,
                body.html_sanitized,
                body.plain_from_html,
            ],
        )?;

        tx.execute(
            "DELETE FROM attachments WHERE message_id=?1",
            params![message_id],
        )?;
        for (meta, data) in attachments {
            tx.execute(
                r#"INSERT INTO attachments (id, message_id, filename, content_type, size, data)
                   VALUES (?1,?2,?3,?4,?5,?6)"#,
                params![
                    meta.id,
                    message_id,
                    meta.filename,
                    meta.content_type,
                    meta.size as i64,
                    data,
                ],
            )?;
        }

        let body_text = body
            .plain
            .clone()
            .or_else(|| body.plain_from_html.clone())
            .unwrap_or_default();
        let to_addrs = summary
            .to
            .iter()
            .map(Address::format)
            .collect::<Vec<_>>()
            .join(", ");

        tx.execute(
            "DELETE FROM messages_fts WHERE message_id=?1",
            params![message_id],
        )?;
        tx.execute(
            r#"INSERT INTO messages_fts (message_id, subject, from_addr, to_addrs, snippet, body)
               VALUES (?1,?2,?3,?4,?5,?6)"#,
            params![
                message_id,
                summary.subject,
                summary.from.format(),
                to_addrs,
                summary.snippet,
                body_text,
            ],
        )?;

        tx.commit()?;
        self.refresh_folder_counts(&summary.folder_id)?;
        Ok(())
    }

    pub fn list_messages(
        &self,
        folder_id: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<MessageSummary>> {
        let mut stmt = self.conn.prepare(
            r#"SELECT id, account_id, folder_id, uid, rfc_message_id, subject,
                      from_name, from_email, to_json, cc_json, date_unix,
                      flag_seen, flag_answered, flag_flagged, flag_draft, flag_deleted,
                      thread_id, in_reply_to, references_json, snippet, has_attachments, is_draft
               FROM messages WHERE folder_id=?1
               ORDER BY date_unix DESC LIMIT ?2 OFFSET ?3"#,
        )?;
        let rows = stmt.query_map(
            params![folder_id, limit as i64, offset as i64],
            row_to_summary,
        )?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn get_message(&self, id: &str) -> Result<MessageDetail> {
        let summary = self.conn.query_row(
            r#"SELECT id, account_id, folder_id, uid, rfc_message_id, subject,
                      from_name, from_email, to_json, cc_json, date_unix,
                      flag_seen, flag_answered, flag_flagged, flag_draft, flag_deleted,
                      thread_id, in_reply_to, references_json, snippet, has_attachments, is_draft
               FROM messages WHERE id=?1"#,
            params![id],
            row_to_summary,
        )?;

        let body = self
            .conn
            .query_row(
                r#"SELECT plain, html, html_sanitized, plain_from_html
                   FROM message_bodies WHERE message_id=?1"#,
                params![id],
                |row| {
                    Ok(MessageBody {
                        plain: row.get(0)?,
                        html: row.get(1)?,
                        html_sanitized: row.get(2)?,
                        plain_from_html: row.get(3)?,
                    })
                },
            )
            .optional()?
            .unwrap_or(MessageBody {
                plain: None,
                html: None,
                html_sanitized: None,
                plain_from_html: None,
            });

        let mut stmt = self.conn.prepare(
            r#"SELECT id, filename, content_type, size FROM attachments WHERE message_id=?1"#,
        )?;
        let attachments = stmt
            .query_map(params![id], |row| {
                Ok(AttachmentMeta {
                    id: row.get(0)?,
                    filename: row.get(1)?,
                    content_type: row.get(2)?,
                    size: row.get::<_, i64>(3)? as u64,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(MessageDetail {
            summary,
            body,
            attachments,
        })
    }

    pub fn get_attachment_data(&self, id: &AttachmentId) -> Result<(AttachmentMeta, Vec<u8>)> {
        self.conn
            .query_row(
                r#"SELECT id, filename, content_type, size, data FROM attachments WHERE id=?1"#,
                params![id],
                |row| {
                    Ok((
                        AttachmentMeta {
                            id: row.get(0)?,
                            filename: row.get(1)?,
                            content_type: row.get(2)?,
                            size: row.get::<_, i64>(3)? as u64,
                        },
                        row.get(4)?,
                    ))
                },
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Error::NotFound(format!("attachment {id}")),
                other => other.into(),
            })
    }

    pub fn known_rfc_message_ids(
        &self,
        account_id: &str,
    ) -> Result<std::collections::HashMap<String, ThreadId>> {
        let mut stmt = self.conn.prepare(
            r#"SELECT rfc_message_id, thread_id FROM messages
               WHERE account_id=?1 AND rfc_message_id IS NOT NULL"#,
        )?;
        let rows = stmt.query_map(params![account_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (rfc, tid) = row?;
            map.insert(rfc, tid);
        }
        Ok(map)
    }

    pub fn list_threads(&self, folder_id: &str, limit: usize) -> Result<Vec<Thread>> {
        let messages = self.list_messages(folder_id, 5000, 0)?;
        Ok(crate::thread::group_into_threads(messages, limit))
    }

    pub fn search_messages(
        &self,
        account_id: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<MessageSummary>> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        // Escape FTS5 special chars by quoting tokens.
        let fts_query = q
            .split_whitespace()
            .map(|t| {
                let cleaned = t.replace('"', "");
                format!("\"{cleaned}\"*")
            })
            .collect::<Vec<_>>()
            .join(" ");

        let sql = if account_id.is_some() {
            r#"
            SELECT m.id, m.account_id, m.folder_id, m.uid, m.rfc_message_id, m.subject,
                   m.from_name, m.from_email, m.to_json, m.cc_json, m.date_unix,
                   m.flag_seen, m.flag_answered, m.flag_flagged, m.flag_draft, m.flag_deleted,
                   m.thread_id, m.in_reply_to, m.references_json, m.snippet, m.has_attachments, m.is_draft
            FROM messages_fts f
            JOIN messages m ON m.id = f.message_id
            WHERE messages_fts MATCH ?1 AND m.account_id = ?2
            ORDER BY m.date_unix DESC
            LIMIT ?3
            "#
        } else {
            r#"
            SELECT m.id, m.account_id, m.folder_id, m.uid, m.rfc_message_id, m.subject,
                   m.from_name, m.from_email, m.to_json, m.cc_json, m.date_unix,
                   m.flag_seen, m.flag_answered, m.flag_flagged, m.flag_draft, m.flag_deleted,
                   m.thread_id, m.in_reply_to, m.references_json, m.snippet, m.has_attachments, m.is_draft
            FROM messages_fts f
            JOIN messages m ON m.id = f.message_id
            WHERE messages_fts MATCH ?1
            ORDER BY m.date_unix DESC
            LIMIT ?2
            "#
        };

        let mut stmt = self.conn.prepare(sql)?;
        let mapped = if let Some(aid) = account_id {
            let rows = stmt.query_map(params![fts_query, aid, limit as i64], row_to_summary)?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        } else {
            let rows = stmt.query_map(params![fts_query, limit as i64], row_to_summary)?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        Ok(mapped)
    }

    // --- Drafts ---

    pub fn save_draft(&self, draft: &Draft) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            r#"
            INSERT INTO drafts (
                id, account_id, folder_id, to_json, cc_json, bcc_json,
                subject, body_plain, body_html, in_reply_to, references_json, updated_at
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
            ON CONFLICT(id) DO UPDATE SET
                account_id=excluded.account_id,
                folder_id=excluded.folder_id,
                to_json=excluded.to_json,
                cc_json=excluded.cc_json,
                bcc_json=excluded.bcc_json,
                subject=excluded.subject,
                body_plain=excluded.body_plain,
                body_html=excluded.body_html,
                in_reply_to=excluded.in_reply_to,
                references_json=excluded.references_json,
                updated_at=excluded.updated_at
            "#,
            params![
                draft.id,
                draft.account_id,
                draft.folder_id,
                serde_json::to_string(&draft.to).unwrap_or_else(|_| "[]".into()),
                serde_json::to_string(&draft.cc).unwrap_or_else(|_| "[]".into()),
                serde_json::to_string(&draft.bcc).unwrap_or_else(|_| "[]".into()),
                draft.subject,
                draft.body_plain,
                draft.body_html,
                draft.in_reply_to,
                serde_json::to_string(&draft.references).unwrap_or_else(|_| "[]".into()),
                draft.updated_at.timestamp(),
            ],
        )?;
        tx.execute(
            "DELETE FROM draft_attachments WHERE draft_id=?1",
            params![draft.id],
        )?;
        for att in &draft.attachments {
            tx.execute(
                r#"INSERT INTO draft_attachments (id, draft_id, filename, content_type, data)
                   VALUES (?1,?2,?3,?4,?5)"#,
                params![att.id, draft.id, att.filename, att.content_type, att.data],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_drafts(&self, account_id: Option<&str>) -> Result<Vec<Draft>> {
        let (sql, aid): (&str, Option<&str>) = if account_id.is_some() {
            (
                r#"SELECT id, account_id, folder_id, to_json, cc_json, bcc_json,
                          subject, body_plain, body_html, in_reply_to, references_json, updated_at
                   FROM drafts WHERE account_id=?1 ORDER BY updated_at DESC"#,
                account_id,
            )
        } else {
            (
                r#"SELECT id, account_id, folder_id, to_json, cc_json, bcc_json,
                          subject, body_plain, body_html, in_reply_to, references_json, updated_at
                   FROM drafts ORDER BY updated_at DESC"#,
                None,
            )
        };
        let mut stmt = self.conn.prepare(sql)?;
        type DraftRow = (
            DraftId,
            AccountId,
            Option<FolderId>,
            String,
            String,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            String,
            i64,
        );
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<DraftRow> {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get(10)?,
                row.get(11)?,
            ))
        };
        let draft_rows: Vec<DraftRow> = if let Some(aid) = aid {
            let rows = stmt.query_map(params![aid], map_row)?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        } else {
            let rows = stmt.query_map([], map_row)?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };

        let mut drafts = Vec::with_capacity(draft_rows.len());
        for row in draft_rows {
            let (
                id,
                account_id,
                folder_id,
                to_json,
                cc_json,
                bcc_json,
                subject,
                body_plain,
                body_html,
                in_reply_to,
                references_json,
                updated_at,
            ) = row;
            let attachments = self.draft_attachments(&id)?;
            drafts.push(Draft {
                id,
                account_id,
                folder_id,
                to: serde_json::from_str(&to_json).unwrap_or_default(),
                cc: serde_json::from_str(&cc_json).unwrap_or_default(),
                bcc: serde_json::from_str(&bcc_json).unwrap_or_default(),
                subject,
                body_plain,
                body_html,
                in_reply_to,
                references: serde_json::from_str(&references_json).unwrap_or_default(),
                attachments,
                updated_at: Utc
                    .timestamp_opt(updated_at, 0)
                    .single()
                    .unwrap_or_else(Utc::now),
            });
        }
        Ok(drafts)
    }

    pub fn get_draft(&self, id: &str) -> Result<Draft> {
        self.list_drafts(None)?
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| Error::NotFound(format!("draft {id}")))
    }

    pub fn delete_draft(&self, id: &str) -> Result<()> {
        let n = self
            .conn
            .execute("DELETE FROM drafts WHERE id=?1", params![id])?;
        if n == 0 {
            return Err(Error::NotFound(format!("draft {id}")));
        }
        Ok(())
    }

    fn draft_attachments(&self, draft_id: &str) -> Result<Vec<DraftAttachment>> {
        let mut stmt = self.conn.prepare(
            r#"SELECT id, filename, content_type, data FROM draft_attachments WHERE draft_id=?1"#,
        )?;
        let rows = stmt.query_map(params![draft_id], |row| {
            Ok(DraftAttachment {
                id: row.get(0)?,
                filename: row.get(1)?,
                content_type: row.get(2)?,
                data: row.get(3)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn next_uid_for_folder(&self, folder_id: &str) -> Result<u32> {
        let max: Option<i64> = self.conn.query_row(
            "SELECT MAX(uid) FROM messages WHERE folder_id=?1",
            params![folder_id],
            |r| r.get(0),
        )?;
        Ok(max.unwrap_or(0) as u32 + 1)
    }

    pub fn ensure_default_data_dir() -> Result<PathBuf> {
        let base = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("opusmail");
        std::fs::create_dir_all(&base)?;
        Ok(base.join("opusmail.db"))
    }
}

fn row_to_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageSummary> {
    let to_json: String = row.get(8)?;
    let cc_json: String = row.get(9)?;
    let refs_json: String = row.get(18)?;
    let date_unix: i64 = row.get(10)?;
    Ok(MessageSummary {
        id: row.get(0)?,
        account_id: row.get(1)?,
        folder_id: row.get(2)?,
        uid: row.get::<_, i64>(3)? as u32,
        rfc_message_id: row.get(4)?,
        subject: row.get(5)?,
        from: Address {
            name: row.get(6)?,
            email: row.get(7)?,
        },
        to: serde_json::from_str(&to_json).unwrap_or_default(),
        cc: serde_json::from_str(&cc_json).unwrap_or_default(),
        date: Utc
            .timestamp_opt(date_unix, 0)
            .single()
            .unwrap_or_else(Utc::now),
        flags: MessageFlags {
            seen: row.get::<_, i64>(11)? != 0,
            answered: row.get::<_, i64>(12)? != 0,
            flagged: row.get::<_, i64>(13)? != 0,
            draft: row.get::<_, i64>(14)? != 0,
            deleted: row.get::<_, i64>(15)? != 0,
        },
        thread_id: row.get(16)?,
        in_reply_to: row.get(17)?,
        references: serde_json::from_str(&refs_json).unwrap_or_default(),
        snippet: row.get(19)?,
        has_attachments: row.get::<_, i64>(20)? != 0,
        is_draft: row.get::<_, i64>(21)? != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{new_id, MessageBody};

    #[test]
    fn account_folder_message_roundtrip_and_fts() {
        let store = Store::open_in_memory().unwrap();
        let account = AccountConfig {
            id: "acc1".into(),
            display_name: "Demo".into(),
            email: "demo@example.com".into(),
            imap: ImapSettings {
                host: "localhost".into(),
                port: 993,
                username: "demo".into(),
                password: "x".into(),
                use_tls: true,
            },
            smtp: SmtpSettings {
                host: "localhost".into(),
                port: 465,
                username: "demo".into(),
                password: "x".into(),
                use_tls: true,
            },
        };
        store.upsert_account(&account).unwrap();
        let folder = Folder {
            id: "f1".into(),
            account_id: account.id.clone(),
            name: "INBOX".into(),
            full_path: "INBOX".into(),
            role: FolderRole::Inbox,
            unread_count: 0,
            total_count: 0,
        };
        store.upsert_folder(&folder).unwrap();

        let summary = MessageSummary {
            id: new_id(),
            account_id: account.id.clone(),
            folder_id: folder.id.clone(),
            uid: 1,
            rfc_message_id: Some("<m1@ex>".into()),
            subject: "Quarterly zebra report".into(),
            from: Address::with_name("Alice", "alice@example.com"),
            to: vec![Address::new("demo@example.com")],
            cc: vec![],
            date: Utc::now(),
            flags: MessageFlags::default(),
            thread_id: "t1".into(),
            in_reply_to: None,
            references: vec![],
            snippet: "The zebra migrated south".into(),
            has_attachments: false,
            is_draft: false,
        };
        let body = MessageBody {
            plain: Some("The zebra migrated south across the plains.".into()),
            html: Some("<p>The <b>zebra</b> migrated south.</p>".into()),
            html_sanitized: Some("<p>The <b>zebra</b> migrated south.</p>".into()),
            plain_from_html: None,
        };
        store.upsert_message(&summary, &body, &[]).unwrap();

        let found = store
            .search_messages(Some(&account.id), "zebra", 10)
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].subject, "Quarterly zebra report");

        let detail = store.get_message(&found[0].id).unwrap();
        assert!(detail.body.plain.unwrap().contains("zebra"));
    }
}
