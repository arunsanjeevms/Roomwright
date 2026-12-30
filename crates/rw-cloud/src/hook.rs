//! Tells other systems what happens in the room, as JSON to a web address.
//!
//! The signature follows the open "Standard Webhooks" way, for which there are ready-made
//! checks in most programming languages: www.standardwebhooks.com

use data_encoding::BASE64;
use jiff::Timestamp;
use rw_win::web::{Body, Request, Web};
use url::Url;

use crate::{
    Problem, Secret, SendError,
    storage::{refused, web_address},
    words::keyed,
};

const PREFIX: &str = "whsec_";

/// One web address that hears about events.
pub struct Hook {
    web: Web,
    address: Url,
    key: zeroize::Zeroizing<Vec<u8>>,
}

/// Makes up a secret that only the receiver gets to know.
pub fn new_secret() -> Result<Secret, String> {
    let mut bytes = zeroize::Zeroizing::new([0; 32]);
    getrandom::fill(&mut *bytes).map_err(|error| error.to_string())?;
    Ok(Secret::new(format!("{PREFIX}{}", BASE64.encode(&*bytes))))
}

impl Hook {
    pub fn new(address: &str, secret: &Secret) -> Result<Self, Problem> {
        let address = web_address(address.trim())?;
        if secret.is_empty() {
            return Err(Problem::NoSecret);
        }
        let text = secret.text().strip_prefix(PREFIX).unwrap_or(secret.text());
        let key = BASE64.decode(text.as_bytes()).map_err(|_| Problem::NoSecret)?;
        let web = Web::new().map_err(|error| Problem::Windows(error.to_string()))?;
        Ok(Self { web, address, key: key.into() })
    }

    fn sign(&self, id: &str, at: &str, body: &str) -> String {
        let text = format!("{id}.{at}.{body}");
        format!("v1,{}", BASE64.encode(&keyed(&self.key, text.as_bytes())))
    }

    /// Sends one event. The same event always has the same `id`, so that the receiver can
    /// tell if it comes twice.
    pub fn send(&self, id: &str, body: &str) -> Result<(), SendError> {
        let at = Timestamp::now().as_second().to_string();
        let headers = [
            ("Content-Type", "application/json; charset=utf-8".to_owned()),
            ("webhook-id", id.to_owned()),
            ("webhook-signature", self.sign(id, &at, body)),
            ("webhook-timestamp", at),
        ];
        let request = Request {
            method: "POST",
            address: &self.address,
            headers: &headers,
            body: Body::Bytes(body.as_bytes()),
        };
        let answer = self.web.ask(request, &mut |_| true)?;
        if answer.is_good() { Ok(()) } else { Err(refused(&answer)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PretendServer;

    /// The example that the libraries for "Standard Webhooks" are tested with.
    #[test]
    fn signatures_are_the_ones_from_the_standard() {
        let secret = Secret::new("whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw");
        let hook = Hook::new("https://school.example/hook", &secret).unwrap();
        let signature =
            hook.sign("msg_p5jXN8AQM9LWM0D4loKWxJek", "1614265330", r#"{"test": 2432232314}"#);
        assert_eq!(signature, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
    }

    #[test]
    fn an_event_arrives_signed() {
        let server = PretendServer::start();
        let secret = new_secret().unwrap();
        assert_ne!(secret, new_secret().unwrap());
        let hook = Hook::new(&server.address("/hook?room=12"), &secret).unwrap();
        hook.send("evt_1", r#"{"type":"hand.raised"}"#).unwrap();
        let heard = server.heard();
        assert_eq!(heard.len(), 1);
        assert_eq!((heard[0].method.as_str(), heard[0].path.as_str()), ("POST", "/hook?room=12"));
        assert_eq!(heard[0].text(), r#"{"type":"hand.raised"}"#);
        let header = |name| heard[0].header(name).unwrap();
        let expected = hook.sign("evt_1", header("webhook-timestamp"), &heard[0].text());
        assert_eq!((header("webhook-id"), header("webhook-signature")), ("evt_1", &*expected));

        server.refuse(410);
        let error = hook.send("evt_2", "{}").unwrap_err();
        assert!(matches!(error, SendError::Refused { status: 410, .. }), "{error}");
    }

    #[test]
    fn a_hook_needs_a_safe_address_and_a_secret() {
        let problem = |address, secret| Hook::new(address, &Secret::new(secret)).err();
        assert_eq!(problem("https://school.example/", ""), Some(Problem::NoSecret));
        assert_eq!(problem("http://school.example/", "whsec_AAAA"), Some(Problem::NotSecure));
        assert_eq!(problem("", "whsec_AAAA"), Some(Problem::NoAddress));
        assert_eq!(problem("school.example/hook", "whsec_AAAA"), None);
    }

    /// Tells one event to whoever listens there, such as the receiver in `EVENTS.md`.
    #[test]
    #[ignore = "needs a receiver"]
    fn what_a_receiver_says() {
        let [address, secret] = ["ROOMWRIGHT_HOOK", "ROOMWRIGHT_SECRET"]
            .map(|name| std::env::var(name).expect("set both variables"));
        let event = r#"{"at":"now","type":"test","pc":{"label":"Léa"},"details":{}}"#;
        let told = Hook::new(&address, &Secret::new(secret)).unwrap().send("evt_1", event);
        println!("{told:?}");
    }
}
