//! Hermetic Surge lifecycle tests: a fake `surge` executable records its
//! argv to a marker file (token presence as a boolean only, never the
//! value) and succeeds/fails per baked-in scenario. No network, no real
//! Surge account, no real token.
// allow: SIZE_OK — single shared hermetic harness (fake surge + TempDir) for all lifecycle cases

use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use openfox_deploy::{
    DeployError, DeployProvider, DeploymentStatus, FileStore, PublishRequest, RegistryStore,
    SurgeProvider, domain_for, mint_label_hex,
};

const FAKE_TOKEN: &str = "fake-token-value-for-fake-surge-0123456789";
const NOW1: &str = "2026-12-14T10:00:00Z";
const NOW2: &str = "2026-12-14T11:00:00Z";

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("openfox-deploy-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy)]
enum FakeMode {
    Ok,
    Fail,
    Sentinel,
}

/// Write a fake `surge` script into `dir`; returns (script, marker).
/// The marker path and failure mode are baked into the script text so
/// parallel tests never share environment or files.
fn fake_surge(dir: &Path, mode: FakeMode) -> (PathBuf, PathBuf) {
    let marker = dir.join("surge-marker.txt");
    let script_path = dir.join("surge");
    let fail_lines = match mode {
        FakeMode::Ok => "exit 0",
        FakeMode::Fail => "echo 'surge boom' >&2\nexit 3",
        FakeMode::Sentinel => "echo \"leak ${SURGE_TOKEN:-}\" >&2\nexit 3",
    };
    let script = format!(
        "#!/bin/sh\n\
         marker='{marker}'\n\
         {{\n\
           for a in \"$@\"; do printf '[%s]' \"$a\"; done\n\
           printf '\\n'\n\
           if [ -n \"${{SURGE_TOKEN:-}}\" ]; then echo 'token_present=yes'; \
           else echo 'token_present=no'; fi\n\
         }} >> \"$marker\"\n\
         {fail_lines}\n",
        marker = marker.display(),
    );
    std::fs::write(&script_path, script).expect("write fake surge");
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake surge");
    (script_path, marker)
}

fn artifact(dir: &Path) -> PathBuf {
    let path = dir.join("index.html");
    std::fs::write(&path, "<html>review</html>").expect("write artifact");
    path
}

fn request(path: PathBuf, pr_number: u64) -> PublishRequest {
    PublishRequest {
        artifact_path: path,
        repository_id: 4242,
        pr_number,
        review_id: "review_test_1".to_owned(),
        head_sha: "a".repeat(40),
        now: NOW1.to_owned(),
    }
}

fn provider(dir: &Path, mode: FakeMode) -> (SurgeProvider<FileStore>, PathBuf, PathBuf) {
    let (exe, marker) = fake_surge(dir, mode);
    let registry = dir.join("registry.json");
    let provider =
        SurgeProvider::new(FileStore::new(registry), exe.clone()).with_token_override(FAKE_TOKEN);
    (provider, exe, marker)
}

fn marker_text(marker: &Path) -> String {
    std::fs::read_to_string(marker).unwrap_or_default()
}

fn is_hex32(label: &str) -> bool {
    label.len() == 32
        && label
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

#[tokio::test]
async fn qa_happy_mocked_surge_lifecycle_publish_registry_teardown_reteardown() {
    let dir = TempDir::new();
    let art = artifact(dir.path());
    let (provider, _exe, marker) = provider(dir.path(), FakeMode::Ok);

    let record = provider
        .publish(&request(art.clone(), 42))
        .await
        .expect("publish succeeds");
    assert_eq!(record.repository_id, 4242);
    assert_eq!(record.pr_number, 42);
    assert_eq!(record.review_id, "review_test_1");
    assert_eq!(record.head_sha, "a".repeat(40));
    assert_eq!(record.status, DeploymentStatus::Active);
    assert_eq!(record.created_at, NOW1);
    assert!(
        is_hex32(&record.deployment_id),
        "label: {}",
        record.deployment_id
    );
    assert_eq!(
        record.domain,
        domain_for(42, &record.deployment_id),
        "domain is pr-<n>-<label>.surge.sh"
    );

    let (records, _) = provider.store().load().await.expect("load registry");
    assert_eq!(records, vec![record.clone()], "registry holds the record");

    let text = marker_text(&marker);
    assert!(
        text.contains(&format!("[{}][{}]", art.display(), record.domain)),
        "publish argv recorded: {text}"
    );
    assert!(
        text.contains("token_present=yes"),
        "token env passed: {text}"
    );
    assert!(!text.contains(FAKE_TOKEN), "token value never in marker");

    provider
        .teardown(&record.identity(), NOW2)
        .await
        .expect("teardown succeeds");
    let text = marker_text(&marker);
    assert!(
        text.contains(&format!("[{}][teardown]", record.domain)),
        "canonical teardown argv: {text}"
    );

    // Idempotent: a second teardown is an Ok no-op and spawns nothing.
    provider
        .teardown(&record.identity(), NOW2)
        .await
        .expect("re-teardown is Ok no-op");
    let text = marker_text(&marker);
    assert_eq!(
        text.matches("[teardown]").count(),
        1,
        "spawned once: {text}"
    );

    let (records, _) = provider.store().load().await.expect("load registry");
    assert_eq!(records[0].status, DeploymentStatus::Cleaned);
    assert_eq!(records[0].updated_at, NOW2);
}

#[tokio::test]
async fn qa_failure_teardown_other_pr_deployment_refused_and_not_spawned() {
    let dir = TempDir::new();
    let (provider, _exe, marker) = provider(dir.path(), FakeMode::Ok);
    let record = provider
        .publish(&request(artifact(dir.path()), 42))
        .await
        .expect("publish");

    // Same deployment_id/domain, but claiming a different PR: foreign.
    let mut foreign = record.identity();
    foreign.pr_number = 99;
    let err = provider
        .teardown(&foreign, NOW2)
        .await
        .expect_err("foreign teardown refused");
    assert!(
        matches!(err, DeployError::ForeignDeployment { .. }),
        "{err:?}"
    );
    assert_eq!(err.exit_code(), 1);

    // Unknown deployment_id: refused as unknown.
    let mut unknown = record.identity();
    unknown.deployment_id = "0".repeat(32);
    let err = provider
        .teardown(&unknown, NOW2)
        .await
        .expect_err("unknown teardown refused");
    assert!(
        matches!(err, DeployError::UnknownDeployment { .. }),
        "{err:?}"
    );

    // Mismatched domain (e.g. inferred from a comment): refused.
    let mut mismatched = record.identity();
    mismatched.domain = "pr-42-deadbeef.surge.sh".to_owned();
    let err = provider
        .teardown(&mismatched, NOW2)
        .await
        .expect_err("domain mismatch refused");
    assert!(
        matches!(err, DeployError::ForeignDeployment { .. }),
        "{err:?}"
    );

    let text = marker_text(&marker);
    assert_eq!(
        text.matches("[teardown]").count(),
        0,
        "surge never spawned: {text}"
    );

    let (records, _) = provider.store().load().await.expect("load registry");
    assert_eq!(records[0].status, DeploymentStatus::Active, "untouched");
}

#[tokio::test]
async fn dry_run_mutates_nothing_and_prints_no_token() {
    let dir = TempDir::new();
    let art = artifact(dir.path());
    let (provider, _exe, marker) = provider(dir.path(), FakeMode::Ok);
    let registry_path = dir.path().join("registry.json");

    let plan = provider
        .dry_run(&request(art, 7))
        .expect("dry run computes a plan");
    assert!(
        plan.domain.starts_with("pr-7-"),
        "domain shape: {}",
        plan.domain
    );
    assert!(plan.domain.ends_with(".surge.sh"));
    assert!(is_hex32(&plan.deployment_id));
    let shown = plan.to_string();
    assert!(shown.contains(&plan.domain));
    assert!(!shown.contains(FAKE_TOKEN), "plan prints no token");

    assert!(!marker.exists(), "fake surge never spawned");
    assert!(!registry_path.exists(), "registry never written");
    let (records, _) = provider.store().load().await.expect("load");
    assert!(records.is_empty());
}

#[tokio::test]
async fn qa_failure_token_sentinel_absent_from_errors_and_registry() {
    let dir = TempDir::new();
    let secret = FAKE_TOKEN.to_owned();
    // Sentinel mode: the fake surge echoes $SURGE_TOKEN to stderr and
    // exits 3. The provider must redact that exact value from its error.
    let (provider, _exe, _marker) = provider(dir.path(), FakeMode::Sentinel);
    let provider = provider.with_token_override(secret.clone());

    let err = provider
        .publish(&request(artifact(dir.path()), 42))
        .await
        .expect_err("sentinel surge fails");
    let shown = format!("{err} {err:?}");
    assert!(
        !shown.contains(&secret),
        "token sentinel absent from error: {shown}"
    );
    assert!(matches!(err, DeployError::SurgeCommand { .. }), "{err:?}");

    let (records, _) = provider.store().load().await.expect("load registry");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, DeploymentStatus::Failed);
    let serialized = serde_json::to_string(&records).expect("serialize");
    assert!(!serialized.contains(&secret), "token absent from registry");
}

#[tokio::test]
async fn mint_format_and_uniqueness() {
    let mut seen = HashSet::new();
    for _ in 0..100 {
        let label = mint_label_hex().expect("mint");
        assert!(is_hex32(&label), "32 lowercase hex: {label}");
        assert!(seen.insert(label), "labels are unique");
    }
    assert_eq!(domain_for(42, "abc"), "pr-42-abc.surge.sh");
}

#[tokio::test]
async fn missing_artifact_rejected_before_spawn() {
    let dir = TempDir::new();
    let (provider, _exe, marker) = provider(dir.path(), FakeMode::Ok);
    let mut req = request(dir.path().join("does-not-exist.html"), 42);
    req.artifact_path = dir.path().join("does-not-exist.html");
    let err = provider.publish(&req).await.expect_err("missing artifact");
    assert!(matches!(err, DeployError::InvalidInput(_)), "{err:?}");
    assert_eq!(err.exit_code(), 2);
    assert!(!marker.exists(), "surge never spawned");
}

#[tokio::test]
async fn publish_surge_failure_records_failed_status() {
    let dir = TempDir::new();
    let (provider, _exe, _marker) = provider(dir.path(), FakeMode::Fail);
    let err = provider
        .publish(&request(artifact(dir.path()), 42))
        .await
        .expect_err("fake surge fails");
    assert!(matches!(err, DeployError::SurgeCommand { .. }), "{err:?}");
    let (records, _) = provider.store().load().await.expect("load registry");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, DeploymentStatus::Failed);
}

