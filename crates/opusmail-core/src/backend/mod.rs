mod mock;
mod smtp;
mod traits;

pub use mock::{MockBackendFactory, MockImapBackend, MockMailbox};
pub use smtp::{send_smtp, SmtpSendResult};
pub use traits::{ImapBackend, MailBackendFactory};
