use std::sync::{Arc, Mutex};

use openfox_forge::bitbucket::BitbucketForge;
use openfox_forge::{CommentSide, Forge, ForgeReview, RepoRef, ReviewComment, ReviewEvent};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
struct CapturedReq {
    method: String,
    path: String,
    body: String,
}

async fn spawn_stub(responses: Vec<String>) -> (String, Arc<Mutex<Vec<CapturedReq>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap2 = captured.clone();
    tokio::spawn(async move {
        for resp in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let mut read = 0usize;
            loop {
                let n = socket.read(&mut buf[read..]).await.unwrap();
                if n == 0 {
                    break;
                }
                read += n;
                if buf[..read].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
                if read >= buf.len() {
                    break;
                }
            }
            let req_text = String::from_utf8_lossy(&buf[..read]).to_string();
            let mut lines = req_text.lines();
            let first = lines.next().unwrap_or("");
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let content_len = req_text
                .lines()
                .find_map(|l| {
                    let low = l.to_ascii_lowercase();
                    low.strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                })
                .unwrap_or(0);
            let header_end = req_text.find("\r\n\r\n").map(|i| i + 4).unwrap_or(read);
            let mut body_bytes = req_text.as_bytes()[header_end..].to_vec();
            while body_bytes.len() < content_len {
                let mut tmp = vec![0u8; content_len - body_bytes.len()];
                let n = socket.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                body_bytes.extend_from_slice(&tmp[..n]);
            }
            let body = String::from_utf8_lossy(&body_bytes[..body_bytes.len().min(content_len)])
                .to_string();
            cap2.lock()
                .unwrap()
                .push(CapturedReq { method, path, body });
            let _ = socket.write_all(resp.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (format!("http://{addr}"), captured)
}

fn json_response(status: u16, body: &str) -> String {
    let reason = match status {
        200 => "OK",
        201 => "Created",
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
        owner: "ws".to_owned(),
        name: "repo".to_owned(),
    }
}

fn pr_meta_json(head: &str) -> String {
    format!(
        r#"{{"id":7,"state":"OPEN","source":{{"commit":{{"hash":"{head}"}}}},"destination":{{"commit":{{"hash":"base123"}}}},"links":{{"html":{{"href":"https://bitbucket.org/ws/repo/pull-requests/7"}}}}}}"#
    )
}

fn diffstat_one_file(path: &str) -> String {
    format!(r#"{{"values":[{{"new":{{"path":"{path}"}}}}],"next":null}}"#)
}
#[tokio::test]
async fn submit_review_right_multiline_payload_has_no_from() {
    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,4 @@\n line1\n+line2\n+line3\n line4\n";
    let (base, cap) = spawn_stub(vec![
        json_response(200, &pr_meta_json("head123")), // get_pr_meta (stale guard)
        json_response(200, &diffstat_one_file("src/a.rs")), // list_pr_files diffstat
        json_response(200, diff),                     // list_pr_files diff
        json_response(
            201,
            r#"{"id":101,"content":{"raw":"ok"},"links":{"html":{"href":"https://bb/1"}}}"#,
        ), // inline comment POST
        json_response(
            201,
            r#"{"id":102,"content":{"raw":"summary"},"links":{"html":{"href":"https://bb/2"}}}"#,
        ), // summary POST
    ])
    .await;

    let forge = BitbucketForge::new("tok", &base).unwrap();
    let review = ForgeReview {
        commit_id: "head123".to_owned(),
        body: "summary body".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![ReviewComment {
            path: "src/a.rs".to_owned(),
            body: "msg".to_owned(),
            line: 4,
            side: CommentSide::Right,
            start_line: Some(2),
            start_side: Some(CommentSide::Right),
        }],
    };

    let out = forge.submit_review(&repo(), 7, &review).await.unwrap();
    assert_eq!(out.id, 102);

    let reqs = cap.lock().unwrap().clone();
    // req0=get_pr_meta, req1=diffstat, req2=diff, req3=inline POST, req4=summary POST
    assert_eq!(reqs.len(), 5);
    assert_eq!(reqs[3].method, "POST");
    assert!(reqs[3].path.ends_with("/pullrequests/7/comments"));

    let v: serde_json::Value = serde_json::from_str(&reqs[3].body).unwrap();
    let inline = &v["inline"];
    assert_eq!(inline["path"], "src/a.rs");
    assert_eq!(inline["to"], 4);
    assert_eq!(inline["start_to"], 2);
    assert!(
        inline.get("from").is_none(),
        "RIGHT must not have from: {inline}"
    );
    assert!(
        inline.get("start_from").is_none(),
        "RIGHT must not have start_from: {inline}"
    );
    let keys: std::collections::BTreeSet<String> =
        inline.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        std::collections::BTreeSet::from(["path".into(), "start_to".into(), "to".into()]),
        "exact keys"
    );
}
#[tokio::test]
async fn submit_review_left_payload_has_no_to() {
    let diff = "diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -1,4 +1,2 @@\n line1\n-line2\n-line3\n line4\n";
    let (base, cap) = spawn_stub(vec![
        json_response(200, &pr_meta_json("head123")), // get_pr_meta
        json_response(200, &diffstat_one_file("src/b.rs")), // diffstat
        json_response(200, diff),                     // diff
        json_response(
            201,
            r#"{"id":201,"content":{"raw":"ok"},"links":{"html":{"href":"https://bb/1"}}}"#,
        ), // inline
        json_response(
            201,
            r#"{"id":202,"content":{"raw":"summary"},"links":{"html":{"href":"https://bb/2"}}}"#,
        ), // summary
    ])
    .await;

    let forge = BitbucketForge::new("tok", &base).unwrap();
    let review = ForgeReview {
        commit_id: "head123".to_owned(),
        body: "summary".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![ReviewComment {
            path: "src/b.rs".to_owned(),
            body: "left msg".to_owned(),
            line: 3,
            side: CommentSide::Left,
            start_line: Some(2),
            start_side: Some(CommentSide::Left),
        }],
    };

    forge.submit_review(&repo(), 7, &review).await.unwrap();
    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 5);
    let v: serde_json::Value = serde_json::from_str(&reqs[3].body).unwrap();
    let inline = &v["inline"];
    assert_eq!(inline["path"], "src/b.rs");
    assert_eq!(inline["from"], 3);
    assert_eq!(inline["start_from"], 2);
    assert!(
        inline.get("to").is_none(),
        "LEFT must not have to: {inline}"
    );
    assert!(
        inline.get("start_to").is_none(),
        "LEFT must not have start_to: {inline}"
    );
    let keys: std::collections::BTreeSet<String> =
        inline.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        std::collections::BTreeSet::from(["from".into(), "path".into(), "start_from".into()]),
        "exact keys"
    );
}
#[tokio::test]
async fn upsert_summary_comment_posts_general_comment_without_inline() {
    // no existing marker -> create (POST)
    let empty = r#"{"values":[],"next":null}"#;
    let created = r#"{"id":55,"content":{"raw":"x"},"links":{"html":{"href":"https://bb/c"}}}"#;
    let (base, cap) =
        spawn_stub(vec![json_response(200, empty), json_response(201, created)]).await;

    let forge = BitbucketForge::new("tok", &base).unwrap();
    let out = forge
        .upsert_summary_comment(
            &repo(),
            7,
            "<!-- openfox:review -->",
            "<!-- openfox:review -->\nhi",
        )
        .await
        .unwrap();
    assert!(out.created);
    assert_eq!(out.id, 55);

    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].method, "POST");
    assert!(reqs[1].path.contains("/pullrequests/7/comments"));
    let v: serde_json::Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert!(
        v.get("inline").is_none(),
        "general comment must not have inline: {v}"
    );
    assert_eq!(v["content"]["raw"], "<!-- openfox:review -->\nhi");
}
#[tokio::test]
async fn submit_review_anchor_outside_diff_demoted_zero_inline_calls() {
    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,3 @@\n line1\n+line2\n line3\n";
    let (base, cap) = spawn_stub(vec![
        json_response(200, &pr_meta_json("head123")), // get_pr_meta
        json_response(200, &diffstat_one_file("src/a.rs")), // diffstat
        json_response(200, diff),                     // diff
        json_response(
            201,
            r#"{"id":301,"content":{"raw":"summary"},"links":{"html":{"href":"https://bb/s"}}}"#,
        ), // summary only
    ])
    .await;

    let forge = BitbucketForge::new("tok", &base).unwrap();
    let review = ForgeReview {
        commit_id: "head123".to_owned(),
        body: "main summary".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![ReviewComment {
            path: "src/a.rs".to_owned(),
            body: "this is outside diff".to_owned(),
            line: 999,
            side: CommentSide::Right,
            start_line: None,
            start_side: None,
        }],
    };

    let out = forge.submit_review(&repo(), 7, &review).await.unwrap();
    assert_eq!(out.id, 301);

    let reqs = cap.lock().unwrap().clone();
    // Must be exactly 4 requests: meta, diffstat, diff, summary POST. ZERO inline calls.
    assert_eq!(reqs.len(), 4, "expected no inline POSTs, got: {reqs:?}");
    assert_eq!(reqs[0].method, "GET");
    assert!(reqs[0].path.contains("/pullrequests/7"));
    assert!(reqs[1].path.contains("/diffstat"));
    assert!(reqs[2].path.ends_with("/diff"));
    assert_eq!(reqs[3].method, "POST");
    assert!(reqs[3].path.ends_with("/pullrequests/7/comments"));

    let v: serde_json::Value = serde_json::from_str(&reqs[3].body).unwrap();
    assert!(
        v.get("inline").is_none(),
        "summary must be general comment: {v}"
    );
    let raw = v["content"]["raw"].as_str().unwrap();
    assert!(raw.contains("main summary"), "missing summary body: {raw}");
    assert!(
        raw.contains("this is outside diff"),
        "demoted comment missing: {raw}"
    );
    assert!(
        raw.contains("could not be placed directly"),
        "demoted section missing: {raw}"
    );
}
#[tokio::test]
async fn upsert_summary_comment_scans_pages_and_patches_marker_comment() {
    // Build stub with known base so page1.next points back to the stub.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let page1 = format!(
        r#"{{"values":[{{"id":1,"content":{{"raw":"nope"}},"user":{{"display_name":"human","type":"user"}},"links":{{"html":{{"href":"https://bb/1"}}}}}}],"next":"{base}/2.0/repositories/ws/repo/pullrequests/7/comments?pagelen=100&page=2"}}"#
    );
    let page2 = r#"{"values":[{"id":2,"content":{"raw":"<!-- openfox:review -->\nold"},"user":{"display_name":"openfox-bot[bot]","nickname":"openfox-bot[bot]","type":"user"},"links":{"html":{"href":"https://bb/2"}}}],"next":null}"#.to_string();
    let updated =
        r#"{"id":2,"content":{"raw":"new"},"links":{"html":{"href":"https://bb/2"}}}"#.to_string();
    let responses = vec![
        json_response(200, &page1),
        json_response(200, &page2),
        json_response(200, &updated),
    ];
    let captured: Arc<Mutex<Vec<CapturedReq>>> = Arc::new(Mutex::new(Vec::new()));
    let cap2 = captured.clone();
    tokio::spawn(async move {
        for resp in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let mut read = 0usize;
            loop {
                let n = socket.read(&mut buf[read..]).await.unwrap();
                if n == 0 {
                    break;
                }
                read += n;
                if buf[..read].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
                if read >= buf.len() {
                    break;
                }
            }
            let req_text = String::from_utf8_lossy(&buf[..read]).to_string();
            let mut lines = req_text.lines();
            let first = lines.next().unwrap_or("");
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let content_len = req_text
                .lines()
                .find_map(|l| {
                    let low = l.to_ascii_lowercase();
                    low.strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                })
                .unwrap_or(0);
            let header_end = req_text.find("\r\n\r\n").map(|i| i + 4).unwrap_or(read);
            let mut body_bytes = req_text.as_bytes()[header_end..].to_vec();
            while body_bytes.len() < content_len {
                let mut tmp = vec![0u8; content_len - body_bytes.len()];
                let n = socket.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                body_bytes.extend_from_slice(&tmp[..n]);
            }
            let body = String::from_utf8_lossy(&body_bytes[..body_bytes.len().min(content_len)])
                .to_string();
            cap2.lock()
                .unwrap()
                .push(CapturedReq { method, path, body });
            let _ = socket.write_all(resp.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let forge = BitbucketForge::new("tok", &base).unwrap();
    let out = forge
        .upsert_summary_comment(
            &repo(),
            7,
            "<!-- openfox:review -->",
            "<!-- openfox:review -->\nnew",
        )
        .await
        .unwrap();
    assert!(!out.created);
    assert_eq!(out.id, 2);

    let reqs = captured.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3);
    assert!(
        reqs[0].path.contains("pagelen=100"),
        "must paginate with pagelen: {}",
        reqs[0].path
    );
    assert_eq!(reqs[2].method, "PUT");
    assert!(reqs[2].path.contains("/comments/2"));
    let v: serde_json::Value = serde_json::from_str(&reqs[2].body).unwrap();
    assert!(v.get("inline").is_none());
}

#[test]
fn new_rejects_empty_token() {
    let err = BitbucketForge::new("   ", "https://api.bitbucket.org").unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("token") || msg.to_lowercase().contains("missing"),
        "got: {msg}"
    );
}

#[test]
fn debug_does_not_leak_token() {
    let forge = BitbucketForge::new("super-secret-token", "https://api.bitbucket.org").unwrap();
    let dbg = format!("{forge:?}");
    assert!(!dbg.contains("super-secret-token"), "token leaked: {dbg}");
    assert!(dbg.contains("***"));
}
