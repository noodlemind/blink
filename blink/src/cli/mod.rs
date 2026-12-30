pub mod app;
pub mod block;
#[cfg(any(unix, windows))]
pub(crate) mod clipboard;
pub mod composer;
pub mod doc;
pub mod doctor;
pub mod ext;
pub mod io;
pub mod open;
pub mod output;
pub mod prompt;
pub mod repl;
pub mod route;
#[cfg(any(unix, windows))]
pub mod screen;
pub mod todo;

pub use app::{run, run_with_exit_code};
pub use route::{resolve_route, RouteAction};
