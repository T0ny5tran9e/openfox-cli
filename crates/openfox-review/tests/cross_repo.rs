use std::sync::atomic::{AtomicUsize, Ordering};

use openfox_forge::{
    ExistingComment, Forge, ForgeError, ForgeReview, Issue, MarkerHit, PrFile, PrMeta, RepoRef,
    ReviewThread, SubmittedReview, UpsertedComment,
};
use openfox_review::cross_repo::{
    CrossRepoConfigError, apply_cross_repo_outcome, changed_exports_from_patches,
    check_cross_repo_conflicts,
};
use openfox_schema::{FindingCategory, SCHEMA_VERSION};

struct SiblingStub {
    default_branch: String,
    search_hits: Vec<String>, // paths to return for any search
    file_content: String,
    search_calls: AtomicUsize,
    file_calls: AtomicUsize,
    default_branch_calls: AtomicUsize,
    comment_calls: AtomicUsize,
    default_branch_err: Option<String>,
    search_err: Option<String>,
    file_err: Option<String>,
}

impl SiblingStub {
    fn new(hit_path: &str, file_content: &str) -> Self {
        Self {
            default_branch: "main".to_owned(),
            search_hits: vec![hit_path.to_owned()],
            file_content: file_content.to_owned(),
            search_calls: AtomicUsize::new(0),
            file_calls: AtomicUsize::new(0),
            default_branch_calls: AtomicUsize::new(0),
            comment_calls: AtomicUsize::new(0),
            default_branch_err: None,
            search_err: None,
            file_err: None,
        }
    }
}

