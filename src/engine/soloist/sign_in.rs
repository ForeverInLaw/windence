//! Signs Soloist in to the listener's account.
//!
//! Soloist has no sign-in of its own. It waits for a Spotify app to pick it
//! from the device list, and the app then hands it a code over the local
//! network. Windence is signed in to the same account, so it does what the app
//! would do. Spotify does not document this, so it may stop working with any
//! build; picking Windence in the Spotify app always remains.

use std::{sync::Arc, time::Duration};

use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures::future::BoxFuture;
use protobuf::Message as _;
use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncRead, BufReader},
    sync::mpsc::{UnboundedReceiver, UnboundedSender},
};

use crate::proto::soloist_sign_in::{AuthInfo, AuthToken, BoundCode};

/// The version of the protocol that Spotify's apps speak.
const VERSION: &str = "2.10.0";
const ACCEPTED: i64 = 101;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const PORT_TIMEOUT: Duration = Duration::from_secs(10);
/// A saved sign-in is restored within this time. Only without one is Soloist
/// signed in again, and it usually says sooner that it has none.
const RESTORE_TIME: Duration = Duration::from_secs(8);
/// How long an accepted sign-in may take to show.
const SETTLE_TIME: Duration = Duration::from_secs(15);

/// How far Soloist's sign-in to Spotify is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SignIn {
    #[default]
    NotRunning,
    InProgress,
    /// It did not work by itself: the listener has to pick Windence in the
    /// Spotify app.
    NeedsSpotifyApp,
    Done,
}

/// What a code must be bound to for Soloist to be able to use it.
pub struct CodeRequest {
    pub client_id: String,
    pub code_challenge: String,
    pub key_thumbprint: String,
}

/// The account to sign in to.
#[derive(Clone)]
pub struct Account {
    pub name: String,
    pub code: Arc<dyn Fn(CodeRequest) -> BoxFuture<'static, Result<String>> + Send + Sync>,
}

/// What Soloist prints that matters here.
#[derive(Debug, PartialEq)]
pub(super) enum Said {
    /// Where it takes the sign-in.
    Port(u16),
    /// It has no saved sign-in.
    Waiting,
}

fn read(line: &str) -> Option<Said> {
    if line.contains("waiting for login") {
        return Some(Said::Waiting);
    }
    let (_, rest) = line.split_once("ZeroConf service on port ")?;
    let port = rest.split_whitespace().next()?.parse().ok()?;
    Some(Said::Port(port))
}

/// Reads everything, because a program whose output is not read gets stuck.
pub(super) async fn listen(output: impl AsyncRead + Unpin, said: UnboundedSender<Said>) {
    let mut lines = BufReader::new(output).split(b'\n');
    while let Ok(Some(line)) = lines.next_segment().await {
        if let Some(message) = read(&String::from_utf8_lossy(&line)) {
            let _ = said.send(message);
        }
    }
}

/// Returns once the sign-in has failed or should have shown. The caller stops
/// it when Soloist is signed in.
pub(super) async fn sign_in(mut said: UnboundedReceiver<Said>, account: Account) -> Result<()> {
    let mut waiting = false;
    let port = tokio::time::timeout(PORT_TIMEOUT, async {
        loop {
            match said.recv().await? {
                Said::Port(port) => return Some(port),
                Said::Waiting => waiting = true,
            }
        }
    })
    .await
    .ok()
    .flatten()
    .context("Soloist did not say where it takes a sign-in")?;
    if !waiting {
        let _ = tokio::time::timeout(RESTORE_TIME, async {
            while said.recv().await.is_some_and(|said| said != Said::Waiting) {}
        })
        .await;
    }
    offer(port, &account).await?;
    log::info!("soloist: the sign-in was accepted");
    tokio::time::sleep(SETTLE_TIME).await;
    Ok(())
}

#[derive(Deserialize)]
struct Info {
    #[serde(rename = "authInfo", default)]
    auth_info: String,
}

#[derive(Deserialize)]
struct Answer {
    status: i64,
    #[serde(rename = "statusString", default)]
    text: String,
}

