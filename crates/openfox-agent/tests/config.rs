//! Todo 9 config tests: D5 explicit provider/model, D6 fallback
//! policy, and §15.1 precedence via injected sources (no real env
//! mutation, temp files only).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use openfox_agent::{
    ConfigError, FlagValues, ProjectConfig, RelatedCompareAgainst, ResolutionInputs, ReviewLens,
    ReviewProfile, ReviewTone, load_project_config, resolve_api_key, resolve_candidates,
    resolve_config,
};
use openfox_schema::{EffortMode, Severity};

/// Write `contents` to a unique temp file and return its path.
fn temp_config(tag: &str, contents: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openfox-t9-{}-{tag}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp config dir");
    let path = dir.join("config.toml");
    fs::write(&path, contents).expect("write temp config");
    path
}

fn env_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    move |name: &str| map.get(name).cloned()
}

fn resolve(
    flags: FlagValues,
    env: &dyn Fn(&str) -> Option<String>,
    project: Option<&Path>,
    user: Option<&Path>,
) -> Result<openfox_agent::LlmConfig, ConfigError> {
    resolve_config(&ResolutionInputs {
        flags,
        env,
        project_config_path: project,
        user_config_path: user,
    })
}

#[test]
fn config_missing_provider_named() {
    let env = env_from(&[]);
    let err =
        resolve(FlagValues::default(), &env, None, None).expect_err("missing provider must fail");
    assert!(
        matches!(err, ConfigError::MissingField { field: "provider" }),
        "expected-provider-missing named field, got: {err:?}"
    );
    assert_eq!(err.exit_code(), 2, "§14.2 invalid-configuration class");
    assert!(
        err.to_string().contains("provider"),
        "names the field: {err}"
    );
}

#[test]
fn config_missing_model_named() {
    let env = env_from(&[]);
    let flags = FlagValues {
        provider: Some("direct".to_owned()),
        ..FlagValues::default()
    };
    let err = resolve(flags, &env, None, None).expect_err("missing model must fail");
    assert!(
        matches!(err, ConfigError::MissingField { field: "model" }),
        "expected-model-missing named field, got: {err:?}"
    );
    assert_eq!(err.exit_code(), 2);
    assert!(err.to_string().contains("model"), "names the field: {err}");
}

#[test]
fn precedence_flag_over_env_over_file() {
    let project = temp_config(
        "precedence",
        "[llm]\nprovider = \"file-provider\"\nmodel = \"file-model\"\ntimeout_seconds = 111\n",
    );
    let env = env_from(&[
        (openfox_agent::ENV_PROVIDER, "env-provider"),
        (openfox_agent::ENV_MODEL, "env-model"),
    ]);
    let flags = FlagValues {
        provider: Some("flag-provider".to_owned()),
        ..FlagValues::default()
    };

    let config = resolve(flags, &env, Some(&project), None).expect("resolves");
    assert_eq!(config.provider, "flag-provider", "flag beats env and file");
    assert_eq!(config.model, "env-model", "env beats file");
    assert_eq!(
        config.timeout,
        Duration::from_secs(111),
        "file wins when flag and env are silent"
    );
    assert!(
        !config.fallback.enabled,
        "fallback disabled by default (D6)"
    );

    let env_only =
        resolve(FlagValues::default(), &env, Some(&project), None).expect("resolves from env");
    assert_eq!(env_only.provider, "env-provider", "env beats file");

    let _ = fs::remove_dir_all(project.parent().expect("temp dir"));
}

#[test]
fn fallback_disabled_no_substitution() {
    let env = env_from(&[]);
    let flags = FlagValues {
        provider: Some("missing-primary".to_owned()),
        model: Some("some-model".to_owned()),
        fallback_providers: Some(vec!["other".to_owned()]),
        ..FlagValues::default()
    };
    let config = resolve(flags, &env, None, None).expect("config itself is valid");
    assert!(!config.fallback.enabled, "list is inert while disabled");
    let err = resolve_candidates(&config, &["other"])
        .expect_err("primary missing with fallback disabled must error, never substitute");
    assert!(
        matches!(err, ConfigError::PrimaryUnavailable { .. }),
        "expected primary-unavailable, got: {err:?}"
    );
    assert!(err.to_string().contains("missing-primary"));
}

