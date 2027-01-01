//! `openraidd` — local OpenRAID control daemon.
//!
//! On Unix this binds a private Unix-domain socket and serves the control API
//! job and event methods from memory with a bounded concurrent accept loop.
//! The Windows named-pipe service host is part of the Windows service work
//! (issue #68); this binary currently exits with a clear message on Windows.

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
    {
        unix::run()
    }
    #[cfg(not(all(unix, any(target_os = "linux", target_os = "macos"))))]
    {
        eprintln!(
            "openraidd: the Windows named-pipe daemon is not implemented yet; Windows service integration is tracked by issue #68. The openraid-control WindowsServer transport can be hosted by the Windows service."
        );
        ExitCode::from(1)
    }
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
mod unix {
    use std::io::Write;
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::Duration;

    use openraid_control::daemon::{Daemon, DaemonConfig, MAX_CONNECTIONS_LIMIT};

    const USAGE: &str = "\
usage: openraidd [options]

Local OpenRAID control daemon over a Unix-domain socket.

Options:
  --socket <path>             Unix-domain socket path (or OPENRAID_CONTROL_SOCKET)
  --max-connections <n>       Maximum concurrent connections (default 16, 1-1024)
  --idle-timeout-ms <ms>      Close connections idle between requests (default 30000)
  --request-timeout-ms <ms>   Deadline for one request read and response write (default 10000)
  --shutdown-grace-ms <ms>    Wait for active connections on shutdown (default 5000)
  --quiet                     Do not log connection lifecycle events
  -h, --help                  Show this help
  --version                   Show the version

The socket's parent directory is created with mode 0700 if missing and must be a
private directory owned by the current user; the daemon refuses a shared or
symlinked directory. The socket itself is mode 0600. Jobs and events are held in
memory and do not survive a restart. Exit codes: 0 clean shutdown, 1 runtime
error, 2 usage error.";

    const VERSION: &str = env!("CARGO_PKG_VERSION");
    const MAX_TIMEOUT_MS: u64 = 86_400_000;

    static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

    extern "C" fn handle_signal(_signal: libc::c_int) {
        SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
    }

    pub(super) fn run() -> ExitCode {
        match run_inner() {
            Ok(code) => code,
            Err((code, message)) => {
                let _ = writeln!(std::io::stderr(), "openraidd: {message}");
                ExitCode::from(code)
            }
        }
    }

    fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, (u8, String)> {
        *index += 1;
        args.get(*index)
            .cloned()
            .ok_or_else(|| (2, format!("{flag} requires a value")))
    }

    fn parse_millis(value: &str, name: &str, allow_zero: bool) -> Result<Duration, (u8, String)> {
        let millis = value.parse::<u64>().map_err(|_| {
            (
                2,
                format!("{name} must be a non-negative integer, got {value:?}"),
            )
        })?;
        if !allow_zero && millis == 0 {
            return Err((2, format!("{name} must be greater than zero")));
        }
        if millis > MAX_TIMEOUT_MS {
            return Err((2, format!("{name} must not exceed {MAX_TIMEOUT_MS} ms")));
        }
        Ok(Duration::from_millis(millis))
    }

    fn install_signal_handlers() -> Result<(), (u8, String)> {
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handle_signal as *const () as usize;
            libc::sigemptyset(&mut action.sa_mask);
            action.sa_flags = 0;
            for signal in [libc::SIGINT, libc::SIGTERM] {
                if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                    return Err((
                        1,
                        format!(
                            "cannot install signal handler: {}",
                            std::io::Error::last_os_error()
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    fn run_inner() -> Result<ExitCode, (u8, String)> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut socket: Option<String> = None;
        let mut max_connections = 16usize;
        let mut idle_timeout = Duration::from_millis(30_000);
        let mut request_timeout = Duration::from_millis(10_000);
        let mut shutdown_grace = Duration::from_millis(5_000);
        let mut quiet = false;

        let mut index = 0;
        while index < args.len() {
            match args[index].as_str() {
                "--socket" => socket = Some(take_value(&args, &mut index, "--socket")?),
                "--max-connections" => {
                    let value = take_value(&args, &mut index, "--max-connections")?;
                    max_connections = value.parse::<usize>().map_err(|_| {
                        (
                            2,
                            format!("--max-connections must be an integer, got {value:?}"),
                        )
                    })?;
                    if max_connections == 0 || max_connections > MAX_CONNECTIONS_LIMIT {
                        return Err((
                            2,
                            format!(
                                "--max-connections must be between 1 and {MAX_CONNECTIONS_LIMIT}"
                            ),
                        ));
                    }
                }
                "--idle-timeout-ms" => {
                    let value = take_value(&args, &mut index, "--idle-timeout-ms")?;
                    idle_timeout = parse_millis(&value, "--idle-timeout-ms", false)?;
                }
                "--request-timeout-ms" => {
                    let value = take_value(&args, &mut index, "--request-timeout-ms")?;
                    request_timeout = parse_millis(&value, "--request-timeout-ms", false)?;
                }
                "--shutdown-grace-ms" => {
                    let value = take_value(&args, &mut index, "--shutdown-grace-ms")?;
                    shutdown_grace = parse_millis(&value, "--shutdown-grace-ms", true)?;
                }
                "--quiet" => quiet = true,
                "-h" | "--help" => {
                    println!("{USAGE}");
                    return Ok(ExitCode::SUCCESS);
                }
                "--version" => {
                    println!("openraidd {VERSION}");
                    return Ok(ExitCode::SUCCESS);
                }
                other => {
                    return Err((2, format!("unknown option: {other}")));
                }
            }
            index += 1;
        }

        let socket = socket
            .filter(|path| !path.is_empty())
            .or_else(|| {
                std::env::var("OPENRAID_CONTROL_SOCKET")
                    .ok()
                    .filter(|path| !path.is_empty())
            })
            .ok_or_else(|| {
                (
                    2,
                    "no control endpoint: pass --socket <path> or set OPENRAID_CONTROL_SOCKET"
                        .to_string(),
                )
            })?;

        install_signal_handlers()?;

        let mut config = DaemonConfig::new(socket);
        config.max_connections = max_connections;
        config.idle_timeout = idle_timeout;
        config.request_timeout = request_timeout;
        config.shutdown_grace = shutdown_grace;
        config.log_events = !quiet;
        let daemon = Daemon::new(config).map_err(|error| (1, format!("cannot start: {error}")))?;
        let handle = daemon.handle();
        let watcher = thread::spawn(move || {
            while !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(50));
            }
            handle.shutdown();
        });
        let result = daemon.run();
        SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
        let _ = watcher.join();
        match result {
            Ok(()) => Ok(ExitCode::SUCCESS),
            Err(error) => Err((1, format!("daemon error: {error}"))),
        }
    }
}
