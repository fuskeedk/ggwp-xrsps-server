use crate::error::{Error, Result};
use crate::mime_util::build_rfc822;
use crate::model::{AccountConfig, Address, ComposeRequest};
use lettre::message::header::ContentType;
use lettre::message::{Attachment, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use tracing::info;

#[derive(Debug, Clone)]
pub struct SmtpSendResult {
    pub message_id: String,
    /// Raw RFC822 suitable for appending to Sent / local cache.
    pub raw: Vec<u8>,
}

/// Build the outbound RFC822 and optionally deliver via lettre SMTP.
///
/// When `smtp.host` is `mock` or password is `mock`, the message is not sent
/// over the network — only built and returned (CI-friendly).
pub async fn send_smtp(account: &AccountConfig, req: &ComposeRequest) -> Result<SmtpSendResult> {
    let from = Address::with_name(&account.display_name, &account.email);
    let raw = build_rfc822(&from, req)?;
    let message_id = extract_message_id(&raw).unwrap_or_else(crate::model::new_id);

    let mock_mode = account.smtp.host == "mock"
        || account.smtp.password == "mock"
        || std::env::var("OPUSMAIL_SMTP_MOCK").is_ok();

    if mock_mode {
        info!(account = %account.email, "smtp mock send");
        return Ok(SmtpSendResult { message_id, raw });
    }

    let email = build_lettre_message(account, req)?;
    let creds = Credentials::new(account.smtp.username.clone(), account.smtp.password.clone());

    let mailer = if account.smtp.use_tls {
        AsyncSmtpTransport::<Tokio1Executor>::relay(&account.smtp.host)
            .map_err(|e| Error::Smtp(e.to_string()))?
            .port(account.smtp.port)
            .credentials(creds)
            .build()
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&account.smtp.host)
            .port(account.smtp.port)
            .credentials(creds)
            .build()
    };

    mailer
        .send(email)
        .await
        .map_err(|e| Error::Smtp(e.to_string()))?;

    Ok(SmtpSendResult { message_id, raw })
}

fn build_lettre_message(account: &AccountConfig, req: &ComposeRequest) -> Result<Message> {
    let mut builder = Message::builder().from(
        format!("{} <{}>", account.display_name, account.email)
            .parse()
            .map_err(|e: lettre::address::AddressError| Error::Smtp(e.to_string()))?,
    );

    for addr in &req.to {
        builder = builder.to(addr
            .format()
            .parse()
            .map_err(|e: lettre::address::AddressError| Error::Smtp(e.to_string()))?);
    }
    for addr in &req.cc {
        builder = builder.cc(addr
            .format()
            .parse()
            .map_err(|e: lettre::address::AddressError| Error::Smtp(e.to_string()))?);
    }
    for addr in &req.bcc {
        builder = builder.bcc(
            addr.format()
                .parse()
                .map_err(|e: lettre::address::AddressError| Error::Smtp(e.to_string()))?,
        );
    }
    builder = builder.subject(&req.subject);

    let multipart = if req.attachments.is_empty() {
        if let Some(html) = req.body_html.as_ref().filter(|h| !h.is_empty()) {
            MultiPart::alternative_plain_html(req.body_plain.clone(), html.clone())
        } else {
            return builder
                .singlepart(SinglePart::plain(req.body_plain.clone()))
                .map_err(|e| Error::Smtp(e.to_string()));
        }
    } else {
        let mut mixed = if let Some(html) = req.body_html.as_ref().filter(|h| !h.is_empty()) {
            MultiPart::mixed().multipart(MultiPart::alternative_plain_html(
                req.body_plain.clone(),
                html.clone(),
            ))
        } else {
            MultiPart::mixed().singlepart(SinglePart::plain(req.body_plain.clone()))
        };
        for att in &req.attachments {
            let ctype = ContentType::parse(&att.content_type)
                .unwrap_or_else(|_| ContentType::parse("application/octet-stream").expect("octet"));
            mixed = mixed
                .singlepart(Attachment::new(att.filename.clone()).body(att.data.clone(), ctype));
        }
        mixed
    };

    builder
        .multipart(multipart)
        .map_err(|e| Error::Smtp(e.to_string()))
}

fn extract_message_id(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw).ok()?;
    for line in text.lines() {
        if let Some(rest) = line
            .strip_prefix("Message-ID:")
            .or_else(|| line.strip_prefix("Message-Id:"))
        {
            return Some(rest.trim().to_string());
        }
        if line.is_empty() {
            break;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ImapSettings, SmtpSettings};

    #[tokio::test]
    async fn mock_smtp_builds_message() {
        let account = AccountConfig {
            id: "a".into(),
            display_name: "Demo".into(),
            email: "demo@example.com".into(),
            imap: ImapSettings {
                host: "mock".into(),
                port: 993,
                username: "demo".into(),
                password: "mock".into(),
                use_tls: true,
            },
            smtp: SmtpSettings {
                host: "mock".into(),
                port: 465,
                username: "demo".into(),
                password: "mock".into(),
                use_tls: true,
            },
        };
        let req = ComposeRequest {
            account_id: account.id.clone(),
            to: vec![Address::new("friend@example.com")],
            cc: vec![],
            bcc: vec![],
            subject: "Hi".into(),
            body_plain: "Hello".into(),
            body_html: None,
            in_reply_to: None,
            references: vec![],
            attachments: vec![],
        };
        let result = send_smtp(&account, &req).await.unwrap();
        let text = String::from_utf8_lossy(&result.raw);
        assert!(text.contains("Subject: Hi"));
        assert!(text.contains("Hello"));
    }
}
