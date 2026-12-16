//! Indexed, single-RIFF AVI 1.0 with AVC and optional signed 16-bit PCM.
use super::*;

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn half(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn read_at(input: &mut (impl Read + Seek), offset: u64, buf: &mut [u8]) -> Result<(), Error> {
    input
        .seek(SeekFrom::Start(offset))
        .map_err(|_| Error::Network)?;
    input.read_exact(buf).map_err(|_| Error::Invalid)
}

fn chunks(mut bytes: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let tag = bytes.get(..4)?.try_into().ok()?;
        let size = usize::try_from(word(bytes, 4)?).ok()?;
        let end = 8usize.checked_add(size)?;
        let data = bytes.get(8..end)?;
        bytes = bytes.get(end + (size & 1)..)?;
        Some((tag, data))
    })
}

fn streams(headers: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    chunks(headers).filter_map(|(kind, data)| {
        if kind != *b"LIST" || data.get(..4)? != b"strl" {
            return None;
        }
        let header = chunks(&data[4..]).find(|(kind, _)| kind == b"strh")?.1;
        let format = chunks(&data[4..]).find(|(kind, _)| kind == b"strf")?.1;
        Some((header, format))
    })
}

struct Layout {
    headers: Vec<u8>,
    index: Vec<u8>,
    movi: (u64, u64),
}

fn layout(input: &mut (impl Read + Seek), length: u64) -> Result<Layout, Error> {
    let mut riff = [0; 12];
    read_at(input, 0, &mut riff)?;
    let end = u64::from(word(&riff, 4).unwrap()) + 8;
    if riff[..4] != *b"RIFF" || riff[8..] != *b"AVI " || end > length {
        crate::runtime::log("video", "AVI layout invalid RIFF bounds");
        return Err(Error::MediaContainer);
    }
    if end + 1 < length {
        let mut next = [0; 12];
        let chained = end + 12 <= length
            && read_at(input, end, &mut next).is_ok()
            && next[..4] == *b"RIFF"
            && next[8..] == *b"AVIX";
        crate::runtime::log(
            "video",
            if chained {
                "AVI layout OpenDML chained RIFF unsupported"
            } else {
                "AVI layout additional data beyond first RIFF"
            },
        );
        return Err(Error::MediaContainer);
    }
    let mut offset = 12;
    let mut layout = Layout {
        headers: Vec::new(),
        index: Vec::new(),
        movi: (0, 0),
    };
    for _ in 0..1024 {
        if offset == end {
            break;
        }
        let mut header = [0; 8];
        read_at(input, offset, &mut header)?;
        let size = u64::from(word(&header, 4).unwrap());
        let body = offset + 8;
        let next = body + size + (size & 1);
        if next > end {
            return Err(Error::Invalid);
        }
        match &header[..4] {
            b"LIST" if size >= 4 => {
                let mut kind = [0; 4];
                read_at(input, body, &mut kind)?;
                match &kind {
                    b"hdrl" if size <= METADATA_CAP => {
                        layout.headers.resize(size as usize - 4, 0);
                        read_at(input, body + 4, &mut layout.headers)?;
                    }
                    b"movi" => layout.movi = (body, body + size),
                    _ => {}
                }
            }
            b"idx1" if size <= SAMPLE_CAP as u64 * 16 && size.is_multiple_of(16) => {
                layout.index.resize(size as usize, 0);
                read_at(input, body, &mut layout.index)?;
            }
            _ => {}
        }
        offset = next;
    }
    if layout.headers.is_empty() || layout.index.is_empty() || layout.movi.0 == 0 {
        crate::runtime::log(
            "video",
            &format!(
                "AVI layout unavailable hdrl={} idx1={} movi={}",
                !layout.headers.is_empty(),
                !layout.index.is_empty(),
                layout.movi.0 != 0,
            ),
        );
        return Err(Error::MediaContainer);
    }
    Ok(layout)
}

fn stream_number(id: &[u8]) -> Option<usize> {
    let first = id[0].checked_sub(b'0').filter(|n| *n <= 9)?;
    let second = id[1].checked_sub(b'0').filter(|n| *n <= 9)?;
    Some(usize::from(first) * 10 + usize::from(second))
}