/// Asks Soloist which code it needs, gets that code and hands it over.
pub(super) async fn offer(port: u16, account: &Account) -> Result<()> {
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(REQUEST_TIMEOUT)
        .build()?;
    let address = format!("http://127.0.0.1:{port}/zc");
    let info = http
        .get(&address)
        .query(&[("action", "getInfo"), ("version", VERSION)])
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    let info: Info = serde_json::from_slice(&info).context("could not read Soloist's answer")?;
    let wanted = AuthInfo::parse_from_bytes(&STANDARD.decode(info.auth_info)?)?;
    let bound = wanted
        .kind
        .into_option()
        .and_then(|kind| kind.bound_code.into_option())
        .context("Soloist asks for another kind of sign-in")?;
    let code = (account.code)(CodeRequest {
        client_id: wanted.client_id,
        code_challenge: bound.code_challenge,
        key_thumbprint: bound.key_thumbprint,
    })
    .await?;
    let token = AuthToken {
        auth_info_id: wanted.id,
        bound_code: Some(BoundCode {
            value: code,
            ..BoundCode::default()
        })
        .into(),
        ..AuthToken::default()
    };
    let blob = STANDARD.encode(token.write_to_bytes()?);
    let answer = http
        .post(&address)
        .form(&[
            ("action", "addUser"),
            ("userName", &account.name),
            ("blob", &blob),
            ("tokenType", "auth_token"),
            ("version", VERSION),
        ])
        .send()
        .await?
        .bytes()
        .await?;
    let answer: Answer =
        serde_json::from_slice(&answer).context("could not read Soloist's answer")?;
    ensure!(
        answer.status == ACCEPTED,
        "Soloist refused the sign-in: {} {}",
        answer.status,
        answer.text
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::TcpListener,
    };

    use super::*;
    use crate::proto::soloist_sign_in::{AuthKind, BoundCodeInfo};

    #[test]
    fn the_port_and_a_missing_sign_in_are_read_from_the_log() {
        let port = "09:59:09.038 I Started ZeroConf service on port 44189 path /zc";
        assert_eq!(read(port), Some(Said::Port(44189)));
        let waiting = "I waiting for login \u{2014} connect to \"Windence\" from your Spotify app";
        assert_eq!(read(waiting), Some(Said::Waiting));
        assert_eq!(read("I zeroconf: received addUser"), None);
    }

    /// Answers one request with `body` and returns what was asked.
    async fn answer(listener: &TcpListener, body: String) -> String {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        loop {
            let mut part = [0; 4096];
            let read = stream.read(&mut part).await.unwrap();
            request.extend_from_slice(&part[..read]);
            let text = String::from_utf8_lossy(&request).to_lowercase();
            let Some((head, sent)) = text.split_once("\r\n\r\n") else {
                continue;
            };
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .map_or(0, |length| length.parse().unwrap());
            if sent.len() >= length {
                break;
            }
        }
        let length = body.len();
        let head = format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {length}");
        stream
            .write_all(format!("{head}\r\n\r\n{body}").as_bytes())
            .await
            .unwrap();
        String::from_utf8(request).unwrap()
    }

    async fn offered(status: i64) -> (Result<()>, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let wanted = AuthInfo {
            id: "request-1".into(),
            client_id: "device-client".into(),
            kind: Some(AuthKind {
                bound_code: Some(BoundCodeInfo {
                    key_thumbprint: "thumbprint".into(),
                    code_challenge: "challenge".into(),
                    ..BoundCodeInfo::default()
                })
                .into(),
                ..AuthKind::default()
            })
            .into(),
            ..AuthInfo::default()
        };
        let info = serde_json::json!({
            "status": 101,
            "authInfo": STANDARD.encode(wanted.write_to_bytes().unwrap()),
        });
        let device = tokio::spawn(async move {
            answer(&listener, info.to_string()).await;
            let result = serde_json::json!({"status": status, "statusString": "said"});
            answer(&listener, result.to_string()).await
        });
        let asked = Arc::new(Mutex::new(Vec::new()));
        let requests = asked.clone();
        let account = Account {
            name: "listener".into(),
            code: Arc::new(move |request: CodeRequest| {
                requests.lock().unwrap().push([
                    request.client_id,
                    request.code_challenge,
                    request.key_thumbprint,
                ]);
                Box::pin(async { Ok("code-1".to_owned()) })
            }),
        };
        let result = offer(port, &account).await;
        assert_eq!(
            *asked.lock().unwrap(),
            [["device-client", "challenge", "thumbprint"]]
        );
        (result, device.await.unwrap())
    }

    #[tokio::test]
    async fn soloist_gets_the_code_it_asked_for() {
        let (result, request) = offered(ACCEPTED).await;
        result.unwrap();
        let (_, form) = request.split_once("\r\n\r\n").unwrap();
        let form: std::collections::HashMap<_, _> = url::form_urlencoded::parse(form.as_bytes())
            .into_owned()
            .collect();
        assert_eq!(form["action"], "addUser");
        assert_eq!(form["userName"], "listener");
        assert_eq!(form["tokenType"], "auth_token");
        let blob = STANDARD.decode(&form["blob"]).unwrap();
        let token = AuthToken::parse_from_bytes(&blob).unwrap();
        assert_eq!(token.auth_info_id, "request-1");
        assert_eq!(token.bound_code.value, "code-1");
    }

    #[tokio::test]
    async fn a_refused_sign_in_is_an_error() {
        assert!(offered(202).await.0.is_err());
    }
}
