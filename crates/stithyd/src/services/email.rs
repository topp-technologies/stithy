//! Notification emails: how they're sent (SMTP or sendmail, from the
//! `[email]` config) and what they say. What's emailed when is the notify
//! service's.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSendmailTransport, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use super::notify::Notice;
use crate::config::{EmailConfig, EmailTransport, SmtpTls};

/// One email.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    pub text: String,
    pub html: String,
}

/// Sends emails.
#[async_trait::async_trait]
pub trait Mailer: Send + Sync {
    async fn send(&self, mail: &Mail) -> anyhow::Result<()>;
}

enum Transport {
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
    Sendmail(AsyncSendmailTransport<Tokio1Executor>),
}

/// The mailer the config asks for.
struct Lettre {
    from: Mailbox,
    transport: Transport,
}

/// Builds the mailer the `[email]` config describes; fails on a config that
/// can't work (no host, plain text to another machine, an unreadable password).
pub fn mailer(config: &EmailConfig) -> anyhow::Result<Arc<dyn Mailer>> {
    let from: Mailbox = config
        .from
        .parse()
        .with_context(|| format!("email.from {:?} is not an address", config.from))?;
    let transport = match config.transport {
        EmailTransport::Sendmail => Transport::Sendmail(match &config.sendmail_command {
            Some(command) => AsyncSendmailTransport::new_with_command(command.clone()),
            None => AsyncSendmailTransport::new(),
        }),
        EmailTransport::Smtp => {
            let host = config
                .smtp_host
                .as_deref()
                .filter(|h| !h.trim().is_empty())
                .context("email.smtp_host is needed to send by SMTP")?;
            let params = || TlsParameters::new(host.to_owned()).context("setting up TLS");
            let (tls, port) = match config.tls {
                SmtpTls::Tls => (Tls::Wrapper(params()?), 465),
                SmtpTls::Starttls => (Tls::Required(params()?), 587),
                SmtpTls::None => {
                    anyhow::ensure!(
                        matches!(host, "localhost" | "127.0.0.1" | "::1"),
                        "email.tls = \"none\" sends passwords and mail in plain text: only to a relay on this machine"
                    );
                    (Tls::None, 25)
                }
            };
            let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
                .port(config.smtp_port.unwrap_or(port))
                .tls(tls)
                .timeout(Some(Duration::from_secs(30)));
            if let Some(user) = &config.smtp_user {
                let path = config
                    .smtp_password_file
                    .as_ref()
                    .context("email.smtp_user needs email.smtp_password_file")?;
                let password = std::fs::read_to_string(path)
                    .with_context(|| format!("reading the SMTP password from {}", path.display()))?;
                let password = password.lines().next().unwrap_or_default().to_owned();
                builder = builder.credentials(Credentials::new(user.clone(), password));
            }
            Transport::Smtp(builder.build())
        }
    };
    Ok(Arc::new(Lettre { from, transport }))
}

#[async_trait::async_trait]
impl Mailer for Lettre {
    async fn send(&self, mail: &Mail) -> anyhow::Result<()> {
        let message = Message::builder()
            .from(self.from.clone())
            .to(mail.to.parse().context("the recipient is not an address")?)
            .subject(&mail.subject)
            .multipart(MultiPart::alternative_plain_html(mail.text.clone(), mail.html.clone()))
            .context("building the email")?;
        match &self.transport {
            Transport::Smtp(t) => t.send(message).await.map(|_| ()).context("SMTP"),
            Transport::Sendmail(t) => t.send(message).await.map_err(|e| sendmail_error(&e.to_string())),
        }
    }
}

/// What went wrong with sendmail, with a hint when a setgid sendmail
/// (Postfix's postdrop, classic sendmail) was kept from dropping the mail.
fn sendmail_error(error: &str) -> anyhow::Error {
    let setgid = ["postdrop", "maildrop", "Permission denied", "not permitted"]
        .iter()
        .any(|s| error.contains(s));
    if setgid {
        anyhow::anyhow!(
            "sendmail: {error} (a setgid sendmail like Postfix's can't work under the service's \
             NoNewPrivileges: turn it off for Stithy, or send by SMTP to localhost)"
        )
    } else {
        anyhow::anyhow!("sendmail: {error}")
    }
}

