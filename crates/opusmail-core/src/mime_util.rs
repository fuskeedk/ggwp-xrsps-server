use crate::error::{Error, Result};
use crate::html_util::{html_to_plain, sanitize_html};
use crate::model::{
    new_id, Address, AttachmentMeta, ComposeRequest, MessageBody, MessageFlags, MessageSummary,
};
use chrono::{DateTime, TimeZone, Utc};
use mailparse::{MailHeaderMap, ParsedMail};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct ParsedMime {
    pub summary_fields: ParsedHeaders,
    pub body: MessageBody,
    pub attachments: Vec<(AttachmentMeta, Vec<u8>)>,
}

#[derive(Debug, Clone)]
pub struct ParsedHeaders {
    pub rfc_message_id: Option<String>,
    pub subject: String,
    pub from: Address,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub date: DateTime<Utc>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
}

pub fn parse_raw_message(raw: &[u8]) -> Result<ParsedMime> {
    let parsed = mailparse::parse_mail(raw).map_err(|e| Error::MailParse(e.to_string()))?;
    let headers = extract_headers(&parsed)?;
    let mut plain = None;
    let mut html = None;
    let mut attachments = Vec::new();
    collect_parts(&parsed, &mut plain, &mut html, &mut attachments)?;

    let html_sanitized = html.as_ref().map(|h| sanitize_html(h));
    let plain_from_html = if plain.is_none() {
        html.as_ref().map(|h| html_to_plain(h))
    } else {
        None
    };

    Ok(ParsedMime {
        summary_fields: headers,
        body: MessageBody {
            plain,
            html,
            html_sanitized,
            plain_from_html,
        },
        attachments,
    })
}

