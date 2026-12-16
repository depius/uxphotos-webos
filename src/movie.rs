//! Progressive ISO-BMFF/QuickTime demux for the isolated hardware player.
mod avi;
mod compat;
use crate::synology::Error;
use std::{
    cell::RefCell,
    io::{self, Read, Seek, SeekFrom},
    time::{Duration, Instant},
};

const METADATA_CAP: u64 = 12 * 1024 * 1024;
pub const PACKET_CAP: u32 = 8 * 1024 * 1024;
const SAMPLE_CAP: usize = 600_000;
const NANO: u64 = 1_000_000_000;

unsafe extern "C" {
    fn ux_display_transform(matrix: *const i32) -> i32;
}

#[cfg(all(target_os = "linux", target_arch = "arm"))]
pub trait ReadSeek: Read + Seek + Send {}
#[cfg(all(target_os = "linux", target_arch = "arm"))]
impl<T: Read + Seek + Send + ?Sized> ReadSeek for T {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Codec {
    H264,
    Hevc,
    Vp9,
}

#[derive(Debug)]
pub struct Video {
    pub transform: u8,
    pub codec: Codec,
    pub width: u16,
    pub height: u16,
    pub profile: u8,
    pub depth: u8,
    pub frame_rate_milli: u32,
    length_bytes: usize,
    parameters: Vec<u8>,
    pub track: Track,
}

impl Video {
    pub fn compatible_profile(&self) -> bool {
        let profile = match self.codec {
            Codec::H264 => self.depth == 8 && matches!(self.profile, 66 | 77 | 88 | 100),
            Codec::Hevc => matches!((self.profile, self.depth), (1, 8) | (2, 8 | 10)),
            Codec::Vp9 => self.profile == 0 && self.depth == 8,
        };
        profile
            && matches!(self.frame_rate_milli, 1..=60_500)
            && self.width.max(self.height) <= 4096
            && (1..=2304).contains(&self.width.min(self.height))
    }
}

#[derive(Debug)]
pub struct Audio {
    pub codec: AudioCodec,
    pub configuration: Vec<u8>,
    pub sample_rate: u32,
    pub channels: u16,
    pub track: Track,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioCodec {
    Aac,
    PcmS16Le,
    PcmS16Be,
}

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub offset: u64,
    pub bytes: u32,
    pub dts: u64,
    pub pts: u64,
    pub span: u32,
    pub key: bool,
}

#[derive(Debug)]
pub struct Track {
    pub samples: Vec<Sample>,
    pub scale: u64,
    start: u64,
    delay_ns: u64,
    end: u64,
}

impl Track {
    pub fn time(&self, units: u64) -> u64 {
        scale_time(units.saturating_sub(self.start), self.scale).saturating_add(self.delay_ns)
    }
    pub fn duration(&self) -> u64 {
        self.time(self.end)
    }
}

pub fn scale_time(value: u64, scale: u64) -> u64 {
    ((u128::from(value) * u128::from(NANO)) / u128::from(scale.max(1))).min(u128::from(u64::MAX))
        as u64
}

pub struct Movie {
    pub container: &'static str,
    pub video: Video,
    pub audio: Option<Audio>,
}

#[derive(Clone, Copy)]
struct Atom<'a> {
    kind: [u8; 4],
    body: &'a [u8],
}

fn atom_header(bytes: &[u8], end: u64) -> Result<([u8; 4], u64, usize), Error> {
    let word = bytes.get(..8).ok_or(Error::Invalid)?;
    let kind = word[4..8].try_into().unwrap();
    let size = u64::from(u32::from_be_bytes(word[..4].try_into().unwrap()));
    let (size, header) = match size {
        0 => (end, 8),
        1 => (
            u64::from_be_bytes(bytes.get(8..16).ok_or(Error::Invalid)?.try_into().unwrap()),
            16,
        ),
        _ => (size, 8),
    };
    if size < header as u64 || size > end {
        return Err(Error::Invalid);
    }
    Ok((kind, size, header))
}

fn atoms(mut bytes: &[u8]) -> impl Iterator<Item = Atom<'_>> {
    std::iter::from_fn(move || {
        let (kind, len, header) = atom_header(bytes, bytes.len() as u64).ok()?;
        let (atom, remaining) = bytes.split_at(len as usize);
        bytes = remaining;
        Some(Atom {
            kind,
            body: &atom[header..],
        })
    })
}

fn child<'a>(bytes: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    atoms(bytes)
        .find(|atom| &atom.kind == name)
        .map(|atom| atom.body)
}