#[tokio::test]
async fn require_token_missing_refuses_before_spawn() {
    let dir = TempDir::new();
    let (exe, marker) = fake_surge(dir.path(), FakeMode::Ok);
    let provider = SurgeProvider::new(FileStore::new(dir.path().join("registry.json")), exe)
        // Empty override resolves to no token regardless of the ambient env.
        .with_token_override("")
        .with_require_token(true);
    let err = provider
        .publish(&request(artifact(dir.path()), 42))
        .await
        .expect_err("missing token refused");
    assert!(matches!(err, DeployError::MissingSurgeToken), "{err:?}");
    assert!(!marker.exists(), "surge never spawned");
    let (records, _) = provider.store().load().await.expect("load registry");
    assert_eq!(records.len(), 1, "failed attempt recorded");
    assert_eq!(records[0].status, DeploymentStatus::Failed);
}

#[tokio::test]
async fn reconcile_tears_down_only_closed_prs_and_is_idempotent() {
    let dir = TempDir::new();
    let art = artifact(dir.path());
    let (provider, _exe, marker) = provider(dir.path(), FakeMode::Ok);
    let first = provider
        .publish(&request(art.clone(), 42))
        .await
        .expect("publish pr 42");
    let second = provider
        .publish(&request(art, 43))
        .await
        .expect("publish pr 43");

    let report = provider
        .reconcile(&[(4242, 42)], NOW2)
        .await
        .expect("reconcile");
    assert_eq!(report.torn_down, vec![first.domain.clone()]);
    assert!(report.failed.is_empty());
    assert!(report.already_cleaned.is_empty());

    let (records, _) = provider.store().load().await.expect("load registry");
    let by_domain = |d: &str| records.iter().find(|r| r.domain == d).unwrap().status;
    assert_eq!(by_domain(&first.domain), DeploymentStatus::Cleaned);
    assert_eq!(
        by_domain(&second.domain),
        DeploymentStatus::Active,
        "open PR untouched"
    );

    // Re-running the sweep is a no-op reporting the already-cleaned entry.
    let report = provider
        .reconcile(&[(4242, 42)], NOW2)
        .await
        .expect("reconcile again");
    assert!(report.torn_down.is_empty());
    assert_eq!(report.already_cleaned, vec![first.domain.clone()]);
    let text = marker_text(&marker);
    assert_eq!(
        text.matches("[teardown]").count(),
        1,
        "torn down once: {text}"
    );
}
