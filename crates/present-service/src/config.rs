//! Configuration, all from the environment. Startup fails naming every missing or malformed setting.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use silicon_present_client::endpoints::{
    self, ACCOUNTS_BACKEND, CONTACTS_BACKEND, Endpoint, IRIS, ORGANIZATIONS_BACKEND, PRESENT,
    PRESENT_BACKEND, TING_BACKEND,
};

/// Every setting the service reads, with what it means. Printed by `present-service --help`.
pub const ENV_HELP: &str = "\
Silicon Present service.

  present-service [serve]     Run the service. It never changes the database's tables: run `migrate` first
  present-service migrate     Bring the database up to this version (needs only PRESENT_DATABASE_URL)
  present-service move-data   Copy the files in PRESENT_DATA_DIR to PRESENT_FILES_BUCKET, then compare every one with
                              the database. Changes neither the folder nor the database; can run again (needs only
                              these two and PRESENT_DATABASE_URL)

Configuration comes from the environment:

Required
  PRESENT_DATABASE_URL        Postgres URL, e.g. postgres://present@127.0.0.1:5490/present
  PRESENT_APP_SECRET          The `present` app's secret at Silicon Accounts (sa_app_...)
  PRESENT_FILES_BUCKET        The private S3 bucket for uploaded files. Sign-in is the usual AWS way (a role, or the
                              AWS_... variables)
  or PRESENT_DATA_DIR         A folder for them instead, for local development, e.g. .dev/data. Not used when a bucket
                              is set

