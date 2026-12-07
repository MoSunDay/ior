//! Zero-dependency networking primitives shared by the `voice` and `llm`
//! crates: a blocking HTTP/1.1 client, a minimal JSON string codec and
//! bearer-auth header construction. No TLS: endpoints are `http://` LAN
//! services (see docs/NODE04-DEPLOY.md).

pub mod auth;
pub mod http;
pub mod json;
