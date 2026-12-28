//! The catalog response path: shipped functions from `gfn.rs`, `gfn/catalog.rs`,
//! `gfn/catalog_actions.rs` and `catalog_types.rs`, from response bytes to serialized games.
//!
//!     catalog parity CASES     print one line per length-prefixed document in CASES
//!     catalog bench JSON N     time N passes over one document, then the JSON parse on its own

use std::hint::black_box;
use std::io::Write as _;
use std::time::Instant;

#[allow(dead_code, clippy::all)]
#[path = "../../../../native/opennow-core/src/catalog_types.rs"]
mod catalog_types;

#[allow(dead_code, clippy::all)]
mod gfn {
    use serde_json::Value;

    #[derive(Debug)]
    pub struct ServiceError {
        pub code: &'static str,
        pub message: String,
    }

    include!(concat!(env!("OUT_DIR"), "/gfn_items.rs"));

    mod catalog_actions {
        use serde_json::Value;
        include!(concat!(env!("OUT_DIR"), "/catalog_actions_items.rs"));
    }

    pub mod catalog {
        use super::*;
        use serde_json::json;
        use std::collections::HashMap;
        include!(concat!(env!("OUT_DIR"), "/catalog_items.rs"));

        /// `catalog_payload_with_budget` once the body is in memory, then the `library_catalog`
        /// mapping. The shipped function takes a `reqwest::Response`, so these lines are restated.
        pub fn games_from_response(bytes: &[u8]) -> Result<Vec<Value>, ServiceError> {
            if bytes.len() > 4 * 1024 * 1024 {
                return Err(ServiceError {
                    code: "catalog_response_too_large",
                    message: "Catalog response exceeds the receive budget".into(),
                });
            }
            let payload: Value = serde_json::from_slice(bytes).map_err(|_| ServiceError {
                code: "invalid_upstream_response",
                message: "Catalog response is not valid JSON".into(),
            })?;
            if payload["errors"].as_array().is_some_and(|errors| !errors.is_empty()) {
                return Err(ServiceError {
                    code: "graphql_error",
                    message: "The catalog query returned GraphQL errors".into(),
                });
            }
            complete_games(&payload["data"]["apps"]["items"])
        }
    }
}

use gfn::catalog::games_from_response;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&args[1]).expect("input file");
    if args[0] == "parity" {
        let mut out = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
            at += 4;
            match games_from_response(&bytes[at..at + len]) {
                Ok(games) => serde_json::to_writer(&mut out, &games).unwrap(),
                Err(error) => write!(out, "error {}: {}", error.code, error.message).unwrap(),
            }
            out.push(b'\n');
            at += len;
        }
        std::io::stdout().write_all(&out).unwrap();
        return;
    }
    let samples: usize = args[2].parse().expect("sample count");
    for _ in 0..samples {
        let start = Instant::now();
        let games = games_from_response(black_box(&bytes)).expect("valid catalog");
        let encoded = black_box(serde_json::to_vec(&games).unwrap());
        drop(games);
        let elapsed = start.elapsed().as_nanos();
        let start = Instant::now();
        drop(black_box(serde_json::from_slice::<serde_json::Value>(black_box(&bytes)).unwrap()));
        let parse = start.elapsed().as_nanos();
        println!("{elapsed} {} {parse}", encoded.len());
    }
}
