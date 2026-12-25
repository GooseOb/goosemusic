//! Child-process helpers and the shared async runtime used by provider backends.

use std::{
    ffi::OsString,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

/// Drain a child pipe to completion, returning what was read. Run it on a
/// helper thread while polling `try_wait` so a chatty child can't deadlock
/// on a full pipe (see [`run_command_with_timeout`]).
pub(crate) fn drain_pipe(pipe: Option<impl Read>) -> Vec<u8> {
    pipe.map_or_default(|mut p| {
        let mut buf = Vec::new();
        let _ = p.read_to_end(&mut buf);
        buf
    })
}

/// Run a child process to completion, killing it when it exceeds `timeout`.
/// `stdin_input`, when present, is fed to the child's stdin on its own
/// thread. stdout/stderr are drained on helper threads so a chatty child
/// can't deadlock on a full pipe while we poll `try_wait`.
pub(crate) fn run_command_with_stdin_and_timeout(
    cmd: &mut Command,
    stdin_input: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<Output> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(if stdin_input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Failed to run {program}"))?;

    // Feed stdin on its own thread; the payload is small (a URL list), so
    // this never blocks, and a child that exits early just breaks the pipe.
    let stdin_handle = stdin_input.map(|input| {
        let stdin = child.stdin.take();
        thread::spawn(move || {
            if let Some(mut stdin) = stdin {
                let _ = stdin.write_all(&input);
            }
        })
    });

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_handle = thread::spawn(move || drain_pipe(stdout));
    let stderr_handle = thread::spawn(move || drain_pipe(stderr));

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    anyhow::bail!(
                        "{program} timed out after {}s",
                        timeout.as_secs_f32().round()
                    );
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err(e) => anyhow::bail!("Failed to wait for {program}: {e}"),
        }
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    if let Some(handle) = stdin_handle {
        let _ = handle.join();
    }
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Run a short-lived child process with no stdin to completion, killing it
/// when it exceeds `timeout`. Thin wrapper over
/// [`run_command_with_stdin_and_timeout`].
pub(crate) fn run_command_with_timeout(cmd: &mut Command, timeout: Duration) -> Result<Output> {
    run_command_with_stdin_and_timeout(cmd, None, timeout)
}

/// Shared multi-thread tokio runtime for async provider backends
/// (`rsoundcloud`, `bandcamp`, `opensubsonic`, innertube-rs). One runtime for
/// all providers instead of one per provider.
///
/// Two workers suffice: provider fetches enter this runtime through
/// [`block_on`], which runs the future on the calling thread, so the workers
/// only serve `tokio::spawn`ed children (`SoundCloud`'s per-kind fan-out).
pub(crate) fn shared_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> = std::sync::LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("Failed to build provider runtime")
    });
    &RUNTIME
}

/// Ceiling for one provider request: the caller thread is parked on it, so a
/// server that never answers must not hold it forever.
const BLOCK_ON_TIMEOUT: Duration = Duration::from_mins(1);

/// Drive an async provider call to completion on [`shared_runtime`], with a
/// timeout. `what` names the backend in the error text.
pub(crate) fn block_on<F, T, E>(what: &str, future: F) -> Result<T>
where
    F: std::future::Future<Output = std::result::Result<T, E>>,
    E: std::fmt::Display,
{
    shared_runtime()
        .block_on(async move { tokio::time::timeout(BLOCK_ON_TIMEOUT, future).await })
        .map_err(|_| anyhow::anyhow!("{what} request timed out"))?
        .map_err(|error| anyhow::anyhow!("{what}: {error}"))
}

/// Ensure `dir` exists and join the sanitized `{id}.mp3` — the shared
/// download-path preamble. The id is a single path segment, so a server-supplied
/// id cannot escape `dir`.
pub(crate) fn download_file_path(dir: &Path, id: &str) -> Result<PathBuf> {
    let segment = crate::util::file_segment(id);
    if segment.is_empty() {
        anyhow::bail!("download id is empty");
    }
    std::fs::create_dir_all(dir).context("download directory not creatable")?;
    Ok(dir.join(format!("{segment}.mp3")))
}

fn create_download_temp(
    dir: &Path,
    file_name: &std::ffi::OsStr,
) -> Result<(PathBuf, std::fs::File)> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    for _ in 0..16 {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = OsString::from(".");
        name.push(file_name);
        name.push(format!(".{}.{n}.tmp", std::process::id()));
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error).context("download file not writable"),
        }
    }
    anyhow::bail!("could not create a temporary download file")
}

/// Stream a request's body into `path`, rejecting an empty download. `what`
/// names the source backend in the error text. The body is written to a
/// temporary file beside `path` and renamed over it only once complete, so a
/// failed or empty download never truncates an existing file.
pub(crate) fn download_to_file(
    request: ureq::RequestBuilder<ureq::typestate::WithoutBody>,
    path: &Path,
    what: &str,
) -> Result<()> {
    let mut response = request
        .call()
        .with_context(|| format!("{what} download failed"))?;
    let dir = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path.file_name().context("download path has no file name")?;
    let (temp_path, mut file) = create_download_temp(dir, file_name)?;
    let written = (|| -> Result<()> {
        std::io::copy(&mut response.body_mut().as_reader(), &mut file)
            .with_context(|| format!("{what} download failed"))?;
        file.flush().context("download flush failed")?;
        if file.metadata().is_ok_and(|meta| meta.len() == 0) {
            anyhow::bail!("{what} download was empty");
        }
        file.sync_all().context("download sync failed")?;
        drop(file);
        std::fs::rename(&temp_path, path).context("download replace failed")?;
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_DIR: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let n = TEST_DIR.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("goosemusic-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn serve_response(response: String) -> String {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 8192];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(response.as_bytes());
        });
        format!("http://{addr}/track.mp3")
    }

    fn ok_response(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn dir_entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn download_paths_are_sanitized() {
        let dir = temp_dir("download-path");
        let path = download_file_path(&dir, "../../escape").unwrap();
        assert_eq!(path, dir.join("..%2F..%2Fescape.mp3"));
        assert!(path.starts_with(&dir));
        assert_eq!(
            download_file_path(&dir, "abc-123").unwrap(),
            dir.join("abc-123.mp3")
        );
        assert!(download_file_path(&dir, "").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn successful_download_replaces_existing_file() {
        let dir = temp_dir("download-ok");
        let path = dir.join("track.mp3");
        std::fs::write(&path, b"old").unwrap();
        let url = serve_response(ok_response("new audio bytes"));

        download_to_file(ureq::agent().get(&url), &path, "Test").unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"new audio bytes".to_vec());
        assert_eq!(dir_entries(&dir), vec!["track.mp3"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_download_preserves_existing_file() {
        let dir = temp_dir("download-empty");
        let path = dir.join("track.mp3");
        std::fs::write(&path, b"keep").unwrap();
        let url = serve_response(ok_response(""));

        let error = download_to_file(ureq::agent().get(&url), &path, "Test").unwrap_err();

        assert!(format!("{error:#}").contains("empty"), "{error:#}");
        assert_eq!(std::fs::read(&path).unwrap(), b"keep".to_vec());
        assert_eq!(dir_entries(&dir), vec!["track.mp3"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncated_download_preserves_existing_file() {
        let dir = temp_dir("download-truncated");
        let path = dir.join("track.mp3");
        std::fs::write(&path, b"keep").unwrap();
        let url = serve_response(
            "HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\nshort".to_string(),
        );

        let result = download_to_file(ureq::agent().get(&url), &path, "Test");

        assert!(result.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"keep".to_vec());
        assert_eq!(dir_entries(&dir), vec!["track.mp3"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
