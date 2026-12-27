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

/// Compared with `_` and `-` read as spaces.
const LABELS: &[&str] = &[
    "access key",
    "accesskey",
    "account key",
    "accountkey",
    "api key",
    "apikey",
    "credential",
    "credentials",
    "db pass",
    "passcode",
    "passphrase",
    "passwd",
    "password",
    "private key",
    "pwd",
    "secret",
    "secret key",
    "secretkey",
    "token",
];

pub fn looks_secret(text: &str) -> bool {
    let text: String = text.chars().map(|c| if c.is_whitespace() && c != '\n' { ' ' } else { c }).collect();
    let text = text.as_str();
    (text.contains("-----BEGIN") && text.contains("PRIVATE KEY"))
        || text
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.' | '+'))
            .any(|word| known_form(word) || random(word))
        // Many keys contain slashes. Files mostly have a dot in their name, or start with a slash.
        || text
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '/' | '+' | '.' | '_' | '-' | ':'))
            // `key:value.`
            .map(|word| word.trim_end_matches(['.', ':']).rsplit(':').next().unwrap_or(""))
            .any(|word| !word.contains('.') && !word.starts_with('/') && random_with_slashes(word))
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
    let amazon = |rest: &str| {
        rest.len() == 16 && !rest.contains(|c: char| !c.is_ascii_uppercase() && !c.is_ascii_digit())
    };
    key || signed_token || ["AKIA", "ASIA"].iter().any(|p| word.strip_prefix(p).is_some_and(amazon))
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

/// The same for a key with slashes, which looks more like a path: capitals, small letters and digits
/// follow each other much more quickly than in names.
fn random_with_slashes(word: &str) -> bool {
    let kind = |b: u8| match b {
        b'0'..=b'9' => 1,
        b'A'..=b'Z' => 2,
        b'a'..=b'z' => 3,
        _ => 4,
    };
    let changes = |part: &str| part.as_bytes().windows(2).filter(|w| kind(w[0]) != kind(w[1])).count();
    word.contains('/')
        && word.len() >= 40
        && (1..=3).all(|k| word.bytes().any(|b| kind(b) == k))
        && word.split('/').map(changes).sum::<usize>() * 4 >= word.len()
}

fn quote(c: char) -> bool {
    matches!(c, '"' | '\'' | '`' | '*')
}

/// `$NAME`, `${NAME}`, `$env:NAME`, `%NAME%`, `<name>` or `{name}`: where a value goes, not the value.
fn placeholder(value: &str) -> bool {
    let value = value.trim_end_matches([',', '.', ';', ')']);
    let inside = |open: &str, close: &str| {
        value.strip_prefix(open).and_then(|v| v.strip_suffix(close)).is_some_and(|v| !v.is_empty())
    };
    let name = |v: &str| {
        !v.is_empty() && v.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    };
    inside("${", "}")
        || inside("<", ">")
        || inside("{", "}")
        || value.starts_with("$env:")
        || value.strip_prefix('$').is_some_and(name)
        || value.strip_prefix('%').and_then(|v| v.strip_suffix('%')).is_some_and(name)
}

/// Leaves out small words between a label and its value, as in `is now hunter2`.
fn skip_fillers(mut rest: &str) -> &str {
    const FILLERS: &[&str] = &[
        "now",
        "still",
        "currently",
        "called",
        "set",
        "to",
        "be",
        "just",
        "simply",
        "always",
        "again:",
        "the",
    ];
    loop {
        let trimmed = rest.trim_start();
        let word = trimmed.split_whitespace().next().unwrap_or("");
        if !FILLERS.contains(&word.to_ascii_lowercase().as_str()) {
            return rest;
        }
        rest = &trimmed[word.len()..];
    }
}

/// Does this start with a value of at least this length? It needs a digit or a symbol that passwords
/// often have. A value of letters alone counts only if
/// `letters` is set, it does not look like a file or a name in code, and nothing but the end of the line
/// or sentence follows, so that `password: ask Ana` is not one. In `password=hunter host=db` the value
/// ends at the space.
fn value_at(rest: &str, least: usize, letters: bool) -> bool {
    let close = letters && !rest.starts_with(char::is_whitespace);
    let rest = skip_fillers(rest);
    // A quoted value can have several words.
    let quoted = rest.trim_start();
    if let Some((inside, _)) =
        quoted.chars().next().filter(|c| letters && quote(*c)).and_then(|c| quoted[1..].split_once(c))
    {
        if inside.len() >= least && inside.contains(' ') && !placeholder(inside) {
            return true;
        }
    }
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || quote(c));
    let end = rest.find(|c: char| c.is_whitespace() || quote(c)).unwrap_or(rest.len());
    let (value, after) = rest.split_at(end);
    let after = after.trim_start_matches(|c: char| c != '\n' && (c.is_whitespace() || quote(c)));
    let core = value.trim_end_matches(['.', ',', '!', '?', ';', ':', ')']);
    let unusual = core.contains(|c: char| c.is_ascii_digit() || "!@#$%^&*+=~".contains(c));
    let name = core.contains(['.', '/', '\\', '_', '(']);
    let alone =
        close || value.ends_with([',', ';']) || after.is_empty() || !after.starts_with(char::is_alphanumeric);
    value.len() >= least
        && !placeholder(value)
        && !core.eq_ignore_ascii_case("1password")
        && (unusual || (letters && alone && !name))
}

