use std::sync::{Arc, Mutex};

use openfox_forge::anchor::{
    AnchorRequest, AnchorResult, map_anchor, map_line_to_position,
    map_line_to_position_with_content, normalize_for_compare, render_demoted_section,
};
use openfox_forge::github::GithubForge;
use openfox_forge::{
    CommentSide, ExistingComment, Forge, ForgeError, ForgeReview, Issue, MarkerHit, PrFile, PrMeta,
    RepoRef, ReviewComment, ReviewEvent, ReviewThread, SubmittedReview, UpsertedComment,
};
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
            // read headers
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
                    let l = l.to_ascii_lowercase();
                    l.strip_prefix("content-length:")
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
        409 => "Conflict",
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

#[test]
fn trait_completeness_mock_compile() {
    // If any method is removed from Forge, this impl fails to compile.
    struct MockForge;
    impl Forge for MockForge {
        async fn get_pr_meta(&self, _repo: &RepoRef, _n: u64) -> Result<PrMeta, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn get_pr_diff(&self, _repo: &RepoRef, _n: u64) -> Result<String, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn list_pr_files(&self, _repo: &RepoRef, _n: u64) -> Result<Vec<PrFile>, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn fetch_issue(&self, _repo: &RepoRef, _n: u64) -> Result<Issue, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn search_code(&self, _repo: &RepoRef, _q: &str) -> Result<Vec<String>, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn upsert_summary_comment(
            &self,
            _repo: &RepoRef,
            _n: u64,
            _marker: &str,
            _body: &str,
        ) -> Result<UpsertedComment, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn submit_review(
            &self,
            _repo: &RepoRef,
            _n: u64,
            _review: &ForgeReview,
        ) -> Result<SubmittedReview, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn list_comments(
            &self,
            _repo: &RepoRef,
            _n: u64,
        ) -> Result<Vec<ExistingComment>, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn read_marker(
            &self,
            _repo: &RepoRef,
            _n: u64,
            _marker: &str,
        ) -> Result<Option<MarkerHit>, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn list_threads(
            &self,
            _repo: &RepoRef,
            _n: u64,
        ) -> Result<Vec<ReviewThread>, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn resolve_thread(&self, _repo: &RepoRef, _id: &str) -> Result<(), ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn get_default_branch(&self, _repo: &RepoRef) -> Result<String, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
        async fn get_file_content(
            &self,
            _repo: &RepoRef,
            _path: &str,
            _git_ref: &str,
        ) -> Result<String, ForgeError> {
            Err(ForgeError::Unsupported("mock".into()))
        }
    }

    fn assert_forge<T: Forge>() {}
    assert_forge::<MockForge>();
}

#[test]
fn anchor_golden_normalize_for_compare() {
    // recorded from aryanbrite normalizeForCompare
    assert_eq!(normalize_for_compare("  Foo   BAR  baz  "), "foo bar baz");
    assert_eq!(normalize_for_compare("\tA\t\tB\n"), "a b");
}

#[test]
fn anchor_golden_map_line_to_position_right_side() {
    let patch1 = "@@ -1,3 +1,4 @@\n line1\n line2\n+added\n line3\n";
    let patch2 =
        "@@ -10,3 +10,3 @@\n context\n-old\n+new\n context2\n@@ -30,2 +30,3 @@\n a\n+b\n c\n";

    // Recorded from TS mapLineToPosition (right-side/new-line semantics).
    assert_eq!(map_line_to_position(patch1, 3, CommentSide::Right), Some(3)); // simple_add
    assert_eq!(map_line_to_position(patch1, 1, CommentSide::Right), Some(1)); // context_line
    assert_eq!(map_line_to_position(patch1, 4, CommentSide::Right), Some(4)); // line_after_add
    assert_eq!(map_line_to_position(patch1, 99, CommentSide::Right), None); // not_in_diff
    assert_eq!(
        map_line_to_position(patch2, 11, CommentSide::Right),
        Some(3)
    ); // deleted_line_new_side
    assert_eq!(map_line_to_position("", 1, CommentSide::Right), None); // empty
    assert_eq!(
        map_line_to_position(patch2, 31, CommentSide::Right),
        Some(6)
    ); // multi_hunk_second
}

