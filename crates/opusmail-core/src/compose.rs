use crate::mime_util::parse_address_list;
use crate::model::{new_id, Address, ComposeRequest, Draft, DraftAttachment, MessageDetail};
use chrono::Utc;

pub fn draft_from_compose(req: ComposeRequest, folder_id: Option<String>) -> Draft {
    Draft {
        id: new_id(),
        account_id: req.account_id,
        folder_id,
        to: req.to,
        cc: req.cc,
        bcc: req.bcc,
        subject: req.subject,
        body_plain: req.body_plain,
        body_html: req.body_html,
        in_reply_to: req.in_reply_to,
        references: req.references,
        attachments: req.attachments,
        updated_at: Utc::now(),
    }
}

pub fn compose_from_draft(draft: &Draft) -> ComposeRequest {
    ComposeRequest {
        account_id: draft.account_id.clone(),
        to: draft.to.clone(),
        cc: draft.cc.clone(),
        bcc: draft.bcc.clone(),
        subject: draft.subject.clone(),
        body_plain: draft.body_plain.clone(),
        body_html: draft.body_html.clone(),
        in_reply_to: draft.in_reply_to.clone(),
        references: draft.references.clone(),
        attachments: draft.attachments.clone(),
    }
}

pub fn reply_to(
    message: &MessageDetail,
    account_id: impl Into<String>,
    reply_all: bool,
) -> ComposeRequest {
    let account_id = account_id.into();
    let subject = prefix_subject(&message.summary.subject, "Re:");
    let mut references = message.summary.references.clone();
    if let Some(mid) = &message.summary.rfc_message_id {
        if !references.iter().any(|r| r == mid) {
            references.push(mid.clone());
        }
    }

    let to = vec![message.summary.from.clone()];
    let mut cc = Vec::new();
    if reply_all {
        for addr in message.summary.to.iter().chain(message.summary.cc.iter()) {
            if to.iter().any(|t| t.email.eq_ignore_ascii_case(&addr.email)) {
                continue;
            }
            cc.push(addr.clone());
        }
    }

    let quoted = quote_body(message);
    ComposeRequest {
        account_id,
        to,
        cc,
        bcc: Vec::new(),
        subject,
        body_plain: format!("\n\n{quoted}"),
        body_html: None,
        in_reply_to: message.summary.rfc_message_id.clone(),
        references,
        attachments: Vec::new(),
    }
}

pub fn forward(message: &MessageDetail, account_id: impl Into<String>) -> ComposeRequest {
    let account_id = account_id.into();
    let subject = prefix_subject(&message.summary.subject, "Fwd:");
    let body = message
        .body
        .plain
        .clone()
        .or_else(|| message.body.plain_from_html.clone())
        .unwrap_or_default();
    let header = format!(
        "---------- Forwarded message ----------\nFrom: {}\nDate: {}\nSubject: {}\nTo: {}\n\n",
        message.summary.from.format(),
        message.summary.date.to_rfc2822(),
        message.summary.subject,
        message
            .summary
            .to
            .iter()
            .map(Address::format)
            .collect::<Vec<_>>()
            .join(", ")
    );
    ComposeRequest {
        account_id,
        to: Vec::new(),
        cc: Vec::new(),
        bcc: Vec::new(),
        subject,
        body_plain: format!("{header}{body}"),
        body_html: None,
        in_reply_to: None,
        references: Vec::new(),
        // Attachments are re-attached by the session after loading bytes.
        attachments: Vec::new(),
    }
}

pub fn parse_recipients(raw: &str) -> Vec<Address> {
    parse_address_list(raw)
}

pub fn attachment_from_bytes(
    filename: impl Into<String>,
    content_type: impl Into<String>,
    data: Vec<u8>,
) -> DraftAttachment {
    DraftAttachment {
        id: new_id(),
        filename: filename.into(),
        content_type: content_type.into(),
        data,
    }
}

fn prefix_subject(subject: &str, prefix: &str) -> String {
    let trimmed = subject.trim();
    let lower = trimmed.to_ascii_lowercase();
    let p = prefix.trim_end_matches(':').to_ascii_lowercase();
    if lower.starts_with(&format!("{p}:")) {
        trimmed.to_string()
    } else {
        format!("{prefix} {trimmed}")
    }
}

fn quote_body(message: &MessageDetail) -> String {
    let body = message
        .body
        .plain
        .as_ref()
        .or(message.body.plain_from_html.as_ref())
        .map(String::as_str)
        .unwrap_or("");
    let mut out = format!(
        "On {}, {} wrote:\n",
        message.summary.date.to_rfc2822(),
        message.summary.from.format()
    );
    for line in body.lines() {
        out.push_str("> ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MessageBody, MessageFlags, MessageSummary};

    fn sample_detail() -> MessageDetail {
        MessageDetail {
            summary: MessageSummary {
                id: new_id(),
                account_id: "a".into(),
                folder_id: "f".into(),
                uid: 1,
                rfc_message_id: Some("<orig@ex>".into()),
                subject: "Hello".into(),
                from: Address::with_name("Alice", "alice@example.com"),
                to: vec![Address::new("me@example.com")],
                cc: vec![Address::new("cc@example.com")],
                date: Utc::now(),
                flags: MessageFlags::default(),
                thread_id: "t".into(),
                in_reply_to: None,
                references: vec![],
                snippet: "Hi".into(),
                has_attachments: false,
                is_draft: false,
            },
            body: MessageBody {
                plain: Some("Hi there".into()),
                html: None,
                html_sanitized: None,
                plain_from_html: None,
            },
            attachments: vec![],
        }
    }

    #[test]
    fn reply_sets_headers() {
        let c = reply_to(&sample_detail(), "a", true);
        assert_eq!(c.subject, "Re: Hello");
        assert_eq!(c.to[0].email, "alice@example.com");
        assert!(c.cc.iter().any(|a| a.email == "cc@example.com"));
        assert_eq!(c.in_reply_to.as_deref(), Some("<orig@ex>"));
        assert!(c.body_plain.contains("> Hi there"));
    }

    #[test]
    fn forward_prefixes_subject() {
        let c = forward(&sample_detail(), "a");
        assert_eq!(c.subject, "Fwd: Hello");
        assert!(c.body_plain.contains("Forwarded message"));
    }
}
