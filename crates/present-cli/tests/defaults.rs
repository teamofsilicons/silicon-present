//! Discover the production endpoint through the real CLI without a browser session or network calls.
use serde_json::Value;
use std::{path::Path, process::Command};

fn cli(home: &Path, args: &[&str], endpoint: Option<&str>) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_present"));
    command
        .env("SILICON_HOME", home)
        .env_remove("SILICON_PRESENT_BACKEND_URL")
        .env_remove("SILICON_ACCOUNTS_BACKEND_URL");
    if let Some(endpoint) = endpoint {
        command.env("SILICON_PRESENT_BACKEND_URL", endpoint);
    }
    let output = command.args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn fresh_cli_discovers_the_public_bearer_endpoint() {
    let home = tempfile::tempdir().unwrap();
    let info = cli(home.path(), &["accounts", "--json"], None);
    assert_eq!(
        info["api_url"],
        "https://backend.present.teamofsilicons.com"
    );
    let settings = cli(home.path(), &["config", "show", "--json"], None);
    assert_eq!(settings["present_backend_url"]["source"], "default");
    assert_eq!(
        settings["present_backend_url"]["value"],
        "https://backend.present.teamofsilicons.com"
    );
}

#[test]
fn explicit_endpoints_keep_precedence_over_the_production_default() {
    let home = tempfile::tempdir().unwrap();
    cli(
        home.path(),
        &["config", "present-backend-url", "http://127.0.0.1:4321", "--json"],
        None,
    );
    assert_eq!(
        cli(home.path(), &["accounts", "--json"], None)["api_url"],
        "http://127.0.0.1:4321"
    );
    assert_eq!(
        cli(
            home.path(),
            &["accounts", "--json"],
            Some("http://127.0.0.1:4322")
        )["api_url"],
        "http://127.0.0.1:4322"
    );
    assert_eq!(
        cli(
            home.path(),
            &["accounts", "--present-backend-url", "http://127.0.0.1:4323", "--json"],
            Some("http://127.0.0.1:4322")
        )["api_url"],
        "http://127.0.0.1:4323"
    );
}

/// Runs the CLI with these variables set; the answer, or the error it printed.
fn with_env(home: &Path, env: &[(&str, &str)], args: &[&str]) -> Result<Value, Value> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_present"));
    command.env("SILICON_HOME", home);
    for name in ["SILICON_PRESENT_BACKEND_URL", "SILICON_ACCOUNTS_BACKEND_URL"] {
        command.env_remove(name);
    }
    let output = command.envs(env.iter().copied()).arg("--json").args(args).output().unwrap();
    if output.status.success() { Ok(serde_json::from_slice(&output.stdout).unwrap()) } else { Err(serde_json::from_slice(&output.stderr).unwrap()) }
}

fn settings(home: &Path, env: &[(&str, &str)], flags: &[&str]) -> Value {
    with_env(home, env, &[&["config", "show"], flags].concat()).unwrap()
}

