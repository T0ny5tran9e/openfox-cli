//! `serve`: loopback-only HTTP server over the `.openfox` store.
//!
//! Std-only (`TcpListener`, thread per connection, `Connection: close`
//! responses). Routes:
//! - `GET /` and `GET /runs/<scope_key>` — single-file HTML regenerated
//!   per request from the stored run + a freshly recomputed scope
//!   (diff + file contents), so working-tree scopes always reflect disk.
//! - `GET /api/runs/<scope_key>/segments` — the run-data JSON document.
//! - `GET /api/runs/<scope_key>/diff.patch` — `{patch, fileContents}`
//!   recomputed per request.
//! - `POST /api/runs/<scope_key>/viewer-state` — replace reviewer view
//!   state after validating every id against the stored run (400 on
//!   unknown ids).

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use openfox_schema::Review;
use openfox_store::{Store, StoredRun};

use crate::ServeArgs;
use crate::error::CliError;
use crate::show_cmd::{read_contents, resolve_from_triple, store_err};

struct Ctx {
    store: Store,
    repo: PathBuf,
    default_run: Option<String>,
}

fn json_response(status: u16, reason: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn text_response(status: u16, reason: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn html_response(html: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        html.len(),
        html
    )
    .into_bytes()
}

fn error_json(status: u16, reason: &str, message: &str) -> Vec<u8> {
    json_response(
        status,
        reason,
        &serde_json::json!({ "error": message }).to_string(),
    )
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Percent-encode one path segment (inverse of `percent_decode`): every
/// byte outside the RFC 3986 unreserved set becomes `%XX`, so a scope
/// key's colons print as `%3A` in startup URLs.
fn percent_encode_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Rebuild the Review IR for a stored run: the stored post-sanitize JSON
/// when present, else a synthesized document from the decomposed columns.
fn review_from_run(stored: &StoredRun) -> Review {
    if !stored.run.review_json.is_empty()
        && let Ok(review) = Review::parse(&stored.run.review_json)
    {
        return review;
    }
    let prologue = stored
        .run
        .prologue_json
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default();
    let findings = serde_json::from_str(&stored.run.findings_json).unwrap_or_default();
    let files = serde_json::from_str(&stored.run.files_json).unwrap_or_default();
    let segments = stored
        .segments
        .iter()
        .map(|c| {
            let hunk_refs = serde_json::from_str(&c.hunk_refs_json).unwrap_or_default();
            let key_changes = c
                .key_changes
                .iter()
                .map(|kc| {
                    let refs = parse_camel_line_refs(&kc.line_refs_json);
                    openfox_schema::KeyChange {
                        content: kc.content.clone(),
                        line_refs: refs,
                    }
                })
                .collect();
            openfox_schema::Segment {
                id: c.external_id.clone(),
                title: c.title.clone(),
                summary: c.summary.clone(),
                file_paths: c.file_paths.clone(),
                hunk_refs,
                key_changes,
                risk: match c.risk_level.as_deref() {
                    Some("low") => Some(openfox_schema::RiskLevel::Low),
                    Some("medium") => Some(openfox_schema::RiskLevel::Medium),
                    Some("high") => Some(openfox_schema::RiskLevel::High),
                    _ => None,
                },
                risk_reasons: c.risk_reasons.clone(),
                finding_ids: Vec::new(),
                clearance_note: c.clearance_note.clone(),
            }
        })
        .collect();
    Review {
        schema_version: openfox_schema::SCHEMA_VERSION.to_owned(),
        review_id: stored.run.scope.scope_key(),
        repository: openfox_schema::Repository {
            owner: String::new(),
            name: Path::new(&stored.run.repo_root)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("local")
                .to_owned(),
            id: 0,
        },
        pull_request: openfox_schema::PullRequest {
            number: 0,
            url: String::new(),
        },
        base_sha: stored.run.scope.base_sha.clone(),
        head_sha: stored.run.scope.head_sha.clone(),
        generated_at: stored.run.generated_at.clone(),
        summary: openfox_schema::Summary {
            title: format!("Review {}", stored.run.scope.scope_key()),
            prologue,
            risk_context: String::new(),
            requirement_coverage: Vec::new(),
        },
        segments,
        files,
        findings,
        quality: openfox_schema::QualityReport::default(),
        blast_radius: None,
        effort: None,
        cross_repo: None,
    }
}

#[derive(serde::Deserialize)]
struct CamelLineRef {
    #[serde(rename = "filePath")]
    file_path: String,
    side: String,
    #[serde(rename = "startLine")]
    start_line: u64,
    #[serde(rename = "endLine")]
    end_line: u64,
}

fn parse_camel_line_refs(json: &str) -> Vec<openfox_schema::LineRef> {
    let refs: Vec<CamelLineRef> = serde_json::from_str(json).unwrap_or_default();
    refs.into_iter()
        .map(|r| openfox_schema::LineRef {
            file_path: r.file_path,
            side: if r.side == "deletions" {
                openfox_schema::LineRefSide::Deletions
            } else {
                openfox_schema::LineRefSide::Additions
            },
            start_line: r.start_line,
            end_line: r.end_line,
        })
        .collect()
}

fn render_state(
    stored: &StoredRun,
    view: &openfox_store::ViewerState,
) -> openfox_render::RenderViewerState {
    let _ = stored;
    openfox_render::RenderViewerState {
        segment_ids: view.viewed_segment_ids.clone(),
        key_change_ids: view.checked_key_change_ids.clone(),
        file_paths: view.viewed_file_paths.clone(),
    }
}

/// Load a stored run + recompute its scope snapshot and contents.
fn load_live(
    ctx: &Ctx,
    scope_key: &str,
) -> Result<
    (
        StoredRun,
        Review,
        openfox_diff::ResolvedScope,
        std::collections::BTreeMap<String, openfox_render::FileContents>,
    ),
    String,
> {
    let stored = ctx
        .store
        .get_run(scope_key)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "run not found".to_owned())?;
    let scope = resolve_from_triple(&ctx.repo, &stored.run.scope).map_err(|e| e.to_string())?;
    let review = review_from_run(&stored);
    let contents = read_contents(&ctx.repo, &scope);
    Ok((stored, review, scope, contents))
}

fn handle(ctx: &Ctx, method: &str, raw_path: &str, body: &[u8]) -> Vec<u8> {
    let path = percent_decode(raw_path.split('?').next().unwrap_or(raw_path));
    let segments: Vec<&str> = path.split('/').collect();

    // GET / and /runs/<key> — single-file HTML, recomputed per request.
    if method == "GET" && (path == "/" || path.is_empty()) {
        let Some(key) = &ctx.default_run else {
            return error_json(404, "Not Found", "no run in store");
        };
        return serve_html(ctx, key);
    }
    if method == "GET" && segments.len() == 3 && segments[1] == "runs" {
        return serve_html(ctx, segments[2]);
    }
    if segments.len() == 5 && segments[1] == "api" && segments[2] == "runs" {
        let key = segments[3];
        match (method, segments[4]) {
            ("GET", "segments") => return serve_segments(ctx, key),
            ("GET", "diff.patch") => return serve_diff_patch(ctx, key),
            ("POST", "viewer-state") => return serve_viewer_state(ctx, key, body),
            _ => {}
        }
    }
    error_json(404, "Not Found", "route not found")
}

fn serve_html(ctx: &Ctx, scope_key: &str) -> Vec<u8> {
    match load_live(ctx, scope_key) {
        Ok((stored, review, scope, contents)) => {
            let view = ctx.store.get_viewer_state(scope_key).unwrap_or_default();
            let state = render_state(&stored, &view);
            let theme = match crate::config::theme_version(&ctx.repo) {
                Ok(theme) => theme,
                Err(err) => return error_json(500, "Internal Server Error", &err.to_string()),
            };
            match openfox_render::render_with_diff_and_contents(
                &review,
                Some(&scope.snapshot),
                Some(&contents),
                Some(&state),
                theme,
            ) {
                Ok(html) => html_response(&html),
                Err(e) => text_response(500, "Internal Server Error", &e.to_string()),
            }
        }
        Err(e) => error_json(500, "Internal Server Error", &e),
    }
}

fn serve_segments(ctx: &Ctx, scope_key: &str) -> Vec<u8> {
    match load_live(ctx, scope_key) {
        Ok((stored, review, scope, contents)) => {
            let view = ctx.store.get_viewer_state(scope_key).unwrap_or_default();
            let state = render_state(&stored, &view);
            match openfox_render::run_data_value(
                &review,
                Some(&scope.snapshot),
                Some(&contents),
                Some(&state),
            ) {
                Ok(value) => json_response(200, "OK", &value.to_string()),
                Err(e) => text_response(500, "Internal Server Error", &e.to_string()),
            }
        }
        Err(e) => error_json(500, "Internal Server Error", &e),
    }
}

fn serve_diff_patch(ctx: &Ctx, scope_key: &str) -> Vec<u8> {
    match load_live(ctx, scope_key) {
        Ok((_stored, _review, scope, contents)) => {
            let mut patch = String::new();
            for file in &scope.snapshot.files {
                patch.push_str(&openfox_render::patch_text_for_file(file));
            }
            let files_json: serde_json::Value = contents
                .iter()
                .map(|(path, c)| {
                    (
                        path.clone(),
                        serde_json::json!({
                            "oldContent": c.old,
                            "newContent": c.new,
                        }),
                    )
                })
                .collect::<serde_json::Map<_, _>>()
                .into();
            json_response(
                200,
                "OK",
                &serde_json::json!({ "patch": patch, "fileContents": files_json }).to_string(),
            )
        }
        Err(e) => error_json(500, "Internal Server Error", &e),
    }
}

fn serve_viewer_state(ctx: &Ctx, scope_key: &str, body: &[u8]) -> Vec<u8> {
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(body) else {
        return error_json(
            400,
            "Bad Request",
            "viewer-state body must be a JSON object",
        );
    };
    let Some(stored) = ctx.store.get_run(scope_key).unwrap_or(None) else {
        return error_json(404, "Not Found", "run not found");
    };
    let pick = |keys: &[&str]| -> Vec<String> {
        for key in keys {
            if let Some(arr) = payload.get(*key).and_then(|v| v.as_array()) {
                return arr
                    .iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect();
            }
        }
        Vec::new()
    };
    let checked = pick(&["checkedKeyChangeIds", "keyChangeIds"]);
    let viewed_segments = pick(&["viewedSegmentIds", "segmentIds"]);
    let viewed_files = pick(&["viewedFilePaths", "filePaths"]);

    let valid_kcs: BTreeSet<&str> = stored
        .segments
        .iter()
        .flat_map(|c| c.key_changes.iter().map(|kc| kc.external_id.as_str()))
        .collect();
    let valid_segments: BTreeSet<&str> = stored
        .segments
        .iter()
        .map(|c| c.external_id.as_str())
        .collect();
    if checked.iter().any(|id| !valid_kcs.contains(id.as_str()))
        || viewed_segments
            .iter()
            .any(|id| !valid_segments.contains(id.as_str()))
    {
        return error_json(400, "Bad Request", "unknown segment or key-change id");
    }
    let view = openfox_store::ViewerState {
        checked_key_change_ids: checked,
        viewed_segment_ids: viewed_segments,
        viewed_file_paths: viewed_files,
    };
    match ctx.store.set_viewer_state(scope_key, &view) {
        Ok(()) => json_response(200, "OK", "{\"ok\":true}"),
        Err(e) => error_json(500, "Internal Server Error", &e.to_string()),
    }
}

fn handle_connection(ctx: Arc<Ctx>, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let Ok(clone) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(clone);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_owned();
    let path = parts.next().unwrap_or("/").to_owned();
    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if line == "\r\n" || line == "\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(rest) = lower.strip_prefix("content-length:") {
                    content_length = rest.trim().parse().unwrap_or(0);
                }
            }
        }
    }
    let mut body = vec![0_u8; content_length];
    if content_length > 0 {
        let _ = reader.read_exact(&mut body);
    }
    let response = handle(&ctx, &method, &path, &body);
    let _ = stream.write_all(&response);
    let _ = stream.flush();
}