impl Movie {
    #[cfg(all(target_os = "linux", target_arch = "arm"))]
    pub fn elementary(video: &[u8], offsets: &[u8], pcm: &[u8]) -> Result<Self, Error> {
        let mut position = 0u64;
        let samples: Vec<Sample> = offsets
            .chunks_exact(5)
            .enumerate()
            .map(|(index, entry)| {
                let bytes = u32::from_le_bytes(entry[..4].try_into().unwrap());
                let time = index as u64;
                let sample = Sample {
                    offset: position,
                    bytes,
                    pts: time,
                    dts: time,
                    span: 1,
                    key: entry[4] != 0,
                };
                position += u64::from(bytes);
                sample
            })
            .collect();
        if samples.is_empty()
            || position != video.len() as u64
            || !samples[0].key
            || samples
                .iter()
                .any(|sample| sample.bytes == 0 || sample.bytes > PACKET_CAP)
        {
            return Err(Error::Invalid);
        }
        let track = |samples: Vec<Sample>, scale: u64| Track {
            end: samples.len() as u64,
            samples,
            scale,
            start: 0,
            delay_ns: 0,
        };
        let audio = if pcm.is_empty() {
            None
        } else {
            const BLOCK: usize = 48_000 * 4 / 50;
            if !pcm.len().is_multiple_of(BLOCK) {
                return Err(Error::Invalid);
            }
            let packets = pcm
                .chunks_exact(BLOCK)
                .enumerate()
                .map(|(index, _)| Sample {
                    offset: position + (index * BLOCK) as u64,
                    bytes: BLOCK as u32,
                    pts: index as u64,
                    dts: index as u64,
                    span: 1,
                    key: true,
                })
                .collect();
            Some(Audio {
                codec: AudioCodec::PcmS16Le,
                configuration: Vec::new(),
                sample_rate: 48_000,
                channels: 2,
                track: track(packets, 50),
            })
        };
        Ok(Self {
            container: "Embedded Annex B",
            audio,
            video: Video {
                transform: 0,
                codec: Codec::H264,
                profile: 66,
                depth: 8,
                width: 640,
                height: 360,
                frame_rate_milli: 25_000,
                length_bytes: 0,
                parameters: Vec::new(),
                track: track(samples, 25),
            },
        })
    }

    pub fn read(input: &mut (impl Read + Seek)) -> Result<Self, Error> {
        let length = input.seek(SeekFrom::End(0)).map_err(|_| Error::Network)?;
        input.seek(SeekFrom::Start(0)).map_err(|_| Error::Network)?;
        let mut header = [0; crate::video::HEADER_CAP];
        let prefix = &mut header[..length.min(crate::video::HEADER_CAP as u64) as usize];
        input.read_exact(prefix).map_err(|_| Error::Network)?;
        match crate::video::container(prefix, length) {
            Some(crate::video::Container::IsoBmff) => Self::read_mp4(input, length),
            Some(crate::video::Container::Matroska) => Self::read_matroska(input, length),
            Some(crate::video::Container::Avi) => Self::read_avi(input, length),
            _ => Err(Error::MediaContainer),
        }
    }

    fn read_mp4(input: &mut (impl Read + Seek), length: u64) -> Result<Self, Error> {
        use mp4parse::{AudioCodecSpecific, CodecType, SampleEntry, TrackType};
        let mut offset = 0;
        let mut preserved = None;
        let mut container = "MP4";
        let mut media = Vec::new();
        for _ in 0..2048 {
            if offset == length {
                break;
            }
            input
                .seek(SeekFrom::Start(offset))
                .map_err(|_| Error::Network)?;
            let mut header = [0; 16];
            input
                .read_exact(&mut header[..8])
                .map_err(|_| Error::Invalid)?;
            if header[..4] == [0, 0, 0, 1] {
                input
                    .read_exact(&mut header[8..])
                    .map_err(|_| Error::Invalid)?;
            }
            let (kind, size, header_len) = atom_header(&header, length - offset)?;
            match &kind {
                b"ftyp" if size >= header_len as u64 + 4 => {
                    let mut brand = [0; 4];
                    input.read_exact(&mut brand).map_err(|_| Error::Invalid)?;
                    if &brand == b"qt  " {
                        container = "MOV";
                    }
                }
                b"mdat" => media.push((offset + header_len as u64, offset + size)),
                b"moof" => return Err(Error::MediaFragmented),
                b"moov" if size <= METADATA_CAP && preserved.is_none() => {
                    let mut metadata = vec![0; size as usize];
                    metadata[..header_len].copy_from_slice(&header[..header_len]);
                    input
                        .read_exact(&mut metadata[header_len..])
                        .map_err(|_| Error::Network)?;
                    preserved = Some(metadata);
                }
                b"moov" => return Err(Error::Invalid),
                _ => {}
            }
            offset += size;
        }
        let moov = preserved
            .filter(|_| !media.is_empty())
            .ok_or(Error::Invalid)?;
        let raw = atoms(&moov).next().ok_or(Error::Invalid)?.body;
        if child(raw, b"mvex").is_some() {
            return Err(Error::MediaFragmented);
        }
        let parsed = mp4parse::read_mp4(&mut moov.as_slice()).map_err(|_| Error::Invalid)?;
        let movie_scale = parsed.timescale.map(|time| time.0).unwrap_or(1);
        let mut video = None;
        let mut audio = None;
        let raw_tracks = atoms(raw).filter(|atom| &atom.kind == b"trak");
        for (track, source) in parsed.tracks.iter().zip(raw_tracks) {
            if track.track_type == TrackType::Video && video.is_none() {
                if let Some(mut info) = video_config(source.body)? {
                    if let Some(header) = &track.tkhd {
                        let m = header.matrix;
                        let matrix = [m.a, m.b, m.u, m.c, m.d, m.v, m.x, m.y, m.w];
                        info.transform = unsafe { ux_display_transform(matrix.as_ptr()) } as u8;
                    }
                    info.track = sample_table(track, &media, movie_scale)?;
                    let duration = info.track.duration();
                    if duration == 0 {
                        return Err(Error::Invalid);
                    }
                    let frames = info.track.samples.len() as u64;
                    info.frame_rate_milli =
                        ((frames * 1_000_000_000_000 / duration).min(120_000)) as u32;
                    video = Some(info);
                }
            } else if track.track_type == TrackType::Audio && audio.is_none() {
                if let Some((codec, sample_rate, channels)) = pcm_description(source.body) {
                    audio = Some(Audio {
                        codec,
                        configuration: Vec::new(),
                        sample_rate,
                        channels,
                        track: pcm_table(track, &media, movie_scale, sample_rate, channels)?,
                    });
                    continue;
                }
                let description = track
                    .stsd
                    .as_ref()
                    .and_then(|box_| box_.descriptions.first());
                if let Some(SampleEntry::Audio(entry)) = description {
                    if entry.protection_info.is_empty() && entry.codec_type == CodecType::AAC {
                        if let AudioCodecSpecific::ES_Descriptor(info) = &entry.codec_specific {
                            if let (Some(sample_rate), Some(channels), true) = (
                                info.audio_sample_rate,
                                info.audio_channel_count,
                                (2..=64).contains(&info.decoder_specific_data.len()),
                            ) {
                                audio = Some(Audio {
                                    codec: AudioCodec::Aac,
                                    configuration: info.decoder_specific_data.to_vec(),
                                    sample_rate,
                                    channels,
                                    track: sample_table(track, &media, movie_scale)?,
                                });
                            }
                        }
                    }
                }
            }
        }
        Ok(Self {
            video: video.ok_or(Error::NativeVideoCodec)?,
            audio,
            container,
        })
    }