#[test]
fn fallback_enabled_order() {
    let env = env_from(&[]);
    let flags = FlagValues {
        provider: Some("a".to_owned()),
        model: Some("m".to_owned()),
        fallback_enabled: Some(true),
        fallback_providers: Some(vec!["b".to_owned(), "c".to_owned()]),
        ..FlagValues::default()
    };
    let config = resolve(flags, &env, None, None).expect("valid");
    // Available list deliberately shuffled: TOML order must win.
    let candidates = resolve_candidates(&config, &["c", "a", "b"]).expect("candidates");
    assert_eq!(
        candidates,
        vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
    );
}

#[test]
fn config_file_fallback_inert_until_enabled() {
    let project = temp_config(
        "fallback-file",
        "[llm]\nprovider = \"p\"\nmodel = \"m\"\n\n[llm.fallback]\nenabled = false\nproviders = [\"b\"]\n",
    );
    let env = env_from(&[]);
    let config = resolve(FlagValues::default(), &env, Some(&project), None).expect("valid");
    assert!(!config.fallback.enabled);
    assert_eq!(config.fallback.providers, vec!["b".to_owned()]);
    let candidates = resolve_candidates(&config, &["p", "b"]).expect("primary available");
    assert_eq!(candidates, vec!["p".to_owned()], "disabled: only primary");
    let _ = fs::remove_dir_all(project.parent().expect("temp dir"));
}

#[test]
fn api_key_read_only_from_named_env_var() {
    let project = temp_config(
        "api-key-env",
        "[llm]\nprovider = \"p\"\nmodel = \"m\"\napi_key_env = \"FAKE_LLM_KEY\"\n",
    );
    let env = env_from(&[]);
    let config = resolve(FlagValues::default(), &env, Some(&project), None).expect("valid");
    assert_eq!(
        config.api_key_env.as_deref(),
        Some("FAKE_LLM_KEY"),
        "config stores the env var NAME, never key material"
    );

    let with_key = env_from(&[("FAKE_LLM_KEY", "sk-fake-test-value")]);
    let secret = resolve_api_key(&config, &with_key).expect("key resolved at runtime");
    let debug = format!("{secret:?}");
    assert!(
        !debug.contains("sk-fake-test-value"),
        "Debug redacts: {debug}"
    );
    assert!(debug.contains("REDACTED"), "Debug marks redaction: {debug}");

    let missing = resolve_api_key(&config, &env);
    assert!(missing.is_none(), "unset env var yields no key");
    let _ = fs::remove_dir_all(project.parent().expect("temp dir"));
}

#[test]
fn unknown_llm_toml_key_fails_closed() {
    let project = temp_config(
        "unknown-key",
        "[llm]\nprovider = \"p\"\nmodel = \"m\"\nbogus_key = 1\n",
    );
    let env = env_from(&[]);
    let err = resolve(FlagValues::default(), &env, Some(&project), None)
        .expect_err("unknown [llm] key must fail closed");
    assert!(matches!(err, ConfigError::Parse { .. }), "got: {err:?}");
    let _ = fs::remove_dir_all(project.parent().expect("temp dir"));
}

