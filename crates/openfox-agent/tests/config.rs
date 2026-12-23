//! Todo 9 config tests: D5 explicit provider/model, D6 fallback
//! policy, and §15.1 precedence via injected sources (no real env
//! mutation, temp files only).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use openfox_agent::{
    ConfigError, FlagValues, ResolutionInputs, resolve_api_key, resolve_candidates, resolve_config,
};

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
