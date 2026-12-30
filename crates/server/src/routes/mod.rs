//! The routes, one file per group, as the Bun server had them (`server/routes/*.ts`). A group that is not ported yet
//! has an empty router: its paths answer 501.

use std::sync::Arc;

use axum::Router;

use crate::App;

pub mod brain;
pub mod chat;
pub mod config;
pub mod debug;
pub mod events;
pub mod herdr;
pub mod live;
pub mod mcp;
pub mod orchestra;
pub mod plugins;
pub mod rooms;
pub mod sessions;
pub mod signin;
pub mod system;
pub mod team;
pub mod team_control;
pub mod term;
pub mod timings;
pub mod users;

pub type Routes = Router<Arc<App>>;

pub fn all() -> Routes {
    [
        sessions::routes(),
        live::routes(),
        herdr::routes(),
        system::routes(),
        events::routes(),
        config::routes(),
        plugins::routes(),
        rooms::routes(),
        team::routes(),
        team_control::routes(),
        brain::routes(),
        orchestra::routes(),
        chat::routes(),
        users::routes(),
        signin::routes(),
        mcp::routes(),
        debug::routes(),
        timings::routes(),
        term::routes(),
    ]
    .into_iter()
    .fold(Router::new(), Router::merge)
}