#[test]
fn opencode_standalone_tri_state_precedence() {
    let flags = FlagValues {
        provider: Some("p".to_owned()),
        model: Some("m".to_owned()),
        ..FlagValues::default()
    };

    // Unset everywhere: tri-state stays None (legacy invocation).
    let env = env_from(&[]);
    let config = resolve(flags.clone(), &env, None, None).expect("resolves");
    assert_eq!(config.opencode_standalone, None, "unset by default");

    // Env true/false are the only accepted spellings.
    let env_true = env_from(&[(openfox_agent::ENV_OPENCODE_STANDALONE, "true")]);
    let config = resolve(flags.clone(), &env_true, None, None).expect("resolves");
    assert_eq!(config.opencode_standalone, Some(true));
    let env_false = env_from(&[(openfox_agent::ENV_OPENCODE_STANDALONE, "false")]);
    let config = resolve(flags.clone(), &env_false, None, None).expect("resolves");
    assert_eq!(config.opencode_standalone, Some(false));

    // Invalid env value fails closed (exit-2 class) without echoing it.
    let env_bad = env_from(&[(openfox_agent::ENV_OPENCODE_STANDALONE, "yes")]);
    let err = resolve(flags.clone(), &env_bad, None, None)
        .expect_err("invalid standalone value must fail");
    assert!(
        matches!(
            err,
            ConfigError::InvalidValue {
                field: "opencode_standalone"
            }
        ),
        "got: {err:?}"
    );
    assert_eq!(err.exit_code(), 2);
    assert!(!err.to_string().contains("yes"), "value not echoed: {err}");

    // Explicit flag beats env, including an explicit opt-out.
    let flag_off = FlagValues {
        opencode_standalone: Some(false),
        ..flags.clone()
    };
    let config = resolve(flag_off, &env_true, None, None).expect("resolves");
    assert_eq!(config.opencode_standalone, Some(false), "flag beats env");

    // Project file beats user file; env beats project file.
    let project = temp_config(
        "standalone-project",
        "[llm]\nprovider = \"p\"\nmodel = \"m\"\nopencode_standalone = true\n",
    );
    let user = temp_config(
        "standalone-user",
        "[llm]\nprovider = \"p\"\nmodel = \"m\"\nopencode_standalone = false\n",
    );
    let config = resolve(FlagValues::default(), &env, Some(&project), Some(&user))
        .expect("resolves from files");
    assert_eq!(config.opencode_standalone, Some(true), "project beats user");
    let config =
        resolve(FlagValues::default(), &env_false, Some(&project), None).expect("resolves");
    assert_eq!(config.opencode_standalone, Some(false), "env beats project");
    let _ = fs::remove_dir_all(project.parent().expect("temp dir"));
    let _ = fs::remove_dir_all(user.parent().expect("temp dir"));
}

// ---------------------------------------------------------------------
// Todo 2: committed `.openfox/config.toml` sections (ADR-0033).
// Single owner of the complete committed-config key set + defaults.
// ---------------------------------------------------------------------

#[test]
fn committed_config_unknown_key_fails_closed_naming_key() {
    let env = env_from(&[]);

    // Unknown key inside a declared section.
    let review = temp_config(
        "unknown-review-key",
        "[llm]\nprovider = \"p\"\nmodel = \"m\"\n\n[review]\nbogus = 1\n",
    );
    let err = resolve(FlagValues::default(), &env, Some(&review), None)
        .expect_err("unknown [review] key must fail closed");
    assert!(matches!(err, ConfigError::Parse { .. }), "got: {err:?}");
    assert_eq!(err.exit_code(), 2, "exit-2 class");
    assert!(err.to_string().contains("bogus"), "names the key: {err}");

    // Unknown root-level key.
    let root = temp_config("unknown-root-key", "bogus_root = 1\n");
    let err = resolve(FlagValues::default(), &env, Some(&root), None)
        .expect_err("unknown root key must fail closed");
    assert!(
        matches!(err, ConfigError::Parse { .. }),
        "root deny: {err:?}"
    );
    assert!(
        err.to_string().contains("bogus_root"),
        "names the key: {err}"
    );

    // Unknown (typo'd) section name.
    let section = temp_config("unknown-section", "[revew]\nverbosity = 1\n");
    let err = resolve(FlagValues::default(), &env, Some(&section), None)
        .expect_err("unknown section must fail closed");
    assert!(
        err.to_string().contains("revew"),
        "names the section: {err}"
    );

    for path in [review, root, section] {
        let _ = fs::remove_dir_all(path.parent().expect("temp dir"));
    }
}

