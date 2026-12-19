pub mod api;
pub mod http;
pub mod security;

use std::io;
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::engine::Blink;

use self::api::{handle_request, WebState};
use self::http::{spawn_http_server, HttpRequest, ServerHandle};
use self::security::generate_random_hex;

pub const DEFAULT_WEB_PORT: u16 = 4173;

static SHUTDOWN_SIGNAL: AtomicBool = AtomicBool::new(false);

pub struct WebConfig {
    pub home: PathBuf,
    pub notebook: Option<String>,
    pub port: Option<u16>,
    pub open_browser: bool,
}

pub struct RunningServer {
    pub addr: SocketAddr,
    pub token: String,
    pub bootstrap_token: String,
    pub initial_notebook: String,
    handle: ServerHandle,
}

impl RunningServer {
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    pub fn url(&self) -> String {
        format!("{}/?token={}", self.base_url(), self.bootstrap_token)
    }

    pub fn stop(mut self) {
        self.handle.stop();
    }
}

pub fn start_server(config: WebConfig) -> io::Result<RunningServer> {
    let engine = Blink::with_home_and_notebook(config.home.clone(), config.notebook.as_deref())?;
    let initial_nb_name = engine.paths().notebook_name.clone();

    let listener = bind_loopback_listener(config.port)?;
    let addr = listener.local_addr()?;
    let token = generate_random_hex(32)?;
    let bootstrap_token = generate_random_hex(32)?;
    let cookie_token = generate_random_hex(32)?;

    let state = Arc::new(WebState::new(
        config.home,
        initial_nb_name.clone(),
        config.notebook,
        token.clone(),
        bootstrap_token.clone(),
        cookie_token,
        addr.port(),
    ));

    let handle = spawn_http_server(
        listener,
        Arc::new(move |req: &HttpRequest| handle_request(&state, req)),
    )?;

    Ok(RunningServer {
        addr,
        token,
        bootstrap_token,
        initial_notebook: initial_nb_name,
        handle,
    })
}

pub fn run_web_command(
    home: PathBuf,
    notebook: Option<String>,
    port: Option<u16>,
    open_browser: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    install_signal_handlers();
    SHUTDOWN_SIGNAL.store(false, Ordering::SeqCst);

    let server = start_server(WebConfig {
        home: home.clone(),
        notebook: notebook.clone(),
        port,
        open_browser,
    })?;

    let url = server.url();
    let nb_display = server.initial_notebook.as_str();
    println!("blink web running for notebook '{nb_display}'");
    println!("  url:   {url} (one-time bootstrap link)");
    println!("  token: {}", server.token);
    println!("  home:  {}", home.display());
    println!("  stop:  press Ctrl+C");

    if open_browser {
        if let Err(err) = launch_browser(&url) {
            eprintln!("note: could not auto-open browser ({err}); open the URL above manually");
        }
    }

    while !SHUTDOWN_SIGNAL.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(100));
    }

    println!("\nstopping blink web...");
    server.stop();
    Ok(())
}

fn bind_loopback_listener(requested_port: Option<u16>) -> io::Result<TcpListener> {
    match requested_port {
        Some(port) => TcpListener::bind(("127.0.0.1", port)),
        None => TcpListener::bind(("127.0.0.1", DEFAULT_WEB_PORT))
            .or_else(|_| TcpListener::bind(("127.0.0.1", 0))),
    }
}

fn launch_browser(url: &str) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(url).spawn()?;
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = url;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "browser launch unsupported on this OS",
        ))
    }
}

#[cfg(unix)]
extern "C" fn handle_shutdown_signal(_sig: libc::c_int) {
    SHUTDOWN_SIGNAL.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
fn install_signal_handlers() {
    unsafe {
        libc::signal(
            libc::SIGINT,
            handle_shutdown_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            handle_shutdown_signal as *const () as libc::sighandler_t,
        );
    }
}

#[cfg(windows)]
extern "system" fn handle_console_ctrl(_ctrl_type: u32) -> i32 {
    SHUTDOWN_SIGNAL.store(true, Ordering::SeqCst);
    1
}

#[cfg(windows)]
fn install_signal_handlers() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(
            handler_routine: Option<extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }
    // SAFETY: `handle_console_ctrl` has the `extern "system"` ABI expected by
    // `SetConsoleCtrlHandler` and only performs an atomic store.
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(handle_console_ctrl), 1);
    }
}

#[cfg(not(any(unix, windows)))]
fn install_signal_handlers() {}