Addresses (each defaults to Team of Silicons' own, except Ting)
  SILICON_PRESENT_BACKEND_URL This service's own address, as clients and the converter reach it, e.g.
                              http://127.0.0.1:4321
  SILICON_PRESENT_URL         The website's address, used in links (tings, follow links) and the only site whose pages may
                              use browser tickets, e.g. http://127.0.0.1:4320
  SILICON_ACCOUNTS_BACKEND_URL  Silicon Accounts, for keys, lookups and proofs; https, or http on this machine.
                              For your own Accounts set only this: the issuer that tokens must name comes from its
                              /.well-known/openid-configuration
  SILICON_CONTACTS_BACKEND_URL  Silicon Contacts
  SILICON_ORGANIZATIONS_BACKEND_URL  Silicon Organizations
  SILICON_TING_BACKEND_URL    Silicon Ting; unset = tings stay in ting_outbox marked ting_not_configured
  SILICON_IRIS_URL            Where default profile photos come from: {url}/pfp/{carbon|silicon}?id=<uuid>

Optional
  PRESENT_FILES_ENDPOINT      Address of an S3-compatible server to use instead of S3 itself (tests)
  PRESENT_BIND                Address to listen on (default 127.0.0.1:4321; the image sets 0.0.0.0:8080)
  PRESENT_DATABASE_CONNECTIONS  Most connections to Postgres that one copy holds (default 5)
  PRESENT_STOP_WAIT_SECONDS   How long a copy that is told to stop still takes requests, until everyone has noticed
                              that /readyz says no (default 5, at most 20; everything ends within 25 seconds)
  PRESENT_APP_ID              The app id tokens must be issued to (default: present)
  PRESENT_CONVERTER_URL       The converter sidecar (renderer/), e.g. http://127.0.0.1:4322; unset = imports,
                              exports and renders answer 503 converter_not_configured
  CONVERTER_SECRET            Shared secret sent as X-Converter-Secret (required when PRESENT_CONVERTER_URL is set)
  PRESENT_TING_APP_ID         Ting's app id at Silicon Accounts (default: ting)
  PRESENT_TING_TIMEOUT_SECONDS  Timeout for each Ting call (default 15)
  PRESENT_ACCOUNTS_WEBHOOK_SECRET  The whsec_ secret of the present app's Accounts webhook; set it to accept
                              POST /v1/accounts/webhook (id changes and profile updates refresh the cache at once)
  PRESENT_POSTMARK_TOKEN      Postmark server token for invite and report emails; unset = emails stay in email_outbox
  PRESENT_POSTMARK_URL        Where Postmark answers (default https://api.postmarkapp.com); https, or http on this machine
  PRESENT_MAIL_FROM           From address for invite emails (default present@teamofsilicons.com)
  RUST_LOG                    Log filter (default info)

Silicon Present records no telemetry.
";

#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub database_connections: u32,
    pub bind: SocketAddr,
    /// How long a stopping copy still takes new requests.
    pub stop_wait: Duration,
    /// This service's own address.
    pub public_url: String,
    /// The website's address.
    pub web_url: String,
    /// The bucket for uploaded files; without one they are in `data_dir`.
    pub files_bucket: Option<String>,
    pub files_endpoint: Option<String>,
    pub data_dir: Option<PathBuf>,
    /// The issuer access tokens must name; `None` = ask the Accounts backend.
    pub accounts_issuer: Option<String>,
    pub accounts_backend_url: String,
    pub app_id: String,
    pub app_secret: String,
    pub iris_url: String,
    pub contacts_url: reqwest::Url,
    pub organizations_url: reqwest::Url,
    pub converter_url: Option<String>,
    pub converter_secret: Option<String>,
    pub ting_url: Option<String>,
    pub ting_app_id: String,
    pub ting_timeout: Duration,
    pub postmark_token: Option<String>,
    pub postmark_url: String,
    pub mail_from: String,
    pub accounts_webhook_secret: Option<String>,
}

fn trim_url(s: String) -> String {
    s.trim().trim_end_matches('/').to_string()
}

const DATABASE_URL: (&str, &str) = (
    "PRESENT_DATABASE_URL",
    "a Postgres URL, e.g. postgres://present@127.0.0.1:5490/present",
);

fn missing((name, example): (&str, &str)) -> String {
    format!("{name} is not set: set it to {example}.")
}

fn from_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// The one setting `migrate` needs.
pub fn database_url_from_env() -> Result<String, Vec<String>> {
    from_env(DATABASE_URL.0).ok_or_else(|| vec![missing(DATABASE_URL)])
}

/// What `move-data` needs.
pub struct MoveData {
    pub database_url: String,
    pub from: PathBuf,
    pub bucket: String,
    pub endpoint: Option<String>,
}

impl MoveData {
    pub fn from_env() -> Result<Self, Vec<String>> {
        let needed = [
            DATABASE_URL,
            ("PRESENT_DATA_DIR", "the folder the files are in today"),
            ("PRESENT_FILES_BUCKET", "the bucket they are copied to"),
        ];
        let problems: Vec<String> = needed
            .into_iter()
            .filter(|(name, _)| from_env(name).is_none())
            .map(missing)
            .collect();
        let [Some(database_url), Some(from), Some(bucket)] = needed.map(|(name, _)| from_env(name))
        else {
            return Err(problems);
        };
        Ok(Self {
            database_url,
            from: from.into(),
            bucket,
            endpoint: from_env("PRESENT_FILES_ENDPOINT"),
        })
    }
}

impl Config {
    /// Reads the environment. On failure returns one line per problem.
    pub fn from_env() -> Result<Self, Vec<String>> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, Vec<String>> {
        let mut problems = Vec::new();
        let get = |k: &str| {
            get(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let mut required = |k: &str, example: &str| match get(k) {
            Some(v) => v,
            None => {
                problems.push(missing((k, example)));
                String::new()
            }
        };
        let database_url = required(DATABASE_URL.0, DATABASE_URL.1);
        let app_secret = required(
            "PRESENT_APP_SECRET",
            "the present app's secret at Silicon Accounts (sa_app_...)",
        );
        let (files_bucket, data_dir) = (
            get("PRESENT_FILES_BUCKET"),
            get("PRESENT_DATA_DIR").map(PathBuf::from),
        );
        if files_bucket.is_none() && data_dir.is_none() {
            problems.push("PRESENT_FILES_BUCKET is not set: set it to the S3 bucket for uploaded files, or PRESENT_DATA_DIR to a folder for them, e.g. .dev/data.".into());
        }
        let bind_raw = get("PRESENT_BIND").unwrap_or_else(|| "127.0.0.1:4321".into());
        let bind = match bind_raw.parse::<SocketAddr>() {
            Ok(b) => b,
            Err(_) => {
                problems.push(format!("PRESENT_BIND is `{bind_raw}`, which isn't an address: use host:port, e.g. 127.0.0.1:4321."));
                "127.0.0.1:4321".parse().expect("valid default")
            }
        };
        let converter_url = get("PRESENT_CONVERTER_URL").map(trim_url);
        let converter_secret = get("CONVERTER_SECRET");
        if converter_url.is_some() && converter_secret.is_none() {
            problems.push("CONVERTER_SECRET is not set but PRESENT_CONVERTER_URL is: set it to the converter's shared secret.".into());
        }
        let mut number =
            |k: &str, default: u64, from: u64, to: u64| match get(k).map(|v| v.parse::<u64>()) {
                None => default,
                Some(Ok(n)) if (from..=to).contains(&n) => n,
                Some(_) => {
                    problems.push(format!(
                        "{k} must be a whole number from {from} to {to}, e.g. {default}."
                    ));
                    default
                }
            };
        let database_connections = number("PRESENT_DATABASE_CONNECTIONS", 5, 2, 100) as u32;
        let stop_wait = Duration::from_secs(number("PRESENT_STOP_WAIT_SECONDS", 5, 0, 20));
        let ting_timeout = match get("PRESENT_TING_TIMEOUT_SECONDS").map(|v| v.parse::<u64>()) {
            None => Duration::from_secs(15),
            Some(Ok(s)) if s > 0 => Duration::from_secs(s),
            Some(_) => {
                problems.push("PRESENT_TING_TIMEOUT_SECONDS must be a whole number of seconds above 0, e.g. 15.".into());
                Duration::from_secs(15)
            }
        };
        // Sign-ins and proofs go to these, so they are https (http on this machine only).
        let mut backend = |endpoint: &Endpoint| {
            let url = endpoints::usable(&endpoint.resolve(get));
            if url.is_none() {
                problems.push(format!(
                    "{} must be an HTTPS address (HTTP on loopback).",
                    endpoint.name
                ));
            }
            url
        };
        let contacts_url = backend(&CONTACTS_BACKEND);
        let organizations_url = backend(&ORGANIZATIONS_BACKEND);
        backend(&ACCOUNTS_BACKEND);
        let accounts_backend_url = ACCOUNTS_BACKEND.resolve(get);
        // The issuer is a name of its own: never built from the address Accounts is called at.
        let accounts_issuer = (accounts_backend_url == ACCOUNTS_BACKEND.address)
            .then(|| endpoints::ACCOUNTS_ISSUER.into());
        for (url, name) in [
            (&contacts_url, CONTACTS_BACKEND.name),
            (&organizations_url, ORGANIZATIONS_BACKEND.name),
        ] {
            if url.as_ref().is_some_and(|u| u.path() != "/") {
                problems.push(format!("{name} must be an address without a path."));
            }
        }
        let postmark_url = get("PRESENT_POSTMARK_URL")
            .map(trim_url)
            .unwrap_or_else(|| "https://api.postmarkapp.com".into());
        if endpoints::usable(&postmark_url).is_none() {
            problems
                .push("PRESENT_POSTMARK_URL must be an HTTPS address (HTTP on loopback).".into());
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Config {
            database_url,
            database_connections,
            bind,
            stop_wait,
            public_url: PRESENT_BACKEND.resolve(get),
            web_url: PRESENT.resolve(get),
            files_bucket,
            files_endpoint: get("PRESENT_FILES_ENDPOINT"),
            data_dir,
            accounts_issuer,
            accounts_backend_url,
            app_id: get("PRESENT_APP_ID").unwrap_or_else(|| "present".into()),
            app_secret,
            organizations_url: organizations_url.expect("validated Organizations origin"),
            contacts_url: contacts_url.expect("validated Contacts origin"),
            iris_url: IRIS.resolve(get),
            converter_url,
            converter_secret,
            ting_url: TING_BACKEND.from_settings(get),
            ting_app_id: get("PRESENT_TING_APP_ID").unwrap_or_else(|| "ting".into()),
            ting_timeout,
            postmark_token: get("PRESENT_POSTMARK_TOKEN"),
            postmark_url,
            mail_from: get("PRESENT_MAIL_FROM")
                .unwrap_or_else(|| "present@teamofsilicons.com".into()),
            accounts_webhook_secret: get("PRESENT_ACCOUNTS_WEBHOOK_SECRET"),
        })
    }

    /// The website's origin, exactly as a browser names it in `Origin`.
    pub fn site_origin(&self) -> String {
        reqwest::Url::parse(&self.web_url)
            .map(|u| u.origin().ascii_serialization())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn names_every_missing_setting() {
        let err = Config::from_lookup(|_| None).unwrap_err();
        let all = err.join("\n");
        for k in [
            "PRESENT_DATABASE_URL",
            "PRESENT_FILES_BUCKET",
            "PRESENT_DATA_DIR",
            "PRESENT_APP_SECRET",
        ] {
            assert!(all.contains(k), "{all}");
        }
    }

    fn with(extra: &[(&str, &str)]) -> Result<Config, Vec<String>> {
        let mut env: HashMap<String, String> = [
            ("PRESENT_DATABASE_URL", "postgres://x"),
            ("PRESENT_DATA_DIR", "/tmp/x"),
            ("PRESENT_APP_SECRET", "s"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .into();
        env.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        Config::from_lookup(|k| env.get(k).cloned())
    }

    #[test]
    fn addresses_default_to_team_of_silicons_with_a_backend_each() {
        let c = with(&[]).unwrap();
        assert_eq!(c.public_url, "https://backend.present.teamofsilicons.com");
        assert_eq!(c.web_url, "https://present.teamofsilicons.com");
        assert_eq!(c.site_origin(), "https://present.teamofsilicons.com");
        assert_eq!(
            c.accounts_backend_url,
            "https://backend.accounts.teamofsilicons.com"
        );
        assert_eq!(
            c.accounts_issuer.as_deref(),
            Some("https://accounts.teamofsilicons.com"),
            "the issuer keeps its name"
        );
        assert_eq!(
            c.contacts_url.as_str(),
            "https://backend.contacts.teamofsilicons.com/"
        );
        assert_eq!(
            c.organizations_url.as_str(),
            "https://backend.organizations.teamofsilicons.com/"
        );
        assert_eq!(c.app_id, "present");
        assert_eq!(c.bind.port(), 4321);
        assert_eq!(
            (c.database_connections, c.stop_wait),
            (5, Duration::from_secs(5))
        );
        assert!(c.ting_url.is_none());
        assert_eq!(c.iris_url, "https://iris.teamofsilicons.com");
    }

    #[test]
    fn your_own_accounts_needs_only_its_address() {
        let c = with(&[(
            "SILICON_ACCOUNTS_BACKEND_URL",
            "https://backend.accounts.example.com",
        )])
        .unwrap();
        assert_eq!(
            c.accounts_backend_url,
            "https://backend.accounts.example.com"
        );
        assert_eq!(
            c.accounts_issuer, None,
            "the issuer is read from that Accounts"
        );
        for bad in [
            "http://accounts.example.com",
            "http://localhost.example.com",
            "https://a:b@accounts.example.com",
        ] {
            let problems = with(&[("SILICON_ACCOUNTS_BACKEND_URL", bad)]).unwrap_err();
            assert_eq!(
                problems,
                ["SILICON_ACCOUNTS_BACKEND_URL must be an HTTPS address (HTTP on loopback)."],
                "{bad}"
            );
        }
    }

    /// The names the cluster sets (apps/present/production in silicon-infrastructure). A new version must start with them.
    #[test]
    fn it_starts_with_the_settings_of_the_cluster() {
        let c = Config::from_lookup(|k| {
            Some(
                match k {
                    "PRESENT_DATABASE_URL" => "postgres://x",
                    "PRESENT_APP_SECRET" | "CONVERTER_SECRET" | "PRESENT_POSTMARK_TOKEN" => "s",
                    "PRESENT_ACCOUNTS_WEBHOOK_SECRET" => "whsec_x",
                    "PRESENT_FILES_BUCKET" => "files",
                    "PRESENT_CONVERTER_URL" => "http://present-converter:8080",
                    "PRESENT_MAIL_FROM" => "present@example.com",
                    "PRESENT_BIND" => "0.0.0.0:8080",
                    "SILICON_TING_BACKEND_URL" => "https://backend.ting.teamofsilicons.com",
                    _ => return None,
                }
                .into(),
            )
        })
        .unwrap();
        assert_eq!(
            c.converter_url.as_deref(),
            Some("http://present-converter:8080")
        );
        assert!(c.ting_url.is_some() && c.postmark_token.is_some() && c.files_bucket.is_some());
    }
}