/// The full key set (plan Todo 2): every declared key parses; this is
/// the single-owner inventory downstream todos consume.
#[test]
fn every_committed_section_parses() {
    let full = r#"
[llm]
provider = "direct"
model = "gpt-x"
base_url = "https://api.example/v1"

[review]
profile = "assertive"
effort = "deep"
verbosity = 2
lens = "security"
tone = "direct"
min_severity = "critical"
min_confidence = 7
max_findings = 9
remediate = false
show_run_cost = true
extra_instructions = "be brief"
summary_location = "summary.md"
findings_location = "findings.md"
resolved_visible_max = 3

[ci]
gate_min_severity = "info"
research_preview = true
max_cost_usd = 5.5

[forge]
gitlab_url = "https://gitlab.example"
gitlab_summary_as_thread = true
gitea_base_url = "https://gitea.example"
azure_org = "org"
azure_project = "proj"

[graph]
enabled = true
max_nodes = 42
context_token_budget = 43
parse_timeout_secs = 44
effort_auto_churn_lines = 45
blast_sensitive_boost = 2
cache_dir = "/tmp/graph-cache"

[related]
compare_against = "default-branch"
repos = ["acme/widgets"]

[ignore]
pr_title = ["^\\[Auto\\]"]
pr_source_branches = ["release/.*"]
pr_target_branches = ["main"]
pr_labels = ["skip-ci"]
include_labels = ["run-review"]
authors = ["dependabot[bot]"]
repositories = ["acme/legacy"]
"#;
    let path = temp_config("all-sections", full);
    let cfg = load_project_config(Some(&path), None).expect("all sections parse");

    assert_eq!(cfg.review.profile, ReviewProfile::Assertive);
    assert_eq!(cfg.review.effort, EffortMode::Deep);
    assert_eq!(cfg.review.verbosity, 2);
    assert_eq!(cfg.review.lens, ReviewLens::Security);
    assert_eq!(cfg.review.tone, ReviewTone::Direct);
    assert_eq!(cfg.review.min_severity, Severity::Critical);
    assert_eq!(cfg.review.min_confidence, 7);
    assert_eq!(cfg.review.max_findings, 9);
    assert!(!cfg.review.remediate);
    assert!(cfg.review.show_run_cost);
    assert_eq!(cfg.review.extra_instructions.as_deref(), Some("be brief"));
    assert_eq!(cfg.review.summary_location.as_deref(), Some("summary.md"));
    assert_eq!(cfg.review.findings_location.as_deref(), Some("findings.md"));
    assert_eq!(cfg.review.resolved_visible_max, Some(3));

    assert_eq!(cfg.ci.gate_min_severity, Severity::Info);
    assert!(cfg.ci.research_preview);
    assert_eq!(cfg.ci.max_cost_usd, 5.5);

    assert_eq!(cfg.forge.gitlab_url, "https://gitlab.example");
    assert!(cfg.forge.gitlab_summary_as_thread);
    assert_eq!(
        cfg.forge.gitea_base_url.as_deref(),
        Some("https://gitea.example")
    );
    assert_eq!(cfg.forge.azure_org.as_deref(), Some("org"));
    assert_eq!(cfg.forge.azure_project.as_deref(), Some("proj"));

    assert!(cfg.graph.enabled);
    assert_eq!(cfg.graph.max_nodes, 42);
    assert_eq!(cfg.graph.context_token_budget, 43);
    assert_eq!(cfg.graph.parse_timeout_secs, 44);
    assert_eq!(cfg.graph.effort_auto_churn_lines, 45);
    assert_eq!(cfg.graph.blast_sensitive_boost, 2);
    assert_eq!(cfg.graph.cache_dir.as_deref(), Some("/tmp/graph-cache"));

    assert_eq!(
        cfg.related.compare_against,
        RelatedCompareAgainst::DefaultBranch
    );
    assert_eq!(cfg.related.repos, vec!["acme/widgets".to_owned()]);

    assert_eq!(cfg.ignore.pr_title, vec!["^\\[Auto\\]".to_owned()]);
    assert_eq!(cfg.ignore.pr_source_branches, vec!["release/.*".to_owned()]);
    assert_eq!(cfg.ignore.pr_target_branches, vec!["main".to_owned()]);
    assert_eq!(cfg.ignore.pr_labels, vec!["skip-ci".to_owned()]);
    assert_eq!(cfg.ignore.include_labels, vec!["run-review".to_owned()]);
    assert_eq!(cfg.ignore.authors, vec!["dependabot[bot]".to_owned()]);
    assert_eq!(cfg.ignore.repositories, vec!["acme/legacy".to_owned()]);

    let _ = fs::remove_dir_all(path.parent().expect("temp dir"));
}

