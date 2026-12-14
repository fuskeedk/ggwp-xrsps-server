use anyhow::{Context, Result};
use egui::{Color32, RichText, ScrollArea, TextEdit, Ui};
use opusmail_core::compose::{attachment_from_bytes, forward, parse_recipients, reply_to};
use opusmail_core::{
    apply_update_and_restart, bootstrap_demo, check_for_update, download_update, AccountConfig,
    ComposeRequest, Draft, Folder, FolderRole, MessageDetail, MessageSummary, Session, Store,
    Thread, UpdateConfig, UpdateInfo, CURRENT_VERSION,
};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::runtime::Runtime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MainTab {
    Mail,
    Drafts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Threads,
    Messages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposeAction {
    None,
    Attach,
    SaveDraft,
    Send,
}

pub struct OpusMailApp {
    rt: Runtime,
    session: Arc<Session>,
    accounts: Vec<AccountConfig>,
    selected_account: Option<String>,
    folders: Vec<Folder>,
    selected_folder: Option<String>,
    threads: Vec<Thread>,
    messages: Vec<MessageSummary>,
    selected_message: Option<String>,
    selected_thread: Option<String>,
    detail: Option<MessageDetail>,
    search_query: String,
    search_results: Vec<MessageSummary>,
    status: String,
    tab: MainTab,
    view_mode: ViewMode,
    drafts: Vec<Draft>,
    show_html: bool,
    compose: Option<ComposeState>,
    compose_action: ComposeAction,
    error: Option<String>,
    pending_update: Option<UpdateInfo>,
    update_busy: bool,
}

struct ComposeState {
    request: ComposeRequest,
    to_text: String,
    cc_text: String,
    title: String,
}

impl OpusMailApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Result<Self> {
        let rt = Runtime::new().context("tokio runtime")?;
        let db_path = std::env::var("OPUSMAIL_DB")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                Store::ensure_default_data_dir().unwrap_or_else(|_| PathBuf::from("opusmail.db"))
            });

        let store = Store::open(&db_path).context("open sqlite")?;
        let accounts = store.list_accounts()?;
        let (session, selected_account) = if accounts.is_empty() {
            let (session, _) = bootstrap_demo(store)?;
            let id = session.list_accounts()?.into_iter().next().map(|a| a.id);
            (session, id)
        } else {
            let factory = Arc::new(opusmail_core::MockBackendFactory::new());
            for account in &accounts {
                if account.imap.host == "mock" {
                    factory.seed_demo_account(account);
                }
            }
            (
                Session::new(store, factory),
                accounts.first().map(|a| a.id.clone()),
            )
        };
        let session = Arc::new(session);

        let mut app = Self {
            rt,
            session,
            accounts: Vec::new(),
            selected_account,
            folders: Vec::new(),
            selected_folder: None,
            threads: Vec::new(),
            messages: Vec::new(),
            selected_message: None,
            selected_thread: None,
            detail: None,
            search_query: String::new(),
            search_results: Vec::new(),
            status: format!("Database: {}", db_path.display()),
            tab: MainTab::Mail,
            view_mode: ViewMode::Threads,
            drafts: Vec::new(),
            show_html: true,
            compose: None,
            compose_action: ComposeAction::None,
            error: None,
            pending_update: None,
            update_busy: false,
        };
        app.reload_accounts();
        if let Some(id) = app.selected_account.clone() {
            app.sync_account(&id);
        }
        Ok(app)
    }

    fn check_updates(&mut self) {
        self.update_busy = true;
        let config = UpdateConfig::default();
        match check_for_update(&config) {
            Ok(Some(info)) => {
                self.status = format!(
                    "Update available: {} → {}",
                    info.current_version, info.latest_version
                );
                self.pending_update = Some(info);
            }
            Ok(None) => {
                self.pending_update = None;
                self.status = format!("OpusMail {CURRENT_VERSION} is up to date");
            }
            Err(e) => {
                self.error = Some(format!("Update check failed: {e}"));
            }
        }
        self.update_busy = false;
    }

    fn install_pending_update(&mut self) {
        let Some(info) = self.pending_update.clone() else {
            return;
        };
        self.update_busy = true;
        self.status = format!("Downloading {}…", info.asset_name);
        match download_update(&info) {
            Ok(staged) => {
                self.status = format!("Installing {}…", info.latest_version);
                if let Err(e) = apply_update_and_restart(&staged) {
                    self.error = Some(format!("Update apply failed: {e}"));
                    self.update_busy = false;
                }
                // On success the process exits inside apply_update_and_restart.
            }
            Err(e) => {
                self.error = Some(format!("Update download failed: {e}"));
                self.update_busy = false;
            }
        }
    }

    fn reload_accounts(&mut self) {
        match self.session.list_accounts() {
            Ok(a) => self.accounts = a,
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn sync_account(&mut self, account_id: &str) {
        let session = Arc::clone(&self.session);
        let id = account_id.to_string();
        match self
            .rt
            .block_on(async move { session.sync_account(&id).await })
        {
            Ok(()) => {
                self.status = format!("Synced account {account_id}");
                self.reload_folders();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn reload_folders(&mut self) {
        let Some(account_id) = self.selected_account.clone() else {
            self.folders.clear();
            return;
        };
        match self.session.list_folders(&account_id) {
            Ok(folders) => {
                self.folders = folders;
                if self.selected_folder.is_none() {
                    self.selected_folder = self
                        .folders
                        .iter()
                        .find(|f| f.role == FolderRole::Inbox)
                        .map(|f| f.id.clone())
                        .or_else(|| self.folders.first().map(|f| f.id.clone()));
                }
                self.reload_list();
                self.reload_drafts();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn reload_list(&mut self) {
        let Some(folder_id) = self.selected_folder.clone() else {
            self.threads.clear();
            self.messages.clear();
            return;
        };
        match self.view_mode {
            ViewMode::Threads => match self.session.list_threads(&folder_id, 500) {
                Ok(t) => {
                    self.threads = t;
                    self.messages.clear();
                }
                Err(e) => self.error = Some(e.to_string()),
            },
            ViewMode::Messages => match self.session.list_messages(&folder_id, 500, 0) {
                Ok(m) => {
                    self.messages = m;
                    self.threads.clear();
                }
                Err(e) => self.error = Some(e.to_string()),
            },
        }
    }

    fn reload_drafts(&mut self) {
        let account_id = self.selected_account.as_deref();
        match self.session.list_drafts(account_id) {
            Ok(d) => self.drafts = d,
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn open_message(&mut self, id: &str) {
        match self.session.get_message(id) {
            Ok(detail) => {
                self.selected_message = Some(id.to_string());
                self.detail = Some(detail);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn run_search(&mut self) {
        let q = self.search_query.clone();
        let account_id = self.selected_account.clone();
        match self.session.search(account_id.as_deref(), &q, 100) {
            Ok(hits) => {
                self.search_results = hits;
                self.status = format!("{} search hits for '{q}'", self.search_results.len());
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn open_compose(&mut self, title: &str, request: ComposeRequest) {
        let to_text = request
            .to
            .iter()
            .map(|a| a.format())
            .collect::<Vec<_>>()
            .join(", ");
        let cc_text = request
            .cc
            .iter()
            .map(|a| a.format())
            .collect::<Vec<_>>()
            .join(", ");
        self.compose = Some(ComposeState {
            request,
            to_text,
            cc_text,
            title: title.to_string(),
        });
        self.compose_action = ComposeAction::None;
    }

    fn start_new_mail(&mut self) {
        let Some(account_id) = self.selected_account.clone() else {
            return;
        };
        self.open_compose("New message", ComposeRequest::new_blank(account_id));
    }

    fn start_reply(&mut self, reply_all: bool) {
        let Some(detail) = self.detail.clone() else {
            return;
        };
        let account_id = detail.summary.account_id.clone();
        let title = if reply_all { "Reply all" } else { "Reply" };
        self.open_compose(title, reply_to(&detail, account_id, reply_all));
    }

    fn start_forward(&mut self) {
        let Some(detail) = self.detail.clone() else {
            return;
        };
        let mut req = forward(&detail, detail.summary.account_id.clone());
        for meta in &detail.attachments {
            if let Ok((_, data)) = self.session.store().get_attachment_data(&meta.id) {
                req.attachments.push(attachment_from_bytes(
                    meta.filename.clone(),
                    meta.content_type.clone(),
                    data,
                ));
            }
        }
        self.open_compose("Forward", req);
    }

    fn save_compose_as_draft(&mut self) {
        let Some(compose) = self.compose.as_mut() else {
            return;
        };
        compose.request.to = parse_recipients(&compose.to_text);
        compose.request.cc = parse_recipients(&compose.cc_text);
        let req = compose.request.clone();
        match self.session.save_draft(req) {
            Ok(_) => {
                self.status = "Draft saved".into();
                self.compose = None;
                self.reload_drafts();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn send_compose(&mut self) {
        let Some(compose) = self.compose.as_mut() else {
            return;
        };
        compose.request.to = parse_recipients(&compose.to_text);
        compose.request.cc = parse_recipients(&compose.cc_text);
        if compose.request.to.is_empty() {
            self.error = Some("Add at least one recipient".into());
            return;
        }
        let req = compose.request.clone();
        let session = Arc::clone(&self.session);
        match self
            .rt
            .block_on(async move { session.send_message(req).await })
        {
            Ok(sent) => {
                self.status = format!("Sent: {}", sent.subject);
                self.compose = None;
                self.reload_list();
                self.reload_folders();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn attach_file(&mut self) {
        let Some(compose) = self.compose.as_mut() else {
            return;
        };
        if let Some(path) = rfd::FileDialog::new().pick_file() {
            match std::fs::read(&path) {
                Ok(data) => {
                    let filename = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("attachment.bin")
                        .to_string();
                    let content_type = guess_content_type(&filename);
                    compose.request.attachments.push(attachment_from_bytes(
                        filename,
                        content_type,
                        data,
                    ));
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
    }
}

impl eframe::App for OpusMailApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(err) = &self.error {
            let mut open = true;
            egui::Window::new("Error")
                .collapsible(false)
                .resizable(true)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.label(RichText::new(err).color(Color32::LIGHT_RED));
                });
            if !open {
                self.error = None;
            }
        }

        if let Some(info) = self.pending_update.clone() {
            let mut open = true;
            egui::Window::new("Update available")
                .collapsible(false)
                .resizable(true)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "OpusMail {} → {}",
                        info.current_version, info.latest_version
                    ));
                    ui.label(
                        RichText::new(
                            "Downloads the new binary and restarts — no full reinstall needed.",
                        )
                        .weak(),
                    );
                    if !info.release_notes.is_empty() {
                        ui.separator();
                        ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                            ui.monospace(&info.release_notes);
                        });
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!self.update_busy, egui::Button::new("Install & restart"))
                            .clicked()
                        {
                            self.install_pending_update();
                        }
                        if ui.button("Later").clicked() {
                            self.pending_update = None;
                        }
                    });
                });
            if !open {
                self.pending_update = None;
            }
        }

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(format!("OpusMail {CURRENT_VERSION}"));
                ui.separator();
                ui.selectable_value(&mut self.tab, MainTab::Mail, "Mail");
                ui.selectable_value(&mut self.tab, MainTab::Drafts, "Drafts");
                ui.separator();
                if ui.button("New message").clicked() {
                    self.start_new_mail();
                }
                if ui.button("Sync").clicked() {
                    if let Some(id) = self.selected_account.clone() {
                        self.sync_account(&id);
                    }
                }
                if ui
                    .add_enabled(!self.update_busy, egui::Button::new("Check for updates"))
                    .clicked()
                {
                    self.check_updates();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Search").clicked() {
                        self.run_search();
                    }
                    ui.add(
                        TextEdit::singleline(&mut self.search_query)
                            .hint_text("Full-text search…")
                            .desired_width(220.0),
                    );
                });
            });
            ui.label(RichText::new(&self.status).small().weak());
        });

        egui::SidePanel::left("folders")
            .default_width(200.0)
            .show(ctx, |ui| {
                ui.heading("Accounts");
                for account in self.accounts.clone() {
                    let selected = self.selected_account.as_deref() == Some(account.id.as_str());
                    if ui.selectable_label(selected, &account.email).clicked() {
                        self.selected_account = Some(account.id.clone());
                        self.selected_folder = None;
                        self.sync_account(&account.id);
                    }
                }
                ui.separator();
                ui.heading("Folders");
                ScrollArea::vertical().show(ui, |ui| {
                    for folder in self.folders.clone() {
                        let selected = self.selected_folder.as_deref() == Some(folder.id.as_str());
                        let label = if folder.unread_count > 0 {
                            format!("{} ({})", folder.name, folder.unread_count)
                        } else {
                            folder.name.clone()
                        };
                        if ui.selectable_label(selected, label).clicked() {
                            self.selected_folder = Some(folder.id);
                            self.selected_message = None;
                            self.detail = None;
                            self.reload_list();
                        }
                    }
                });
            });

        if self.compose.is_some() {
            self.compose_panel(ctx);
        }

        match self.compose_action {
            ComposeAction::Attach => {
                self.compose_action = ComposeAction::None;
                self.attach_file();
            }
            ComposeAction::SaveDraft => {
                self.compose_action = ComposeAction::None;
                self.save_compose_as_draft();
            }
            ComposeAction::Send => {
                self.compose_action = ComposeAction::None;
                self.send_compose();
            }
            ComposeAction::None => {}
        }

        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            MainTab::Mail => self.mail_ui(ui),
            MainTab::Drafts => self.drafts_ui(ui),
        });
    }
}

impl OpusMailApp {
    fn mail_ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("View:");
            if ui
                .selectable_label(self.view_mode == ViewMode::Threads, "Conversations")
                .clicked()
            {
                self.view_mode = ViewMode::Threads;
                self.reload_list();
            }
            if ui
                .selectable_label(self.view_mode == ViewMode::Messages, "Messages")
                .clicked()
            {
                self.view_mode = ViewMode::Messages;
                self.reload_list();
            }
        });

        if !self.search_results.is_empty() {
            ui.group(|ui| {
                ui.label(RichText::new("Search results").strong());
                ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                    for msg in self.search_results.clone() {
                        let selected = self.selected_message.as_deref() == Some(msg.id.as_str());
                        if ui
                            .selectable_label(
                                selected,
                                format!("{} — {}", msg.subject, msg.from.format()),
                            )
                            .clicked()
                        {
                            self.open_message(&msg.id);
                        }
                    }
                });
                if ui.button("Clear search").clicked() {
                    self.search_results.clear();
                }
            });
            ui.separator();
        }

        let available = ui.available_height();
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width() * 0.42, available),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.heading(match self.view_mode {
                        ViewMode::Threads => "Conversations",
                        ViewMode::Messages => "Messages",
                    });
                    ScrollArea::vertical().show(ui, |ui| match self.view_mode {
                        ViewMode::Threads => {
                            for thread in self.threads.clone() {
                                let selected =
                                    self.selected_thread.as_deref() == Some(thread.id.as_str());
                                let label = format!(
                                    "{}  ·  {} msgs{}",
                                    thread.subject,
                                    thread.message_count,
                                    if thread.unread_count > 0 {
                                        format!(" · {} unread", thread.unread_count)
                                    } else {
                                        String::new()
                                    }
                                );
                                if ui.selectable_label(selected, label).clicked() {
                                    self.selected_thread = Some(thread.id.clone());
                                    if let Some(mid) = thread.message_ids.last() {
                                        self.open_message(mid);
                                    }
                                }
                            }
                        }
                        ViewMode::Messages => {
                            for msg in self.messages.clone() {
                                let selected =
                                    self.selected_message.as_deref() == Some(msg.id.as_str());
                                let mark = if msg.flags.seen { " " } else { "●" };
                                let label =
                                    format!("{mark} {} — {}", msg.subject, msg.from.format());
                                if ui.selectable_label(selected, label).clicked() {
                                    self.open_message(&msg.id);
                                }
                            }
                        }
                    });
                },
            );

            ui.separator();

            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), available),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.message_view(ui);
                },
            );
        });
    }

    fn message_view(&mut self, ui: &mut Ui) {
        let Some(detail) = self.detail.clone() else {
            ui.label("Select a message to read.");
            return;
        };

        ui.horizontal(|ui| {
            if ui.button("Reply").clicked() {
                self.start_reply(false);
            }
            if ui.button("Reply all").clicked() {
                self.start_reply(true);
            }
            if ui.button("Forward").clicked() {
                self.start_forward();
            }
            ui.checkbox(&mut self.show_html, "Show sanitized HTML source");
        });

        ui.heading(&detail.summary.subject);
        ui.label(format!("From: {}", detail.summary.from.format()));
        ui.label(format!(
            "To: {}",
            detail
                .summary
                .to
                .iter()
                .map(|a| a.format())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        ui.label(format!("Date: {}", detail.summary.date.to_rfc2822()));
        if detail.summary.has_attachments {
            ui.label(format!(
                "Attachments: {}",
                detail
                    .attachments
                    .iter()
                    .map(|a| format!("{} ({} bytes)", a.filename, a.size))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        ui.separator();

        let body_text = if self.show_html {
            detail
                .body
                .html_sanitized
                .as_ref()
                .or(detail.body.html.as_ref())
                .cloned()
                .or_else(|| detail.body.plain.clone())
                .or_else(|| detail.body.plain_from_html.clone())
                .unwrap_or_else(|| "(empty body)".into())
        } else {
            detail
                .body
                .plain
                .clone()
                .or_else(|| detail.body.plain_from_html.clone())
                .or_else(|| {
                    detail
                        .body
                        .html_sanitized
                        .as_ref()
                        .map(|h| opusmail_core::html_util::html_to_plain(h))
                })
                .unwrap_or_else(|| "(empty body)".into())
        };

        ScrollArea::vertical().show(ui, |ui| {
            ui.monospace(&body_text);
        });
    }

    fn drafts_ui(&mut self, ui: &mut Ui) {
        ui.heading("Drafts");
        if ui.button("Refresh").clicked() {
            self.reload_drafts();
        }
        ScrollArea::vertical().show(ui, |ui| {
            for draft in self.drafts.clone() {
                ui.group(|ui| {
                    ui.label(RichText::new(&draft.subject).strong());
                    ui.label(format!(
                        "To: {}",
                        draft
                            .to
                            .iter()
                            .map(|a| a.format())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                    ui.label(
                        RichText::new(draft.body_plain.chars().take(120).collect::<String>())
                            .weak(),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Edit").clicked() {
                            self.open_compose(
                                "Edit draft",
                                opusmail_core::compose_from_draft(&draft),
                            );
                        }
                        if ui.button("Send").clicked() {
                            let session = Arc::clone(&self.session);
                            let id = draft.id.clone();
                            match self
                                .rt
                                .block_on(async move { session.send_draft(&id).await })
                            {
                                Ok(sent) => {
                                    self.status = format!("Sent draft: {}", sent.subject);
                                    self.reload_drafts();
                                    self.reload_list();
                                }
                                Err(e) => self.error = Some(e.to_string()),
                            }
                        }
                        if ui.button("Delete").clicked() {
                            if let Err(e) = self.session.delete_draft(&draft.id) {
                                self.error = Some(e.to_string());
                            } else {
                                self.reload_drafts();
                            }
                        }
                    });
                });
            }
        });
    }

    fn compose_panel(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let title = self
            .compose
            .as_ref()
            .map(|c| c.title.clone())
            .unwrap_or_else(|| "Compose".into());

        let mut action = ComposeAction::None;
        egui::Window::new(title)
            .open(&mut open)
            .default_width(640.0)
            .show(ctx, |ui| {
                let Some(compose) = self.compose.as_mut() else {
                    return;
                };
                ui.horizontal(|ui| {
                    ui.label("To:");
                    ui.add(
                        TextEdit::singleline(&mut compose.to_text)
                            .desired_width(ui.available_width()),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Cc:");
                    ui.add(
                        TextEdit::singleline(&mut compose.cc_text)
                            .desired_width(ui.available_width()),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Subject:");
                    ui.add(
                        TextEdit::singleline(&mut compose.request.subject)
                            .desired_width(ui.available_width()),
                    );
                });
                let att_label = if compose.request.attachments.is_empty() {
                    "(none)".to_string()
                } else {
                    compose
                        .request
                        .attachments
                        .iter()
                        .map(|a| a.filename.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                ui.label(format!("Attachments: {att_label}"));
                ui.add(
                    TextEdit::multiline(&mut compose.request.body_plain)
                        .desired_width(f32::INFINITY)
                        .desired_rows(16),
                );
                ui.horizontal(|ui| {
                    if ui.button("Attach…").clicked() {
                        action = ComposeAction::Attach;
                    }
                    if ui.button("Save draft").clicked() {
                        action = ComposeAction::SaveDraft;
                    }
                    if ui.button("Send").clicked() {
                        action = ComposeAction::Send;
                    }
                });
            });

        if !open {
            self.compose = None;
        } else if action != ComposeAction::None {
            self.compose_action = action;
        }
    }
}

fn guess_content_type(filename: &str) -> String {
    match filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "txt" => "text/plain",
        "html" | "htm" => "text/html",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
    .to_string()
}