#[test]
fn anchor_golden_content_verified_right_side() {
    let patch1 = "@@ -1,3 +1,4 @@\n line1\n line2\n+added\n line3\n";
    let file1 = "line1\nline2\nadded\nline3\n";
    // Recorded from TS mapLineToPositionWithContent.
    assert_eq!(
        map_line_to_position_with_content(patch1, 3, CommentSide::Right, Some(file1)),
        Some(3)
    ); // content_exact
    assert_eq!(
        map_line_to_position_with_content(
            patch1,
            2,
            CommentSide::Right,
            Some("line1\nTOTALLY DIFFERENT\nadded\nline3\n")
        ),
        Some(2)
    ); // content mismatch but same newLine => best-effort position
    assert_eq!(
        map_line_to_position_with_content(patch1, 3, CommentSide::Right, None),
        Some(3)
    ); // no file content fallback
}

#[test]
fn anchor_golden_more_cases() {
    let patch_del = "@@ -5,3 +5,2 @@\n keep\n-removed\n keep2\n";
    assert_eq!(
        map_line_to_position(patch_del, 5, CommentSide::Right),
        Some(1)
    );
    assert_eq!(
        map_line_to_position(patch_del, 6, CommentSide::Right),
        Some(3)
    );
    assert_eq!(map_line_to_position(patch_del, 7, CommentSide::Right), None);

    let patch3 = "@@ -1,3 +1,3 @@\n alpha\n-beta\n+beta changed\n gamma\n";
    let file3 = "alpha\nbeta changed\ngamma\n";
    assert_eq!(
        map_line_to_position_with_content(patch3, 2, CommentSide::Right, Some(file3)),
        Some(3)
    );

    let patch_no_nl = "@@ -1,2 +1,2 @@\n a\n-b\n+c\n\\ No newline at end of file\n";
    assert_eq!(
        map_line_to_position(patch_no_nl, 2, CommentSide::Right),
        Some(3)
    );
    assert_eq!(
        map_line_to_position(patch_no_nl, 99, CommentSide::Right),
        None
    );
}

#[test]
fn anchor_left_side_deleted_line_is_commentable() {
    let patch = "@@ -10,3 +10,2 @@\n context\n-removed\n context2\n";
    // left side old line 10 is context (commentable), 11 is deletion (commentable), 12 context.
    assert_eq!(map_line_to_position(patch, 10, CommentSide::Left), Some(1));
    assert_eq!(map_line_to_position(patch, 11, CommentSide::Left), Some(2));
    assert_eq!(map_line_to_position(patch, 12, CommentSide::Left), Some(3));
    // right side: 10 context, 11 context2 (old 11 removed so new skips)
    assert_eq!(map_line_to_position(patch, 10, CommentSide::Right), Some(1));
    assert_eq!(map_line_to_position(patch, 11, CommentSide::Right), Some(3));
}

#[test]
fn anchor_maps_or_demotes() {
    let patch = "@@ -1,2 +1,3 @@\n line1\n+added\n line2\n";
    let ok = map_anchor(
        patch,
        &AnchorRequest {
            path: "src/lib.rs".into(),
            line: 2,
            side: Some(CommentSide::Right),
            start_line: None,
            start_side: None,
            body: "note".into(),
            file_content: None,
        },
    );
    match ok {
        AnchorResult::Mapped(c) => {
            assert_eq!(c.path, "src/lib.rs");
            assert_eq!(c.line, 2);
            assert_eq!(c.side, CommentSide::Right);
            assert_eq!(c.body, "note");
        }
        AnchorResult::Demoted(d) => panic!("expected mapped, got {d:?}"),
    }

    let missing_side = map_anchor(
        patch,
        &AnchorRequest {
            path: "src/lib.rs".into(),
            line: 2,
            side: None,
            start_line: None,
            start_side: None,
            body: "note".into(),
            file_content: None,
        },
    );
    match missing_side {
        AnchorResult::Demoted(d) => assert_eq!(d.reason, "missing_side"),
        AnchorResult::Mapped(_) => panic!("expected demoted"),
    }

    let outside = map_anchor(
        patch,
        &AnchorRequest {
            path: "src/lib.rs".into(),
            line: 99,
            side: Some(CommentSide::Right),
            start_line: None,
            start_side: None,
            body: "note".into(),
            file_content: None,
        },
    );
    match outside {
        AnchorResult::Demoted(d) => {
            assert_eq!(d.reason, "line_not_commentable");
            assert_eq!(d.line, 99);
        }
        AnchorResult::Mapped(_) => panic!("expected demoted"),
    }
}

