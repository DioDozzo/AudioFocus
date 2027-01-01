// "Feedback": what you write goes to us with one click, with the versions and the end of the log. It passes
// through our website, which makes an issue of it in a private project (functions/feedback.js, in the project of
// the website). The window is in main.ts, its texts in strings.ts.
use crate::log_file;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const SEND_TO: &str = "https://audiofocus.tinaz.space/feedback";
const PRIVACY_PAGE: &str = "https://audiofocus.tinaz.space/privacy.html";
/// The website waits for GitHub less than this, so its answer comes first
const ANSWER_WITHIN: Duration = Duration::from_secs(20);
const CONNECT_WITHIN: Duration = Duration::from_secs(10);
/// The website keeps what fits in an issue, a little more than half of this
const LOG_BYTES: usize = 100_000;

/// The same fields as in functions/feedback.js: it refuses anything else.
#[derive(Serialize)]
struct Feedback {
    message: String,
    email: String,
    version: &'static str,
    system: &'static str,
    webview: String,
    platform: &'static str,
    log: String,
}

/// Why it didn't arrive. The words are in strings.ts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Failure {
    /// No internet: it didn't go out
    Offline,
    /// No answer in time: it may have arrived
    Timeout,
    /// Too many today, from here
    Limit,
    /// Too many today, from everyone
    LimitAll,
    /// The website, or GitHub behind it, has a problem
    Failed,
}

#[tauri::command]
pub async fn send_feedback(message: String, email: String) -> Result<(), Failure> {
    let feedback = Feedback {
        message,
        email,
        version: env!("CARGO_PKG_VERSION"),
        system: log_file::system(),
        webview: tauri::webview_version().unwrap_or_default(),
        platform: if cfg!(windows) { "windows" } else { "mac" },
        log: log_file::tail(LOG_BYTES),
    };
    let sent = send(SEND_TO, &feedback, ANSWER_WITHIN).await;
    // Never what is in it
    match sent {
        Ok(()) => log!("feedback: sent"),
        Err(why) => log!("feedback: not sent, {why:?}"),
    }
    sent
}

/// Which limit, when the website says 429.
#[derive(Deserialize)]
struct Over {
    limit: String,
}

async fn send(address: &str, feedback: &Feedback, within: Duration) -> Result<(), Failure> {
    // As the updater does: without it the client stops the app. If there is one already, that stays
    #[allow(deprecated)] // the other one, aws-lc, would be one more big component
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .user_agent(concat!("AudioFocus/", env!("CARGO_PKG_VERSION")))
        .timeout(within)
        .connect_timeout(CONNECT_WITHIN)
        .build()
        .map_err(|_| Failure::Failed)?;
    let answer = client.post(address).json(feedback).send().await.map_err(|e| {
        // Without a connection nothing went out, also when it's the connection that takes too long
        if e.is_timeout() && !e.is_connect() { Failure::Timeout } else { Failure::Offline }
    })?;
    match answer.status().as_u16() {
        201 => Ok(()),
        429 => match answer.json::<Over>().await {
            Ok(over) if over.limit == "all" => Err(Failure::LimitAll),
            _ => Err(Failure::Limit),
        },
        504 => Err(Failure::Timeout),
        status => {
            log!("feedback: the website answers {status}");
            Err(Failure::Failed)
        }
    }
}

/// What happens to a feedback, on our website.
#[tauri::command]
pub fn open_privacy_page() -> Result<(), String> {
    crate::ui::open_page(PRIVACY_PAGE)
}

/// Opens the folder of the log, with the log selected.
#[tauri::command]
pub fn show_log() -> Result<(), String> {
    let path = log_file::path();
    #[cfg(not(windows))]
    let started = std::process::Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(windows)]
    let started = {
        use std::os::windows::process::CommandExt;
        // explorer wants the quotes only around the path
        std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn()
    };
    started.map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Sends a feedback to a website that answers `status`: what it answers us, and what arrived there.
    fn sent_to(status: &'static str, says: &'static str) -> (Result<(), Failure>, String) {
        let site = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/feedback", site.local_addr().unwrap());
        let arrived = std::thread::spawn(move || {
            let (mut visitor, _) = site.accept().unwrap();
            let (mut request, mut some) = (Vec::new(), [0; 4096]);
            while !request.ends_with(b"}") {
                let n = visitor.read(&mut some).unwrap();
                request.extend_from_slice(&some[..n]);
            }
            write!(visitor, "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{says}", says.len()).unwrap();
            String::from_utf8(request).unwrap()
        });
        let feedback = Feedback {
            message: "What \"happened\"?\nA & B, 50% più".into(),
            email: "anna@example.com".into(),
            version: "0.9.3",
            system: "macOS 27.3",
            webview: "22626.1".into(),
            platform: "mac",
            log: "one\ntwo\n".into(),
        };
        let answer = tauri::async_runtime::block_on(send(&address, &feedback, ANSWER_WITHIN));
        (answer, arrived.join().unwrap())
    }

    #[test]
    fn everything_arrives() {
        let (answer, arrived) = sent_to("201 Created", "");
        assert_eq!(answer, Ok(()));
        let (head, body) = arrived.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /feedback ") && head.to_lowercase().contains("content-type: application/json"), "{head}");
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "message": "What \"happened\"?\nA & B, 50% più", "email": "anna@example.com", "version": "0.9.3",
                "system": "macOS 27.3", "webview": "22626.1", "platform": "mac", "log": "one\ntwo\n",
            })
        );
    }

    #[test]
    fn says_why_it_did_not_arrive() {
        assert_eq!(sent_to("429 Too Many Requests", r#"{"limit":"address"}"#).0, Err(Failure::Limit));
        assert_eq!(sent_to("429 Too Many Requests", r#"{"limit":"all"}"#).0, Err(Failure::LimitAll));
        assert_eq!(sent_to("429 Too Many Requests", "").0, Err(Failure::Limit));
        assert_eq!(sent_to("502 Bad Gateway", "").0, Err(Failure::Failed));
        // GitHub didn't answer the website in time
        assert_eq!(sent_to("504 Gateway Timeout", "").0, Err(Failure::Timeout));
        // A page instead of an answer, e.g. from the wifi of a hotel
        assert_eq!(sent_to("200 OK", "<html>").0, Err(Failure::Failed));
        let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap(); // closed again at once
        assert_eq!(tauri::async_runtime::block_on(send(&format!("http://{nobody}/feedback"), &empty(), ANSWER_WITHIN)), Err(Failure::Offline));
    }

    #[test]
    fn no_answer_in_time_is_not_offline() {
        let site = TcpListener::bind("127.0.0.1:0").unwrap(); // takes the call, and never answers
        let address = format!("http://{}/feedback", site.local_addr().unwrap());
        assert_eq!(tauri::async_runtime::block_on(send(&address, &empty(), Duration::from_millis(300))), Err(Failure::Timeout));
    }

    /// The names are the ones of `feedbackFailed` in strings.ts.
    #[test]
    fn the_window_knows_their_names() {
        let names = [Failure::Offline, Failure::Timeout, Failure::Limit, Failure::LimitAll, Failure::Failed].map(|f| serde_json::to_value(f).unwrap());
        assert_eq!(names, ["offline", "timeout", "limit", "limitAll", "failed"]);
    }

    fn empty() -> Feedback {
        Feedback { message: String::new(), email: String::new(), version: "", system: "", webview: String::new(), platform: "mac", log: String::new() }
    }
}
