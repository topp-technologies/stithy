//! What an entry must not hold: secrets and personal data, found in its
//! text before it is kept.

/// What a text holds that knowledge must not: a secret or personal data, named.
#[cfg(test)]
pub fn scan(text: &str) -> Option<&'static str> {
    scan_at(text).map(|(what, _)| what)
}

/// The start of what was found, enough to find it, not enough to give it away.
fn masked(s: &str) -> String {
    let start: String = s.chars().take(4).collect();
    if s.chars().count() > 4 {
        format!("{start}…")
    } else {
        start
    }
}

/// What a text holds that knowledge must not, and where: its start, masked.
pub fn scan_at(text: &str) -> Option<(&'static str, String)> {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return Some(("a private key", "-----BEGIN … PRIVATE KEY".into()));
    }
    for word in
        text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ',' | ';' | '(' | ')' | '<' | '>'))
    {
        let w = word.trim_matches(|c: char| matches!(c, '.' | ':' | '!' | '?'));
        if let Some(found) = secret(w) {
            return Some((found, masked(w)));
        }
        if email(w) {
            return Some(("an e-mail address", masked(w)));
        }
    }
    if let Some(found) = assigned_secret(text) {
        return Some(found);
    }
    numbers(text)
}

fn secret(w: &str) -> Option<&'static str> {
    let upper = |s: &str| s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if (w.starts_with("AKIA") || w.starts_with("ASIA")) && w.len() == 20 && upper(w) {
        return Some("an AWS access key");
    }
    for (prefix, min, what) in [
        ("ghp_", 30, "a GitHub token"),
        ("gho_", 30, "a GitHub token"),
        ("ghs_", 30, "a GitHub token"),
        ("ghu_", 30, "a GitHub token"),
        ("github_pat_", 30, "a GitHub token"),
        ("glpat-", 20, "a GitLab token"),
        ("xoxb-", 20, "a Slack token"),
        ("xoxp-", 20, "a Slack token"),
        ("sk_live_", 20, "a Stripe key"),
        ("sk-ant-", 30, "an Anthropic API key"),
        ("AIza", 35, "a Google API key"),
    ] {
        if w.starts_with(prefix) && w.len() >= min {
            return Some(what);
        }
    }
    // A JSON web token: three base64url parts, the first a JSON header.
    let parts: Vec<&str> = w.split('.').collect();
    if parts.len() == 3
        && parts[0].starts_with("eyJ")
        && parts[1].starts_with("eyJ")
        && parts
            .iter()
            .all(|p| p.len() >= 8 && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    {
        return Some("a token (JWT)");
    }
    None
}

/// `password = hunter22`, `api_key: "…"`: a value given to a secret's name.
fn assigned_secret(text: &str) -> Option<(&'static str, String)> {
    let lower = text.to_lowercase();
    for name in [
        "password",
        "passwd",
        "secret",
        "api_key",
        "apikey",
        "token",
        "client_secret",
    ] {
        let mut from = 0;
        while let Some(i) = lower[from..].find(name) {
            let at = from + i + name.len();
            from = at;
            let rest = lower[at..].trim_start_matches([' ', '"', '\'']);
            let Some(rest) = rest.strip_prefix(['=', ':']) else {
                continue;
            };
            let value: String = rest
                .trim_start_matches([' ', '"', '\''])
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | ',' | ';'))
                .collect();
            // A placeholder isn't a secret: `<token>`, `$TOKEN`, `***`, `…`.
            let placeholder =
                value.starts_with(['<', '$', '{', '*', '.']) || value.contains("…") || value.contains("xxx");
            if value.chars().count() >= 8 && !placeholder {
                // Its name only: a secret's first letters give part of it away.
                return Some(("a password or secret", format!("{name} = …")));
            }
        }
    }
    None
}

fn email(w: &str) -> bool {
    let Some((user, domain)) = w.split_once('@') else {
        return false;
    };
    let ok_user = !user.is_empty()
        && user
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'));
    let labels: Vec<&str> = domain.split('.').collect();
    let ok_domain = labels.len() >= 2
        && labels
            .iter()
            .all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'))
        && labels
            .last()
            .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(char::is_alphabetic));
    // Addresses made up for examples, and those nobody reads, aren't anyone's.
    let made_up = ["example.com", "example.org", "example.net", "example.test", "acme.test"]
        .iter()
        .any(|d| domain.eq_ignore_ascii_case(d))
        || domain.ends_with(".test")
        || domain.ends_with(".example")
        || user.starts_with("noreply")
        || user.starts_with("no-reply");
    ok_user && ok_domain && !made_up
}