#[test]
fn demoted_section_renders_exact_heading() {
    let patch = "@@ -1,1 +1,2 @@\n line1\n+line2\n";
    let reqs = vec![
        AnchorRequest {
            path: "a.rs".into(),
            line: 2,
            side: Some(CommentSide::Right),
            start_line: None,
            start_side: None,
            body: "ok".into(),
            file_content: None,
        },
        AnchorRequest {
            path: "b.rs".into(),
            line: 500,
            side: Some(CommentSide::Right),
            start_line: None,
            start_side: None,
            body: "bad".into(),
            file_content: None,
        },
    ];
    let mut mapped = Vec::new();
    let mut demoted = Vec::new();
    for r in &reqs {
        match map_anchor(patch, r) {
            AnchorResult::Mapped(c) => mapped.push(c),
            AnchorResult::Demoted(d) => demoted.push(d),
        }
    }
    assert_eq!(mapped.len(), 1);
    assert_eq!(demoted.len(), 1);
    let section = render_demoted_section(&demoted);
    assert!(section.contains("### Inline comments (could not be placed directly)"));
    assert!(section.contains("b.rs#L500"));
    assert!(section.contains("line_not_commentable"));
    assert!(section.contains("bad"));
}

#[tokio::test]
async fn github_submit_review_posts_bulk_review() {
    // 1) get_pr_meta (stale check) 2) POST review
    let pr_json = r#"{"number":7,"html_url":"https://x/pull/7","state":"open","base":{"sha":"base1"},"head":{"sha":"head1"}}"#;
    let review_json = r#"{"id":55,"html_url":"https://x/review/55"}"#;
    let (base, cap) = spawn_stub(vec![
        json_response(200, pr_json),
        json_response(200, review_json),
    ])
    .await;
    let forge = GithubForge::new("tok", base).unwrap();
    let review = ForgeReview {
        commit_id: "head1".to_owned(),
        body: "## Summary\nok".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![ReviewComment {
            path: "src/lib.rs".to_owned(),
            body: "fix this".to_owned(),
            line: 10,
            side: CommentSide::Right,
            start_line: None,
            start_side: None,
        }],
    };
    let out = forge.submit_review(&repo(), 7, &review).await.unwrap();
    assert_eq!(out.id, 55);
    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].method, "GET");
    assert!(reqs[0].path.contains("/pulls/7"));
    assert_eq!(reqs[1].method, "POST");
    assert!(reqs[1].path.ends_with("/repos/o/r/pulls/7/reviews"));
    let payload: serde_json::Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert_eq!(payload["commit_id"], "head1");
    assert_eq!(payload["event"], "COMMENT");
    assert_eq!(payload["comments"][0]["path"], "src/lib.rs");
    assert_eq!(payload["comments"][0]["line"], 10);
    assert_eq!(payload["comments"][0]["side"], "RIGHT");
    assert!(payload["comments"][0].get("position").is_none());
    // no PENDING ever
    assert_ne!(payload["event"], "PENDING");
}

#[tokio::test]
async fn github_submit_review_rejects_stale_head_no_post() {
    let pr_json = r#"{"number":7,"html_url":"https://x/pull/7","state":"open","base":{"sha":"base1"},"head":{"sha":"actual_head"}}"#;
    let (base, cap) = spawn_stub(vec![json_response(200, pr_json)]).await;
    let forge = GithubForge::new("tok", base).unwrap();
    let review = ForgeReview {
        commit_id: "expected_head".to_owned(),
        body: "body".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![],
    };
    let err = forge.submit_review(&repo(), 7, &review).await.unwrap_err();
    match err {
        ForgeError::StaleHead { expected, actual } => {
            assert_eq!(expected, "expected_head");
            assert_eq!(actual, "actual_head");
        }
        other => panic!("expected StaleHead, got {other:?}"),
    }
    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1, "only the PR meta GET should happen");
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(
        err_exit(&ForgeError::StaleHead {
            expected: "e".into(),
            actual: "a".into()
        }),
        8
    );
}