    fn read_matroska(input: &mut (impl Read + Seek), length: u64) -> Result<Self, Error> {
        use veloce_matroska::Codec as Mkv;
        let file = veloce_matroska::open(BoundedIndex {
            length,
            state: RefCell::new((&mut *input, 0usize)),
            deadline: Instant::now() + Duration::from_secs(5),
        })
        .map_err(|error| {
            if matches!(error, veloce_matroska::Error::Unsupported(_)) {
                Error::MediaContainer
            } else {
                Error::Invalid
            }
        })?;
        let timestamp_scale = file.info.timestamp_scale;
        let container = if file.doc_type == "webm" {
            "WebM"
        } else {
            "Matroska"
        };
        let mut video = None;
        let mut audio = None;
        for track in file
            .tracks
            .into_iter()
            .filter(|track| track.enabled && track.encodings.is_empty())
        {
            if let Some(info) = track.video.filter(|_| video.is_none()) {
                let (codec, configuration) = match &track.codec {
                    Mkv::Avc { avcc } => (Codec::H264, avcc.as_slice()),
                    Mkv::Hevc { hvcc } => (Codec::Hevc, hvcc.as_slice()),
                    Mkv::Vp9 { .. } if info.alpha_mode == 0 => (Codec::Vp9, &[][..]),
                    _ => continue,
                };
                let width = u16::try_from(info.pixel_width).map_err(|_| Error::VideoProfile)?;
                let height = u16::try_from(info.pixel_height).map_err(|_| Error::VideoProfile)?;
                let index = mkv_track(
                    &track.samples,
                    timestamp_scale,
                    track.default_duration_ns,
                    length,
                )?;
                let (length_bytes, profile, depth, parameters) = if codec == Codec::Vp9 {
                    let first = index
                        .samples
                        .iter()
                        .find(|sample| sample.key)
                        .ok_or(Error::Invalid)?;
                    input
                        .seek(SeekFrom::Start(first.offset))
                        .map_err(|_| Error::Network)?;
                    let mut byte = [0];
                    input.read_exact(&mut byte).map_err(|_| Error::Network)?;
                    if byte[0] & 0xfcu8 != 0x80 {
                        return Err(Error::VideoProfile);
                    }
                    (0, 0, 8, Vec::new())
                } else {
                    if configuration.len() > 128 * 1024 {
                        return Err(Error::Invalid);
                    }
                    codec_config(codec, configuration)?
                };
                let frame_rate_milli = ((index.samples.len() as u64 * 1_000_000_000_000
                    / index.duration().max(1))
                .min(120_000)) as u32;
                video = Some(Video {
                    transform: 0,
                    codec,
                    width,
                    height,
                    profile,
                    depth,
                    frame_rate_milli,
                    length_bytes,
                    parameters,
                    track: index,
                });
            } else if let Some(info) = track.audio.filter(|_| audio.is_none()) {
                let (codec, configuration) = match track.codec {
                    Mkv::Aac { asc } if (2..=64).contains(&asc.len()) => (AudioCodec::Aac, asc),
                    Mkv::Pcm {
                        float: false,
                        big_endian: false,
                        bits: 16,
                    } => (AudioCodec::PcmS16Le, Vec::new()),
                    _ => continue,
                };
                let sample_rate = info
                    .output_sampling_frequency
                    .unwrap_or(info.sampling_frequency) as u32;
                let channels = u16::try_from(info.channels).unwrap_or(0);
                if matches!(sample_rate, 32_000 | 44_100 | 48_000) && matches!(channels, 1 | 2) {
                    if let Ok(index) = mkv_track(
                        &track.samples,
                        timestamp_scale,
                        track.default_duration_ns,
                        length,
                    ) {
                        audio = Some(Audio {
                            codec,
                            configuration,
                            sample_rate,
                            channels,
                            track: index,
                        });
                    }
                }
            }
        }
        Ok(Self {
            container,
            video: video.ok_or(Error::Unsupported)?,
            audio,
        })
    }
}

