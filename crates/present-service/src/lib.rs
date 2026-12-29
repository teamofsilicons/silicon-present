//! Silicon Present's service: the API, live sync, storage, sharing, comments, versions, Ting and presentations.
//! See docs/architecture.md ("The service") for the contract. No telemetry.

/// A query string built from constant column lists (never from input): audited safe for sqlx.
macro_rules! sql {
    ($($t:tt)*) => { sqlx::AssertSqlSafe(format!($($t)*)) };
}

pub mod access;
pub mod accounts;
pub mod auth;
pub mod bus;
pub mod config;
pub mod converter;
pub mod error;
pub mod extract;
pub mod health;
pub mod ids;
pub mod mail;
pub mod move_data;
pub mod pictures;
pub mod rooms;
pub mod routes;
pub mod state;
pub mod storage;
pub mod store;
pub mod tickets;
pub mod ting_sessions;
pub mod tings;
pub mod viewers;
pub mod views;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use silicon_accounts_client::AccountsClient;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

pub use config::Config;
pub use state::{AppState, Deps};

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

fn configure_tls() {
    // Reqwest and Ting's WebSocket client enable different Rustls providers.
    // Select one before any implicit TLS builder runs; preserve a host's choice.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// A pool for Postgres that connects when it is first used. The database may be away when a copy starts: /readyz says so,
/// and the copy works as soon as it answers.
fn pool(database_url: &str, max_connections: u32) -> anyhow::Result<sqlx::PgPool> {
    configure_tls();
    let options: PgConnectOptions = database_url
        .parse()
        .map_err(|_| anyhow::anyhow!("PRESENT_DATABASE_URL isn't a Postgres URL, e.g. postgres://present@127.0.0.1:5490/present"))?;
    // Copies wait for each other's row locks (rooms.rs). One that hangs in the middle of a change must not block a deck.
    let options = options.options([
        ("lock_timeout", "10s"),
        ("idle_in_transaction_session_timeout", "15s"),
    ]);
    Ok(PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(10))
        .connect_lazy_with(options))
}

/// Connects to Postgres. Never changes the database: `present-service migrate` does that.
pub async fn connect(database_url: &str, max_connections: u32) -> anyhow::Result<sqlx::PgPool> {
    let pool = pool(database_url, max_connections)?;
    pool.acquire()
        .await
        .with_context(|| "Silicon Present couldn't connect to PRESENT_DATABASE_URL; is Postgres running (scripts/dev-db.sh start)?")?;
    Ok(pool)
}

/// `present-service migrate`: brings the database up to this version. Run it once before an update; a second run changes
/// nothing, and two at the same time wait for each other.
pub async fn migrate(database_url: &str) -> anyhow::Result<()> {
    let pool = connect(database_url, 1).await?;
    // A migration may wait for another one and may take long. This is the pool's only connection.
    sqlx::raw_sql("set lock_timeout = 0; set idle_in_transaction_session_timeout = 0")
        .execute(&pool)
        .await?;
    MIGRATOR
        .run(&pool)
        .await
        .context("running the database migrations failed")?;
    tracing::info!(
        "the database has all {} migrations",
        MIGRATOR.iter().count()
    );
    pool.close().await;
    Ok(())
}

fn accounts_client(cfg: &Config) -> anyhow::Result<AccountsClient> {
    AccountsClient::builder()
        .base_url(cfg.accounts_backend_url.clone())
        .timeout(Duration::from_secs(15))
        .user_agent(format!("silicon-present/{}", env!("CARGO_PKG_VERSION")))
        .max_retries(1)
        .build()
        .map_err(|e| {
            anyhow::anyhow!(
                "The Silicon Accounts address `{}` can't be used: {}",
                cfg.accounts_backend_url,
                e
            )
        })
}