fn err_exit(e: &ForgeError) -> u8 {
    e.exit_code()
}

#[tokio::test]
async fn github_upsert_summary_comment_creates_then_updates() {
    // first: list comments -> empty; then POST
    let empty = "[]";
    let created = r#"{"id":10,"html_url":"https://x/c/10","body":"<!-- openfox:review -->\nhi","author_association":"OWNER","user":{"type":"User"}}"#;
    let (base, cap) =
        spawn_stub(vec![json_response(200, empty), json_response(201, created)]).await;
    let forge = GithubForge::new("tok", base).unwrap();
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
    assert_eq!(out.id, 10);
    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs[1].method, "POST");
    assert!(reqs[1].path.contains("/issues/7/comments"));

    // update case: list returns existing marker by bot
    let list = r#"[{"id":10,"html_url":"https://x/c/10","body":"<!-- openfox:review -->\nold","author_association":"NONE","user":{"type":"Bot"}}]"#;
    let updated = r#"{"id":10,"html_url":"https://x/c/10","body":"new"}"#;
    let (base2, cap2) =
        spawn_stub(vec![json_response(200, list), json_response(200, updated)]).await;
    let forge2 = GithubForge::new("tok", base2).unwrap();
    let out2 = forge2
        .upsert_summary_comment(
            &repo(),
            7,
            "<!-- openfox:review -->",
            "<!-- openfox:review -->\nnew",
        )
        .await
        .unwrap();
    assert!(!out2.created);
    let reqs2 = cap2.lock().unwrap().clone();
    assert_eq!(reqs2[1].method, "PATCH");
    assert!(reqs2[1].path.contains("/issues/comments/10"));
}

#[tokio::test]
async fn github_read_marker_and_list_comments() {
    let list = r#"[{"id":10,"html_url":"https://x/c/10","body":"<!-- openfox:review -->\nhead_sha: abc123\nfingerprints: f1,f2","author_association":"MEMBER","user":{"type":"User"}}]"#;
    let (base, _cap) = spawn_stub(vec![json_response(200, list), json_response(200, list)]).await;
    let forge = GithubForge::new("tok", base).unwrap();
    let hit = forge
        .read_marker(&repo(), 7, "<!-- openfox:review -->")
        .await
        .unwrap()
        .expect("marker");
    assert_eq!(hit.comment_id, 10);
    assert_eq!(hit.head_sha.as_deref(), Some("abc123"));
    assert_eq!(hit.fingerprints, vec!["f1", "f2"]);

    let comments = forge.list_comments(&repo(), 7).await.unwrap();
    assert_eq!(comments.len(), 1);
    assert!(comments[0].bot_or_collaborator);
}

#[tokio::test]
async fn github_threads_unsupported() {
    let forge = GithubForge::new("tok", "http://127.0.0.1:9").unwrap();
    let e = forge.list_threads(&repo(), 1).await.unwrap_err();
    assert!(matches!(e, ForgeError::Unsupported(_)));
    let e2 = forge.resolve_thread(&repo(), "t1").await.unwrap_err();
    assert!(matches!(e2, ForgeError::Unsupported(_)));
}

#[tokio::test]
async fn github_fetch_issue() {
    let body = r#"{"number":42,"title":"Bug","body":"Steps","state":"open"}"#;
    let (base, _cap) = spawn_stub(vec![json_response(200, body)]).await;
    let forge = GithubForge::new("tok", base).unwrap();
    let issue = forge.fetch_issue(&repo(), 42).await.unwrap();
    assert_eq!(issue.number, 42);
    assert_eq!(issue.title, "Bug");
    assert_eq!(issue.body, "Steps");
}

use openfox_forge::gitea::GiteaForge;
use openfox_forge::gitlab::GitlabForge;

