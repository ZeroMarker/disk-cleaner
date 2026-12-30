use std::collections::HashMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(crate) fn home_dir_opt() -> Option<PathBuf> {
    env_path("HOME").or_else(|| env_path("USERPROFILE"))
}

pub(crate) fn home_dir() -> PathBuf {
    // `cache` refuses to run without a home directory, so the fallback is
    // only reached by helpers called outside that command.
    home_dir_opt().unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn xdg_cache_dir(home: &Path) -> PathBuf {
    env_path("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache"))
}

pub(crate) fn command_path(cmd: &str, args: &[&str]) -> anyhow::Result<Option<PathBuf>> {
    // The same lookup is made by several callers (for example `go env` and
    // `gem env`); each spawns a process, so remember the answers.
    static CACHE: OnceLock<Mutex<HashMap<String, Option<PathBuf>>>> = OnceLock::new();
    let key = format!("{cmd} {}", args.join(" "));
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().unwrap().get(&key) {
        return Ok(hit.clone());
    }
    let result = run_path_command(cmd, args)?;
    cache.lock().unwrap().insert(key, result.clone());
    Ok(result)
}

fn run_path_command(cmd: &str, args: &[&str]) -> anyhow::Result<Option<PathBuf>> {
    let output = match timed_output(cmd, args, timeout("DCLEAN_LOOKUP_TIMEOUT_SECS", 10)?) {
        Ok(output) => output,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => anyhow::bail!("{cmd} lookup failed: {e}"),
    };
    if !output.status.success() {
        return Ok(None);
    }
    let value = String::from_utf8(output.stdout)?;
    let value = value.trim();
    Ok((!value.is_empty()).then(|| PathBuf::from(value)))
}

pub(crate) fn timeout(var: &str, default: u64) -> anyhow::Result<Duration> {
    let secs = match std::env::var(var) {
        Ok(value) => value
            .parse::<std::num::NonZeroU64>()
            .map_err(|_| anyhow::anyhow!("{var} must be a positive integer"))?
            .get(),
        Err(std::env::VarError::NotPresent) => default,
        Err(e) => return Err(e.into()),
    };
    Ok(Duration::from_secs(secs))
}

// Drain both streams concurrently so a full pipe cannot stall the command.
// Descendants can inherit pipes, so bound the wait for EOF as well.
fn drain(mut stream: impl Read + Send + 'static) -> mpsc::Receiver<io::Result<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut data = Vec::new();
        let result = stream.read_to_end(&mut data).map(|_| data);
        let _ = tx.send(result);
    });
    rx
}

pub(crate) fn timed_output(cmd: &str, args: &[&str], limit: Duration) -> io::Result<Output> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let start = Instant::now();
    let stdout = drain(child.stdout.take().unwrap());
    let stderr = drain(child.stderr.take().unwrap());
    let remaining = || limit.saturating_sub(start.elapsed());
    let expired = || {
        io::Error::new(
            io::ErrorKind::TimedOut,
            format!("{cmd} timed out after {limit:?}"),
        )
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if !remaining().is_zero() => {
                std::thread::sleep(remaining().min(Duration::from_millis(10)))
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result.err().unwrap_or_else(expired));
            }
        }
    };
    let read = |rx: mpsc::Receiver<io::Result<Vec<u8>>>| {
        rx.recv_timeout(remaining()).map_err(|_| expired())?
    };
    Ok(Output {
        status,
        stdout: read(stdout)?,
        stderr: read(stderr)?,
    })
}