struct BoundedIndex<T> {
    length: u64,
    state: RefCell<(T, usize)>,
    deadline: Instant,
}

impl<T: Read + Seek> veloce_matroska::ByteSource for BoundedIndex<T> {
    fn len(&self) -> u64 {
        self.length
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let mut state = self.state.borrow_mut();
        state.1 = state.1.saturating_add(buf.len());
        if state.1 > 32 << 20 || Instant::now() > self.deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Matroska index exceeded its startup budget",
            ));
        }
        state.0.seek(SeekFrom::Start(offset))?;
        state.0.read_exact(buf)
    }
}

fn mkv_track(
    raw: &[veloce_matroska::Sample],
    scale: u64,
    default_duration: Option<u64>,
    length: u64,
) -> Result<Track, Error> {
    if raw.is_empty() || scale == 0 {
        return Err(Error::Invalid);
    }
    let first = raw.iter().map(|sample| sample.pts).min().unwrap_or(0);
    let last = raw.iter().map(|sample| sample.pts).max().unwrap_or(first);
    let nominal = default_duration
        .filter(|duration| *duration > 0)
        .unwrap_or_else(|| {
            ((last.abs_diff(first).saturating_mul(scale))
                / raw.len().saturating_sub(1).max(1) as u64)
                .max(1)
        });
    let mut samples = Vec::with_capacity(raw.len());
    let mut dts = (first.max(0) as u64).saturating_mul(scale);
    let mut end = 0;
    for frame in raw {
        if frame.size == 0
            || frame.size > PACKET_CAP
            || frame.offset.saturating_add(u64::from(frame.size)) > length
        {
            return Err(Error::Invalid);
        }
        let pts = (frame.pts.max(0) as u64).saturating_mul(scale);
        let span = u32::try_from(if frame.duration == 0 {
            nominal
        } else {
            frame.duration.saturating_mul(scale)
        })
        .map_err(|_| Error::Invalid)?;
        end = end.max(pts.saturating_add(u64::from(span)));
        samples.push(Sample {
            offset: frame.offset,
            bytes: frame.size,
            pts,
            dts,
            span,
            key: frame.keyframe,
        });
        dts = dts.saturating_add(u64::from(span));
    }
    Ok(Track {
        samples,
        scale: NANO,
        start: 0,
        delay_ns: 0,
        end,
    })
}

fn video_config(track: &[u8]) -> Result<Option<Video>, Error> {
    let entry = child(track, b"mdia")
        .and_then(|b| child(b, b"minf"))
        .and_then(|b| child(b, b"stbl"))
        .and_then(|b| child(b, b"stsd"))
        .and_then(|b| b.get(8..))
        .and_then(|b| atoms(b).next());
    let Some(entry) = entry else { return Ok(None) };
    let (codec, box_name) = match &entry.kind {
        b"avc1" | b"avc3" => (Codec::H264, b"avcC"),
        b"hvc1" | b"hev1" => (Codec::Hevc, b"hvcC"),
        _ => return Ok(None),
    };
    let body = entry.body;
    // VisualSampleEntry includes a 78-byte fixed header before its codec boxes.
    let boxes = body.get(78..).ok_or(Error::Invalid)?;
    let width = u16::from_be_bytes(body[24..26].try_into().unwrap());
    let height = u16::from_be_bytes(body[26..28].try_into().unwrap());
    let config = child(boxes, box_name)
        .filter(|b| b.len() < 128 * 1024)
        .ok_or(Error::Invalid)?;
    let (length_bytes, profile, depth, parameters) = codec_config(codec, config)?;
    if width == 0
        || height == 0
        || width > 4096
        || height > 4096
        || u32::from(width) * u32::from(height) > 4096 * 2160
    {
        return Err(Error::VideoProfile);
    }
    Ok(Some(Video {
        transform: 0,
        codec,
        width,
        height,
        profile,
        depth,
        frame_rate_milli: 0,
        length_bytes,
        parameters,
        track: Track {
            samples: Vec::new(),
            scale: 1,
            start: 0,
            delay_ns: 0,
            end: 0,
        },
    }))
}