fn gitlab_repo() -> RepoRef {
    RepoRef {
        owner: "group".to_owned(),
        name: "proj".to_owned(),
    }
}

#[tokio::test]
async fn gitlab_submit_review_posts_draft_notes_then_bulk_publish() {
    // 1) GET MR (diff_refs) 2) POST draft note 3) POST bulk_publish
    let mr_json = r#"{"iid":7,"state":"opened","web_url":"https://gl.example/g/p/-/merge_requests/7","sha":"headsha","diff_refs":{"base_sha":"base111","head_sha":"head222","start_sha":"start333"}}"#;
    let draft1 = r#"{"id":101}"#;
    let publish = r#"[]"#;
    let (base, cap) = spawn_stub(vec![
        json_response(200, mr_json),
        json_response(201, draft1),
        json_response(200, publish),
    ])
    .await;
    let forge = GitlabForge::new("tok", base, false).unwrap();
    let review = ForgeReview {
        commit_id: "head222".to_owned(),
        body: "## Summary\nok".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![ReviewComment {
            path: "src/lib.rs".to_owned(),
            body: "fix this".to_owned(),
            line: 10,
            side: CommentSide::Right,
            start_line: None,
            start_side: None,
        }],
    };
    let out = forge
        .submit_review(&gitlab_repo(), 7, &review)
        .await
        .unwrap();
    assert_eq!(out.html_url, "https://gl.example/g/p/-/merge_requests/7");

    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3, "MR fetch + 1 draft + 1 bulk_publish");
    assert_eq!(reqs[0].method, "GET");
    assert!(
        reqs[0]
            .path
            .contains("/projects/group%2Fproj/merge_requests/7")
    );

    // Draft note carries exact diff_refs SHAs from MR response.
    assert_eq!(reqs[1].method, "POST");
    assert!(
        reqs[1]
            .path
            .ends_with("/projects/group%2Fproj/merge_requests/7/draft_notes")
    );
    let draft_payload: serde_json::Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert_eq!(draft_payload["note"], "fix this");
    assert_eq!(draft_payload["position"]["base_sha"], "base111");
    assert_eq!(draft_payload["position"]["head_sha"], "head222");
    assert_eq!(draft_payload["position"]["start_sha"], "start333");
    assert_eq!(draft_payload["position"]["position_type"], "text");
    assert_eq!(draft_payload["position"]["new_path"], "src/lib.rs");
    assert_eq!(draft_payload["position"]["old_path"], "src/lib.rs");
    assert_eq!(draft_payload["position"]["new_line"], 10);
    assert!(draft_payload["position"]["old_line"].is_null());

    // Exact publish path, NO action param.
    assert_eq!(reqs[2].method, "POST");
    assert_eq!(
        reqs[2].path,
        "/api/v4/projects/group%2Fproj/merge_requests/7/draft_notes/bulk_publish"
    );
    let publish_payload: serde_json::Value = serde_json::from_str(&reqs[2].body).unwrap();
    assert!(publish_payload.get("action").is_none(), "no action param");
    assert_eq!(publish_payload["ids"][0], 101);
    assert_eq!(publish_payload["note"], "## Summary\nok");
}

#[tokio::test]
async fn gitlab_submit_review_missing_diff_refs_errors_with_zero_notes_posted() {
    // MR response has no diff_refs.
    let mr_json = r#"{"iid":7,"state":"opened","web_url":"https://gl.example/x","sha":"head222"}"#;
    let (base, cap) = spawn_stub(vec![json_response(200, mr_json)]).await;
    let forge = GitlabForge::new("tok", base, false).unwrap();
    let review = ForgeReview {
        commit_id: "head222".to_owned(),
        body: "body".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![ReviewComment {
            path: "src/lib.rs".to_owned(),
            body: "fix".to_owned(),
            line: 1,
            side: CommentSide::Right,
            start_line: None,
            start_side: None,
        }],
    };
    let err = forge
        .submit_review(&gitlab_repo(), 7, &review)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("diff_refs"), "error mentions diff_refs: {msg}");
    assert_eq!(err.exit_code(), 7);
    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1, "only MR GET; zero draft notes posted");
    assert_eq!(reqs[0].method, "GET");
}