impl Forge for SiblingStub {
    async fn get_pr_meta(&self, _repo: &RepoRef, _n: u64) -> Result<PrMeta, ForgeError> {
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn get_pr_diff(&self, _repo: &RepoRef, _n: u64) -> Result<String, ForgeError> {
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn list_pr_files(&self, _repo: &RepoRef, _n: u64) -> Result<Vec<PrFile>, ForgeError> {
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn fetch_issue(&self, _repo: &RepoRef, _n: u64) -> Result<Issue, ForgeError> {
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn search_code(&self, _repo: &RepoRef, _q: &str) -> Result<Vec<String>, ForgeError> {
        self.search_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(msg) = &self.search_err {
            return Err(ForgeError::Forbidden(msg.clone()));
        }
        Ok(self.search_hits.clone())
    }
    async fn upsert_summary_comment(
        &self,
        _repo: &RepoRef,
        _n: u64,
        _marker: &str,
        _body: &str,
    ) -> Result<UpsertedComment, ForgeError> {
        self.comment_calls.fetch_add(1, Ordering::SeqCst);
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn submit_review(
        &self,
        _repo: &RepoRef,
        _n: u64,
        _review: &ForgeReview,
    ) -> Result<SubmittedReview, ForgeError> {
        self.comment_calls.fetch_add(1, Ordering::SeqCst);
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn list_comments(
        &self,
        _repo: &RepoRef,
        _n: u64,
    ) -> Result<Vec<ExistingComment>, ForgeError> {
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn read_marker(
        &self,
        _repo: &RepoRef,
        _n: u64,
        _marker: &str,
    ) -> Result<Option<MarkerHit>, ForgeError> {
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn list_threads(
        &self,
        _repo: &RepoRef,
        _n: u64,
    ) -> Result<Vec<ReviewThread>, ForgeError> {
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn resolve_thread(&self, _repo: &RepoRef, _id: &str) -> Result<(), ForgeError> {
        Err(ForgeError::Unsupported("stub".into()))
    }
    async fn get_default_branch(&self, _repo: &RepoRef) -> Result<String, ForgeError> {
        self.default_branch_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(msg) = &self.default_branch_err {
            return Err(ForgeError::Forbidden(msg.clone()));
        }
        Ok(self.default_branch.clone())
    }
    async fn get_file_content(
        &self,
        _repo: &RepoRef,
        _path: &str,
        _git_ref: &str,
    ) -> Result<String, ForgeError> {
        self.file_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(msg) = &self.file_err {
            return Err(ForgeError::Forbidden(msg.clone()));
        }
        Ok(self.file_content.clone())
    }
}

fn primary_patch_removes_foo() -> Vec<(String, String)> {
    vec![(
        "src/lib.rs".to_owned(),
        "@@ -1,3 +1,2 @@\n-pub fn foo() {\n-    1\n-}\n+pub fn bar() {\n+    1\n+}\n".to_owned(),
    )]
}

#[tokio::test]
async fn removed_export_referenced_by_sibling_emits_one_primary_incompatibility() {
    let stub = SiblingStub::new("src/consumer.rs", "fn main() { foo(); }\n");
    let out = check_cross_repo_conflicts(
        &stub,
        &["acme/sibling".to_owned()],
        "default-branch",
        &primary_patch_removes_foo(),
        "review-1",
    )
    .await
    .unwrap();

    assert_eq!(out.report.repos_checked, vec!["acme/sibling".to_owned()]);
    assert_eq!(out.findings.len(), 1);
    let f = &out.findings[0];
    assert_eq!(f.category, FindingCategory::Incompatibility);
    assert_eq!(f.file_path, "src/lib.rs");
    assert!(f.title.contains("foo"));
    assert!(f.body.contains("acme/sibling"));
    assert_eq!(f.source, openfox_schema::FindingSource::Graph);

    // Foreign evidence: blast reasons + cross_repo report section, no foreign paths in files[] (report only).
    assert!(out.blast_reasons.iter().any(|r| r.contains("cross-repo:")));
    assert_eq!(out.report.conflicts.len(), 1);
    assert_eq!(out.report.conflicts[0].symbol, "foo");
    assert_eq!(out.report.conflicts[0].repo, "acme/sibling");

    // No sibling comment/review posting endpoints called.
    assert_eq!(stub.comment_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn allowlist_empty_makes_zero_sibling_requests() {
    let stub = SiblingStub::new("src/consumer.rs", "fn main() { foo(); }\n");
    let out = check_cross_repo_conflicts(
        &stub,
        &[],
        "default-branch",
        &primary_patch_removes_foo(),
        "review-1",
    )
    .await
    .unwrap();

    assert!(out.findings.is_empty());
    assert!(out.report.repos_checked.is_empty());
    assert_eq!(stub.search_calls.load(Ordering::SeqCst), 0);
    assert_eq!(stub.file_calls.load(Ordering::SeqCst), 0);
    assert_eq!(stub.default_branch_calls.load(Ordering::SeqCst), 0);
    assert_eq!(stub.comment_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn compare_against_other_than_default_branch_errors() {
    let stub = SiblingStub::new("src/consumer.rs", "fn main() { foo(); }\n");
    let err = check_cross_repo_conflicts(
        &stub,
        &["acme/sibling".to_owned()],
        "release-branch",
        &primary_patch_removes_foo(),
        "review-1",
    )
    .await
    .unwrap_err();
    assert_eq!(
        err,
        CrossRepoConfigError::UnsupportedCompareAgainst("release-branch".to_owned())
    );
    // no requests at all
    assert_eq!(stub.search_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn sibling_403_warns_and_continues_without_crash() {
    let stub = SiblingStub {
        search_err: Some("forbidden".to_owned()),
        ..SiblingStub::new("src/consumer.rs", "fn main() { foo(); }\n")
    };
    let out = check_cross_repo_conflicts(
        &stub,
        &["acme/sibling".to_owned()],
        "default-branch",
        &primary_patch_removes_foo(),
        "review-1",
    )
    .await
    .unwrap();
    assert!(out.findings.is_empty());
    assert!(out.report.warnings.iter().any(|w| w.contains("search for")));
    assert!(!out.report.warnings.is_empty());
}

#[test]
fn changed_exports_detects_removed_pub_fn() {
    let changes = changed_exports_from_patches(&[(
        "src/lib.rs".to_owned(),
        "@@ -1,2 +0,0 @@\n-pub fn foo() {}\n-pub fn keep() {}\n".to_owned(),
    )]);
    let names: Vec<_> = changes.iter().map(|c| c.name.as_str()).collect();
    assert!(names.contains(&"foo"));
    assert!(names.contains(&"keep"));
}

#[test]
fn changed_exports_ignores_signature_unchanged() {
    let changes = changed_exports_from_patches(&[(
        "src/lib.rs".to_owned(),
        "@@ -1,1 +1,1 @@\n-pub fn foo() { 1 }\n+pub fn foo() { 2 }\n".to_owned(),
    )]);
    // same signature (body differs) -> no incompatibility signal
    assert!(changes.is_empty());
}

#[test]
fn changed_exports_detects_signature_change() {
    let changes = changed_exports_from_patches(&[(
        "src/lib.rs".to_owned(),
        "@@ -1,1 +1,1 @@\n-pub fn foo(a: i32) -> i32\n+pub fn foo(a: i32, b: i32) -> i32\n"
            .to_owned(),
    )]);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].name, "foo");
    assert_eq!(changes[0].change, "signature-changed");
}

#[test]
fn apply_outcome_sets_cross_repo_and_reasons_without_touching_files() {
    let mut review = minimal_review();
    let stub_outcome = openfox_review::cross_repo::CrossRepoOutcome {
        report: openfox_schema::CrossRepoReport {
            repos_checked: vec!["acme/sibling".into()],
            conflicts: vec![openfox_schema::CrossRepoConflict {
                repo: "acme/sibling".into(),
                symbol: "foo".into(),
                primary_path: "src/lib.rs".into(),
                evidence: "sibling ref".into(),
            }],
            warnings: vec![],
        },
        findings: vec![openfox_schema::Finding {
            id: "f1".into(),
            severity: openfox_schema::Severity::Warning,
            title: "t".into(),
            body: "b".into(),
            file_path: "src/lib.rs".into(),
            start_line: 1,
            end_line: 1,
            side: openfox_schema::DiffSide::Right,
            confidence: 0.9,
            evidence: vec![],
            category: openfox_schema::FindingCategory::Incompatibility,
            suggestion: None,
            fingerprint: None,
            source: openfox_schema::FindingSource::Graph,
        }],
        blast_reasons: vec!["cross-repo: sibling ref".into()],
        lookups: 2,
        repos_considered: 1,
    };
    let files_before = review.files.clone();
    apply_cross_repo_outcome(&mut review, stub_outcome);
    assert_eq!(
        review.files, files_before,
        "foreign paths must not enter IR files[]"
    );
    let cr = review.cross_repo.as_ref().unwrap();
    assert_eq!(cr.repos_checked, vec!["acme/sibling"]);
    assert_eq!(cr.conflicts[0].symbol, "foo");
    assert!(
        review
            .blast_radius
            .as_ref()
            .unwrap()
            .reasons
            .iter()
            .any(|r| r.contains("cross-repo:"))
    );
    assert!(
        review
            .findings
            .iter()
            .any(|f| f.category == FindingCategory::Incompatibility)
    );
}

fn minimal_review() -> openfox_schema::Review {
    openfox_schema::Review {
        schema_version: SCHEMA_VERSION.to_owned(),
        review_id: "r1".to_owned(),
        repository: openfox_schema::Repository {
            owner: "o".into(),
            name: "r".into(),
            id: 1,
        },
        pull_request: openfox_schema::PullRequest {
            number: 1,
            url: "https://x.test/p/1".into(),
        },
        base_sha: "b".into(),
        head_sha: "h".into(),
        generated_at: "2026-01-01T00:00:00Z".into(),
        summary: openfox_schema::Summary {
            title: "t".into(),
            prologue: openfox_schema::Prologue::default(),
            risk_context: "rc".into(),
            requirement_coverage: vec![],
        },
        segments: vec![],
        files: vec![],
        findings: vec![],
        quality: openfox_schema::QualityReport::default(),
        blast_radius: None,
        effort: None,
        cross_repo: None,
    }
}
