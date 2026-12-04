//! The vault's part of the page agent, `agent.js`, and what its messages come to. Its world is
//! the page's, so everything it says is page content (rule 9): checked and bounded here, and
//! only ever turned into an offer the user answers.

use serde::Deserialize;
use zeroize::Zeroizing;

/// The vault's agent, as the engine runs it: an expression giving a function of `send`.
pub const SCRIPT: &str = include_str!("agent.js");

/// What fills a login, run by the app in a tab's top frame (see [`fill_script`]).
const FILL: &str = include_str!("fill.js");
/// What fills saved details into a form (see [`contact_script`]).
const CONTACT: &str = include_str!("contact.js");

/// The longest username and password taken from a page.
const USERNAME_MAX: usize = 256;
const PASSWORD_MAX: usize = 1024;

/// What a message from the vault's agent says.
#[derive(Debug, PartialEq)]
pub enum Heard {
    /// A filled-in password was sent with its form.
    Submitted {
        username: Zeroizing<String>,
        password: Zeroizing<String>,
    },
    /// Whether the frame still shows a password field: once its page loaded, or after a submit.
    Settled { password: bool },
    /// A login field of the top frame has the keyboard, at this place in the viewport (CSS
    /// pixels); `new` if its form asks for a new password. Or, with `contact`, a contact or
    /// address field.
    Focus {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        new: bool,
        contact: bool,
    },
    /// It lost the keyboard.
    Blur,
}

#[derive(Deserialize)]
#[serde(tag = "t", deny_unknown_fields)]
enum Message {
    #[serde(rename = "vault.submit")]
    Submit { username: String, password: String },
    #[serde(rename = "vault.settled")]
    Settled { password: bool },
    #[serde(rename = "vault.focus")]
    Focus {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        new: bool,
        contact: bool,
    },
    #[serde(rename = "vault.blur")]
    Blur,
}

/// The vault's reading of an agent message: `None` if it is not the vault's, or not one it
/// takes (too long, no password).
pub fn hear(message: &str) -> Option<Heard> {
    // The agent writes `t` first; anything else is Shield's.
    if !message.starts_with(r#"{"t":"vault."#) {
        return None;
    }
    match serde_json::from_str(message).ok()? {
        Message::Submit { username, password } => {
            let (username, password) = (Zeroizing::new(username), Zeroizing::new(password));
            let fits = username.chars().count() <= USERNAME_MAX
                && (1..=PASSWORD_MAX).contains(&password.chars().count())
                && !username.chars().any(char::is_control);
            fits.then_some(Heard::Submitted { username, password })
        }
        Message::Settled { password } => Some(Heard::Settled { password }),
        Message::Focus {
            x,
            y,
            width,
            height,
            new,
            contact,
        } => {
            // Where the page says its field is only places the list; still, nothing absurd.
            let fits = |v: f64| v.is_finite() && v.abs() <= 100_000.0;
            [x, y, width, height]
                .into_iter()
                .all(fits)
                .then_some(Heard::Focus {
                    x,
                    y,
                    width: width.max(0.0),
                    height: height.max(0.0),
                    new,
                    contact,
                })
        }
        Message::Blur => Some(Heard::Blur),
    }
}

/// The script that fills a login in a tab's top frame, if it still shows `origin`; with
/// `submit`, it sends the form too ("Sign in as"). It holds the password: run it, never log it.
pub fn fill_script(origin: &str, username: &str, password: &str, submit: bool) -> String {
    script(origin, username, password, submit, false)
}

/// The script that puts a new password (the generator's) in the new-password fields of the form
/// with the keyboard, in a tab's top frame, if it still shows `origin`.
pub fn new_password_script(origin: &str, password: &str) -> String {
    script(origin, "", password, false, true)
}

/// The script that fills saved details into the form with the keyboard, in a tab's top frame, if
/// it still shows `origin`. It holds the details: run it, never log it.
pub fn contact_script(origin: &str, details: &crate::Identity) -> String {
    let details = serde_json::to_string(details).unwrap_or_default();
    let origin = serde_json::Value::from(origin).to_string();
    format!("({})({origin}, {details})", CONTACT.trim_end())
}

fn script(origin: &str, username: &str, password: &str, submit: bool, fresh: bool) -> String {
    // JSON strings are JavaScript strings.
    let quote = |text: &str| serde_json::Value::from(text).to_string();
    format!(
        "({})({}, {}, {}, {submit}, {fresh})",
        FILL.trim_end(),
        quote(origin),
        quote(username),
        quote(password)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_vaults_messages_are_read_and_bounded() {
        let submitted = hear(r#"{"t":"vault.submit","username":"me","password":"pw"}"#);
        assert_eq!(
            submitted,
            Some(Heard::Submitted {
                username: Zeroizing::new("me".into()),
                password: Zeroizing::new("pw".into()),
            })
        );
        assert_eq!(
            hear(r#"{"t":"vault.settled","password":true}"#),
            Some(Heard::Settled { password: true })
        );
        let long = "x".repeat(PASSWORD_MAX + 1);
        for refused in [
            format!(r#"{{"t":"vault.submit","username":"me","password":"{long}"}}"#),
            r#"{"t":"vault.submit","username":"me","password":""}"#.into(),
            r#"{"t":"vault.submit","username":"a\nb","password":"pw"}"#.into(),
            r#"{"t":"vault.submit","username":"me","password":"pw","x":1}"#.into(),
            r#"{"t":"vault.other"}"#.into(),
            r#"{"t":"start"}"#.into(),
            "not json".into(),
        ] {
            assert_eq!(hear(&refused), None, "{refused}");
        }
    }

    #[test]
    fn focus_is_read_and_absurd_places_refused() {
        assert_eq!(
            hear(
                r#"{"t":"vault.focus","x":10,"y":20,"width":200,"height":-3,"new":true,"contact":false}"#
            ),
            Some(Heard::Focus {
                x: 10.0,
                y: 20.0,
                width: 200.0,
                height: 0.0,
                new: true,
                contact: false,
            })
        );
        assert_eq!(
            hear(
                r#"{"t":"vault.focus","x":1e9,"y":0,"width":1,"height":1,"new":false,"contact":true}"#
            ),
            None
        );
        assert_eq!(hear(r#"{"t":"vault.blur"}"#), Some(Heard::Blur));
    }

    #[test]
    fn the_fill_script_quotes_what_it_is_given() {
        let password = format!("p\"w'{}", '\u{2028}');
        let script = fill_script("https://a.test", "me", &password, true);
        assert!(script.starts_with("(// Fills"));
        let end = format!(
            r#"("https://a.test", "me", "p\"w'{}", true, false)"#,
            '\u{2028}'
        );
        assert!(script.ends_with(&end));
        let fresh = new_password_script("https://a.test", "N3w!");
        assert!(fresh.ends_with(r#"("https://a.test", "", "N3w!", false, true)"#));
    }

    #[test]
    fn the_agent_is_one_expression() {
        let script = SCRIPT.trim_end();
        assert!(script.ends_with("})"));
        assert!(script.contains("(function (send) {"));
    }
}
