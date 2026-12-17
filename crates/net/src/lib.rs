//! Zero-dependency networking primitives shared by the `voice` and `llm`
//! crates: a blocking HTTP/1.1 client (plus `https://` via system `curl`),
//! a minimal JSON string codec and bearer-auth header construction.

pub mod auth;
pub mod http;
pub mod http_raw;
pub mod https;
pub mod json;
