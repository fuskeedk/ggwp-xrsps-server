use crate::model::{Address, MessageSummary, Thread};
use std::collections::HashMap;

/// Group messages into conversation threads, newest activity first.
pub fn group_into_threads(messages: Vec<MessageSummary>, limit: usize) -> Vec<Thread> {
    let mut by_thread: HashMap<String, Vec<MessageSummary>> = HashMap::new();
    for msg in messages {
        by_thread
            .entry(msg.thread_id.clone())
            .or_default()
            .push(msg);
    }

    let mut threads: Vec<Thread> = by_thread
        .into_iter()
        .map(|(id, mut msgs)| {
            msgs.sort_by_key(|m| m.date);
            let last = msgs.last().cloned();
            let subject = msgs
                .iter()
                .find(|m| !m.subject.is_empty())
                .map(|m| normalize_subject(&m.subject))
                .unwrap_or_else(|| "(no subject)".into());
            let mut participants: Vec<Address> = Vec::new();
            for m in &msgs {
                push_unique(&mut participants, m.from.clone());
                for t in &m.to {
                    push_unique(&mut participants, t.clone());
                }
            }
            let unread_count = msgs.iter().filter(|m| !m.flags.seen).count() as u32;
            let message_ids = msgs.iter().map(|m| m.id.clone()).collect();
            Thread {
                id,
                subject,
                participants,
                last_date: last.map(|m| m.date).unwrap_or_default(),
                message_count: msgs.len() as u32,
                unread_count,
                message_ids,
            }
        })
        .collect();

    threads.sort_by_key(|a| std::cmp::Reverse(a.last_date));
    threads.truncate(limit);
    threads
}

fn normalize_subject(subject: &str) -> String {
    let mut s = subject.trim().to_string();
    loop {
        let lower = s.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("re:") {
            s = rest.trim().to_string();
            continue;
        }
        if let Some(rest) = lower.strip_prefix("fw:") {
            s = rest.trim().to_string();
            continue;
        }
        if let Some(rest) = lower.strip_prefix("fwd:") {
            s = rest.trim().to_string();
            continue;
        }
        break;
    }
    if s.is_empty() {
        "(no subject)".into()
    } else {
        s
    }
}

fn push_unique(list: &mut Vec<Address>, addr: Address) {
    if list
        .iter()
        .any(|a| a.email.eq_ignore_ascii_case(&addr.email))
    {
        return;
    }
    list.push(addr);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{new_id, MessageFlags};
    use chrono::Utc;

    fn msg(thread: &str, subject: &str, seen: bool) -> MessageSummary {
        MessageSummary {
            id: new_id(),
            account_id: "a".into(),
            folder_id: "f".into(),
            uid: 1,
            rfc_message_id: None,
            subject: subject.into(),
            from: Address::new("a@example.com"),
            to: vec![Address::new("b@example.com")],
            cc: vec![],
            date: Utc::now(),
            flags: MessageFlags {
                seen,
                ..Default::default()
            },
            thread_id: thread.into(),
            in_reply_to: None,
            references: vec![],
            snippet: String::new(),
            has_attachments: false,
            is_draft: false,
        }
    }

    #[test]
    fn groups_by_thread_id() {
        let threads = group_into_threads(
            vec![
                msg("t1", "Hello", false),
                msg("t1", "Re: Hello", true),
                msg("t2", "Other", false),
            ],
            10,
        );
        assert_eq!(threads.len(), 2);
        let t1 = threads.iter().find(|t| t.id == "t1").unwrap();
        assert_eq!(t1.message_count, 2);
        assert_eq!(t1.unread_count, 1);
        assert_eq!(t1.subject, "Hello");
    }
}