impl Movie {
    pub(super) fn read_avi(input: &mut (impl Read + Seek), length: u64) -> Result<Self, Error> {
        let Layout {
            headers,
            index,
            movi,
        } = layout(input, length)?;
        let (video_id, (header, format)) = streams(&headers)
            .enumerate()
            .find(|(_, (header, _))| header.get(..4) == Some(b"vids"))
            .ok_or(Error::MediaContainer)?;
        let fourcc = format.get(16..20).ok_or(Error::Invalid)?;
        let sanitized: String = fourcc
            .iter()
            .map(|b| {
                if b.is_ascii_alphanumeric() || *b == b' ' {
                    *b as char
                } else {
                    '?'
                }
            })
            .collect();
        let audio_format = streams(&headers)
            .find(|(header, _)| header.get(..4) == Some(b"auds"))
            .and_then(|(_, format)| half(format, 0));
        crate::runtime::log(
            "video",
            &format!("AVI indexed video_fourcc={sanitized} audio_tag={audio_format:?}"),
        );
        if ![b"H264", b"X264", b"AVC1"]
            .iter()
            .any(|tag| fourcc.eq_ignore_ascii_case(*tag))
        {
            return Err(Error::VideoProfile);
        }
        let size = |offset| {
            word(format, offset)
                .and_then(|n| u16::try_from((n as i32).unsigned_abs()).ok())
                .ok_or(Error::Invalid)
        };
        let (width, height) = (size(4)?, size(8)?);
        let step = word(header, 20).filter(|n| *n > 0).ok_or(Error::Invalid)?;
        let rate = word(header, 24).filter(|n| *n > 0).ok_or(Error::Invalid)?;
        let delay = |start: u32, step: u32, rate: u32| {
            scale_time(u64::from(start) * u64::from(step), u64::from(rate))
        };
        let track = |rate, delay_ns| Track {
            samples: Vec::new(),
            scale: u64::from(rate),
            start: 0,
            delay_ns,
            end: 0,
        };
        let mut video = track(rate, delay(word(header, 28).unwrap_or(0), step, rate));
        let mut audio = streams(&headers)
            .enumerate()
            .find_map(|(id, (header, format))| {
                if header.get(..4)? != b"auds" || half(format, 0)? != 1 || half(format, 14)? != 16 {
                    return None;
                }
                let channels = half(format, 2).filter(|c| matches!(c, 1 | 2))?;
                let sample_rate = word(format, 4).filter(|r| matches!(r, 32000 | 44100 | 48000))?;
                if half(format, 12)? != channels * 2 {
                    return None;
                }
                let audio_delay = delay(
                    word(header, 28)?,
                    word(header, 20)?,
                    word(header, 24)?.max(1),
                );
                Some((
                    id,
                    Audio {
                        codec: AudioCodec::PcmS16Le,
                        configuration: Vec::new(),
                        sample_rate,
                        channels,
                        track: track(sample_rate, audio_delay),
                    },
                ))
            });
        let mut index_base = None;
        for entry in index.chunks_exact(16) {
            let Some(stream) = stream_number(entry) else {
                continue;
            };
            let bytes = word(entry, 12).unwrap();
            if bytes == 0 {
                continue;
            }
            let (target, units, key) =
                if stream == video_id && matches!(&entry[2..4], b"dc" | b"db") {
                    (&mut video, step, word(entry, 4).unwrap() & 16 != 0)
                } else if let Some((id, audio)) = audio
                    .as_mut()
                    .filter(|(id, _)| *id == stream && &entry[2..4] == b"wb")
                {
                    let _ = id;
                    let alignment = u32::from(audio.channels) * 2;
                    if bytes % alignment != 0 || bytes / alignment > audio.sample_rate {
                        return Err(Error::Invalid);
                    }
                    (&mut audio.track, bytes / alignment, true)
                } else {
                    continue;
                };
            let relative = u64::from(word(entry, 8).unwrap());
            if index_base.is_none() {
                for base in [movi.0, movi.0 + 4, 0] {
                    let at = base + relative;
                    if at < movi.0 + 4 || at + 8 + u64::from(bytes) > movi.1 {
                        continue;
                    }
                    let mut tag = [0; 8];
                    read_at(input, at, &mut tag)?;
                    if tag[..4] == entry[..4] && word(&tag, 4) == Some(bytes) {
                        index_base = Some(base);
                        break;
                    }
                }
            }
            let offset = index_base.ok_or(Error::Invalid)? + relative + 8;
            if bytes > PACKET_CAP || offset < movi.0 + 12 || offset + u64::from(bytes) > movi.1 {
                return Err(Error::Invalid);
            }
            target.samples.push(Sample {
                offset,
                bytes,
                pts: target.end,
                dts: target.end,
                span: units,
                key,
            });
            target.end += u64::from(units);
        }
        let first = video
            .samples
            .first()
            .filter(|sample| sample.key)
            .ok_or(Error::VideoProfile)?;
        let mut prefix = vec![0; first.bytes.min(4096) as usize];
        read_at(input, first.offset, &mut prefix)?;
        let (length_bytes, profile, depth, parameters) =
            if prefix.starts_with(&[0, 0, 1]) || prefix.starts_with(&[0, 0, 0, 1]) {
                let profile = prefix
                    .windows(5)
                    .find_map(|nal| (nal[..3] == [0, 0, 1] && nal[3] & 31 == 7).then_some(nal[4]))
                    .ok_or_else(|| {
                        crate::runtime::log("video", "AVI AVC Annex B keyframe missing SPS");
                        Error::VideoProfile
                    })?;
                (0, profile, 8, Vec::new())
            } else {
                // BITMAPINFOHEADER has a 40-byte fixed prefix. Only accept extradata
                // that parses as a complete decoder configuration.
                let config = format
                    .get(40..)
                    .filter(|data| data.len() <= 128 * 1024)
                    .ok_or(Error::VideoProfile)?;
                codec_config(Codec::H264, config).map_err(|_| {
                    crate::runtime::log("video", "AVI AVC keyframe framing or avcC unsupported");
                    Error::VideoProfile
                })?
            };
        let video = Video {
            transform: 0,
            codec: Codec::H264,
            profile,
            depth,
            width,
            height,
            frame_rate_milli: (u64::from(rate) * 1000 / u64::from(step)).min(u64::from(u32::MAX))
                as u32,
            length_bytes,
            parameters,
            track: video,
        };
        if !video.compatible_profile() {
            return Err(Error::VideoProfile);
        }
        Ok(Self {
            container: "AVI",
            video,
            audio: audio
                .map(|(_, track)| track)
                .filter(|track| !track.track.samples.is_empty()),
        })
    }
}
