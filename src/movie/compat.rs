//! Index MOV samples using libavformat over a payload-free view of the file.
use super::{
    atom_header, codec_config, Audio, AudioCodec, Codec, Movie, Sample, Track, Video, METADATA_CAP,
    PACKET_CAP,
};
use crate::{legacy, synology::Error};
use std::{
    ffi::{c_char, c_void},
    io::{self, Read, Seek, SeekFrom},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};

const UNITS: u64 = 1_000_000;

struct Metadata<'a, R> {
    file: &'a mut R,
    ranges: &'a [(u64, u64)],
    position: u64,
    length: u64,
    budget: usize,
}

impl<R: Read + Seek> Read for Metadata<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let index = self
            .ranges
            .partition_point(|&(_, end)| end <= self.position);
        let same_payload = self
            .ranges
            .get(index)
            .filter(|&&(start, _)| start <= self.position);
        let n = if let Some(&(_, end)) = same_payload {
            let n = (out.len() as u64).min(end - self.position) as usize;
            out[..n].fill(0);
            n
        } else {
            let end = self
                .ranges
                .get(index)
                .map_or(self.length, |&(begin, _)| begin);
            let n = (out.len() as u64).min(end - self.position) as usize;
            if n > 0 && self.budget == 0 {
                return Err(io::Error::other("MOV metadata budget exceeded"));
            }
            self.file.seek(SeekFrom::Start(self.position))?;
            let n = self.file.read(&mut out[..n.min(self.budget)])?;
            self.budget -= n;
            n
        };
        self.position += n as u64;
        Ok(n)
    }
}

impl<R> Seek for Metadata<'_, R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let next = match to {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::Current(n) => i128::from(self.position) + i128::from(n),
            SeekFrom::End(n) => i128::from(self.length) + i128::from(n),
        };
        if !(0..=i128::from(self.length)).contains(&next) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "MOV seek"));
        }
        self.position = next as u64;
        Ok(self.position)
    }
}

#[repr(C)]
struct TrackInfo {
    lane: i32,
    codec: i32,
    width: i32,
    height: i32,
    fps_milli: i32,
    rate: i32,
    channels: i32,
    configuration_bytes: i32,
    configuration: *const u8,
    transform: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Packet {
    lane: i32,
    bytes: i32,
    key: i32,
    offset: i64,
    dts_us: i64,
    pts_us: i64,
    duration_us: i64,
}

struct Index<'a> {
    ranges: &'a [(u64, u64)],
    video: Option<Video>,
    audio: Option<Audio>,
    lanes: [Vec<Packet>; 2],
}

unsafe extern "C" {
    fn ux_ff_movie_index(
        input: *mut c_void,
        read: legacy::ReadFn,
        seek: legacy::SeekFn,
        active: legacy::ActiveFn,
        report: unsafe extern "C" fn(*const c_char),
        index: *mut c_void,
        track: unsafe extern "C" fn(*mut c_void, *const TrackInfo) -> i32,
        packet: unsafe extern "C" fn(*mut c_void, *const Packet) -> i32,
    ) -> i32;
}

fn empty_track() -> Track {
    Track {
        samples: Vec::new(),
        scale: UNITS,
        start: 0,
        delay_ns: 0,
        end: 0,
    }
}

unsafe extern "C" fn track(output: *mut c_void, info: *const TrackInfo) -> i32 {
    let output = &mut *output.cast::<Index<'_>>();
    let info = &*info;
    let bytes = match info.configuration_bytes {
        0 => &[],
        1..=65536 if !info.configuration.is_null() => {
            std::slice::from_raw_parts(info.configuration, info.configuration_bytes as usize)
        }
        _ => return 0,
    };
    match (info.lane, info.codec) {
        (0, 1 | 2) => {
            let codec = if info.codec == 1 {
                Codec::H264
            } else {
                Codec::Hevc
            };
            let Ok((length_bytes, profile, depth, parameters)) = codec_config(codec, bytes) else {
                return 0;
            };
            if !(1..=4096).contains(&info.width) || !(1..=4096).contains(&info.height) {
                return 0;
            }
            output.video = Some(Video {
                transform: info.transform as u8,
                codec,
                width: info.width as u16,
                height: info.height as u16,
                profile,
                depth,
                frame_rate_milli: info.fps_milli.max(0) as u32,
                length_bytes,
                parameters,
                track: empty_track(),
            });
        }
        (1, 3..=5)
            if matches!(info.rate, 32000 | 44100 | 48000) && matches!(info.channels, 1 | 2) =>
        {
            let codec = match info.codec {
                3 if (2..=64).contains(&bytes.len()) => AudioCodec::Aac,
                4 => AudioCodec::PcmS16Le,
                5 => AudioCodec::PcmS16Be,
                _ => return 0,
            };
            output.audio = Some(Audio {
                codec,
                configuration: bytes.to_vec(),
                sample_rate: info.rate as u32,
                channels: info.channels as u16,
                track: empty_track(),
            });
        }
        _ => return 0,
    }
    1
}

