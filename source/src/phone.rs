//! Typing on a phone instead of with the remote. The TV shows a QR code for a small page it serves itself
//! on the home network. The address holds a one-time secret, only local addresses are answered, the page
//! closes once something is sent or after 10 minutes, and passwords are never sent out to the phone.

use crate::util;
use std::io::Read;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BODY_LIMIT: u64 = 64 * 1024;
const LIFETIME: Duration = Duration::from_secs(600);

#[derive(Clone, Debug)]
pub struct PhoneField {
    pub key: String,
    pub label: String,
    pub password: bool,
    pub value: String,
}

/// This device's address on the home network, if it has one.
pub fn local_ip() -> Option<IpAddr> {
    // Nothing is sent: choosing a route is enough to learn which address the device would use.
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:53").or_else(|_| socket.connect("10.255.255.255:1")).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback() && util::is_private_host(&ip.to_string())).then_some(ip)
}

pub struct PhonePage {
    pub url: String,
    server: tiny_http::Server,
    secret: String,
}

/// Opens the page's address, without answering anyone yet.
pub fn open(ip: IpAddr) -> Result<PhonePage, String> {
    let server = tiny_http::Server::http(SocketAddr::new(ip, 0)).map_err(|_| "the page for your phone couldn't be opened".to_string())?;
    let port = server.server_addr().to_ip().map(|a| a.port()).ok_or("the page for your phone couldn't be opened")?;
    let secret = util::random_token(16);
    Ok(PhonePage { url: format!("http://{ip}:{port}/{secret}"), server, secret })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// What the phone is sent: never a password, nor an address with a password in it.
pub fn safe_to_show(field: &PhoneField) -> &str {
    let lower = field.value.to_lowercase();
    if field.password || lower.contains("password=") || lower.contains("pass=") || lower.contains("token=") {
        ""
    } else {
        &field.value
    }
}

const STYLE: &str = "body{margin:0;background:#14171c;color:#eee;font:18px/1.4 Roboto,system-ui,sans-serif}\
main{max-width:520px;margin:0 auto;padding:24px 18px}h1{font-size:24px;font-weight:600;margin:0 0 20px}\
label{display:block;margin:16px 0 6px;color:#a8a8a8;font-size:15px}\
input{box-sizing:border-box;width:100%;padding:13px;font-size:17px;color:#eee;background:#1f232a;border:1px solid #444;border-radius:8px}\
button{width:100%;margin-top:24px;padding:14px;font-size:18px;font-weight:600;color:#fff;background:#3086e8;border:0;border-radius:8px}";

fn wrap(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<meta name=\"referrer\" content=\"no-referrer\"><title>{0}</title><style>{STYLE}</style></head><body><main><h1>{0}</h1>{body}</main></body></html>",
        escape(title)
    )
}

pub fn form_page(title: &str, fields: &[PhoneField], secret: &str) -> String {
    let mut body = format!("<form method=\"post\" action=\"/{}\" autocomplete=\"off\">", escape(secret));
    for (i, field) in fields.iter().enumerate() {
        let kind = if field.password { "password" } else { "text" };
        let hidden = !field.value.is_empty() && safe_to_show(field).is_empty();
        let extra = if hidden { " placeholder=\"Leave empty to keep the current one\"" } else { "" };
        let focus = if i == 0 { " autofocus" } else { "" };
        body.push_str(&format!(
            "<label for=\"f{i}\">{}</label><input id=\"f{i}\" name=\"f{i}\" type=\"{kind}\" value=\"{}\" autocapitalize=\"off\" autocorrect=\"off\" spellcheck=\"false\"{extra}{focus}>",
            escape(&field.label),
            escape(safe_to_show(field)),
        ));
    }
    body.push_str("<button type=\"submit\">Send to TV</button></form>");
    wrap(title, &body)
}

fn hex(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|d| d as u8)
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() && hex(bytes[i + 1]).is_some() && hex(bytes[i + 2]).is_some() => {
                out.push(hex(bytes[i + 1]).unwrap_or(0) * 16 + hex(bytes[i + 2]).unwrap_or(0));
                i += 2;
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads what the form sent, as each field's key and value.
pub fn read_form(body: &str, fields: &[PhoneField]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for pair in body.split('&') {
        let Some((name, value)) = pair.split_once('=') else { continue };
        let Some(index) = name.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) else { continue };
        if let Some(field) = fields.get(index) {
            out.push((field.key.clone(), decode(value)));
        }
    }
    out
}

