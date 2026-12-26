//! Finds text that looks like a password or key, so that it is never saved. It knows common forms and
//! cannot find every secret.

const PREFIXES: &[&str] = &[
    "AIza",
    "AKIA",
    "ASIA",
    "dop_v1_",
    "ghp_",
    "gho_",
    "ghr_",
    "ghs_",
    "ghu_",
    "github_pat_",
    "glpat-",
    "hf_",
    "npm_",
    "pypi-",
    "rk_live_",
    "sk-",
    "sk_live_",
    "sk_test_",
    "whsec_",
    "xapp-",
    "xoxa-",
    "xoxb-",
    "xoxp-",
    "xoxr-",
    "xoxs-",
];

const LABELS: &[&str] = &[
    "access_key",
    "access-key",
    "account_key",
    "accountkey",
    "api_key",
    "api-key",
    "apikey",
    "api key",
    "credential",
    "credentials",
    "passphrase",
    "passwd",
    "password",
    "private_key",
    "pwd",
    "secret",
    "secret_key",
    "token",
];

pub fn looks_secret(text: &str) -> bool {
    (text.contains("-----BEGIN") && text.contains("PRIVATE KEY"))
        || text
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.' | '+'))
            .any(|word| known_form(word) || random(word))
        || labelled(text)
        || in_address(text)
}

fn mixed(s: &str) -> bool {
    s.contains(|c: char| c.is_ascii_digit()) && s.contains(|c: char| c.is_ascii_alphabetic())
}

fn known_form(word: &str) -> bool {
    let key =
        PREFIXES.iter().any(|p| word.strip_prefix(p).is_some_and(|rest| rest.len() >= 12 && mixed(rest)));
    let signed_token = word.starts_with("eyJ") && word.matches('.').count() >= 2 && word.len() > 40;
    key || signed_token
}

/// A long run of capitals, small letters and digits with no pattern to it. Commit numbers have no
/// capitals, and long names have few digits, so neither is caught.
fn random(word: &str) -> bool {
    let count = |f: fn(&char) -> bool| word.chars().filter(f).count();
    let digit: Vec<bool> = word.chars().map(|c| c.is_ascii_digit()).collect();
    let changes = digit.windows(2).filter(|w| w[0] != w[1]).count();
    word.len() >= 32
        && count(char::is_ascii_uppercase) >= 3
        && count(char::is_ascii_lowercase) >= 3
        && changes >= 4
}

/// `password: hunter2`, `DB_TOKEN="…"`, `the api key is …`, `Bearer …`
fn labelled(text: &str) -> bool {
    let quote = |c: char| matches!(c, '"' | '\'' | '`' | '*');
    let lower = text.to_ascii_lowercase(); // keeps every position the same
    let value_at = |rest: &str, least: usize| {
        let value = rest.trim_start_matches(|c: char| c.is_whitespace() || quote(c));
        let value = value.split(|c: char| c.is_whitespace() || quote(c)).next().unwrap_or("");
        value.len() >= least && mixed(value) && !value.starts_with(['$', '<', '{', '%'])
    };
    let after = |label: &str| {
        lower.match_indices(label).map(|(at, _)| text[at + label.len()..].to_string()).collect::<Vec<_>>()
    };
    LABELS.iter().flat_map(|l| after(l)).any(|rest| {
        let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || quote(c));
        [":=", ":", "=", "is ", "is: "]
            .iter()
            .any(|sep| rest.strip_prefix(sep).is_some_and(|value| value_at(value, 6)))
    }) || after("bearer ").iter().any(|rest| value_at(rest, 16))
}

/// `https://name:password@host`
fn in_address(text: &str) -> bool {
    text.split("://").skip(1).any(|rest| {
        let host = rest.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        host.rsplit_once('@')
            .and_then(|(user, _)| user.split_once(':'))
            .is_some_and(|(_, password)| !password.is_empty() && !password.starts_with(['$', '<', '{', '%']))
    })
}

#[cfg(test)]
mod tests {
    use super::looks_secret;

    #[test]
    fn found() {
        // Put together here, so that scanners of this repository do not report them.
        let run = "a1B2c3D4e5F6g7H8i9J0";
        for text in [
            format!("Use sk-ant-api03-{run} for the model"),
            format!("key=ghp_{run}"),
            format!("AKIA{}", "IOSFODNN7EXAMPLE"),
            format!("header Bearer {run}"),
            format!("eyJ{run}.{run}.{run}"),
            format!("The shared value {run}{run}"),
            "-----BEGIN RSA PRIVATE KEY-----".into(),
            "The database password is hunter2".into(),
            "DB_PASSWORD=\"s3cret!\"".into(),
            "**Token**: abc12345".into(),
            "{\"api_key\": \"abc12345\"}".into(),
            "postgres://admin:letmein@db.internal/app".into(),
        ] {
            assert!(looks_secret(&text), "{text}");
        }
    }

    #[test]
    fn ordinary_facts() {
        for text in [
            "The password is stored in the company vault",
            "Set DB_PASSWORD=$DB_PASSWORD_2 before running the tests",
            "Tokens expire after 15 minutes",
            "Fixed in 7fb2fda0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6",
            "AbstractSingletonProxyFactoryBean2ConfigurationForTests is generated",
            "See https://example.com/a?b=1 or mail someone@example.com",
            "sk-learn-style-interfaces are used everywhere",
            "The build lives in C:\\Users\\Ana\\AppData\\Local\\Proven",
            "Das Passwort steht im Tresor – größer als 12 Zeichen",
        ] {
            assert!(!looks_secret(text), "{text}");
        }
    }
}
