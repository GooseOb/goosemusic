use std::{
    io::{self, SeekFrom},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

/// A symphonia `MediaSource` over a cache file that yt-dlp is still writing.
///
/// Reports itself as **non-seekable** while the download is running so
/// symphonia's format readers demux *sequentially* during initialization. On
/// a partial file a seek would hit bytes the writer has not produced yet,
/// which can fail the probe outright. Reads at EOF *block* (with a short
/// sleep) while the writer is alive, so the decoder sees a file that grows
/// until the download finishes — at which point a real `EOF` is reported and
/// the track ends normally. Once the writer is done the file is whole, so the
/// source becomes seekable and in-place seeks (e.g. the progress bar) work
/// without replaying.
pub(super) struct GrowingMediaSource {
    pub(super) file: std::fs::File,
    /// `Some(flag)` while the copy thread is still writing: reads block at
    /// EOF until the flag flips to `false`. `None` means the download is
    /// already complete, so a 0-byte read is a genuine EOF.
    pub(super) writer_alive: Option<Arc<AtomicBool>>,
}

impl GrowingMediaSource {
    fn download_done(&self) -> bool {
        self.writer_alive
            .as_ref()
            .is_none_or(|w| !w.load(Ordering::Acquire))
    }
}

impl io::Read for GrowingMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let start = std::time::Instant::now();
        loop {
            let still_writing = self
                .writer_alive
                .as_ref()
                .is_some_and(|w| w.load(Ordering::Acquire));
            match self.file.read(buf) {
                Ok(0) => {
                    if !still_writing || start.elapsed() > Duration::from_mins(10) {
                        return Ok(0);
                    }
                    // The writer may have produced the final bytes and cleared
                    // the flag between the read and now; retry so EOF is only
                    // reported by a read that started after observing it done.
                    thread::sleep(Duration::from_millis(15));
                }
                result => return result,
            }
        }
    }
}

impl io::Seek for GrowingMediaSource {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        // Seeking is only valid once the download is complete; during live
        // streaming the source is intentionally non-seekable.
        if self.download_done() {
            self.file.seek(pos)
        } else {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "streaming source is not seekable",
            ))
        }
    }
}

impl symphonia::core::io::MediaSource for GrowingMediaSource {
    fn is_seekable(&self) -> bool {
        // Live (partial) files are non-seekable so symphonia demuxes
        // sequentially; the probe then never tries to seek into bytes the
        // writer has not produced yet. Once the download is done the file is
        // whole, so the still-playing source becomes seekable without a
        // replay.
        self.download_done()
    }

    fn byte_len(&self) -> Option<u64> {
        if self.download_done() {
            self.file.metadata().ok().map(|m| m.len())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs::File,
        io::{Read, Write},
        sync::atomic::AtomicU64,
    };

    use super::*;

    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    fn temp_path() -> std::path::PathBuf {
        let n = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("goosemusic-growing-{}-{n}", std::process::id()))
    }

    #[test]
    fn read_waits_for_the_writer_and_returns_appended_bytes() {
        let path = temp_path();
        File::create(&path).unwrap();
        let flag = Arc::new(AtomicBool::new(true));
        let writer_path = path.clone();
        let writer_flag = flag.clone();
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&writer_path)
                .unwrap();
            file.write_all(b"abc").unwrap();
            writer_flag.store(false, Ordering::Release);
        });
        let mut source = GrowingMediaSource {
            file: File::open(&path).unwrap(),
            writer_alive: Some(flag),
        };
        let mut buf = [0u8; 8];

        let n = source.read(&mut buf).unwrap();

        assert_eq!(&buf[..n], b"abc");
        writer.join().unwrap();
        drop(source);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn clearing_the_writer_flag_unblocks_eof() {
        let path = temp_path();
        File::create(&path).unwrap();
        let flag = Arc::new(AtomicBool::new(true));
        let writer_flag = flag.clone();
        let clearer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            writer_flag.store(false, Ordering::Release);
        });
        let mut source = GrowingMediaSource {
            file: File::open(&path).unwrap(),
            writer_alive: Some(flag),
        };
        let mut buf = [0u8; 8];

        assert_eq!(source.read(&mut buf).unwrap(), 0);
        clearer.join().unwrap();
        drop(source);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn completed_source_reports_eof_without_blocking() {
        let path = temp_path();
        std::fs::write(&path, b"hello").unwrap();
        let mut source = GrowingMediaSource {
            file: File::open(&path).unwrap(),
            writer_alive: None,
        };
        let mut buf = [0u8; 8];

        assert_eq!(source.read(&mut buf).unwrap(), 5);
        assert_eq!(&buf[..5], b"hello");
        assert_eq!(source.read(&mut buf).unwrap(), 0);
        drop(source);
        let _ = std::fs::remove_file(path);
    }
}
