//! The whole page for the human's own devices. Tailscale Serve stands before this listener and says
//! who sends a request. Only the account that this computer is signed in with gets in.

use crate::{connect, share, web};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tiny_http::{Header, Server};

/// How many requests are answered at once. The others are turned away.
const BUSY: usize = 32;
const REFUSED: &str = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Tyrant</title><p>Tyrant opens only for its owner. Use the Tailscale account that the computer with Tyrant is signed in with, and its private address.</p></html>";

/// What this computer is called in the private network, and whose it is.
#[derive(Clone, Debug, PartialEq)]
struct Own {
    name: String,
    login: String,
}
/// From what `tailscale status --json` printed. A computer with tags belongs to nobody.
fn own(v: &Value) -> Option<Own> {
    let me = &v["Self"];
    let tagged = me["Tags"].as_array().is_some_and(|t| !t.is_empty());
    let id = me["UserID"].as_u64().filter(|id| *id > 0 && !tagged)?;
    let name = me["DNSName"].as_str()?.trim_end_matches('.');
    let login = v["User"][id.to_string()]["LoginName"].as_str()?;
    let (name, login) = (name.to_ascii_lowercase(), login.trim().to_lowercase());
    let good = v["BackendState"] == "Running" && share::is_ts(&name) && login.contains('@');
    good.then_some(Own { name, login })
}
/// The host that a request of the owner is for. Serve names everyone once and removes what they say
/// about themselves. It has no name for the internet and for devices that belong to nobody.
fn admit(headers: &[Header], own: &Own) -> Option<String> {
    let all = |key: &'static str| -> Vec<&str> {
        let found = headers.iter().filter(|h| h.field.equiv(key));
        found.map(|h| h.value.as_str()).collect()
    };
    let ([host], [who], []) = (
        &all("Host")[..],
        &all("Tailscale-User-Login")[..],
        &all("Tailscale-Funnel-Request")[..],
    ) else {
        return None;
    };
    // A page elsewhere could give its own name our address.
    let (name, at) = host.split_once(':').unwrap_or((host, "443"));
    let port = at.parse::<u16>().is_ok_and(|n| n.to_string() == at);
    let ours = port && name.eq_ignore_ascii_case(&own.name);
    (ours && who.trim().to_lowercase() == own.login).then(|| host.to_string())
}

#[derive(Default)]
pub struct Phone(Mutex<Option<(Instant, Option<Own>)>>);
impl Phone {
    /// Asked again after a while, as the human may change how Tailscale leads here.
    fn own(&self, port: u16) -> Option<Own> {
        let mut known = self.0.lock().unwrap();
        if let Some((at, own)) = &*known
            && at.elapsed() < Duration::from_secs(if own.is_some() { 30 } else { 3 })
        {
            return own.clone();
        }
        let ask = |args: &[&str]| -> Value {
            let out = connect::run("tailscale", args, 5).unwrap_or_default();
            serde_json::from_slice(&out).unwrap_or_default()
        };
        let status = ask(&["status", "--json"]);
        // Who passes connections on as they are lets everyone say who they are.
        let serve = share::status(
            Some(port),
            true,
            &status,
            &ask(&["serve", "status", "--json"]),
        );
        let found = own(&status).filter(|_| serve["raw"] == false && serve["served"] == true);
        *known = Some((Instant::now(), found.clone()));
        found
    }
    pub fn serve(self: Arc<Self>, server: &Server, port: u16, app: &Arc<web::App>) {
        // Everyone at work holds one of these.
        let slots = Arc::new(());
        for req in server.incoming_requests() {
            if Arc::strong_count(&slots) > BUSY {
                web::respond(
                    req,
                    503,
                    "text/plain",
                    "Tyrant is busy. Try again in a moment.",
                );
                continue;
            }
            let (phone, app, slot) = (self.clone(), app.clone(), slots.clone());
            // Without a thread the request is dropped, which ends it with an error.
            let _ = thread::Builder::new().spawn(move || {
                let _slot = slot;
                let host = phone.own(port).and_then(|own| admit(req.headers(), &own));
                match host {
                    Some(host) => app.serve(req, &host, &format!("https://{host}")),
                    None => web::respond(req, 403, "text/html; charset=utf-8", REFUSED),
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn status() -> Value {
        json!({"BackendState":"Running","Self":{"UserID":7,"DNSName":"Mac.tail1.ts.net."},
            "User":{"7":{"LoginName":"Me@Example.com"},"8":{"LoginName":"bob@example.com"}}})
    }
    #[test]
    fn the_owner_is_who_this_computer_is_signed_in_as() {
        let me = own(&status()).unwrap();
        assert_eq!(
            (me.name.as_str(), me.login.as_str()),
            ("mac.tail1.ts.net", "me@example.com")
        );
        for (path, value) in [
            ("/BackendState", json!("Stopped")),
            ("/Self/Tags", json!(["tag:server"])),
            ("/Self/UserID", json!(9)),
            ("/Self/UserID", json!(0)),
            ("/Self/DNSName", json!("mac.example.com.")),
            ("/Self/DNSName", json!("")),
            ("/User/7/LoginName", json!("")),
            ("/User/7/LoginName", json!("tagged-devices")),
        ] {
            let mut v = status();
            if path == "/Self/Tags" {
                v["Self"]["Tags"] = value
            } else {
                *v.pointer_mut(path).unwrap() = value
            }
            assert_eq!(own(&v), None, "{path}");
        }
        assert_eq!(own(&Value::Null), None);
    }
    #[test]
    fn nobody_else_gets_in() {
        let me = own(&status()).unwrap();
        let from = |all: &[(&str, &str)]| {
            let all: Vec<_> = all
                .iter()
                .map(|(k, v)| Header::from_bytes(*k, *v).unwrap())
                .collect();
            admit(&all, &me)
        };
        const HOST: (&str, &str) = ("Host", "mac.tail1.ts.net:8443");
        const ME: (&str, &str) = ("Tailscale-User-Login", "me@example.com");
        assert_eq!(from(&[HOST, ME]).unwrap(), "mac.tail1.ts.net:8443");
        assert!(
            from(&[
                ("Host", "mac.tail1.ts.net"),
                ("tailscale-user-login", " ME@example.com")
            ])
            .is_some()
        );
        for all in [
            &[HOST][..],
            &[ME],
            &[HOST, ("Tailscale-User-Login", "bob@example.com")],
            &[HOST, ("Tailscale-User-Login", "")],
            &[HOST, ME, ME],
            &[HOST, HOST, ME],
            &[HOST, ME, ("Tailscale-User-Login", "bob@example.com")],
            &[HOST, ME, ("Tailscale-Funnel-Request", "?1")],
            &[("Host", "127.0.0.1:4319"), ME],
            &[("Host", "localhost:4319"), ME],
            &[("Host", "other.tail1.ts.net"), ME],
            &[("Host", "mac.tail1.ts.net.evil.com"), ME],
            &[("Host", "mac.tail1.ts.net:x"), ME],
            &[("Host", "mac.tail1.ts.net:08443"), ME],
        ] {
            assert_eq!(from(all), None, "{all:?}");
        }
    }
}