fn extract_headers(parsed: &ParsedMail<'_>) -> Result<ParsedHeaders> {
    let get = |name: &str| {
        parsed
            .headers
            .get_first_value(name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let subject = get("Subject").unwrap_or_else(|| "(no subject)".to_string());
    let from = parse_address_list(&get("From").unwrap_or_default())
        .into_iter()
        .next()
        .unwrap_or_else(|| Address::new("unknown@invalid"));
    let to = parse_address_list(&get("To").unwrap_or_default());
    let cc = parse_address_list(&get("Cc").unwrap_or_default());
    let date = get("Date")
        .and_then(|d| mailparse::dateparse(&d).ok())
        .map(|ts| Utc.timestamp_opt(ts, 0).single().unwrap_or_else(Utc::now))
        .unwrap_or_else(Utc::now);

    let references = get("References")
        .map(|r| {
            r.split_whitespace()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    Ok(ParsedHeaders {
        rfc_message_id: get("Message-ID").or_else(|| get("Message-Id")),
        subject,
        from,
        to,
        cc,
        date,
        in_reply_to: get("In-Reply-To"),
        references,
    })
}

fn collect_parts(
    part: &ParsedMail<'_>,
    plain: &mut Option<String>,
    html: &mut Option<String>,
    attachments: &mut Vec<(AttachmentMeta, Vec<u8>)>,
) -> Result<()> {
    let ctype = part.ctype.mimetype.to_ascii_lowercase();

    if !part.subparts.is_empty() {
        for sub in &part.subparts {
            collect_parts(sub, plain, html, attachments)?;
        }
        return Ok(());
    }

    let disposition = part
        .headers
        .get_first_value("Content-Disposition")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_attachment = disposition.starts_with("attachment")
        || (disposition.contains("filename=") && !ctype.starts_with("text/"));

    let body = part
        .get_body_raw()
        .map_err(|e| Error::MailParse(e.to_string()))?;

    if is_attachment || (!ctype.starts_with("text/") && ctype != "multipart/alternative") {
        let filename = extract_filename(part).unwrap_or_else(|| "attachment.bin".to_string());
        let meta = AttachmentMeta {
            id: new_id(),
            filename,
            content_type: ctype,
            size: body.len() as u64,
        };
        attachments.push((meta, body));
        return Ok(());
    }

    let text = part
        .get_body()
        .map_err(|e| Error::MailParse(e.to_string()))?;
    if ctype.starts_with("text/plain") && plain.is_none() {
        *plain = Some(text);
    } else if ctype.starts_with("text/html") && html.is_none() {
        *html = Some(text);
    }
    Ok(())
}

fn extract_filename(part: &ParsedMail<'_>) -> Option<String> {
    if let Some(disp) = part.headers.get_first_value("Content-Disposition") {
        if let Some(name) = param_value(&disp, "filename") {
            return Some(name);
        }
    }
    if let Some(ctype) = part.headers.get_first_value("Content-Type") {
        if let Some(name) = param_value(&ctype, "name") {
            return Some(name);
        }
    }
    None
}

fn param_value(header: &str, key: &str) -> Option<String> {
    for part in header.split(';').skip(1) {
        let part = part.trim();
        let mut kv = part.splitn(2, '=');
        let k = kv.next()?.trim();
        if !k.eq_ignore_ascii_case(key) {
            continue;
        }
        let mut v = kv.next()?.trim().to_string();
        if v.starts_with('"') && v.ends_with('"') && v.len() >= 2 {
            v = v[1..v.len() - 1].to_string();
        }
        return Some(v);
    }
    None
}

/// Parse a comma-separated address list into structured addresses.
pub fn parse_address_list(raw: &str) -> Vec<Address> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    // Prefer mailparse when possible; fall back to a simple splitter.
    match mailparse::addrparse(raw) {
        Ok(list) => list
            .iter()
            .filter_map(|a| match a {
                mailparse::MailAddr::Single(info) => Some(Address {
                    name: info.display_name.clone(),
                    email: info.addr.clone(),
                }),
                mailparse::MailAddr::Group(g) => g.addrs.first().map(|info| Address {
                    name: info
                        .display_name
                        .clone()
                        .or_else(|| Some(g.group_name.clone())),
                    email: info.addr.clone(),
                }),
            })
            .collect(),
        Err(_) => raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                if let Some((name, email)) = s.rsplit_once('<') {
                    let email = email.trim_end_matches('>').trim().to_string();
                    let name = name.trim().trim_matches('"').to_string();
                    if name.is_empty() {
                        Address::new(email)
                    } else {
                        Address::with_name(name, email)
                    }
                } else {
                    Address::new(s.to_string())
                }
            })
            .collect(),
    }
}

pub fn build_summary_from_parsed(
    account_id: impl Into<String>,
    folder_id: impl Into<String>,
    uid: u32,
    flags: MessageFlags,
    thread_id: impl Into<String>,
    parsed: &ParsedMime,
    is_draft: bool,
) -> MessageSummary {
    let snippet = parsed
        .body
        .plain
        .as_ref()
        .or(parsed.body.plain_from_html.as_ref())
        .map(|s| {
            let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
            t.chars().take(160).collect()
        })
        .unwrap_or_default();

    MessageSummary {
        id: new_id(),
        account_id: account_id.into(),
        folder_id: folder_id.into(),
        uid,
        rfc_message_id: parsed.summary_fields.rfc_message_id.clone(),
        subject: parsed.summary_fields.subject.clone(),
        from: parsed.summary_fields.from.clone(),
        to: parsed.summary_fields.to.clone(),
        cc: parsed.summary_fields.cc.clone(),
        date: parsed.summary_fields.date,
        flags,
        thread_id: thread_id.into(),
        in_reply_to: parsed.summary_fields.in_reply_to.clone(),
        references: parsed.summary_fields.references.clone(),
        snippet,
        has_attachments: !parsed.attachments.is_empty(),
        is_draft,
    }
}

/// Build a raw RFC822 message for SMTP / draft storage.
pub fn build_rfc822(from: &Address, req: &ComposeRequest) -> Result<Vec<u8>> {
    let message_id = format!("<{}@opusmail.local>", new_id());
    let date = Utc::now().to_rfc2822();
    let boundary = format!("----=_OpusMail_{}", new_id().replace('-', ""));

    let mut headers = Vec::new();
    headers.push(format!("Message-ID: {message_id}"));
    headers.push(format!("Date: {date}"));
    headers.push(format!("From: {}", from.format()));
    if !req.to.is_empty() {
        headers.push(format!(
            "To: {}",
            req.to
                .iter()
                .map(Address::format)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !req.cc.is_empty() {
        headers.push(format!(
            "Cc: {}",
            req.cc
                .iter()
                .map(Address::format)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    headers.push(format!("Subject: {}", encode_subject(&req.subject)));
    headers.push("MIME-Version: 1.0".to_string());
    if let Some(irt) = &req.in_reply_to {
        headers.push(format!("In-Reply-To: {irt}"));
    }
    if !req.references.is_empty() {
        headers.push(format!("References: {}", req.references.join(" ")));
    }

    let has_attachments = !req.attachments.is_empty();
    let has_html = req.body_html.as_ref().is_some_and(|h| !h.is_empty());

    let mut body = String::new();
    if has_attachments {
        headers.push(format!(
            "Content-Type: multipart/mixed; boundary=\"{boundary}\""
        ));
        body.push_str(&format!("--{boundary}\r\n"));
        if has_html {
            let alt = format!("----=_OpusAlt_{}", new_id().replace('-', ""));
            body.push_str(&format!(
                "Content-Type: multipart/alternative; boundary=\"{alt}\"\r\n\r\n"
            ));
            body.push_str(&format!("--{alt}\r\n"));
            body.push_str("Content-Type: text/plain; charset=utf-8\r\n");
            body.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
            body.push_str(&req.body_plain);
            body.push_str("\r\n");
            body.push_str(&format!("--{alt}\r\n"));
            body.push_str("Content-Type: text/html; charset=utf-8\r\n");
            body.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
            body.push_str(req.body_html.as_deref().unwrap_or(""));
            body.push_str("\r\n");
            body.push_str(&format!("--{alt}--\r\n"));
        } else {
            body.push_str("Content-Type: text/plain; charset=utf-8\r\n");
            body.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
            body.push_str(&req.body_plain);
            body.push_str("\r\n");
        }
        for att in &req.attachments {
            body.push_str(&format!("--{boundary}\r\n"));
            body.push_str(&format!(
                "Content-Type: {}; name=\"{}\"\r\n",
                att.content_type, att.filename
            ));
            body.push_str(&format!(
                "Content-Disposition: attachment; filename=\"{}\"\r\n",
                att.filename
            ));
            body.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
            let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &att.data);
            for chunk in b64.as_bytes().chunks(76) {
                body.push_str(std::str::from_utf8(chunk).unwrap_or(""));
                body.push_str("\r\n");
            }
        }
        body.push_str(&format!("--{boundary}--\r\n"));
    } else if has_html {
        let alt = format!("----=_OpusAlt_{}", new_id().replace('-', ""));
        headers.push(format!(
            "Content-Type: multipart/alternative; boundary=\"{alt}\""
        ));
        body.push_str(&format!("--{alt}\r\n"));
        body.push_str("Content-Type: text/plain; charset=utf-8\r\n");
        body.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
        body.push_str(&req.body_plain);
        body.push_str("\r\n");
        body.push_str(&format!("--{alt}\r\n"));
        body.push_str("Content-Type: text/html; charset=utf-8\r\n");
        body.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
        body.push_str(req.body_html.as_deref().unwrap_or(""));
        body.push_str("\r\n");
        body.push_str(&format!("--{alt}--\r\n"));
    } else {
        headers.push("Content-Type: text/plain; charset=utf-8".to_string());
        headers.push("Content-Transfer-Encoding: 8bit".to_string());
        body.push_str(&req.body_plain);
        body.push_str("\r\n");
    }

    let mut out = headers.join("\r\n");
    out.push_str("\r\n\r\n");
    out.push_str(&body);
    Ok(out.into_bytes())
}

fn encode_subject(subject: &str) -> String {
    if subject.is_ascii() {
        subject.to_string()
    } else {
        // Simple RFC2047 encoded-word for non-ASCII subjects.
        let b64 = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            subject.as_bytes(),
        );
        format!("=?UTF-8?B?{b64}?=")
    }
}

/// Resolve conversation thread id from In-Reply-To / References against known Message-IDs.
pub fn resolve_thread_id(
    rfc_message_id: Option<&str>,
    in_reply_to: Option<&str>,
    references: &[String],
    known: &HashMap<String, String>,
) -> String {
    for key in in_reply_to
        .into_iter()
        .chain(references.iter().map(String::as_str))
    {
        if let Some(tid) = known.get(key) {
            return tid.clone();
        }
    }
    rfc_message_id
        .map(|m| format!("thread:{m}"))
        .unwrap_or_else(new_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DraftAttachment;

    #[test]
    fn roundtrip_simple_message() {
        let raw = b"From: Alice <alice@example.com>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: Hello\r\n\
Message-ID: <m1@example.com>\r\n\
Date: Tue, 1 Jul 2024 12:00:00 +0000\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Hi Bob!\r\n";
        let parsed = parse_raw_message(raw).unwrap();
        assert_eq!(parsed.summary_fields.subject, "Hello");
        assert_eq!(parsed.summary_fields.from.email, "alice@example.com");
        assert_eq!(parsed.body.plain.as_deref(), Some("Hi Bob!\r\n"));
    }

    #[test]
    fn build_and_parse_with_attachment() {
        let from = Address::with_name("Me", "me@example.com");
        let req = ComposeRequest {
            account_id: "a1".into(),
            to: vec![Address::new("you@example.com")],
            cc: vec![],
            bcc: vec![],
            subject: "Files".into(),
            body_plain: "See attached".into(),
            body_html: Some("<p>See attached</p>".into()),
            in_reply_to: None,
            references: vec![],
            attachments: vec![DraftAttachment {
                id: new_id(),
                filename: "note.txt".into(),
                content_type: "text/plain".into(),
                data: b"hello".to_vec(),
            }],
        };
        let raw = build_rfc822(&from, &req).unwrap();
        let parsed = parse_raw_message(&raw).unwrap();
        assert_eq!(parsed.summary_fields.subject, "Files");
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].0.filename, "note.txt");
        assert!(parsed.body.html.is_some());
    }
}
