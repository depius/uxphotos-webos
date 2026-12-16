//! Bounded random access over an authenticated loopback media endpoint.
use std::{
    collections::VecDeque,
    io::{self, Read, Seek, SeekFrom},
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
    time::{Duration, Instant},
};

const BLOCK: u64 = 512 * 1024;
const BOOTSTRAP: u64 = 256 * 1024;
const MAX_RANGE: u64 = 2 * 1024 * 1024;

#[derive(Default)]
pub struct Transport {
    pub requests: AtomicU64,
    pub downloaded: AtomicU64,
    pub requested: AtomicU64,
    pub largest: AtomicU64,
    pub header_ms: AtomicU64,
    pub body_ms: AtomicU64,
    pub transfer_ms: AtomicU64,
    pub hits: AtomicU64,
    pub misses: AtomicU64,
    pub retries: AtomicU64,
    pub discarded: AtomicU64,
    pub cached: AtomicUsize,
}

pub struct RangeFile<'a> {
    agent: ureq::Agent,
    uri: &'a str,
    active: &'a AtomicBool,
    epoch: &'a AtomicUsize,
    stats: &'a Transport,
    position: u64,
    length: u64,
    budget: usize,
    cache: VecDeque<(u64, Vec<u8>)>,
    cached: usize,
    last_start: u64,
    last_end: u64,
    bytes_per_sec: u64,
}

impl<'a> RangeFile<'a> {
    pub fn open(
        uri: &'a str,
        active: &'a AtomicBool,
        epoch: &'a AtomicUsize,
        stats: &'a Transport,
        budget: usize,
    ) -> io::Result<Self> {
        let mut reader = Self {
            agent: ureq::AgentBuilder::new()
                .try_proxy_from_env(false)
                .redirects(0)
                .timeout_connect(Duration::from_secs(2))
                .timeout_read(Duration::from_millis(1800))
                .timeout_write(Duration::from_secs(2))
                .max_idle_connections_per_host(1)
                .build(),
            uri,
            active,
            epoch,
            stats,
            position: 0,
            length: 0,
            budget,
            cache: VecDeque::new(),
            cached: 0,
            last_start: 0,
            last_end: 0,
            bytes_per_sec: 0,
        };
        reader.fetch(0, BOOTSTRAP)?;
        Ok(reader)
    }

