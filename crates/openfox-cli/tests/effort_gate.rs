use std::fs;
use std::process::Command;

fn openfox() -> Command {
    Command::new(env!("CARGO_BIN_EXE_openfox"))
}

#[test]
fn effort_deep_without_research_preview_exits_2() {
    let tmp = std::env::temp_dir().join(format!(
        "openfox-effort-gate-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let repo = &tmp;
    let st = Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("init")
        .status()
        .unwrap();
    assert!(st.success());
    fs::create_dir_all(repo.join(".openfox")).unwrap();
    fs::write(
        repo.join(".openfox/config.toml"),
        "[review]\neffort = \"deep\"\n\n[ci]\nresearch_preview = false\n",
    )
    .unwrap();

    let out = openfox()
        .args(["review", "--repo"])
        .arg(repo)
        .args(["--base", "HEAD", "--head", "HEAD", "--json"])
        .output()
        .expect("run openfox");
    let code = out.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        code, 2,
        "expected exit 2, got {code}\nstdout={stdout}\nstderr={stderr}"
    );
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        combined.contains("research_preview"),
        "message should name research_preview gate, got: {combined}"
    );
    let _ = fs::remove_dir_all(&tmp);
}
