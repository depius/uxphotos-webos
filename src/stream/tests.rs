use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::Arc,
    thread::{self, JoinHandle},
};

#[derive(Default)]
struct OriginCounters {
    requests: AtomicU64,
    bytes: AtomicU64,
    sockets: AtomicU64,
}

struct Origin {
    url: String,
    stop: Arc<AtomicBool>,
    counts: Arc<OriginCounters>,
    job: Option<JoinHandle<()>>,
}

impl Origin {
    fn start(bytes: Vec<u8>, persistent: bool, delay: Duration, fail: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/fixture", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let running = stop.clone();
        let counts = Arc::new(OriginCounters::default());
        let counter = counts.clone();
        let job = thread::spawn(move || {
            while !running.load(Relaxed) {
                let Ok((socket, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                };
                counter.sockets.fetch_add(1, Relaxed);
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_millis(250)))
                    .unwrap();
                socket.set_nodelay(true).unwrap();
                let mut connection = BufReader::new(socket);
                loop {
                    let mut line = String::new();
                    let mut range = None;
                    if connection.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    loop {
                        line.clear();
                        if connection.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some((header, value)) = line.split_once(':') {
                            if header.eq_ignore_ascii_case("range") {
                                range = value.trim().strip_prefix("bytes=").and_then(|bounds| {
                                    let (start, end) = bounds.split_once('-')?;
                                    Some((start.parse::<usize>().ok()?, end.parse::<usize>().ok()?))
                                });
                            }
                        }
                    }
                    let Some((start, end)) = range else {
                        break;
                    };
                    let end = end.min(bytes.len() - 1);
                    assert!(start <= end);
                    let number = counter.requests.fetch_add(1, Relaxed);
                    thread::sleep(delay);
                    let stream = connection.get_mut();
                    if fail && number == 1 {
                        let _ = stream.write_all(
                            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        break;
                    }
                    let keep = if persistent { "keep-alive" } else { "close" };
                    if write!(stream, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: {keep}\r\n\r\n",
                        bytes.len(), end - start + 1).is_err() { break; }
                    let mut complete = true;
                    for slab in bytes[start..=end].chunks(128 * 1024) {
                        if !delay.is_zero() {
                            // Pace bodies at about 20 MiB/s on top of the response header latency.
                            thread::sleep(Duration::from_nanos(
                                slab.len() as u64 * 1_000_000_000 / (20 * 1024 * 1024),
                            ));
                        }
                        if stream.write_all(slab).is_err() {
                            complete = false;
                            break;
                        }
                        counter.bytes.fetch_add(slab.len() as u64, Relaxed);
                    }
                    if !persistent || !complete {
                        break;
                    }
                }
            }
        });
        Self {
            url,
            stop,
            counts,
            job: Some(job),
        }
    }
}

impl Drop for Origin {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        self.job.take().unwrap().join().unwrap();
    }
}

#[test]
fn blocks_survive_backward_reads_and_retry_on_the_same_media() {
    let source = (0..3 * BLOCK)
        .map(|pos| (pos % 251) as u8)
        .collect::<Vec<_>>();
    let origin = Origin::start(source.clone(), true, Duration::ZERO, true);
    let active = AtomicBool::new(true);
    let epoch = AtomicUsize::new(0);
    let stats = Transport::default();
    let mut reader =
        RangeFile::open(&origin.url, &active, &epoch, &stats, 4 * 1024 * 1024).unwrap();
    let mut bytes = [0; 31];
    for start in [BOOTSTRAP - 10, 2 * BLOCK + 100, 8, 2 * BLOCK + 105] {
        reader.seek(SeekFrom::Start(start)).unwrap();
        reader.read_exact(&mut bytes).unwrap_or_else(|error| {
            panic!(
                "offset {start}: {error:?}; requests {} origin bytes {} client bytes {}",
                origin.counts.requests.load(Relaxed),
                origin.counts.bytes.load(Relaxed),
                stats.downloaded.load(Relaxed)
            )
        });
        assert_eq!(
            &bytes,
            &source[start as usize..start as usize + bytes.len()]
        );
    }
    assert_eq!(stats.retries.load(Relaxed), 1);
    assert!(stats.hits.load(Relaxed) >= 3);
    assert!(stats.cached.load(Relaxed) <= 4 * 1024 * 1024);
    assert!(origin.counts.sockets.load(Relaxed) < stats.requests.load(Relaxed));
    reader.seek(SeekFrom::End(-4)).unwrap();
    assert_eq!(reader.read(&mut bytes).unwrap(), 4);
    assert_eq!(reader.read(&mut bytes).unwrap(), 0);
    reader.seek(SeekFrom::End(-1)).unwrap();
    assert_eq!(
        reader.seek(SeekFrom::Current(1)).unwrap(),
        source.len() as u64
    );
    reader.seek(SeekFrom::Start(0)).unwrap();
    assert!(reader.seek(SeekFrom::Current(-1)).is_err());
    active.store(false, Relaxed);
    assert_eq!(
        reader.read_exact(&mut bytes).unwrap_err().kind(),
        io::ErrorKind::ConnectionAborted
    );
}