    fn alive(&self, generation: usize) -> io::Result<()> {
        if self.active.load(Relaxed) && self.epoch.load(Relaxed) == generation {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::ConnectionAborted))
        }
    }

    fn fetch(&mut self, start: u64, size: u64) -> io::Result<()> {
        let end = start
            .saturating_add(size - 1)
            .min(self.length.checked_sub(1).unwrap_or(u64::MAX));
        let generation = self.epoch.load(Relaxed);
        for attempt in 0..3 {
            self.alive(generation)?;
            match self.receive(start, end, generation) {
                Ok(bytes) => {
                    while self.cached + bytes.len() > self.budget || self.cache.len() >= 16 {
                        let Some((_, old)) = self.cache.pop_back() else {
                            break;
                        };
                        self.cached -= old.len();
                    }
                    self.last_start = start;
                    self.last_end = start + bytes.len() as u64;
                    self.cached += bytes.len();
                    self.stats.cached.store(self.cached, Relaxed);
                    self.cache.push_front((start, bytes));
                    return Ok(());
                }
                Err(error)
                    if attempt < 2
                        && !matches!(
                            error.kind(),
                            io::ErrorKind::InvalidData
                                | io::ErrorKind::PermissionDenied
                                | io::ErrorKind::ConnectionAborted
                        ) =>
                {
                    self.stats.retries.fetch_add(1, Relaxed);
                    std::thread::sleep(Duration::from_millis(60 << attempt));
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!()
    }

    fn receive(&mut self, start: u64, end: u64, generation: usize) -> io::Result<Vec<u8>> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "Invalid media range");
        let begin = Instant::now();
        let wanted = end - start + 1;
        self.stats.requests.fetch_add(1, Relaxed);
        self.stats.requested.fetch_add(wanted, Relaxed);
        self.stats.largest.fetch_max(wanted, Relaxed);
        let response = self
            .agent
            .get(self.uri)
            .set("Range", &format!("bytes={start}-{end}"))
            .set("Accept-Encoding", "identity")
            .call()
            .map_err(|error| match error {
                ureq::Error::Status(401 | 403, _) => {
                    io::Error::from(io::ErrorKind::PermissionDenied)
                }
                ureq::Error::Status(400 | 404 | 416, _) => invalid(),
                _ => io::Error::other("Media range transport failed"),
            })?;
        let body_start = Instant::now();
        self.stats
            .header_ms
            .fetch_add(body_start.duration_since(begin).as_millis() as u64, Relaxed);
        if response.status() != 206 {
            return Err(invalid());
        }
        let (actual, total) = response
            .header("Content-Range")
            .and_then(|v| v.strip_prefix("bytes "))
            .and_then(|v| v.split_once('/'))
            .ok_or_else(invalid)?;
        let total = total.parse::<u64>().map_err(|_| invalid())?;
        let (first, last) = actual.split_once('-').ok_or_else(invalid)?;
        let (first, last) = (
            first.parse::<u64>().map_err(|_| invalid())?,
            last.parse::<u64>().map_err(|_| invalid())?,
        );
        if total == 0
            || first != start
            || last < first
            || last != end.min(total - 1)
            || (self.length != 0 && self.length != total)
        {
            return Err(invalid());
        }
        let count = (last - first + 1) as usize;
        if response
            .header("Content-Length")
            .is_some_and(|s| s.parse::<usize>().ok() != Some(count))
        {
            return Err(invalid());
        }
        let mut body = response.into_reader();
        let mut result = Vec::with_capacity(count);
        let mut slab = [0; 32 * 1024];
        loop {
            if let Err(error) = self.alive(generation) {
                self.stats.discarded.fetch_add(result.len() as u64, Relaxed);
                return Err(error);
            }
            if begin.elapsed() > Duration::from_secs(9) {
                return Err(io::Error::from(io::ErrorKind::TimedOut));
            }
            let limit = (count - result.len() + 1).min(slab.len());
            let received = body.read(&mut slab[..limit])?;
            if received == 0 {
                break;
            }
            self.stats.downloaded.fetch_add(received as u64, Relaxed);
            if result.len() + received > count {
                return Err(invalid());
            }
            result.extend_from_slice(&slab[..received]);
        }
        self.stats
            .transfer_ms
            .fetch_add(begin.elapsed().as_millis() as u64, Relaxed);
        let body_ms = body_start.elapsed().as_millis().max(1) as u64;
        self.stats.body_ms.fetch_add(body_ms, Relaxed);
        if result.len() != count {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        let rate = count as u64 * 1000 / body_ms;
        self.bytes_per_sec = if self.bytes_per_sec == 0 {
            rate
        } else {
            (self.bytes_per_sec * 3 + rate) / 4
        };
        self.length = total;
        Ok(result)
    }
}

impl Read for RangeFile<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.alive(self.epoch.load(Relaxed))?;
        if out.is_empty() || self.position >= self.length {
            return Ok(0);
        }
        let contains = |(start, bytes): &(u64, Vec<u8>)| {
            self.position >= *start && self.position - *start < bytes.len() as u64
        };
        let index = if let Some(index) = self.cache.iter().position(contains) {
            self.stats.hits.fetch_add(1, Relaxed);
            index
        } else {
            self.stats.misses.fetch_add(1, Relaxed);
            let aligned = if self.position == self.last_end {
                self.position
            } else {
                self.position / BLOCK * BLOCK
            };
            let sequential = self.position >= self.last_end.saturating_sub(BOOTSTRAP)
                && self.position <= self.last_end.saturating_add(BLOCK)
                && self.position >= self.last_start;
            let size = if sequential {
                let paced = self.bytes_per_sec.saturating_mul(225) / 1000;
                let cap = MAX_RANGE.min((self.budget as u64) / 3);
                (paced.min(cap) / BLOCK).max(1) * BLOCK
            } else {
                BLOCK
            };
            self.fetch(aligned, size.max(BLOCK))?;
            0
        };
        let (start, bytes) = self.cache.remove(index).unwrap();
        let from = (self.position - start) as usize;
        let count = out.len().min(bytes.len() - from);
        out[..count].copy_from_slice(&bytes[from..from + count]);
        self.position += count as u64;
        self.cache.push_front((start, bytes));
        Ok(count)
    }
}

impl Seek for RangeFile<'_> {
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

#[cfg(test)]
mod tests;
