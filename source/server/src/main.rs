use channelboard_server::{build_state, router, spawn_release_checks};
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let db_path = std::env::var("CHANNELBOARD_DB").unwrap_or_else(|_| "/data/channelboard.db".into());
    let bind = std::env::var("CHANNELBOARD_BIND").unwrap_or_else(|_| "0.0.0.0:8787".into());
    let user = std::env::var("CHANNELBOARD_ADMIN_USER").ok().filter(|u| !u.trim().is_empty()).unwrap_or_else(|| "admin".into());
    let password = std::env::var("CHANNELBOARD_ADMIN_PASSWORD").ok().filter(|p| !p.is_empty());
    let org = std::env::var("CHANNELBOARD_ORG_NAME").unwrap_or_else(|_| "Tivicraft".into());
    let state = match build_state(&db_path, &user, password.as_deref(), &org) {
        Ok(mut s) => {
            if let Ok(repo) = std::env::var("CHANNELBOARD_RELEASE_REPO") {
                s.set_release_repo(&repo);
            }
            Arc::new(s)
        }
        Err(e) => {
            eprintln!("channelboard-server: {e}");
            std::process::exit(1);
        }
    };
    spawn_release_checks(state.clone());
    let listener = tokio::net::TcpListener::bind(&bind).await.expect("can't listen on that address");
    eprintln!("channelboard-server: listening on {bind}");
    axum::serve(listener, router(state).into_make_service_with_connect_info::<std::net::SocketAddr>()).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await.unwrap();
}
