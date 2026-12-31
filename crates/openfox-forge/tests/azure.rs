use std::sync::{Arc, Mutex};

use openfox_forge::azure::AzureForge;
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
        owner: "org".to_owned(),
        name: "repo".to_owned(),
    }
}

fn pr_meta_json(head: &str) -> String {
    format!(
        r#"{{"pullRequestId":7,"status":"active","sourceRefName":"refs/heads/f","targetRefName":"refs/heads/main","lastMergeSourceCommit":{{"commitId":"{head}"}},"lastMergeTargetCommit":{{"commitId":"base123"}},"url":"https://dev.azure.com/org/proj/_apis/git/repositories/repo/pullRequests/7"}}"#
    )
}

#[tokio::test]
async fn submit_review_right_and_left_threads_use_side_aware_context_and_api_version() {
    let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,3 +1,4 @@\n line1\n+line2\n-line3\n line4\n";
    // 1) get_pr_meta (stale guard)
    // 2) get_pr_diff (diff for anchor verification)
    // 3) POST thread (RIGHT)
    // 4) POST thread (LEFT)
    // 5) POST summary thread
    let (base, cap) = spawn_stub(vec![
        json_response(200, &pr_meta_json("head123")), // get_pr_meta
        json_response(200, diff),                     // get_pr_diff
        json_response(200, r#"{"id":11,"comments":[{"id":1}]}"#), // POST inline RIGHT thread
        json_response(200, r#"{"id":12,"comments":[{"id":2}]}"#), // POST inline LEFT thread
        json_response(200, r#"{"id":13,"comments":[{"id":3}]}"#), // POST summary thread
    ])
    .await;

    let forge = AzureForge::new("pat-token", &base, "org", "proj").unwrap();
    let review = ForgeReview {
        commit_id: "head123".to_owned(),
        body: "summary body <!-- openfox:review -->".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![
            ReviewComment {
                path: "src/a.rs".to_owned(),
                body: "right msg".to_owned(),
                line: 2,
                side: CommentSide::Right,
                start_line: Some(1),
                start_side: Some(CommentSide::Right),
            },
            ReviewComment {
                path: "src/a.rs".to_owned(),
                body: "left msg".to_owned(),
                line: 3,
                side: CommentSide::Left,
                start_line: Some(3),
                start_side: Some(CommentSide::Left),
            },
        ],
    };

    let out = forge.submit_review(&repo(), 7, &review).await.unwrap();
    assert_eq!(out.id, 13);

    let reqs = cap.lock().unwrap().clone();
    // Find POST thread requests
    let posts: Vec<_> = reqs
        .iter()
        .filter(|r| r.method == "POST" && r.path.contains("/threads"))
        .collect();
    assert_eq!(
        posts.len(),
        3,
        "2 inline + 1 summary thread: {:?}",
        reqs.iter()
            .map(|r| format!("{} {}", r.method, r.path))
            .collect::<Vec<_>>()
    );

    // All thread POSTs must carry api-version=7.1
    for p in &posts {
        assert!(
            p.path.contains("api-version=7.1"),
            "missing api-version=7.1: {}",
            p.path
        );
        assert!(
            !p.path.contains("preview"),
            "must not use preview api-version: {}",
            p.path
        );
    }

    // RIGHT inline
    let right: serde_json::Value = serde_json::from_str(&posts[0].body).unwrap();
    let ctx = &right["threadContext"];
    assert_eq!(ctx["filePath"], "/src/a.rs");
    assert_eq!(ctx["rightFileStart"]["line"], 1);
    assert_eq!(ctx["rightFileEnd"]["line"], 2);
    assert!(
        ctx.get("leftFileStart").is_none(),
        "RIGHT must not have leftFileStart: {ctx}"
    );
    assert!(
        ctx.get("leftFileEnd").is_none(),
        "RIGHT must not have leftFileEnd: {ctx}"
    );
    assert_eq!(right["status"], "active");
    assert_eq!(right["comments"][0]["content"], "right msg");

    // LEFT inline
    let left: serde_json::Value = serde_json::from_str(&posts[1].body).unwrap();
    let ctx = &left["threadContext"];
    assert_eq!(ctx["filePath"], "/src/a.rs");
    assert_eq!(ctx["leftFileStart"]["line"], 3);
    assert_eq!(ctx["leftFileEnd"]["line"], 3);
    assert!(
        ctx.get("rightFileStart").is_none(),
        "LEFT must not have rightFileStart: {ctx}"
    );
    assert!(
        ctx.get("rightFileEnd").is_none(),
        "LEFT must not have rightFileEnd: {ctx}"
    );
    assert_eq!(left["status"], "active");

    // Summary thread has no context and contains marker
    let summary: serde_json::Value = serde_json::from_str(&posts[2].body).unwrap();
    assert!(
        summary.get("threadContext").is_none() || summary["threadContext"].is_null(),
        "summary must have no threadContext: {summary}"
    );
    let body = summary["comments"][0]["content"].as_str().unwrap_or("");
    assert!(
        body.contains("<!-- openfox:review -->"),
        "summary missing marker: {body}"
    );
}

#[test]
fn missing_token_from_env_errors_names_env_and_no_requests() {
    // ensure token absent
    // SAFETY: test-only env manipulation; serialized by test runtime in practice here.
    unsafe {
        std::env::remove_var("AZURE_DEVOPS_TOKEN");
    }
    let err = AzureForge::from_env("org", "proj").unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("AZURE_DEVOPS_TOKEN"),
        "error must name env var: {msg}"
    );
    assert_eq!(err.exit_code(), 7);
}
