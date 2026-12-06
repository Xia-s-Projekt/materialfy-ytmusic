//! Native Rust YouTube Music InnerTube API client + parsers + artwork engine,
//! modeled on Metrolist / innertubex.

pub mod artwork;
pub mod client;
pub mod http;
pub mod innertube;
pub mod innertube_client;
pub mod link;
pub mod map;
pub mod parsers;
pub mod util;

pub use client::{SessionCheck, YtClient, YtError};
pub use http::{Http, WebApiLimits};
/// Compat alias for old sf-api::ApiError uses.
pub type ApiError = YtError;