fn first_word(text: &str) -> &str {
    text.split_whitespace().next().unwrap_or("").trim_matches(quote)
}

/// `password: hunter2`, `DB_TOKEN="…"`, `the api key is …`, `--password hunter2`, `Bearer …`
fn labelled(text: &str) -> bool {
    // Both keep every position the same. Labels and small words are looked for here, and what follows
    // them in the text itself.
    let small = text.to_ascii_lowercase();
    let labels = small.replace(['_', '-'], " ");
    let ends = |label: &'static str| labels.match_indices(label).map(move |(at, _)| at + label.len());
    LABELS.iter().flat_map(|l| ends(l).map(move |at| (l, at))).any(|(label, at)| {
        let at = if small[at..].starts_with('s') { at + 1 } else { at };
        // `API_KEY_PROD=…` and `password (staging): …`. With more in the name it may well be a setting, such
        // as `token_limit`, so the value must have both letters and digits.
        let more = small[at..].len()
            - small[at..]
                .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                .len();
        let more = match small[at + more..].strip_prefix(" (").and_then(|s| s.split_once(')')) {
            Some((inside, _)) => more + inside.len() + 3,
            None => more,
        };
        let named = small[at + more..].trim_start_matches(|c: char| c == ' ' || quote(c));
        if more > 0 && named.starts_with([':', '=']) {
            let value = &text[text.len() - named.len() + 1..];
            if value_at(value, 6, false) && mixed(first_word(value)) {
                return true;
            }
        }
        // `tokens: 200000` is a number of them.
        if *label == "token" && small[..at].ends_with('s') {
            let value = small[at..].trim_start_matches([' ', ':', '=']);
            if first_word(value).trim_end_matches(['.', ',']).bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
        }
        // Without a separator, a short word is more likely a name such as `sha256` or `OAuth2`.
        if small[at..].starts_with(char::is_whitespace) && value_at(&text[at..], 7, false) {
            return true;
        }
        let at = text.len() - text[at..].trim_start_matches(|c: char| c.is_whitespace() || quote(c)).len();
        [
            (":=", true),
            ("=>", true),
            ("->", true),
            (":", true),
            ("=", true),
            ("is ", false),
            ("is: ", true),
            ("- ", false),
            ("– ", false),
            ("— ", false),
            ("→", false),
            ("was ", false),
            ("are ", false),
            ("will ", false),
            ("should ", false),
            ("must ", false),
            ("|", false),
            (",", false),
        ]
        .iter()
        .any(|(sep, letters)| {
            small[at..].replacen('\n', " ", 1).starts_with(sep)
                && value_at(&text[at + sep.len()..], 6, *letters)
        }) || described(&small[at..], &text[at..])
    }) || short_label(&labels, text)
        || ends("bearer").any(|at| value_at(text[at..].trim_start_matches([':', '=']), 16, false))
        || ends("basic").any(|at| value_at(text[at..].trim_start_matches([':', '=']), 12, false))
        || small.contains("hooks.slack.com/services/")
        || ends(" u ").any(|at| {
            // `curl -u name:password`
            let login = first_word(&text[at..]);
            text[..at].ends_with("-u ")
                && login.split_once(':').is_some_and(|(_, p)| !p.is_empty() && !placeholder(p))
        })
}

/// `pass: hunter2`. The word has other uses, as in `tests pass: 120`, so this needs both letters and digits.
fn short_label(labels: &str, text: &str) -> bool {
    labels.match_indices("pass").any(|(at, _)| {
        let rest = text[at + 4..].trim_start();
        !labels[..at].ends_with(char::is_alphanumeric)
            && rest.starts_with([':', '='])
            && value_at(&rest[1..], 6, false)
            && mixed(first_word(&rest[1..]))
    })
}