fn nal_group<'a>(
    mut bytes: &'a [u8],
    count: usize,
    output: &mut Vec<u8>,
) -> Result<&'a [u8], Error> {
    for _ in 0..count {
        let len = usize::from(u16::from_be_bytes(
            bytes.get(..2).ok_or(Error::Invalid)?.try_into().unwrap(),
        ));
        let nal = bytes
            .get(2..2 + len)
            .filter(|nal| !nal.is_empty())
            .ok_or(Error::Invalid)?;
        output.extend_from_slice(&[0, 0, 0, 1]);
        output.extend_from_slice(nal);
        bytes = &bytes[2 + len..];
    }
    Ok(bytes)
}

fn codec_config(codec: Codec, config: &[u8]) -> Result<(usize, u8, u8, Vec<u8>), Error> {
    let mut parameters = Vec::new();
    let tuple = match codec {
        Codec::H264 if config.len() >= 7 && config[0] == 1 => {
            let rest = nal_group(&config[6..], usize::from(config[5] & 31), &mut parameters)?;
            let n = *rest.first().ok_or(Error::Invalid)?;
            nal_group(&rest[1..], usize::from(n), &mut parameters)?;
            let depth = if matches!(config[1], 66 | 77 | 88 | 100) {
                8
            } else {
                return Err(Error::VideoProfile);
            };
            (usize::from(config[4] & 3) + 1, config[1], depth)
        }
        Codec::Hevc if config.len() >= 23 && config[0] == 1 => {
            let mut rest = &config[23..];
            for _ in 0..config[22] {
                let header = rest.get(..3).ok_or(Error::Invalid)?;
                let count = usize::from(u16::from_be_bytes(header[1..3].try_into().unwrap()));
                rest = nal_group(&rest[3..], count, &mut parameters)?;
            }
            (
                usize::from(config[21] & 3) + 1,
                config[1] & 31,
                (config[17] & 7) + 8,
            )
        }
        _ => return Err(Error::Invalid),
    };
    Ok((tuple.0, tuple.1, tuple.2, parameters))
}

impl Video {
    pub fn annex_b(&self, packet: &[u8], inject: bool) -> Result<Vec<u8>, Error> {
        if self.codec == Codec::Vp9 || self.length_bytes == 0 {
            return Ok(packet.to_vec());
        }
        let mut source = packet;
        let mut result =
            Vec::with_capacity(packet.len() + if inject { self.parameters.len() } else { 0 });
        if inject {
            result.extend_from_slice(&self.parameters);
        }
        while !source.is_empty() {
            let header = source.get(..self.length_bytes).ok_or(Error::Invalid)?;
            let length = header
                .iter()
                .fold(0usize, |value, byte| (value << 8) | usize::from(*byte));
            let end = self
                .length_bytes
                .checked_add(length)
                .ok_or(Error::Invalid)?;
            let nal = source
                .get(self.length_bytes..end)
                .filter(|n| !n.is_empty())
                .ok_or(Error::Invalid)?;
            if result.len() + nal.len() + 4 > PACKET_CAP as usize {
                return Err(Error::Invalid);
            }
            result.extend_from_slice(&[0, 0, 0, 1]);
            result.extend_from_slice(nal);
            source = &source[end..];
        }
        Ok(result)
    }
}