/// Plan-stated defaults for every key; missing files contribute nothing.
#[test]
fn plan_defaults_without_any_config_file() {
    let cfg = load_project_config(None, None).expect("defaults");
    assert_eq!(cfg, ProjectConfig::default(), "no files == plan defaults");

    assert_eq!(cfg.review.profile, ReviewProfile::Chill);
    assert_eq!(cfg.review.effort, EffortMode::Auto);
    assert_eq!(cfg.review.verbosity, 0);
    assert_eq!(cfg.review.lens, ReviewLens::Senior);
    assert_eq!(cfg.review.tone, ReviewTone::Balanced);
    assert_eq!(cfg.review.min_severity, Severity::Warning);
    assert_eq!(cfg.review.min_confidence, 0);
    assert_eq!(cfg.review.max_findings, 6);
    assert!(cfg.review.remediate);
    assert!(!cfg.review.show_run_cost);
    assert_eq!(cfg.review.extra_instructions, None);
    assert_eq!(cfg.review.summary_location, None);
    assert_eq!(cfg.review.findings_location, None);
    assert_eq!(cfg.review.resolved_visible_max, None);

    assert_eq!(cfg.ci.gate_min_severity, Severity::Warning);
    assert!(!cfg.ci.research_preview);
    assert_eq!(cfg.ci.max_cost_usd, 2.00, "plan default 2.00");

    assert_eq!(cfg.forge.gitlab_url, "https://gitlab.com");
    assert!(!cfg.forge.gitlab_summary_as_thread);
    assert_eq!(cfg.forge.gitea_base_url, None);
    assert_eq!(cfg.forge.azure_org, None);
    assert_eq!(cfg.forge.azure_project, None);

    assert!(!cfg.graph.enabled);
    assert_eq!(cfg.graph.max_nodes, 100_000);
    assert_eq!(cfg.graph.context_token_budget, 4_000);
    assert_eq!(cfg.graph.parse_timeout_secs, 900);
    assert_eq!(cfg.graph.effort_auto_churn_lines, 200);
    assert_eq!(cfg.graph.blast_sensitive_boost, 1);
    assert_eq!(cfg.graph.cache_dir, None);

    assert_eq!(
        cfg.related.compare_against,
        RelatedCompareAgainst::DefaultBranch
    );
    assert!(cfg.related.repos.is_empty());

    assert!(cfg.ignore.pr_title.is_empty());
    assert!(cfg.ignore.pr_source_branches.is_empty());
    assert!(cfg.ignore.pr_target_branches.is_empty());
    assert!(cfg.ignore.pr_labels.is_empty());
    assert!(cfg.ignore.include_labels.is_empty());
    assert!(cfg.ignore.authors.is_empty());
    assert!(cfg.ignore.repositories.is_empty());
}

/// Precedence for the new sections: committed project beats user
/// per field; a key present only in the user file survives.
#[test]
fn section_precedence_project_beats_user_per_field() {
    let project = temp_config(
        "section-project",
        "[review]\nverbosity = 2\nprofile = \"assertive\"\n",
    );
    let user = temp_config(
        "section-user",
        "[review]\nverbosity = 1\nmax_findings = 9\n\n[ci]\nresearch_preview = true\n",
    );
    let cfg = load_project_config(Some(&project), Some(&user)).expect("merge");
    assert_eq!(cfg.review.verbosity, 2, "committed project beats user");
    assert_eq!(cfg.review.profile, ReviewProfile::Assertive);
    assert_eq!(cfg.review.max_findings, 9, "user-only key survives");
    assert!(cfg.ci.research_preview, "user-only section survives");

    let _ = fs::remove_dir_all(project.parent().expect("temp dir"));
    let _ = fs::remove_dir_all(user.parent().expect("temp dir"));
}

/// base_url is the one field whose order inverts: flag > env > user
/// config > committed project config (plan Todo 2).
#[test]
fn base_url_precedence_user_beats_committed_project() {
    let project = temp_config(
        "baseurl-project",
        "[llm]\nprovider = \"p\"\nmodel = \"m\"\nbase_url = \"https://project.example\"\n",
    );
    let user = temp_config(
        "baseurl-user",
        "[llm]\nprovider = \"p\"\nmodel = \"m\"\nbase_url = \"https://user.example\"\n",
    );

    let env = env_from(&[]);
    let cfg = resolve(FlagValues::default(), &env, Some(&project), Some(&user)).expect("resolves");
    assert_eq!(
        cfg.base_url.as_deref(),
        Some("https://user.example"),
        "user config beats committed project"
    );

    let env_bu = env_from(&[(openfox_agent::ENV_BASE_URL, "https://env.example")]);
    let cfg =
        resolve(FlagValues::default(), &env_bu, Some(&project), Some(&user)).expect("resolves");
    assert_eq!(
        cfg.base_url.as_deref(),
        Some("https://env.example"),
        "env beats user"
    );

    let flags = FlagValues {
        base_url: Some("https://flag.example".to_owned()),
        ..FlagValues::default()
    };
    let cfg = resolve(flags, &env_bu, Some(&project), Some(&user)).expect("resolves");
    assert_eq!(
        cfg.base_url.as_deref(),
        Some("https://flag.example"),
        "flag beats env"
    );

    let _ = fs::remove_dir_all(project.parent().expect("temp dir"));
    let _ = fs::remove_dir_all(user.parent().expect("temp dir"));
}