#[tokio::test]
async fn gitlab_submit_review_stale_head_no_posts() {
    let mr_json = r#"{"iid":7,"state":"opened","web_url":"https://gl.example/x","diff_refs":{"base_sha":"b","head_sha":"actual","start_sha":"s"}}"#;
    let (base, cap) = spawn_stub(vec![json_response(200, mr_json)]).await;
    let forge = GitlabForge::new("tok", base, false).unwrap();
    let review = ForgeReview {
        commit_id: "expected".to_owned(),
        body: "body".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![],
    };
    let err = forge
        .submit_review(&gitlab_repo(), 7, &review)
        .await
        .unwrap_err();
    match err {
        ForgeError::StaleHead { expected, actual } => {
            assert_eq!(expected, "expected");
            assert_eq!(actual, "actual");
        }
        other => panic!("expected StaleHead, got {other:?}"),
    }
    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
}

#[tokio::test]
async fn gitlab_resolve_outdated_bot_threads_content_based() {
    // compare old..new shows src/lib.rs line 10 changed
    let compare_json = r#"{"diffs":[{"old_path":"src/lib.rs","new_path":"src/lib.rs","diff":"@@ -8,3 +8,3 @@\n ctx\n-old\n+new\n ctx2\n"}]}"#;
    // discussions: one bot-owned resolvable inline thread anchored at src/lib.rs line 9 (touched) and one at line 99 (not touched)
    let discussions_json = r#"[
      {"id":"disc-1","notes":[{"id":1,"body":"bot comment","system":false,"resolvable":true,"resolved":false,"author":{"bot":true,"username":"openfox"},"position":{"new_path":"src/lib.rs","old_path":"src/lib.rs","new_line":9,"old_line":null}}]},
      {"id":"disc-2","notes":[{"id":2,"body":"bot comment2","system":false,"resolvable":true,"resolved":false,"author":{"bot":true,"username":"openfox"},"position":{"new_path":"src/lib.rs","old_path":"src/lib.rs","new_line":99,"old_line":null}}]}
    ]"#;
    let resolve_ok = r#"{"id":"disc-1","notes":[]}"#;
    let (base, cap) = spawn_stub(vec![
        json_response(200, discussions_json),
        json_response(200, compare_json),
        json_response(200, resolve_ok),
    ])
    .await;
    let forge = GitlabForge::new("tok", base, false).unwrap();
    let resolved = forge
        .resolve_outdated_bot_threads(&gitlab_repo(), 7, "oldhead", "newhead")
        .await
        .unwrap();
    assert_eq!(resolved, 1, "only the touched-line thread resolved");
    let reqs = cap.lock().unwrap().clone();
    // GET discussions, GET compare, PUT resolve disc-1
    assert_eq!(reqs.len(), 3);
    assert!(reqs[0].path.contains("/discussions"));
    assert!(reqs[1].path.contains("/repository/compare"));
    assert!(reqs[1].path.contains("from=oldhead"));
    assert!(reqs[1].path.contains("to=newhead"));
    assert_eq!(reqs[2].method, "PUT");
    assert!(reqs[2].path.contains("/discussions/disc-1"));
    let payload: serde_json::Value = serde_json::from_str(&reqs[2].body).unwrap();
    assert_eq!(payload["resolved"], true);
}

fn gitea_repo() -> RepoRef {
    RepoRef {
        owner: "o".to_owned(),
        name: "r".to_owned(),
    }
}

