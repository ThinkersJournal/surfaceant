//! `surfaceant-front --apex <zone> --cert <key+chain.pem> [--bind <addr:port>] [--upstream <loopback addr:port>] [--allow-admin]`

use std::{process::ExitCode, time::Duration};

use surfaceant_edge::{
    alert::Stderr,
    front::{FrontConfig, serve},
    rate::Limit,
};

const USAGE: &str = "usage: surfaceant-front --apex <zone> --cert <key+chain.pem> [--bind <addr:port>] [--upstream <loopback addr:port>] [--allow-admin]";

fn config(args: &[String]) -> Option<FrontConfig> {
    let arg = |n: &str| {
        args.iter()
            .position(|a| a == n)
            .and_then(|i| args.get(i + 1))
    };
    Some(FrontConfig {
        apex: arg("--apex")?.trim_end_matches('.').to_ascii_lowercase(),
        cert: arg("--cert")?.into(),
        bind: arg("--bind").map_or("127.0.0.1:8443", |s| s).parse().ok()?,
        upstream: arg("--upstream")
            .map_or("127.0.0.1:8793", |s| s)
            .parse()
            .ok()?,
        handshake_timeout: Duration::from_secs(10),
        max_connections: 4096,
        max_per_source: 64,
        alerts: std::sync::Arc::new(Stderr),
        rate: Some(Limit {
            burst: 50.0,
            per_sec: 10.0,
        }),
        request_rate: Some(Limit {
            burst: 100.0,
            per_sec: 20.0,
        }),
        idle_timeout: Duration::from_secs(60),
        request_timeout: Duration::from_secs(60),
        write_stall_timeout: Duration::from_secs(60),
        upgraded_idle_timeout: Duration::from_secs(120),
        allow_admin: args.iter().any(|a| a == "--allow-admin"),
    })
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let Some(cfg) = config(&args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match serve(cfg).await {
        Ok((addr, task)) => {
            eprintln!("surfaceant-front: tls on {addr}");
            let _ = tokio::signal::ctrl_c().await;
            task.abort();
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("surfaceant-front: {e}");
            ExitCode::FAILURE
        }
    }
}
