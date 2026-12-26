//! `present-service`: run Silicon Present's service. Configuration is all environment; `--help` lists it.

use present_service::{Config, config, config::ENV_HELP};

fn started() {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx=warn".into()))
        .init();
}

/// The settings, or the end of the program with a line for each problem.
fn settings<T>(found: Result<T, Vec<String>>) -> T {
    found.unwrap_or_else(|problems| {
        for p in problems {
            tracing::error!("can't start, a setting is wrong: {p}");
        }
        tracing::error!("see `present-service --help` for every setting");
        std::process::exit(2);
    })
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{ENV_HELP}");
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("present-service {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] | ["serve"] => {
            started();
            present_service::run(settings(Config::from_env())).await
        }
        ["migrate"] => {
            started();
            present_service::migrate(&settings(config::database_url_from_env())).await
        }
        ["move-data"] => {
            started();
            present_service::move_data::run(settings(config::MoveData::from_env())).await
        }
        other => {
            eprintln!("present-service knows `serve` (also without a command), `migrate` and `move-data`, not `{}`. See `present-service --help`.", other.join(" "));
            std::process::exit(2);
        }
    };
    if let Err(e) = done {
        tracing::error!("present-service stopped: {e:#}");
        std::process::exit(1);
    }
}
