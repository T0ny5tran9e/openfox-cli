//! Loopback tests for `ticket::fetch_linked_issues` (task 8):
//! extraction -> forge fetch -> warn-and-continue -> budget fit.
//! Hermetic: local stub only, no network, no real token.

use openfox_forge::RepoRef;
use openfox_forge::github::GithubForge;
use openfox_forge::ticket::{MAX_TICKET_CHARACTERS, extract_ticket_numbers, fetch_linked_issues};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_stub(responses: Vec<String>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        for resp in responses {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 65536];
            let mut read = 0usize;
            loop {
                let Ok(n) = socket.read(&mut buf[read..]).await else {
                    break;
                };
                if n == 0 || read >= buf.len() {
                    break;
                }
                read += n;
                if buf[..read].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let _ = socket.write_all(resp.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    format!("http://{addr}")
}

fn json_response(status: u16, body: &str) -> String {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        _ => "OK",
    };
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
}

fn repo() -> RepoRef {
    RepoRef {
        owner: "o".to_owned(),
        name: "r".to_owned(),
    }
}

#[tokio::test]
async fn ticket_fetch_linked_issues_happy_path() {
    let body = r#"{"number":7,"title":"Spec seven","body":"criterion text","state":"open"}"#;
    let base = spawn_stub(vec![json_response(200, body)]).await;
    let forge = GithubForge::new("tok", base).unwrap();
    let out = fetch_linked_issues(&forge, &repo(), "feature/7-x", "", "").await;
    assert!(out.warnings.is_empty(), "warnings: {:?}", out.warnings);
    assert_eq!(out.issues.len(), 1);
    assert_eq!(out.issues[0].number, 7);
    assert_eq!(out.issues[0].title, "Spec seven");
    assert_eq!(out.issues[0].body, "criterion text");
}

#[tokio::test]
async fn ticket_fetch_404_warns_and_continues() {
    // Two references: first 404s, second resolves.
    let ok = r#"{"number":2,"title":"Second","body":"b","state":"open"}"#;
    let base = spawn_stub(vec![
        json_response(404, r#"{"message":"Not Found"}"#),
        json_response(200, ok),
    ])
    .await;
    let forge = GithubForge::new("tok", base).unwrap();
    let out = fetch_linked_issues(&forge, &repo(), "", "closes #1 closes #2", "").await;
    assert_eq!(out.issues.len(), 1, "second issue still fetched");
    assert_eq!(out.issues[0].number, 2);
    assert_eq!(out.warnings.len(), 1);
    assert!(
        out.warnings[0].contains("#1"),
        "warning: {}",
        out.warnings[0]
    );
    assert!(
        out.warnings[0].contains("404"),
        "warning: {}",
        out.warnings[0]
    );
}

#[tokio::test]
async fn ticket_fetch_all_404_is_warning_only() {
    let base = spawn_stub(vec![json_response(404, r#"{"message":"Not Found"}"#)]).await;
    let forge = GithubForge::new("tok", base).unwrap();
    let out = fetch_linked_issues(&forge, &repo(), "", "closes #3", "").await;
    assert!(out.issues.is_empty());
    assert_eq!(out.warnings.len(), 1);
    assert!(out.warnings[0].contains("404"));
}

#[tokio::test]
async fn ticket_fetch_fits_total_budget() {
    // Two issues whose combined title+body exceeds the total budget:
    // the binary-search prefix keeps the first, warns about the drop.
    let big_a = "a".repeat(MAX_TICKET_CHARACTERS - 10);
    let big_b = "b".repeat(MAX_TICKET_CHARACTERS - 10);
    let resp_a = format!(r#"{{"number":1,"title":"A","body":"{big_a}","state":"open"}}"#);
    let resp_b = format!(r#"{{"number":2,"title":"B","body":"{big_b}","state":"open"}}"#);
    let base = spawn_stub(vec![
        json_response(200, &resp_a),
        json_response(200, &resp_b),
    ])
    .await;
    let forge = GithubForge::new("tok", base).unwrap();
    let out = fetch_linked_issues(&forge, &repo(), "", "closes #1 closes #2", "").await;
    assert_eq!(out.issues.len(), 1, "prefix fit keeps one issue");
    assert_eq!(out.issues[0].number, 1);
    assert!(
        out.warnings.iter().any(|w| w.contains("budget")),
        "budget warning expected: {:?}",
        out.warnings
    );
}

#[test]
fn ticket_extraction_matches_pure_entrypoint() {
    // The fetch helper must use the same extraction as the pure port.
    assert_eq!(
        extract_ticket_numbers("release/2026-11-15", "closes #4", ""),
        vec![4]
    );
}