/// The real adapters: Silicon Accounts, Silicon Ting (when configured) and the converter (when configured).
pub fn real_deps(cfg: &Config) -> anyhow::Result<Deps> {
    configure_tls();
    let client = accounts_client(cfg)?;
    if let Some(url) = &cfg.ting_url {
        ting_client::api_origin(url)?;
    }
    let http = reqwest::Client::builder()
        .timeout(cfg.ting_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    Ok(Deps {
        verifier: Arc::new(auth::AccountsTokenVerifier::new(
            client.clone(),
            &cfg.app_id,
            cfg.accounts_issuer.as_deref(),
            &cfg.app_secret,
        )),
        directory: Arc::new(accounts::AccountsAppDirectory {
            client: client.clone(),
            app_id: cfg.app_id.clone(),
            app_secret: cfg.app_secret.clone(),
        }),
        ting: cfg.ting_url.clone().map(|url| {
            Arc::new(tings::HttpTingSender::new(
                http.clone(),
                url,
                client.clone(),
                cfg.app_id.clone(),
                cfg.app_secret.clone(),
                cfg.ting_app_id.clone(),
            )) as Arc<dyn tings::TingSender>
        }),
        converter: match (&cfg.converter_url, &cfg.converter_secret) {
            (Some(url), Some(secret)) => Some(Arc::new(converter::HttpConverter {
                http: reqwest::Client::builder()
                    .timeout(Duration::from_secs(300))
                    .build()?,
                url: url.clone(),
                secret: secret.clone(),
            }) as Arc<dyn converter::Converter>),
            _ => None,
        },
    })
}

/// Starts the background workers (Ting and email outbox, the other copies, presence expiry, idle rooms). Returns the ones that finish their current
/// item and end when this copy is told to stop, so that stopping can wait for them.
pub fn spawn_workers(st: &AppState) -> Vec<tokio::task::JoinHandle<()>> {
    tokio::spawn(rooms::run_upkeep(st.clone()));
    tokio::spawn(bus::run_sender(st.clone()));
    tokio::spawn(bus::run_listener(st.clone()));
    vec![
        tokio::spawn(tings::run_worker(st.clone())),
        tokio::spawn(mail::run_worker(st.clone())),
    ]
}

/// Serves the API on a bound listener until this copy is told to stop. Then it still answers for `stop_wait`, because
/// whoever sends requests here needs a moment to notice, and finishes the running requests.
pub async fn serve(listener: tokio::net::TcpListener, st: AppState) -> std::io::Result<()> {
    let (stopping, wait) = (st.stopping.clone(), st.cfg.stop_wait);
    let svc = routes::service(st.clone());
    axum::serve(
        listener,
        axum::ServiceExt::<axum::extract::Request>::into_make_service(svc),
    )
    .with_graceful_shutdown(async move {
        stopping.cancelled().await;
        tokio::time::sleep(wait).await;
    })
    .await?;
    // Changes whose caller hung up have no connection that the server would have waited for.
    st.changes.close();
    st.changes.wait().await;
    Ok(())
}

/// The longest a copy takes to stop, counted from the signal. What still runs then is cut off.
const STOP_WITHIN: Duration = Duration::from_secs(25);

/// Resolves on SIGTERM (how a pod is stopped) or Ctrl-C.
async fn told_to_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let (Ok(mut term), Ok(mut int)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) {
            tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// `present-service serve`: adapters, workers, listen, and a clean stop.
pub async fn run(cfg: Config) -> anyhow::Result<()> {
    if let (None, Some(dir)) = (&cfg.files_bucket, &cfg.data_dir) {
        std::fs::create_dir_all(dir.join("assets"))
            .with_context(|| format!("PRESENT_DATA_DIR `{}` can't be created", dir.display()))?;
    }
    let pool = pool(&cfg.database_url, cfg.database_connections)?;
    let deps = real_deps(&cfg)?;
    let bind = cfg.bind;
    let st = AppState::new(cfg, pool, deps);
    let listener = tokio::net::TcpListener::bind(bind).await.with_context(|| {
        format!("can't listen on {bind} (PRESENT_BIND); is something else using it?")
    })?;
    let stopping = st.stopping.clone();
    tokio::spawn({
        let stopping = stopping.clone();
        async move {
            told_to_stop().await;
            tracing::info!("told to stop: not ready any more, finishing what runs");
            stopping.cancel();
        }
    });
    let workers = tokio::spawn({
        let st = st.clone();
        async move {
            if health::database_ready(&st).await {
                futures::future::join_all(spawn_workers(&st)).await;
            }
        }
    });
    tracing::info!("Silicon Present service listening on http://{bind}");
    let work = async {
        serve(listener, st.clone()).await?;
        let _ = workers.await;
        anyhow::Ok(())
    };
    let too_long = async {
        stopping.cancelled().await;
        tokio::time::sleep(STOP_WITHIN).await;
    };
    tokio::select! {
        done = work => {
            done?;
            tracing::info!("stopped");
        }
        () = too_long => tracing::warn!("stopped after {} seconds with work still running", STOP_WITHIN.as_secs()),
    }
    Ok(())
}
