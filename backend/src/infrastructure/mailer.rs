use async_trait::async_trait;
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use crate::domain::DomainError;
use crate::domain::auth::Mailer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpTls {
    /// Plain SMTP: only for a local catcher such as Mailpit.
    None,
    StartTls,
    Tls,
}

#[derive(Clone)]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    pub tls: SmtpTls,
    pub username: Option<String>,
    pub password: Option<String>,
    pub from: String,
}

pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl SmtpMailer {
    pub fn new(s: SmtpSettings) -> Result<Self, DomainError> {
        let builder = match s.tls {
            SmtpTls::None => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&s.host),
            SmtpTls::StartTls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&s.host)
                .map_err(DomainError::internal)?,
            SmtpTls::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(&s.host)
                .map_err(DomainError::internal)?,
        }
        .port(s.port);
        let builder = match (s.username, s.password) {
            (Some(u), Some(p)) => builder.credentials(Credentials::new(u, p)),
            _ => builder,
        };
        Ok(Self {
            transport: builder.build(),
            from: s
                .from
                .parse()
                .map_err(|_| DomainError::internal("SMTP_FROM is not a valid mailbox"))?,
        })
    }
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send(&self, to: &str, subject: &str, body: &str) -> Result<(), DomainError> {
        let msg = Message::builder()
            .from(self.from.clone())
            .to(to.parse().map_err(DomainError::internal)?)
            .subject(subject)
            .body(body.to_owned())
            .map_err(DomainError::internal)?;
        self.transport
            .send(msg)
            .await
            .map(|_| ())
            .map_err(DomainError::internal)
    }
}

/// Used when SMTP is not configured: the app still runs, reset emails are not delivered.
pub struct DisabledMailer;

#[async_trait]
impl Mailer for DisabledMailer {
    async fn send(&self, _to: &str, subject: &str, _body: &str) -> Result<(), DomainError> {
        // Never log the body: it contains the reset token.
        tracing::warn!(subject, "SMTP_HOST not set; email not sent");
        Ok(())
    }
}