fn sample_table(
    track: &mp4parse::Track,
    media: &[(u64, u64)],
    movie_scale: u64,
) -> Result<Track, Error> {
    use mp4parse::TimeOffsetVersion;
    let scale = track
        .timescale
        .filter(|scale| scale.0 != 0)
        .ok_or(Error::Invalid)?
        .0;
    let durations = &track.stts.as_ref().ok_or(Error::Invalid)?.samples;
    let count = durations
        .iter()
        .try_fold(0usize, |sum, s| sum.checked_add(s.sample_count as usize))
        .filter(|count| (1..=SAMPLE_CAP).contains(count))
        .ok_or(Error::Invalid)?;
    let chunks = &track.stco.as_ref().ok_or(Error::Invalid)?.offsets;
    let mappings = &track.stsc.as_ref().ok_or(Error::Invalid)?.samples;
    let sizes = track.stsz.as_ref().ok_or(Error::Invalid)?;
    if mappings
        .first()
        .is_none_or(|mapping| mapping.first_chunk != 1)
        || mappings
            .windows(2)
            .any(|pair| pair[0].first_chunk >= pair[1].first_chunk)
        || (sizes.sample_size == 0 && sizes.sample_sizes.len() != count)
    {
        return Err(Error::Invalid);
    }
    let sync = track.stss.as_ref().map(|box_| box_.samples.as_slice());
    let mut duration = durations
        .iter()
        .flat_map(|s| std::iter::repeat_n(s.sample_delta, s.sample_count as usize));
    let mut compositions = track
        .ctts
        .iter()
        .flat_map(|table| table.samples.iter())
        .flat_map(|s| {
            let offset = match s.time_offset {
                TimeOffsetVersion::Version0(n) => i64::from(n),
                TimeOffsetVersion::Version1(n) => i64::from(n),
            };
            std::iter::repeat_n(offset, s.sample_count as usize)
        });
    let mut samples = Vec::with_capacity(count);
    let mut rules = mappings.iter().peekable();
    let mut mapping = rules.next().ok_or(Error::Invalid)?;
    let mut dts = 0u64;
    for (index, &start) in chunks.iter().enumerate() {
        if rules
            .peek()
            .is_some_and(|rule| rule.first_chunk as usize == index + 1)
        {
            mapping = rules.next().unwrap();
        }
        if mapping.sample_description_index != 1 || mapping.samples_per_chunk == 0 {
            return Err(Error::MediaSampleDescription);
        }
        let mut offset = start;
        for _ in 0..mapping.samples_per_chunk {
            let i = samples.len();
            if i >= count {
                return Err(Error::Invalid);
            }
            let bytes = if sizes.sample_size > 0 {
                sizes.sample_size
            } else {
                sizes.sample_sizes[i]
            };
            let span = duration.next().ok_or(Error::Invalid)?;
            let next = offset.checked_add(u64::from(bytes)).ok_or(Error::Invalid)?;
            let medium = media.partition_point(|(start, _)| *start <= offset);
            if medium == 0 || next > media[medium - 1].1 {
                return Err(Error::Invalid);
            }
            if bytes == 0 || bytes > PACKET_CAP || span == 0 {
                return Err(Error::Invalid);
            }
            let pts = dts.saturating_add_signed(compositions.next().unwrap_or(0));
            let key = sync.is_none_or(|ids| ids.binary_search(&((i + 1) as u32)).is_ok());
            samples.push(Sample {
                offset,
                bytes,
                dts,
                pts,
                span,
                key,
            });
            offset = next;
            dts = dts.checked_add(u64::from(span)).ok_or(Error::Invalid)?;
        }
    }
    if samples.len() != count {
        return Err(Error::Invalid);
    }
    Ok(Track {
        end: samples
            .iter()
            .map(|s| s.pts.saturating_add(u64::from(s.span)))
            .max()
            .unwrap_or(0),
        samples,
        scale,
        start: track.media_time.map_or(0, |t| t.0),
        delay_ns: track
            .empty_duration
            .map_or(0, |t| scale_time(t.0, movie_scale)),
    })
}

fn pcm_description(track: &[u8]) -> Option<(AudioCodec, u32, u16)> {
    let table = child(child(child(track, b"mdia")?, b"minf")?, b"stbl")?;
    let descriptions = child(table, b"stsd")?;
    let entry = atoms(descriptions.get(8..)?).next()?;
    let data = entry.body;
    let u16_at = |i| {
        data.get(i..i + 2)
            .map(|s| u16::from_be_bytes(s.try_into().unwrap()))
    };
    let u32_at = |i| {
        data.get(i..i + 4)
            .map(|s| u32::from_be_bytes(s.try_into().unwrap()))
    };
    let version = u16_at(8)?;
    let (big_endian, channels, rate) = match &entry.kind {
        b"sowt" | b"twos" if version <= 1 && u16_at(18)? == 16 => {
            let rate = u32_at(24)?;
            if rate & 0xffff != 0 {
                return None;
            }
            (entry.kind == *b"twos", u16_at(16)?, rate >> 16)
        }
        b"lpcm" if version == 2 && u32_at(48)? == 16 => {
            let flags = u32_at(52)?;
            let rate = f64::from_be_bytes(data.get(32..40)?.try_into().unwrap());
            let channels = u16::try_from(u32_at(40)?).ok()?;
            if flags & !2 != 12 || !rate.is_finite() || rate.fract() != 0.0 {
                return None;
            }
            (flags & 2 != 0, channels, rate as u32)
        }
        _ => return None,
    };
    (matches!(rate, 32000 | 44100 | 48000) && matches!(channels, 1 | 2)).then_some((
        if big_endian {
            AudioCodec::PcmS16Be
        } else {
            AudioCodec::PcmS16Le
        },
        rate,
        channels,
    ))
}

