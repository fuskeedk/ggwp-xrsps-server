# OpusMail Roadmap

Performance-first desktop mail client. Milestones are ordered by user value and dependency order.

## Milestone 1 — Core mail loop (current)

Local-first foundation that feels instant without real cloud credentials in CI.

- [x] Cargo workspace: `opusmail-core` + `opusmail-app` (egui)
- [x] Multi-account model (IMAP + SMTP settings)
- [x] SQLite cache with FTS5 full-text search
- [x] Folder list + message list with conversation threading
- [x] Message view: plain text + sanitized HTML (safe subset)
- [x] Compose / reply / forward with attachments
- [x] Drafts (create, save, list, send)
- [x] Mock / in-memory IMAP backend tests (no live credentials)
- [x] Document build & run
- [x] Windows Setup installer + Linux install script
- [x] In-app updater (GitHub Releases → replace binary & restart)

## Milestone 2 — Real protocol polish

- [ ] Production IMAP sync (IDLE, UIDPLUS, CONDSTORE/QRESYNC when available)
- [ ] Incremental folder sync + offline write queue
- [ ] Attachment download on demand + disk cache eviction
- [ ] SMTP send pipeline with retries and outbox
- [ ] Encrypted credential store (OS keyring)
- [ ] Account setup wizard (auto-discover common providers)

## Milestone 3 — Search, rules, and power mail

- [ ] Advanced search operators (from:, to:, has:attachment, before:)
- [ ] Server-side search fallback when cache is cold
- [ ] Rules / filters (move, flag, forward, label)
- [ ] Signatures per account + quick-reply templates
- [ ] Categories / tags synchronized where the provider supports them
- [ ] Undo send (short delay outbox)

## Milestone 4 — Calendar, contacts, tasks

- [ ] Contacts (local + CardDAV)
- [ ] Calendar (local + CalDAV)
- [ ] Tasks / to-dos with due dates and mail linkage
- [ ] Free/busy and meeting invite (iMIP) basics

## Milestone 5 — Provider breadth

- [ ] Gmail (OAuth2 + IMAP/SMTP or API where beneficial)
- [ ] Microsoft 365 / Exchange Online (OAuth2 + Graph or EWS-compatible path)
- [ ] Generic OAuth2 for IMAP/SMTP providers
- [ ] Multi-window / system tray / notifications

## Milestone 6 — Outlook parity depth

- [ ] Shared mailboxes / delegates
- [ ] Focused inbox heuristics
- [ ] Rich HTML compose (inline images, tables)
- [ ] S/MIME and optional OpenPGP
- [ ] Import/export (PST/MBOX where feasible)
- [ ] Accessibility and internationalization pass