unsafe extern "C" fn packet(output: *mut c_void, value: *const Packet) -> i32 {
    let output = &mut *output.cast::<Index<'_>>();
    let p = *value;
    if p.offset < 0 || p.bytes <= 0 || p.bytes as u32 > PACKET_CAP {
        return 0;
    }
    let offset = p.offset as u64;
    let i = output.ranges.partition_point(|&(begin, _)| begin <= offset);
    if i == 0 || offset + p.bytes as u64 > output.ranges[i - 1].1 {
        return 0;
    }
    let Some(lane) = output.lanes.get_mut(p.lane as usize) else {
        return 0;
    };
    if lane.last().is_some_and(|last| last.dts_us > p.dts_us) {
        return 0;
    }
    lane.push(p);
    1
}

fn samples(packets: &[Packet], origin: i64, nominal_us: u32) -> Result<Track, Error> {
    let mut track = empty_track();
    track.samples.reserve(packets.len());
    for (i, p) in packets.iter().enumerate() {
        let duration = if p.duration_us > 0 {
            p.duration_us
        } else {
            packets
                .get(i + 1)
                .map_or(i64::from(nominal_us), |n| n.dts_us.saturating_sub(p.dts_us))
        };
        let span = u32::try_from(duration.max(1)).map_err(|_| Error::MediaSampleDescription)?;
        let pts = p.pts_us.saturating_sub(origin) as u64;
        let dts = p.dts_us.saturating_sub(origin) as u64;
        track.end = track.end.max(pts + u64::from(span));
        track.samples.push(Sample {
            offset: p.offset as u64,
            bytes: p.bytes as u32,
            pts,
            dts,
            span,
            key: p.key != 0,
        });
    }
    Ok(track)
}