fn pcm_table(
    track: &mp4parse::Track,
    media: &[(u64, u64)],
    movie_scale: u64,
    rate: u32,
    channels: u16,
) -> Result<Track, Error> {
    let scale = track.timescale.ok_or(Error::Invalid)?.0;
    let durations = &track.stts.as_ref().ok_or(Error::Invalid)?.samples;
    let chunks = &track.stco.as_ref().ok_or(Error::Invalid)?.offsets;
    let mappings = &track.stsc.as_ref().ok_or(Error::Invalid)?.samples;
    let sizes = track.stsz.as_ref().ok_or(Error::Invalid)?;
    let bytes_per_frame = u32::from(channels) * 2;
    if scale != u64::from(rate)
        || durations.iter().any(|d| d.sample_delta != 1)
        || ![1, bytes_per_frame].contains(&sizes.sample_size)
        || mappings.first().is_none_or(|m| m.first_chunk != 1)
        || mappings
            .windows(2)
            .any(|p| p[0].first_chunk >= p[1].first_chunk)
    {
        return Err(Error::MediaSampleDescription);
    }
    let count: u64 = durations.iter().map(|d| u64::from(d.sample_count)).sum();
    let mut samples = Vec::new();
    let mut rules = mappings.iter().peekable();
    let mut rule = rules.next().ok_or(Error::Invalid)?;
    let mut timestamp = 0u64;
    for (i, &start) in chunks.iter().enumerate() {
        if rules
            .peek()
            .is_some_and(|m| m.first_chunk as usize == i + 1)
        {
            rule = rules.next().unwrap();
        }
        if rule.sample_description_index != 1 || rule.samples_per_chunk == 0 {
            return Err(Error::MediaSampleDescription);
        }
        let mut frames = rule.samples_per_chunk;
        let end = start
            .checked_add(u64::from(frames) * u64::from(bytes_per_frame))
            .ok_or(Error::Invalid)?;
        let range = media.partition_point(|&(begin, _)| begin <= start);
        if range == 0 || end > media[range - 1].1 || timestamp + u64::from(frames) > count {
            return Err(Error::Invalid);
        }
        let mut offset = start;
        while frames > 0 {
            if samples.len() >= SAMPLE_CAP {
                return Err(Error::Invalid);
            }
            let span = frames.min(rate / 20);
            let bytes = span * bytes_per_frame;
            samples.push(Sample {
                offset,
                bytes,
                pts: timestamp,
                dts: timestamp,
                span,
                key: true,
            });
            timestamp += u64::from(span);
            offset += u64::from(bytes);
            frames -= span;
        }
    }
    if timestamp == 0 || timestamp != count || rules.next().is_some() {
        return Err(Error::Invalid);
    }
    Ok(Track {
        samples,
        scale,
        end: timestamp,
        start: track.media_time.map_or(0, |t| t.0),
        delay_ns: track
            .empty_duration
            .map_or(0, |t| scale_time(t.0, movie_scale)),
    })
}