/// The email for what waits for someone: one line each, with its link.
pub fn compose(to: &str, items: &[Notice], base: Option<&str>) -> Mail {
    let base = base.map(|b| b.trim_end_matches('/')).unwrap_or_default();
    let subject = match items {
        [one] => one.title.clone(),
        many => format!("{} things wait for you in Stithy", many.len()),
    };
    let settings = format!("{base}/settings/notifications");
    let mut text = String::new();
    let mut html =
        String::from("<div style=\"font-family:system-ui,sans-serif;font-size:14px;line-height:1.5;color:#1c1917\">");
    for item in items {
        let url = format!("{base}{}", item.url);
        text.push_str(&format!("{}\n{}\n{url}\n\n", item.title, item.body));
        html.push_str(&format!(
            "<p style=\"margin:0 0 16px\"><a href=\"{}\" style=\"color:#c2410c;font-weight:600\">{}</a><br>{}</p>",
            escape(&url),
            escape(&item.title),
            escape(&item.body)
        ));
    }
    text.push_str(&format!("-- \nStithy · change what you're emailed about: {settings}\n"));
    html.push_str(&format!(
        "<p style=\"margin:24px 0 0;font-size:12px;color:#78716c\">Stithy · <a href=\"{}\" style=\"color:#78716c\">change what you're emailed about</a></p></div>",
        escape(&settings)
    ));
    Mail {
        to: to.to_owned(),
        subject,
        text,
        html,
    }
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Records what it would send (tests).
#[cfg(test)]
#[derive(Default)]
pub struct FakeMailer {
    pub sent: std::sync::Mutex<Vec<Mail>>,
    pub fail: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
#[async_trait::async_trait]
impl Mailer for FakeMailer {
    async fn send(&self, mail: &Mail) -> anyhow::Result<()> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            anyhow::bail!("the relay is down");
        }
        self.sent.lock().unwrap().push(mail.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(title: &str, url: &str) -> Notice {
        Notice {
            title: title.into(),
            body: "Fix <login> & more in budget-api".into(),
            tag: "t".into(),
            url: url.into(),
            urgent: true,
        }
    }

    #[test]
    fn one_line_per_item_with_its_link() {
        let one = compose(
            "ada@example.com",
            &[notice("Agent #3 asks to run a command", "/p/1/sessions/2")],
            Some("https://stithy.example/"),
        );
        assert_eq!(one.subject, "Agent #3 asks to run a command");
        assert!(one.text.contains("https://stithy.example/p/1/sessions/2\n"));
        assert!(one.text.contains("https://stithy.example/settings/notifications"));
        assert!(one.html.contains("Fix &lt;login&gt; &amp; more"));
        let two = compose("ada@example.com", &[notice("a", "/a"), notice("b", "/b")], None);
        assert_eq!(two.subject, "2 things wait for you in Stithy");
        assert!(two.text.starts_with("a\n"));
        assert!(
            two.text.contains("\n/b\n"),
            "without public_url, the path: {}",
            two.text
        );
    }

    #[test]
    fn configs_that_cant_work_are_refused() {
        let smtp = |host: Option<&str>, tls| EmailConfig {
            from: "Stithy <stithy@example.com>".into(),
            transport: EmailTransport::Smtp,
            smtp_host: host.map(Into::into),
            smtp_port: None,
            tls,
            smtp_user: None,
            smtp_password_file: None,
            sendmail_command: None,
        };
        assert!(mailer(&smtp(Some("mail.example.com"), SmtpTls::Starttls)).is_ok());
        assert!(mailer(&smtp(None, SmtpTls::Starttls)).is_err());
        assert!(mailer(&smtp(Some("mail.example.com"), SmtpTls::None)).is_err());
        assert!(mailer(&smtp(Some("localhost"), SmtpTls::None)).is_ok());
        let mut user = smtp(Some("mail.example.com"), SmtpTls::Tls);
        user.smtp_user = Some("stithy".into());
        assert!(mailer(&user).is_err(), "a user needs a password file");
        let mut bad = smtp(Some("mail.example.com"), SmtpTls::Tls);
        bad.from = "not an address".into();
        assert!(mailer(&bad).is_err());
    }

    #[test]
    fn a_blocked_setgid_sendmail_says_what_to_do() {
        let e = sendmail_error("postdrop: warning: mail_queue_enter: create file maildrop/1: Permission denied");
        assert!(e.to_string().contains("NoNewPrivileges"), "{e}");
        assert!(!sendmail_error("exit status 75").to_string().contains("NoNewPrivileges"));
    }

    #[tokio::test]
    async fn sendmail_gets_the_message() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("mail.txt");
        let script = dir.path().join("sendmail");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho \"$@\" > {0}.args\ncat > {0}\n", out.display()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = EmailConfig {
            from: "Stithy <stithy@example.com>".into(),
            transport: EmailTransport::Sendmail,
            smtp_host: None,
            smtp_port: None,
            tls: SmtpTls::Starttls,
            smtp_user: None,
            smtp_password_file: None,
            sendmail_command: Some(script),
        };
        let mail = compose(
            "ada@example.com",
            &[notice("Agent #3 needs you", "/x")],
            Some("https://s.example"),
        );
        mailer(&config).unwrap().send(&mail).await.unwrap();
        let sent = std::fs::read_to_string(&out).unwrap();
        assert!(sent.contains("Subject: Agent #3 needs you"), "{sent}");
        assert!(sent.contains("To: ada@example.com"), "{sent}");
        assert!(sent.contains("multipart/alternative"), "{sent}");
    }
}
