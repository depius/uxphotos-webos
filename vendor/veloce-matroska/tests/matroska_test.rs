//! Comprehensive integration tests for veloce-matroska.

use std::io::Cursor;
use veloce_matroska::{Demuxer, LacingMode, MkvWriter, MuxOptions, TrackKind, TrackSpec, open};

#[test]
fn test_matroska_mux_and_demux_roundtrip() {
    for lacing in [LacingMode::None, LacingMode::Ebml] {
        let mut video = TrackSpec::new(TrackKind::Video, "V_MJPEG");
        video.video_size = Some((640, 480));
        video.default_duration_ns = Some(40_000_000); // 25 fps

        let mut audio = TrackSpec::new(TrackKind::Audio, "A_PCM/INT/LIT");
        audio.audio = Some((48000.0, 2, Some(16)));

        let opts = MuxOptions {
            lacing,
            ..Default::default()
        };

        let mut writer = MkvWriter::new(Cursor::new(Vec::new()), vec![video, audio], opts)
            .expect("create mkv writer");

        let mut expected_frames = Vec::new();

        // Write 20 video frames and 20 audio frames
        for i in 0..20i64 {
            let v_payload = vec![i as u8; 200 + i as usize];
            let is_key = i % 5 == 0;
            writer
                .write_frame(0, i * 40_000_000, is_key, &v_payload, None)
                .unwrap();
            expected_frames.push((0usize, i * 40, v_payload, is_key));

            let a_payload = vec![(i * 2) as u8; 400];
            writer
                .write_frame(1, i * 40_000_000, true, &a_payload, None)
                .unwrap();
            expected_frames.push((1, i * 40, a_payload, true));
        }

        let bytes = writer.finish().expect("finish mkv").into_inner();
        assert!(!bytes.is_empty());

        // Demux with streaming Demuxer
        let mut demuxer = Demuxer::from_slice(&bytes).expect("create demuxer from slice");
        assert_eq!(demuxer.tracks().len(), 2);
        assert_eq!(demuxer.tracks()[0].kind, TrackKind::Video);
        assert_eq!(demuxer.tracks()[1].kind, TrackKind::Audio);

        let packets: Vec<_> = demuxer.by_ref().map(|p| p.unwrap()).collect();
        assert_eq!(packets.len(), expected_frames.len());

        for (packet, expected) in packets.iter().zip(&expected_frames) {
            assert_eq!(packet.track, expected.0);
            assert_eq!(packet.pts, expected.1);
            assert_eq!(packet.data, expected.2.as_slice());
            assert_eq!(packet.keyframe, expected.3);
        }

        // Open with indexed table parser
        let mkv_file = open(bytes.as_slice()).expect("open indexed mkv");
        assert_eq!(mkv_file.tracks.len(), 2);
        assert_eq!(mkv_file.tracks[0].samples.len(), 20);

        // Read specific sample on demand
        let sample_data = mkv_file.read_sample(bytes.as_slice(), 0, 5).unwrap();
        assert_eq!(sample_data, vec![5u8; 205]);
    }
}