#[tokio::test]
async fn gitea_submit_review_uses_position_mode_golden_positions() {
    // Fixture patch: added line at new-file line 2 is diff position 2.
    // @@ -1,3 +1,4 @@
    //  fn a() {}      (pos 1, new 1)
    // +fn b() {}      (pos 2, new 2)  <-- target
    //  fn c() {}      (pos 3, new 3)
    //  fn d() {}      (pos 4, new 4)
    let pr_json = r#"{"number":7,"state":"open","html_url":"https://gitea.example/o/r/pulls/7","head":{"sha":"head222"},"base":{"sha":"base111"}}"#;
    let files_json = r#"[{"filename":"src/lib.rs","patch":"@@ -1,3 +1,4 @@\n fn a() {}\n+fn b() {}\n fn c() {}\n fn d() {}\n"}]"#;
    let review_resp = r#"{"id":99,"html_url":"https://gitea.example/o/r/pulls/7#review-99"}"#;
    let (base, cap) = spawn_stub(vec![
        json_response(200, pr_json),
        json_response(200, files_json),
        json_response(200, review_resp),
    ])
    .await;
    let forge = GiteaForge::new("tok", base).unwrap();
    let review = ForgeReview {
        commit_id: "head222".to_owned(),
        body: "## Summary\nok".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![ReviewComment {
            path: "src/lib.rs".to_owned(),
            body: "fix this".to_owned(),
            line: 2,
            side: CommentSide::Right,
            start_line: None,
            start_side: None,
        }],
    };
    let out = forge
        .submit_review(&gitea_repo(), 7, &review)
        .await
        .unwrap();
    assert_eq!(out.id, 99);

    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3, "meta + files + create review");
    assert_eq!(reqs[0].method, "GET");
    assert!(reqs[0].path.contains("/api/v1/repos/o/r/pulls/7"));
    assert_eq!(reqs[1].method, "GET");
    assert!(reqs[1].path.contains("/api/v1/repos/o/r/pulls/7/files"));
    assert_eq!(reqs[2].method, "POST");
    assert_eq!(reqs[2].path, "/api/v1/repos/o/r/pulls/7/reviews");

    let payload: serde_json::Value = serde_json::from_str(&reqs[2].body).unwrap();
    assert_eq!(payload["commit_id"], "head222");
    assert_eq!(payload["event"], "COMMENT");
    assert_eq!(payload["body"], "## Summary\nok");
    let c = &payload["comments"][0];
    assert_eq!(c["path"], "src/lib.rs");
    assert_eq!(c["body"], "fix this");
    // Golden position: RIGHT-side line 2 in this patch is diff position 2.
    assert_eq!(c["new_position"], 2);
    assert_eq!(c["old_position"], 0);
    // Separate wire struct: never GitHub line/side fields.
    assert!(c.get("line").is_none(), "must not send GitHub line");
    assert!(c.get("side").is_none(), "must not send GitHub side");
    assert!(c.get("start_line").is_none());
    assert!(c.get("start_side").is_none());
    assert!(c.get("position").is_none());
}

#[tokio::test]
async fn gitea_submit_review_position_beyond_patch_end_demotes_to_summary() {
    let pr_json = r#"{"number":7,"state":"open","html_url":"https://gitea.example/o/r/pulls/7","head":{"sha":"head222"},"base":{"sha":"base111"}}"#;
    let files_json =
        r#"[{"filename":"src/lib.rs","patch":"@@ -1,1 +1,2 @@\n fn a() {}\n+fn b() {}\n"}]"#;
    let review_resp = r#"{"id":100,"html_url":"https://gitea.example/o/r/pulls/7#review-100"}"#;
    let (base, cap) = spawn_stub(vec![
        json_response(200, pr_json),
        json_response(200, files_json),
        json_response(200, review_resp),
    ])
    .await;
    let forge = GiteaForge::new("tok", base).unwrap();
    let review = ForgeReview {
        commit_id: "head222".to_owned(),
        body: "## Summary".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![ReviewComment {
            path: "src/lib.rs".to_owned(),
            body: "out of range".to_owned(),
            line: 999,
            side: CommentSide::Right,
            start_line: None,
            start_side: None,
        }],
    };
    let _out = forge
        .submit_review(&gitea_repo(), 7, &review)
        .await
        .unwrap();
    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3);
    let payload: serde_json::Value = serde_json::from_str(&reqs[2].body).unwrap();
    // Demoted: no inline comments posted.
    let comments = payload["comments"].as_array().unwrap();
    assert!(comments.is_empty(), "no inline calls for demoted finding");
    // Demoted to summary body.
    let body = payload["body"].as_str().unwrap();
    assert!(body.contains("could not be placed directly"), "{body}");
    assert!(body.contains("src/lib.rs#L999"));
    assert!(body.contains("line_not_commentable"));
}