fn answer(request: tiny_http::Request, code: u16, html: String) {
    let mut response = tiny_http::Response::from_string(html).with_status_code(code);
    for (name, value) in [
        ("Content-Type", "text/html; charset=utf-8"),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'"),
    ] {
        if let Ok(header) = tiny_http::Header::from_bytes(name, value) {
            response.add_header(header);
        }
    }
    let _ = request.respond(response);
}

/// Waits for the phone. Gives back what it sent, or nothing if this was cancelled or ran out of time.
pub fn serve(page: PhonePage, title: &str, fields: &[PhoneField], cancel: &Arc<AtomicBool>) -> Option<Vec<(String, String)>> {
    let started = Instant::now();
    let path = format!("/{}", page.secret);
    while !cancel.load(Ordering::SeqCst) && started.elapsed() < LIFETIME {
        let mut request = match page.server.recv_timeout(Duration::from_millis(300)) {
            Ok(Some(request)) => request,
            Ok(None) => continue,
            Err(_) => return None,
        };
        let nearby = request.remote_addr().is_some_and(|a| util::is_private_host(&a.ip().to_string()));
        if !nearby || request.url() != path {
            answer(request, 404, wrap("Not found", ""));
            continue;
        }
        if *request.method() == tiny_http::Method::Post {
            let mut body = String::new();
            if request.as_reader().take(BODY_LIMIT).read_to_string(&mut body).is_err() {
                answer(request, 400, wrap("That didn't work. Please try again.", ""));
                continue;
            }
            answer(request, 200, wrap("Sent to your TV", "<p>You can close this page.</p>"));
            return Some(read_form(&body, fields));
        }
        answer(request, 200, form_page(title, fields, &page.secret));
    }
    None
}

/// The QR code's squares, row by row, true for dark.
pub fn qr_modules(text: &str) -> Option<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let width = code.width();
    let modules = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
    Some((width, modules))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Vec<PhoneField> {
        vec![
            PhoneField { key: "form:url".into(), label: "Server <address>".into(), password: false, value: "https://e.com".into() },
            PhoneField { key: "form:pass".into(), label: "Password".into(), password: true, value: "secret".into() },
        ]
    }

    #[test]
    fn typed_text_comes_back_intact() {
        let got = read_form("f0=https%3A%2F%2Ftv.example%2Fa+b&f1=p%26ss%C3%A9&f9=ignored", &fields());
        assert_eq!(got, vec![("form:url".to_string(), "https://tv.example/a b".to_string()), ("form:pass".to_string(), "p&ssé".to_string())]);
    }

    #[test]
    fn a_broken_percent_sign_stays_as_typed() {
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("a%zz"), "a%zz");
    }

    #[test]
    fn the_page_never_shows_a_password_and_escapes_labels() {
        let page = form_page("Add <playlist>", &fields(), "abc");
        assert!(!page.contains("secret"));
        assert!(page.contains("Server &lt;address&gt;"));
        assert!(page.contains("value=\"https://e.com\""));
        assert!(!page.contains("<playlist>"));
    }

    #[test]
    fn addresses_with_passwords_in_them_are_not_shown() {
        let mut field = fields().remove(0);
        field.value = "https://e.com/xmltv.php?username=a&password=b".into();
        assert_eq!(safe_to_show(&field), "");
    }

    #[test]
    fn qr_codes_are_square() {
        let (width, modules) = qr_modules("http://192.168.1.5:40000/0123456789abcdef").unwrap();
        assert_eq!(modules.len(), width * width);
    }

    #[test]
    fn a_phone_can_load_the_page_and_send_it() {
        let page = open("127.0.0.1".parse().unwrap()).unwrap();
        let url = page.url.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let waiter = {
            let cancel = cancel.clone();
            std::thread::spawn(move || serve(page, "Add playlist", &fields(), &cancel))
        };
        let base = url.rsplit_once('/').unwrap().0.to_string();
        assert_eq!(ureq::get(&format!("{base}/wrong")).call().err().map(|e| matches!(e, ureq::Error::Status(404, _))), Some(true));
        let html = ureq::get(&url).call().unwrap().into_string().unwrap();
        assert!(html.contains("Send to TV"));
        ureq::post(&url).send_string("f0=hello").unwrap();
        let got = waiter.join().unwrap().unwrap();
        assert_eq!(got, vec![("form:url".to_string(), "hello".to_string())]);
    }

    #[test]
    fn cancelling_stops_the_page() {
        let page = open("127.0.0.1".parse().unwrap()).unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        assert!(serve(page, "T", &fields(), &cancel).is_none());
    }
}