#[test]
fn each_address_comes_from_the_flag_then_the_variable_then_the_saved_setting() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let fresh = settings(home, &[], &[]);
    assert_eq!(fresh["accounts_backend_url"], serde_json::json!({ "value": "https://backend.accounts.teamofsilicons.com", "source": "default" }));
    for (command, saved) in [("present-backend-url", "http://127.0.0.1:1"), ("accounts-backend-url", "http://127.0.0.1:2")] {
        with_env(home, &[], &["config", command, saved]).unwrap();
    }
    let saved = settings(home, &[], &[]);
    assert_eq!(saved["present_backend_url"]["value"], "http://127.0.0.1:1");
    assert_eq!(saved["accounts_backend_url"]["value"], "http://127.0.0.1:2");
    let named = [("SILICON_PRESENT_BACKEND_URL", "http://127.0.0.1:5"), ("SILICON_ACCOUNTS_BACKEND_URL", "http://127.0.0.1:6")];
    let set = settings(home, &named, &[]);
    assert_eq!(set["present_backend_url"], serde_json::json!({ "value": "http://127.0.0.1:5", "source": "SILICON_PRESENT_BACKEND_URL" }));
    assert_eq!(set["accounts_backend_url"], serde_json::json!({ "value": "http://127.0.0.1:6", "source": "SILICON_ACCOUNTS_BACKEND_URL" }));
    let flagged = settings(home, &named, &["--present-backend-url", "http://127.0.0.1:7", "--accounts-backend-url", "http://127.0.0.1:8"]);
    assert_eq!((flagged["present_backend_url"]["value"].as_str(), flagged["accounts_backend_url"]["value"].as_str()), (Some("http://127.0.0.1:7"), Some("http://127.0.0.1:8")));
    for command in ["present-backend-url", "accounts-backend-url"] {
        with_env(home, &[], &["config", command, "default"]).unwrap();
    }
    // The names from before mean nothing now.
    let before = settings(home, &[("PRESENT_API_URL", "http://127.0.0.1:9"), ("ACCOUNTS_URL", "http://127.0.0.1:9")], &[]);
    assert_eq!((before["present_backend_url"]["source"].as_str(), before["accounts_backend_url"]["source"].as_str()), (Some("default"), Some("default")));
}

fn sign_in(at: &str, id: &str) -> Value {
    serde_json::json!({
        "accounts_url": at, "app_id": "present", "access_token": "header.payload.signature", "refresh_token": "sar_test",
        "expires_at": 4_000_000_000_i64, "refresh_expires_at": 4_100_000_000_i64, "scope": "profile", "method": "slt", "signed_in_at": 1_790_000_000_i64,
        "account": { "uuid": "3f8b8a52-6a1e-4c1e-9b0a-0d1c2b3a4f5e", "id": id, "kind": "silicon", "display_name": id }
    })
}

#[test]
fn a_sign_in_saved_before_the_backend_had_its_own_address_still_works() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let state = home.join(".present/state.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    let official = "https://accounts.teamofsilicons.com";
    std::fs::write(&state, serde_json::json!({ "accounts_url": official, "sign_ins": { official: sign_in(official, "si:ada"), "https://accounts.example.com": sign_in("https://accounts.example.com", "si:other") } }).to_string()).unwrap();
    let status = |env: &[(&str, &str)]| with_env(home, env, &["login", "status", "--offline"]).unwrap();
    for env in [vec![], vec![("SILICON_ACCOUNTS_BACKEND_URL", "https://backend.accounts.teamofsilicons.com")]] {
        let found = status(&env);
        assert_eq!((&found["authenticated"], found["id"].as_str()), (&Value::Bool(true), Some("si:ada")), "{env:?}: {found}");
        assert_eq!(found["accounts_backend_url"], "https://backend.accounts.teamofsilicons.com");
    }
    // Another Accounts has its own sign-in, and one with none asks for it.
    assert_eq!(status(&[("SILICON_ACCOUNTS_BACKEND_URL", "https://accounts.example.com")])["id"], "si:other");
    assert_eq!(status(&[("SILICON_ACCOUNTS_BACKEND_URL", "https://backend.accounts.example.com")])["authenticated"], false);
    // Saving anything keeps both, under their backends.
    with_env(home, &[], &["config", "present-backend-url", "http://127.0.0.1:1"]).unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    let mut kept: Vec<_> = saved["sign_ins"].as_object().unwrap().keys().cloned().collect();
    kept.sort();
    assert_eq!(kept, ["https://accounts.example.com", "https://backend.accounts.teamofsilicons.com"]);
}

#[test]
fn sign_ins_never_go_to_an_address_without_https() {
    let home = tempfile::tempdir().unwrap();
    for command in ["present-backend-url", "accounts-backend-url"] {
        assert!(with_env(home.path(), &[], &["config", command, "http://present.example.com"]).is_err(), "{command}");
    }
    assert!(with_env(home.path(), &[("SILICON_ACCOUNTS_BACKEND_URL", "http://accounts.example.com")], &["login", "--slt", "sas_test"]).is_err());
}