/// `for staging is hunter2` or `was changed to hunter2`, after a label. Only a few words further on, and in the same sentence.
/// `small` is the text in small letters.
fn described(small: &str, text: &str) -> bool {
    let near: String = small.chars().take(60).take_while(|c| *c != '\n').collect();
    let near = near.split(". ").next().unwrap_or("");
    let near = format!(" {near}");
    [" for ", " of ", " to ", " on ", " in ", " at ", " was ", " is "]
        .iter()
        .any(|word| near.starts_with(word))
        && [" is ", ": ", "=", " to "]
            .iter()
            .any(|sep| near.match_indices(sep).any(|(at, _)| value_at(&text[at + sep.len() - 1..], 6, false)))
}

/// `https://name:password@host`. The password may contain a slash, but `https://host:80/@name` has none.
fn in_address(text: &str) -> bool {
    text.split("://").skip(1).any(|rest| {
        let address = rest.split(char::is_whitespace).next().unwrap_or("");
        address.rsplit_once('@').and_then(|(user, _)| user.split_once(':')).is_some_and(|(name, password)| {
            let host = name.contains('.') || name == "localhost";
            let port =
                host && password.split_once('/').is_some_and(|(p, _)| p.bytes().all(|b| b.is_ascii_digit()));
            !password.is_empty() && !port && !name.contains('/') && !placeholder(password)
        })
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
            "password=letmeinplease".into(),
            "password: $ecret123".into(),
            "Log in as admin, password: letmein.\nThen restart.".into(),
            "Secret access key: wJalrXUtnFEMI/K7MDENG/bPxRfiCYzzzzzzzzzz".into(),
            "Secret key: abc12345xyz".into(),
            "The private key is abc12345xyz".into(),
            "aws_secret_access_key = abc12345xyz".into(),
            "x-api-key: abc12345xyz".into(),
            "Connect with mysql --user admin --password hunter2".into(),
            "Log in with password hunter2".into(),
            "Authorization: Basic YWRtaW46aHVudGVyMg==".into(),
            "The database password is 84629173".into(),
            "Connect with mysql --user admin --password 84629173".into(),
            "The password is let!me!in".into(),
            "The password for staging is hunter2".into(),
            "Passwords: hunter2".into(),
            "DB_PASS=hunter22".into(),
            "aws key wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY1".into(),
            "postgres://admin:let/me1in@db/app".into(),
            "password=letmein host=db".into(),
            "password: hunter, user: bob".into(),
            format!("AKIA{}", "IOSFODNNAEXAMPLE"),
            "The aws key is wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY1.".into(),
            "aws:wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY1".into(),
            "API_KEY_PROD=abc12345xyz".into(),
            "PASSWORD_PROD = 'hunter22'".into(),
            "secret_key_base: abcdefabcdef123456".into(),
            "password (staging): hunter22".into(),
            "token: 84629173".into(),
            "password - hunter2".into(),
            "Set the password to hunter2".into(),
            "The password was changed to hunter2".into(),
            "Staging login is admin, pass: hunter2".into(),
            "postgres://admin:2024/xKq@db/app".into(),
            "password: \"correct horse battery staple\"".into(),
            "| password | hunter2 |".into(),
            "password, hunter2".into(),
            "The password is now hunter2".into(),
            "The password for the db that is on prod is hunter2".into(),
            "password should be hunter2".into(),
            format!("Bearer: {run}"),
            "curl -u admin:letmein x".into(),
            "https://hooks.slack.com/services/T0A/B0A/x".into(),
            "The password is\nhunter2".into(),
            "The password is\u{A0}hunter2".into(),
            "API_KEYS=abc12345".into(),
            "PASSWORDS: HUNTER2".into(),
            "PASSWORD FOR ÜBUNG IS HUNTER2".into(),
            "'password' => 'hunter2'".into(),
            "token={abc12345".into(),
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
            "password: ask Ana for it",
            "password=${DB_PASSWORD} and token: <your-token-1>, secret=%SECRET_1%, pwd=$env:PWD1",
            "The token OAuth2 returns, and its secret SHA256 digest, use basic authentication",
            "The password is required!",
            "The password for staging is in the vault. Port is 8080808",
            "Open https://localhost:8080/@vite/client or https://example.com/a:b@c",
            "Look in crates/memory/src/V2/ApiClient3/HttpServer.rs and src/components/V2/ApiClient3/HttpServer/Main",
            "Credentials: .env.local",
            "Secrets: config/secrets.yml",
            "token = process.env.API_TOKEN",
            "password = settings.DB_PASSWORD",
            "Password: 1Password",
            "Design tokens = tailwind.config.js",
            "Max tokens: 200000, token_limit=200000, and we refer to the token as described in RFC6750",
            "The password (see the vault) changes monthly",
            "All tests pass: 1200000 of them, bypass=abc1234",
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