/// A committed project `base_url` is honored only over https;
/// http loopback (127.0.0.1/localhost) is exempt for test servers.
#[test]
fn committed_base_url_https_or_loopback_only() {
    let env = env_from(&[]);
    let mk = |tag: &str, url: &str| {
        temp_config(
            tag,
            &format!("[llm]\nprovider = \"p\"\nmodel = \"m\"\nbase_url = \"{url}\"\n"),
        )
    };

    let https = mk("bu-https", "https://api.example/v1");
    let cfg = resolve(FlagValues::default(), &env, Some(&https), None).expect("https ok");
    assert_eq!(cfg.base_url.as_deref(), Some("https://api.example/v1"));

    let loopback_ip = mk("bu-loop-ip", "http://127.0.0.1:8080");
    resolve(FlagValues::default(), &env, Some(&loopback_ip), None)
        .expect("loopback 127.0.0.1 exempt");
    let loopback_host = mk("bu-loop-host", "http://localhost:3000");
    resolve(FlagValues::default(), &env, Some(&loopback_host), None)
        .expect("loopback localhost exempt");

    let plain = mk("bu-plain", "http://example.com");
    let err = resolve(FlagValues::default(), &env, Some(&plain), None)
        .expect_err("non-loopback http from committed config must fail");
    assert!(
        matches!(err, ConfigError::InvalidValue { field: "base_url" }),
        "got: {err:?}"
    );
    assert_eq!(err.exit_code(), 2, "exit-2 class");
    assert!(err.to_string().contains("base_url"), "names the key: {err}");

    // When a higher-precedence source supplies base_url, the
    // committed value is never honored — and never validated.
    let user = mk("bu-user-override", "https://user.example");
    let cfg = resolve(FlagValues::default(), &env, Some(&plain), Some(&user))
        .expect("user override means the committed value is not honored");
    assert_eq!(cfg.base_url.as_deref(), Some("https://user.example"));

    for path in [https, loopback_ip, loopback_host, plain, user] {
        let _ = fs::remove_dir_all(path.parent().expect("temp dir"));
    }
}

/// Enum-valued and range-bounded keys fail closed (exit 2) naming
/// the offending value/key.
#[test]
fn invalid_section_values_fail_closed_naming_the_value() {
    let env = env_from(&[]);
    let mk = |tag: &str, body: &str| temp_config(tag, body);

    let profile = mk("val-profile", "[review]\nprofile = \"bogus\"\n");
    let err =
        resolve(FlagValues::default(), &env, Some(&profile), None).expect_err("bad profile fails");
    assert!(matches!(err, ConfigError::Parse { .. }), "got: {err:?}");
    assert_eq!(err.exit_code(), 2);
    assert!(err.to_string().contains("bogus"), "names value: {err}");

    let compare = mk("val-compare", "[related]\ncompare_against = \"main\"\n");
    let err = resolve(FlagValues::default(), &env, Some(&compare), None)
        .expect_err("only default-branch accepted");
    assert!(matches!(err, ConfigError::Parse { .. }), "got: {err:?}");
    assert_eq!(err.exit_code(), 2);
    assert!(err.to_string().contains("main"), "names value: {err}");

    let verbosity = mk("val-verbosity", "[review]\nverbosity = 3\n");
    let err = resolve(FlagValues::default(), &env, Some(&verbosity), None)
        .expect_err("verbosity is 0|1|2");
    assert!(matches!(err, ConfigError::Parse { .. }), "got: {err:?}");
    assert_eq!(err.exit_code(), 2);
    assert!(err.to_string().contains("verbosity"), "names key: {err}");

    let confidence = mk("val-confidence", "[review]\nmin_confidence = 11\n");
    let err = resolve(FlagValues::default(), &env, Some(&confidence), None)
        .expect_err("min_confidence is 0..=10");
    assert!(matches!(err, ConfigError::Parse { .. }), "got: {err:?}");
    assert_eq!(err.exit_code(), 2);
    assert!(
        err.to_string().contains("min_confidence"),
        "names key: {err}"
    );

    for path in [profile, compare, verbosity, confidence] {
        let _ = fs::remove_dir_all(path.parent().expect("temp dir"));
    }
}
