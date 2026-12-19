//! A stand-in for the Creative Downloads gateway, for the terminal recordings in `docs/demo`.
//!
//! It serves made-up data for every call that the recorded commands make: the creations, variants
//! and packages of the publisher "Northwind Studio", the whole publish protocol (package template,
//! draft, rows, negotiation, chunk uploads, file commits, hand-off), community posts, post images
//! and personal access tokens. The state lives in memory, so a publish or a new post
//! shows up in the lists that follow it.
//!
//! ```text
//! cargo run -p cdl --example demo_server -- 127.0.0.1:8787 /tmp/lantern-keep/build
//! CDL_API_URL=http://127.0.0.1:8787 CDL_TOKEN=demo cdl creation list
//! ```
//!
//! With a build folder, the server first writes the demo build of "Lantern Keep" there (see
//! `fixture`) and hashes the files that the previous package already stores, so a publish of that
//! folder commits them without a byte. The server accepts any bearer token, never calls another service and
//! runs until it is stopped. Each refused request leaves one line on stderr (see `gateway`).
//! `docs/demo/render.sh` starts one server for each recording.

mod catalog;
mod creator;
mod fixture;
mod gateway;
mod publish;
mod upload;

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::ExitCode;

use wiremock::matchers::any;
use wiremock::{Mock, MockServer};

use crate::fixture::PreviousFile;
use crate::gateway::Gateway;

const USAGE: &str = "usage: demo_server <address> [<build folder>], \
                     for example: demo_server 127.0.0.1:8787 /tmp/lantern-keep/build";

#[tokio::main]
async fn main() -> ExitCode {
    let server = match start().await {
        Ok(server) => server,
        Err(message) => {
            report(&format!("demo_server: {message}"));
            return ExitCode::FAILURE;
        }
    };
    report(&format!("The demo gateway listens on {}.", server.uri()));
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
    ExitCode::SUCCESS
}

/// The build comes first: the package template names its unchanged files with their hashes.
async fn start() -> Result<MockServer, String> {
    let mut args = std::env::args_os().skip(1);
    let address = args.next().and_then(|value| value.into_string().ok()).ok_or(USAGE)?;
    let build = args.next().map(PathBuf::from);
    if args.next().is_some() {
        return Err(USAGE.to_owned());
    }
    let previous = match build {
        Some(folder) => prepare_build(folder).await?,
        None => Vec::new(),
    };
    let listener = TcpListener::bind(&address)
        .map_err(|error| format!("cannot listen on {address}: {error}"))?;
    let local = listener.local_addr().map_err(|error| error.to_string())?;
    let server = MockServer::builder().listener(listener).disable_request_recording().start().await;
    Mock::given(any())
        .respond_with(Gateway::new(format!("http://{local}"), previous))
        .mount(&server)
        .await;
    Ok(server)
}

/// The build has about 420 MiB to write and hash, so this work runs on the blocking pool
/// (RS-DONT-06).
async fn prepare_build(folder: PathBuf) -> Result<Vec<PreviousFile>, String> {
    tokio::task::spawn_blocking(move || {
        fixture::write(&folder).map_err(|error| {
            format!("cannot write the demo build to {}: {error}", folder.display())
        })?;
        fixture::previous_files(&folder)
            .map_err(|error| format!("cannot hash the demo build in {}: {error}", folder.display()))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[expect(clippy::print_stderr, reason = "the server reports its address and each refused request")]
pub fn report(message: &str) {
    eprintln!("{message}");
}