// 1.0.10 replaced its sole 1 MiB window whenever a read missed.
struct OldWindow<'a> {
    agent: ureq::Agent,
    url: &'a str,
    position: u64,
    length: u64,
    start: u64,
    window: Vec<u8>,
}

impl OldWindow<'_> {
    fn fetch(&mut self, start: u64) -> io::Result<()> {
        let end = start
            .saturating_add(1024 * 1024 - 1)
            .min(self.length.checked_sub(1).unwrap_or(u64::MAX));
        let response = self
            .agent
            .get(self.url)
            .set("Range", &format!("bytes={start}-{end}"))
            .call()
            .map_err(io::Error::other)?;
        self.length = response
            .header("Content-Range")
            .unwrap()
            .split_once('/')
            .unwrap()
            .1
            .parse()
            .unwrap();
        let mut bytes = Vec::new();
        response.into_reader().read_to_end(&mut bytes)?;
        self.start = start;
        self.window = bytes;
        Ok(())
    }
}

impl Read for OldWindow<'_> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.length || output.is_empty() {
            return Ok(0);
        }
        if self.position < self.start || self.position - self.start >= self.window.len() as u64 {
            self.fetch(self.position)?;
        }
        let source = &self.window[(self.position - self.start) as usize..];
        let count = output.len().min(source.len());
        output[..count].copy_from_slice(&source[..count]);
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for OldWindow<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.position = match position {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
            SeekFrom::End(delta) => self.length.checked_add_signed(delta),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

fn read_movie(mut input: impl Read + Seek, start: Instant) -> (u64, usize, u64, u64) {
    use crate::movie::{self, Movie};
    let movie = Movie::read(&mut input).unwrap();
    let video = &movie.video.track;
    let length = video.duration();
    let mut reads = video
        .samples
        .iter()
        .map(|sample| (video.time(sample.dts), *sample))
        .collect::<Vec<_>>();
    if let Some(audio) = &movie.audio {
        reads.extend(
            audio
                .track
                .samples
                .iter()
                .map(|sample| (audio.track.time(sample.dts), *sample)),
        );
    }
    reads.sort_by_key(|(time, _)| *time);
    let mut used = 0;
    let mut hash = 0u64;
    let mut first = None;
    for (_, sample) in &reads {
        let packet = movie::read_sample(&mut input, *sample).unwrap();
        first.get_or_insert_with(|| start.elapsed().as_millis() as u64);
        used += packet.len() as u64;
        hash = hash.rotate_left(3) ^ u64::from(packet[0]) ^ u64::from(*packet.last().unwrap());
    }
    println!("duration_ms={} sample_reads={} bytes_consumed={used} first_sample_ms={} sample_fingerprint={hash}",
        length / 1_000_000, reads.len(), first.unwrap());
    (length, reads.len(), used, hash)
}

#[test]
#[ignore = "requires generated AV fixtures and timed loopback I/O"]
fn benchmark_range_transport() {
    let input = std::env::var("UXPHOTOS_STREAM_FIXTURES").unwrap();
    for path in std::env::split_paths(&input) {
        let file = std::fs::read(&path).unwrap();
        println!(
            "fixture={} input_bytes={} header_delay_ms=25 configured_body_mib_s=20",
            path.file_name().unwrap().to_string_lossy(),
            file.len()
        );
        let active = AtomicBool::new(true);
        let epoch = AtomicUsize::new(0);
        let stats = Transport::default();
        let mut baseline = None;
        for persistent in [false, true] {
            let origin = Origin::start(file.clone(), persistent, Duration::from_millis(25), false);
            let start = Instant::now();
            let summary = if persistent {
                let reader =
                    RangeFile::open(&origin.url, &active, &epoch, &stats, 6 * 1024 * 1024).unwrap();
                read_movie(reader, start)
            } else {
                let mut old = OldWindow {
                    agent: ureq::AgentBuilder::new().try_proxy_from_env(false).build(),
                    url: &origin.url,
                    position: 0,
                    length: 0,
                    start: 0,
                    window: Vec::new(),
                };
                old.fetch(0).unwrap();
                read_movie(old, start)
            };
            let seconds = start.elapsed().as_secs_f64();
            let bytes = origin.counts.bytes.load(Relaxed);
            let requests = origin.counts.requests.load(Relaxed);
            let sockets = origin.counts.sockets.load(Relaxed);
            println!("release={} elapsed_s={seconds:.3} requests={requests} sockets={sockets} transferred={bytes} transferred_mib_s={:.2} useful_mib_s={:.2}",
                if persistent {"1.0.11"} else {"1.0.10"}, bytes as f64 / (1048576. * seconds), summary.2 as f64 / (1048576. * seconds));
            if let Some(before) = baseline {
                assert_eq!(summary, before);
                println!(
                    "range_hits={} misses={} final_cache={} largest_range={} header_ms_total={}",
                    stats.hits.load(Relaxed),
                    stats.misses.load(Relaxed),
                    stats.cached.load(Relaxed),
                    stats.largest.load(Relaxed),
                    stats.header_ms.load(Relaxed)
                );
            } else {
                baseline = Some(summary);
            }
        }
    }
}