impl Movie {
    pub fn compatible_mov(
        file: &mut (impl Read + Seek),
        active: &AtomicBool,
    ) -> Result<Self, Error> {
        let length = file.seek(SeekFrom::End(0)).map_err(|_| Error::Network)?;
        let mut ranges = Vec::new();
        let mut offset = 0;
        let mut atoms = 0;
        let mut matched = false;
        let started = Instant::now();
        while offset < length {
            if !active.load(Relaxed) {
                return Err(Error::Cancelled);
            }
            atoms += 1;
            if atoms > 32768 || started.elapsed() > Duration::from_secs(5) {
                return Err(Error::MediaFragmented);
            }
            let bytes = (length - offset).min(16) as usize;
            let mut header = [0; 16];
            file.seek(SeekFrom::Start(offset))
                .and_then(|_| file.read_exact(&mut header[..bytes]))
                .map_err(|_| Error::Network)?;
            let (kind, size, head) = atom_header(&header[..bytes], length - offset)?;
            if &kind == b"mdat" {
                ranges.push((offset + head as u64, offset + size));
            } else if &kind == b"moov" {
                if size > METADATA_CAP {
                    return Err(Error::MediaContainer);
                }
                matched = true;
            }
            offset += size;
        }
        if !matched || ranges.is_empty() {
            return Err(Error::MediaContainer);
        }
        let mut output = Index {
            ranges: &ranges,
            video: None,
            audio: None,
            lanes: [Vec::new(), Vec::new()],
        };
        let mut input = legacy::Input::open(
            Box::new(Metadata {
                file,
                ranges: &ranges,
                length,
                position: 0,
                budget: (METADATA_CAP * 2) as usize,
            }),
            active,
        )?;
        let status = unsafe {
            ux_ff_movie_index(
                (&mut input as *mut legacy::Input<'_>).cast(),
                legacy::read,
                legacy::seek,
                legacy::active,
                legacy::report,
                (&mut output as *mut Index<'_>).cast(),
                track,
                packet,
            )
        };
        if !active.load(Relaxed) {
            return Err(Error::Cancelled);
        }
        if status != 0 || output.lanes[0].is_empty() {
            return Err(Error::MediaSampleDescription);
        }
        let mut video = output.video.ok_or(Error::NativeVideoCodec)?;
        let origin = output
            .lanes
            .iter()
            .flatten()
            .map(|p| p.dts_us.min(p.pts_us))
            .min()
            .ok_or(Error::Invalid)?;
        video.track = samples(
            &output.lanes[0],
            origin,
            (1_000_000_000 / video.frame_rate_milli.max(1000)).max(1),
        )?;
        if !(1..=60_500).contains(&video.frame_rate_milli) && video.track.end != 0 {
            video.frame_rate_milli = ((video.track.samples.len() as u64 * 1_000_000_000)
                / video.track.end)
                .min(120_000) as u32;
        }
        let audio = if let Some(mut audio) = output.audio.filter(|_| !output.lanes[1].is_empty()) {
            audio.track = samples(
                &output.lanes[1],
                origin,
                1024 * 1_000_000 / audio.sample_rate,
            )?;
            Some(audio)
        } else {
            None
        };
        Ok(Self {
            container: "ISO BMFF (FFmpeg compatibility)",
            video,
            audio,
        })
    }
}

#[cfg(test)]
#[test]
fn ffmpeg_index_keeps_original_video_offsets() {
    let mut file = std::io::Cursor::new(include_bytes!("../../assets/test/avc-aac.mp4").as_slice());
    let native = Movie::read(&mut file).unwrap();
    let movie = Movie::compatible_mov(&mut file, &AtomicBool::new(true)).unwrap();
    assert_eq!(
        native.video.track.samples.len(),
        movie.video.track.samples.len()
    );
    assert_eq!(movie.audio.unwrap().codec, AudioCodec::Aac);
    for (&left, &right) in native
        .video
        .track
        .samples
        .iter()
        .zip(&movie.video.track.samples)
    {
        assert_eq!(
            (left.offset, left.bytes, left.key),
            (right.offset, right.bytes, right.key)
        );
    }
}

#[cfg(test)]
#[test]
fn synthetic_pcm_and_fragmented_movies_follow_the_hardware_index_contract() {
    let Some(root) = std::env::var_os("UXPHOTOS_FIXTURES_117").map(std::path::PathBuf::from) else {
        return;
    };
    let open = |name| std::fs::File::open(root.join(name)).unwrap();
    for (name, codec) in [
        ("avc-pcm.mov", AudioCodec::PcmS16Le),
        ("avc-pcm-be.mov", AudioCodec::PcmS16Be),
    ] {
        let mut file = open(name);
        let movie = Movie::read(&mut file).unwrap();
        assert_eq!(movie.video.codec, Codec::H264);
        assert!(movie.video.compatible_profile());
        let audio = movie.audio.unwrap();
        assert_eq!(
            (audio.codec, audio.sample_rate, audio.channels),
            (codec, 44100, 1)
        );
        assert!(audio.track.samples.len() < 5000);
        let frames: u64 = audio
            .track
            .samples
            .iter()
            .map(|p| {
                assert_eq!(p.span, p.bytes / 2);
                u64::from(p.span)
            })
            .sum();
        let expected = if name == "avc-pcm.mov" { 49_567 } else { 3000 };
        assert!(((audio.track.duration() / 1_000_000) as i64 - expected).abs() < 25);
        assert_eq!(frames, audio.track.end);
    }
    let ordinary = Movie::read(&mut open("avc-aac.mov")).unwrap();
    for name in ["avc-fragmented.mp4", "avc-fragmented.mov"] {
        let mut file = open(name);
        assert!(matches!(
            Movie::read(&mut file),
            Err(Error::MediaFragmented)
        ));
        let movie = Movie::compatible_mov(&mut file, &AtomicBool::new(true)).unwrap();
        assert!(movie.video.compatible_profile());
        assert_eq!(
            movie.video.track.samples.len(),
            ordinary.video.track.samples.len()
        );
        assert_eq!(movie.audio.unwrap().codec, AudioCodec::Aac);
        assert!((9250..=9450).contains(&(movie.video.track.duration() / 1_000_000)));
        for &sample in movie.video.track.samples.iter().filter(|s| s.key) {
            let compressed = super::read_sample(&mut file, sample).unwrap();
            let packet = movie.video.annex_b(&compressed, true).unwrap();
            assert!(packet.starts_with(&[0, 0, 0, 1]));
        }
    }
}
