//! The machine-readable reference. The guide and its chapters are pages, so the website serves them.
use crate::state::AppState;
use axum::{Router, routing::get};

pub fn routes() -> Router<AppState> {
    Router::new().route(
        "/openapi.json",
        get(|| async {
            (
                [("content-type", "application/json")],
                include_str!("../../../../docs/openapi.json"),
            )
        }),
    )
}