pub(crate) fn run_serve(args: &ServeArgs, json_mode: bool) -> Result<crate::CmdOutcome, CliError> {
    // Fail fast on an invalid [theme] config before binding; the
    // per-request re-read in serve_html still governs live edits.
    crate::config::theme_version(&args.repo)?;
    let store =
        Store::open(&args.repo.join(".openfox").join("openfox.sqlite")).map_err(store_err)?;
    let default_run = match &args.run {
        Some(key) => Some(key.clone()),
        None => {
            let mut latest: Option<(String, String)> = None;
            for key in store.list_scope_keys().map_err(store_err)? {
                if let Ok(Some(stored)) = store.get_run(&key) {
                    let generated = stored.run.generated_at.clone();
                    if latest.as_ref().is_none_or(|(_, g)| generated > *g) {
                        latest = Some((key, generated));
                    }
                }
            }
            latest.map(|(key, _)| key)
        }
    };
    let listener = TcpListener::bind(("127.0.0.1", args.port))
        .map_err(|e| CliError::General(format!("bind 127.0.0.1:{}: {e}", args.port)))?;
    let addr = listener
        .local_addr()
        .map_err(|e| CliError::General(e.to_string()))?;
    let url = format!("http://{addr}/");
    if json_mode {
        println!(
            "{}",
            serde_json::json!({ "status": "ok", "code": 0, "error": "success", "url": url })
        );
    } else {
        // Discoverability: ready-to-open URLs for the default (newest or
        // `--run`) run, so operators/agents need not fish the scope key
        // out of `show` stdout. One `println!` for all lines: consumers
        // that read only the first line and close stdout must not leave
        // the server panicking on a broken pipe mid-print.
        match &default_run {
            Some(key) => {
                let base = url.trim_end_matches('/');
                let encoded = percent_encode_segment(key);
                println!(
                    "{url}\nsegments: {base}/runs/{encoded}\napi segments: {base}/api/runs/{encoded}/segments"
                );
            }
            None => println!("{url}\nno runs stored yet (run `openfox show` first)"),
        }
        let _ = std::io::stdout().flush();
    }
    let ctx = Arc::new(Ctx {
        store,
        repo: args.repo.clone(),
        default_run,
    });
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let ctx = Arc::clone(&ctx);
                std::thread::spawn(move || handle_connection(ctx, stream));
            }
            Err(e) => return Err(CliError::General(format!("accept: {e}"))),
        }
    }
    Err(CliError::General("serve listener closed".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::percent_encode_segment;

    #[test]
    fn encodes_scope_key_colons_and_keeps_unreserved() {
        assert_eq!(
            percent_encode_segment("committed:aaa-bbb_1.2~x"),
            "committed%3Aaaa-bbb_1.2~x"
        );
        assert_eq!(percent_encode_segment(""), "");
    }
}