/// A payment card number (Luhn) or an IBAN (mod 97), spaces allowed.
fn numbers(text: &str) -> Option<(&'static str, String)> {
    // Runs of digits and spaces or dashes (cards), and of letters and digits with spaces (IBANs).
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let mut j = i;
            let mut digits = String::new();
            while j < chars.len()
                && (chars[j].is_ascii_digit()
                    || ((chars[j] == ' ' || chars[j] == '-') && j + 1 < chars.len() && chars[j + 1].is_ascii_digit()))
            {
                if chars[j].is_ascii_digit() {
                    digits.push(chars[j]);
                }
                j += 1;
            }
            if (13..=19).contains(&digits.len()) && luhn(&digits) {
                return Some(("a payment card number", masked(&digits)));
            }
            i = j.max(i + 1);
            continue;
        }
        if chars[i].is_ascii_uppercase() && (i == 0 || !chars[i - 1].is_alphanumeric()) {
            let mut j = i;
            let mut iban = String::new();
            while j < chars.len()
                && (chars[j].is_ascii_alphanumeric()
                    || (chars[j] == ' ' && j + 1 < chars.len() && chars[j + 1].is_ascii_alphanumeric()))
            {
                if chars[j] != ' ' {
                    iban.push(chars[j]);
                }
                j += 1;
                // Each group's end may be the IBAN's end: words can follow it.
                let at_end = j >= chars.len() || !chars[j].is_ascii_alphanumeric();
                if at_end && iban_ok(&iban) {
                    return Some(("an IBAN", masked(&iban)));
                }
                if iban.len() > 34 {
                    break;
                }
            }
        }
        i += 1;
    }
    None
}

fn luhn(digits: &str) -> bool {
    let mut sum = 0;
    for (i, d) in digits.bytes().rev().map(|b| u32::from(b - b'0')).enumerate() {
        sum += if i % 2 == 1 {
            let x = d * 2;
            if x > 9 { x - 9 } else { x }
        } else {
            d
        };
    }
    sum % 10 == 0 && !digits.bytes().all(|b| b == digits.as_bytes()[0])
}

fn iban_ok(s: &str) -> bool {
    let b = s.as_bytes();
    if !(15..=34).contains(&b.len())
        || !b[0].is_ascii_uppercase()
        || !b[1].is_ascii_uppercase()
        || !b[2].is_ascii_digit()
        || !b[3].is_ascii_digit()
        || !b.iter().all(u8::is_ascii_alphanumeric)
    {
        return false;
    }
    let moved = format!("{}{}", &s[4..], &s[..4]);
    let mut rem: u32 = 0;
    for c in moved.chars() {
        let v = match c.to_digit(36) {
            Some(v) => v,
            None => return false,
        };
        for d in v.to_string().chars() {
            rem = (rem * 10 + d.to_digit(10).unwrap_or(0)) % 97;
        }
    }
    rem == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_personal_data_are_found_and_placeholders_are_not() {
        assert_eq!(scan("Use AKIAIOSFODNN7EXAMPLE for S3"), Some("an AWS access key"));
        assert_eq!(
            scan("token ghp_abcdefghijklmnopqrstuvwxyz0123456789"),
            Some("a GitHub token")
        );
        assert_eq!(scan("-----BEGIN OPENSSH PRIVATE KEY-----\nb3Bl"), Some("a private key"));
        assert_eq!(
            scan("the admin password = hunter2hunter2"),
            Some("a password or secret")
        );
        assert_eq!(scan("Ask ana.lopez@acme.com about it."), Some("an e-mail address"));
        assert_eq!(
            scan("Card 4111 1111 1111 1111 for tests"),
            Some("a payment card number")
        );
        assert_eq!(scan("Pay to DE89 3704 0044 0532 0130 00."), Some("an IBAN"));
        assert_eq!(scan("Refunds go to DE89 3704 0044 0532 0130 00 only."), Some("an IBAN"));
        assert_eq!(scan("DE89370400440532013000 (IBAN)"), Some("an IBAN"));
        assert_eq!(scan("Set `token: <your token>` in the config."), None);
        assert_eq!(scan("password: $DB_PASSWORD from the vault"), None);
        assert_eq!(
            scan("Mails go out as noreply@acme.com; tests use bob@example.com."),
            None
        );
        assert_eq!(
            scan("Sessions expire after 1800 seconds; order 1234567890123 is fine."),
            None
        );
        assert_eq!(scan("Five logins a minute per address."), None);
        // Where: enough to find it, not to give it away.
        assert_eq!(
            scan_at("Use AKIAIOSFODNN7EXAMPLE for S3"),
            Some(("an AWS access key", "AKIA…".to_owned()))
        );
        assert_eq!(
            scan_at("the admin password = hunter2hunter2"),
            Some(("a password or secret", "password = …".to_owned()))
        );
    }
}
