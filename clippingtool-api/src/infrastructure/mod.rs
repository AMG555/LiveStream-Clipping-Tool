//! Application infrastructure: shared state, router, middleware, health check.

pub mod router;
pub mod rate_limit;
pub mod security;
pub mod security_headers;
pub mod state;

pub use state::AppState;