#[tokio::test]
async fn gitea_upsert_summary_comment_patches_only_trusted_marker() {
    // Planted-marker test (mirrors openfox-github precedent): an untrusted
    // marker comment must NOT be patched; the trusted bot/admin marker is.
    let list = r#"[
      {"id":50,"body":"<!-- openfox:review -->\nplanted","html_url":"https://g/50","user":{"login":"random-user","is_admin":false}},
      {"id":51,"body":"<!-- openfox:review -->\nold","html_url":"https://g/51","user":{"login":"openfox-bot","is_admin":false}}
    ]"#;
    let updated = r#"{"id":51,"body":"new","html_url":"https://g/51"}"#;
    let (base, cap) = spawn_stub(vec![json_response(200, list), json_response(200, updated)]).await;
    let forge = GiteaForge::new("tok", base).unwrap();
    let out = forge
        .upsert_summary_comment(
            &gitea_repo(),
            7,
            "<!-- openfox:review -->",
            "<!-- openfox:review -->\nnew",
        )
        .await
        .unwrap();
    assert!(!out.created);
    assert_eq!(out.id, 51);
    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].method, "GET");
    assert!(reqs[0].path.contains("/api/v1/repos/o/r/issues/7/comments"));
    assert_eq!(reqs[1].method, "PATCH");
    assert!(
        reqs[1]
            .path
            .contains("/api/v1/repos/o/r/issues/comments/51"),
        "must patch trusted marker comment, not planted one: {}",
        reqs[1].path
    );
}

#[tokio::test]
async fn gitea_upsert_summary_comment_creates_when_only_planted_marker() {
    // Only an untrusted planted marker exists -> create new comment (no patch).
    let list = r#"[
      {"id":50,"body":"<!-- openfox:review -->\nplanted","html_url":"https://g/50","user":{"login":"random-user","is_admin":false}}
    ]"#;
    let created = r#"{"id":60,"body":"<!-- openfox:review -->\nnew","html_url":"https://g/60"}"#;
    let (base, cap) = spawn_stub(vec![json_response(200, list), json_response(201, created)]).await;
    let forge = GiteaForge::new("tok", base).unwrap();
    let out = forge
        .upsert_summary_comment(
            &gitea_repo(),
            7,
            "<!-- openfox:review -->",
            "<!-- openfox:review -->\nnew",
        )
        .await
        .unwrap();
    assert!(out.created);
    assert_eq!(out.id, 60);
    let reqs = cap.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].method, "POST");
    assert!(reqs[1].path.contains("/api/v1/repos/o/r/issues/7/comments"));
}

#[tokio::test]
async fn gitea_submit_review_left_side_golden_position() {
    // @@ -1,3 +1,2 @@
    //  keep1      (pos 1)
    // -removed    (pos 2, old line 2)  <-- LEFT target
    //  keep2      (pos 3)
    let pr_json = r#"{"number":7,"state":"open","html_url":"https://gitea.example/o/r/pulls/7","head":{"sha":"h"},"base":{"sha":"b"}}"#;
    let files_json =
        r#"[{"filename":"a.txt","patch":"@@ -1,3 +1,2 @@\n keep1\n-removed\n keep2\n"}]"#;
    let review_resp = r#"{"id":5}"#;
    let (base, cap) = spawn_stub(vec![
        json_response(200, pr_json),
        json_response(200, files_json),
        json_response(200, review_resp),
    ])
    .await;
    let forge = GiteaForge::new("tok", base).unwrap();
    let review = ForgeReview {
        commit_id: "h".to_owned(),
        body: "b".to_owned(),
        event: ReviewEvent::Comment,
        comments: vec![ReviewComment {
            path: "a.txt".to_owned(),
            body: "gone".to_owned(),
            line: 2,
            side: CommentSide::Left,
            start_line: None,
            start_side: None,
        }],
    };
    forge
        .submit_review(&gitea_repo(), 7, &review)
        .await
        .unwrap();
    let reqs = cap.lock().unwrap().clone();
    let payload: serde_json::Value = serde_json::from_str(&reqs[2].body).unwrap();
    let c = &payload["comments"][0];
    assert_eq!(c["old_position"], 2);
    assert_eq!(c["new_position"], 0);
}