pub fn read_sample(
    input: &mut (impl Read + Seek + ?Sized),
    sample: Sample,
) -> Result<Vec<u8>, Error> {
    input
        .seek(SeekFrom::Start(sample.offset))
        .map_err(|_| Error::Network)?;
    let mut bytes = vec![0; sample.bytes as usize];
    input.read_exact(&mut bytes).map_err(|_| Error::Network)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_quicktime_transforms_in_regular_and_fragmented_files() {
        let Some(folder) = std::env::var_os("UXPHOTOS_FIXTURES_118").map(std::path::PathBuf::from)
        else {
            let matrix = [-65536, 0, 0, 0, -65536, 0, 1920 << 16, 1080 << 16, 1 << 30];
            assert_eq!(unsafe { ux_display_transform(matrix.as_ptr()) }, 2);
            return;
        };
        for (file, expected) in [
            ("orientation-0.mov", 0),
            ("orientation-90.mov", 3),
            ("orientation-180.mov", 2),
            ("orientation-270.mov", 1),
            ("orientation-mirror.mov", 4),
        ] {
            let movie = Movie::read(&mut std::fs::File::open(folder.join(file)).unwrap()).unwrap();
            assert_eq!(movie.video.transform, expected, "{file}");
        }
        for (angle, expected) in [(90, 3), (180, 2), (270, 1)] {
            let mut input =
                std::fs::File::open(folder.join(format!("orientation-fragmented-{angle}.mp4")))
                    .unwrap();
            let movie =
                Movie::compatible_mov(&mut input, &std::sync::atomic::AtomicBool::new(true))
                    .unwrap();
            assert_eq!(movie.video.transform, expected);
        }
    }

    #[test]
    fn fragmented_iso_bmff_has_a_distinct_index_rejection() {
        let original = include_bytes!("../assets/test/avc-aac.mp4");
        let ftyp = u32::from_be_bytes(original[..4].try_into().unwrap()) as usize;
        let mut file = original[..ftyp].to_vec();
        file.extend_from_slice(b"\0\0\0\x08moof");
        file.extend_from_slice(&original[ftyp..]);
        assert!(matches!(
            Movie::read(&mut std::io::Cursor::new(file)),
            Err(Error::MediaFragmented)
        ));
    }

    #[test]
    fn indexes_avi_avc_and_pcm_with_container_clocks() {
        let bytes = include_bytes!("../assets/test/avc-pcm.avi");
        let mut input = std::io::Cursor::new(bytes);
        let result = Movie::read(&mut input).unwrap();
        assert_eq!(result.container, "AVI");
        assert_eq!(result.video.frame_rate_milli, 25_000);
        assert_eq!(
            result.video.track.time(result.video.track.samples[1].pts),
            40_000_000
        );
        let video = read_sample(&mut input, result.video.track.samples[0]).unwrap();
        assert!(video.starts_with(&[0, 0, 0, 1]));
        assert_eq!(result.audio.unwrap().sample_rate, 48_000);
        assert!(Movie::read(&mut std::io::Cursor::new(&bytes[..bytes.len() - 128])).is_err());
    }

    #[test]
    fn indexes_matroska_pcm_and_webm_without_rewriting_vp9() {
        let inputs = [
            (
                include_bytes!("../assets/test/avc-pcm.mkv").as_slice(),
                "Matroska",
                Codec::H264,
                Some(AudioCodec::PcmS16Le),
            ),
            (
                include_bytes!("../assets/test/vp9-video-only.webm").as_slice(),
                "WebM",
                Codec::Vp9,
                None,
            ),
        ];
        for (bytes, container, codec, audio) in inputs {
            let mut input = io::Cursor::new(bytes);
            let movie = Movie::read(&mut input).unwrap();
            assert_eq!(movie.container, container);
            assert_eq!(movie.video.codec, codec);
            assert!(movie.video.compatible_profile());
            assert_eq!(movie.audio.map(|track| track.codec), audio);
            assert!(movie
                .video
                .track
                .samples
                .windows(2)
                .all(|pair| pair[0].dts < pair[1].dts));
            let key = movie
                .video
                .track
                .samples
                .iter()
                .find(|frame| frame.key)
                .unwrap();
            let packet = read_sample(&mut input, *key).unwrap();
            let framed = movie.video.annex_b(&packet, true).unwrap();
            if codec == Codec::Vp9 {
                assert_eq!(framed, packet);
            } else {
                assert_eq!(&framed[..4], &[0, 0, 0, 1]);
            }
        }
        assert!(Movie::read(&mut io::Cursor::new(b"\x1a\x45\xdf\xa3\x88broken")).is_err());
    }

    #[test]
    fn admits_main10_mov_without_conflating_bit_depth_with_hdr() {
        let bytes = include_bytes!("../assets/test/hevc-main10-1080p.mov").as_slice();
        let mut input = std::io::Cursor::new(bytes);
        let movie = Movie::read(&mut input).unwrap();
        let mut video = movie.video;
        assert_eq!(
            (movie.container, video.codec, video.profile, video.depth),
            ("MOV", Codec::Hevc, 2, 10)
        );
        assert_eq!(
            (video.width, video.height, video.frame_rate_milli),
            (1920, 1080, 29_977)
        );
        let audio = movie.audio.unwrap();
        assert_eq!((audio.sample_rate, audio.channels), (44_100, 2));
        let packet = read_sample(&mut input, video.track.samples[0]).unwrap();
        let annex = video.annex_b(&packet, true).unwrap();
        assert_eq!(&annex[..5], &[0, 0, 0, 1, 0x40]);
        assert!(video.compatible_profile());
        video.depth = 12;
        assert!(!video.compatible_profile());
    }

    #[test]
    fn demuxes_avc_faststart_and_hevc_tail_metadata_with_aac() {
        for (bytes, codec, container, geometry, frame_rate, frames) in [
            (
                include_bytes!("../assets/test/avc-aac.mp4").as_slice(),
                Codec::H264,
                "MP4",
                (1920, 1080),
                30_000,
                38,
            ),
            (
                include_bytes!("../assets/test/hevc-aac.mov").as_slice(),
                Codec::Hevc,
                "MOV",
                (96, 64),
                24_000,
                30,
            ),
        ] {
            let mut input = std::io::Cursor::new(bytes);
            let movie = Movie::read(&mut input).unwrap();
            let video = movie.video;
            assert_eq!(movie.container, container);
            assert_eq!(video.codec, codec);
            assert_eq!((video.width, video.height), geometry);
            assert_eq!(video.depth, 8);
            assert!(video.profile > 0);
            assert_eq!(video.frame_rate_milli, frame_rate);
            assert_eq!(video.track.samples.len(), frames);
            assert!(video.track.samples.windows(2).all(|p| p[0].dts < p[1].dts));
            assert!(video.track.samples.iter().filter(|s| s.key).count() >= 2);
            let sample = video.track.samples[0];
            let packet = read_sample(&mut input, sample).unwrap();
            let framed = video.annex_b(&packet, true).unwrap();
            assert!(framed.starts_with(&[0, 0, 0, 1]));
            assert!(framed.len() > packet.len());
            match codec {
                Codec::H264 => assert_eq!(framed[4] & 31, 7),
                Codec::Hevc => assert_eq!((framed[4] >> 1) & 63, 32),
                Codec::Vp9 => unreachable!("fixture is an Annex B codec"),
            }
            assert!(video.annex_b(&[0xff; 8], false).is_err());
            let audio = movie.audio.unwrap();
            assert!(!audio.configuration.is_empty());
            assert_eq!((audio.sample_rate, audio.channels), (48_000, 1));
            assert_eq!(audio.track.scale, 48_000);
            assert_eq!(scale_time(1024, audio.track.scale), 21_333_333);
            assert!((1_200_000_000..=1_300_000_000).contains(&video.track.duration()));
            assert!(!read_sample(&mut input, audio.track.samples[0])
                .unwrap()
                .is_empty());
        }
    }
}
