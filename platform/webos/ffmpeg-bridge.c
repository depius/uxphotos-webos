/* Narrow C ABI for the pinned, statically linked FFmpeg implementation. */
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/avstring.h>
#include <libavutil/time.h>
#include <libavutil/channel_layout.h>
#include <libavutil/display.h>
#include <libavutil/log.h>
#include <libavutil/mem.h>
#include <libavutil/pixdesc.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>

#define MAX_PIXELS (640 * 480)
#define MAX_PACKET (8 * 1024 * 1024)
#define ASF_PACKET_CAP 128
#define ASF_BYTE_CAP (4 * 1024 * 1024)
#define AUDIO_SAMPLES 8192
#define OUTPUT_HZ 48000
#define PROBE_BUDGET (20 * 1024 * 1024)

typedef int (*ux_read)(void *, uint8_t *, int);
typedef int64_t (*ux_seek)(void *, int64_t, int);
typedef int (*ux_active)(void *);
typedef void (*ux_report)(const char *);

struct ux_media_info {
    int width, height, fps_milli, codec, audio, audio_codec;
    int turns;
    int64_t duration_us, bitrate;
    char container[32];
};

struct ux_media_frame {
    const uint8_t *data;
    int bytes, width, height, samples;
    int layout, flags;
    const uint8_t *planes[3];
    int strides[3];
    int64_t pts_us, duration_us, decode_us, convert_us;
};

struct ux_ff {
    void *user;
    ux_read read;
    ux_seek seek;
    ux_active active;
    ux_report report;
    AVIOContext *io;
    AVFormatContext *format;
    AVCodecContext *codecs[2];
    AVPacket *packet;
    AVFrame *frame;
    struct SwsContext *scale;
    SwrContext *resample;
    int streams[2];
    int receiving, drain, eof;
    int width, height, audio_rate, audio_format;
    int video_fps_milli;
    int asf, deferred_head, deferred_len, deferred_bytes;
    int video_frames, audio_frames, audio_offset, audio_pending, video_errors;
    int64_t audio_decode_us;
    int audio_timeline, retained_video;
    int64_t audio_anchor, audio_output_samples, audio_input_end;
    int64_t pts[2], origin, video_interval, video_pixel_rate, packet_us;
    int probe_left;
    AVChannelLayout audio_layout;
    AVPacket *deferred_video[ASF_PACKET_CAP];
    uint8_t *video, *audio;
};

const char *ux_ff_version(void) { return av_version_info(); }

static int report(struct ux_ff *s, const char *operation, int code, int lane, const AVFrame *frame) {
    char error[AV_ERROR_MAX_STRING_SIZE] = "ok", line[448];
    const AVCodecContext *ctx = lane >= 0 ? s->codecs[lane] : NULL;
    const AVStream *stream = s->format && lane >= 0 && s->streams[lane] >= 0
        ? s->format->streams[s->streams[lane]] : NULL;
    if (code < 0) av_strerror(code, error, sizeof(error));
    const char *name = frame && lane == 0 ? av_get_pix_fmt_name(frame->format)
                       : frame && lane == 1 ? av_get_sample_fmt_name(frame->format) : NULL;
    snprintf(line, sizeof(line), "%s code=%d (%s) demux=%s lane=%s codec=%s format=%s(%d) geometry=%dx%d rate=%d channels=%d samples=%d",
             operation, code, error, s->format && s->format->iformat ? s->format->iformat->name : "unknown",
             lane < 0 ? "container" : lane == 0 ? "video" : "audio",
             ctx ? avcodec_get_name(ctx->codec_id) : stream ? avcodec_get_name(stream->codecpar->codec_id) : "unknown",
             name ? name : "unknown", frame ? frame->format : -1,
             frame ? frame->width : s->width, frame ? frame->height : s->height,
             frame ? frame->sample_rate : 0, frame ? frame->ch_layout.nb_channels : 0, frame ? frame->nb_samples : 0);
    s->report(line);
    return code;
}

static int read_buffer(void *opaque, uint8_t *out, int size) {
    struct ux_ff *s = opaque;
    if (!s->active(s->user)) return AVERROR_EXIT;
    if (s->probe_left == 0) return AVERROR(EFBIG);
    size = FFMIN(size, 1024 * 1024);
    if (s->probe_left > 0) size = FFMIN(s->probe_left, size);
    int got = s->read(s->user, out, size);
    if (got < 0 || got > size) return AVERROR(EIO);
    if (s->probe_left > 0) s->probe_left -= got;
    return got ? got : AVERROR_EOF;
}

static int64_t seek_buffer(void *opaque, int64_t offset, int mode) {
    struct ux_ff *s = opaque;
    if (!s->active(s->user)) return AVERROR_EXIT;
    return s->seek(s->user, offset, mode & ~AVSEEK_FORCE);
}

static int interrupted(void *opaque) {
    struct ux_ff *s = opaque;
    return !s->active(s->user);
}

struct ux_index_track {
    int lane, codec, width, height, fps_milli, rate, channels, configuration_bytes;
    const uint8_t *configuration;
    int transform;
};

// Quarter turns clockwise in the low two bits, with a source-space
// horizontal reflection in bit 2. Translation is discarded when fitting.
int ux_display_transform(const int32_t matrix[9]) {
    static const int axes[8][4] = {
        {1,0,0,1}, {0,1,-1,0}, {-1,0,0,-1}, {0,-1,1,0},
        {-1,0,0,1}, {0,-1,-1,0}, {1,0,0,-1}, {0,1,1,0}
    };
    if (matrix[2] || matrix[5] || matrix[8] != 1 << 30) return 0;
    int64_t entries[4] = {matrix[0], matrix[1], matrix[3], matrix[4]};
    for (int i = 0; i < 8; ++i) {
        int j = 0;
        for (; j < 4; ++j) {
            if (llabs(entries[j] - 65536 * axes[i][j]) > 128) break;
        }
        if (j == 4) return i;
    }
    return 0;
}

static int stream_transform(const AVCodecParameters *p) {
    const AVPacketSideData *display = av_packet_side_data_get(p->coded_side_data,
        p->nb_coded_side_data, AV_PKT_DATA_DISPLAYMATRIX);
    int32_t matrix[9];
    if (!display || display->size < sizeof(matrix)) return 0;
    memcpy(matrix, display->data, sizeof(matrix));
    return ux_display_transform(matrix);
}

struct ux_index_packet {
    int lane, bytes, key;
    int64_t offset, dts_us, pts_us, duration_us;
};

typedef int (*ux_track)(void *, const struct ux_index_track *);
typedef int (*ux_packet)(void *, const struct ux_index_packet *);

int ux_ff_probe(void *user, ux_read read, ux_seek seek, ux_active active, ux_report log);

static void reset_deferred(struct ux_ff *s) {
    for (int i = 0; i < ASF_PACKET_CAP; ++i) av_packet_free(&s->deferred_video[i]);
    s->deferred_head = s->deferred_len = s->deferred_bytes = 0;
}

void ux_ff_close(struct ux_ff *s) {
    if (!s) return;
    reset_deferred(s);
    avcodec_free_context(&s->codecs[0]);
    avcodec_free_context(&s->codecs[1]);
    av_packet_free(&s->packet);
    av_frame_free(&s->frame);
    avformat_close_input(&s->format);
    if (s->io) av_freep(&s->io->buffer);
    avio_context_free(&s->io);
    sws_freeContext(s->scale);
    swr_free(&s->resample);
    av_channel_layout_uninit(&s->audio_layout);
    av_free(s->video);
    av_free(s->audio);
    free(s);
}

int ux_ff_movie_index(void *user, ux_read read, ux_seek seek, ux_active active, ux_report log,
                      void *index, ux_track track, ux_packet packet) {
    struct ux_ff *s = calloc(1, sizeof(*s));
    if (!s) return AVERROR(ENOMEM);
    s->user = user;
    s->read = read;
    s->seek = seek;
    s->active = active;
    s->report = log;
    s->probe_left = -1;
    int status = AVERROR(ENOMEM);
    uint8_t *buffer = av_malloc(32768);
    if (!buffer) goto done;
    s->io = avio_alloc_context(buffer, 32768, 0, s, read_buffer, NULL, seek_buffer);
    if (!s->io) { av_free(buffer); goto done; }
    s->format = avformat_alloc_context();
    if (!s->format) goto done;
    s->format->flags |= AVFMT_FLAG_CUSTOM_IO | AVFMT_FLAG_NOPARSE | AVFMT_FLAG_NOFILLIN;
    s->format->pb = s->io;
    s->format->max_streams = 12;
    s->format->max_index_size = 24 * 1024 * 1024;
    s->format->interrupt_callback = (AVIOInterruptCB){ interrupted, s };
    const AVInputFormat *mov = av_find_input_format("mov");
    if (!mov) { status = AVERROR_DEMUXER_NOT_FOUND; goto done; }
    status = avformat_open_input(&s->format, NULL, mov, NULL);
    report(s, "ISO BMFF compatibility header", status, -1, NULL);
    if (status < 0) goto done;
    int selected[2] = { -1, -1 };
    for (unsigned i = 0; i < s->format->nb_streams; ++i) {
        AVStream *stream = s->format->streams[i];
        AVCodecParameters *p = stream->codecpar;
        int lane, codec;
        switch (p->codec_id) {
        case AV_CODEC_ID_H264: lane = 0; codec = 1; break;
        case AV_CODEC_ID_HEVC: lane = 0; codec = 2; break;
        case AV_CODEC_ID_AAC: lane = 1; codec = 3; break;
        case AV_CODEC_ID_PCM_S16LE: lane = 1; codec = 4; break;
        case AV_CODEC_ID_PCM_S16BE: lane = 1; codec = 5; break;
        default: stream->discard = AVDISCARD_ALL; continue;
        }
        if (selected[lane] != -1 || (stream->disposition & AV_DISPOSITION_ATTACHED_PIC)) {
            stream->discard = AVDISCARD_ALL;
            continue;
        }
        AVRational fps = stream->avg_frame_rate.num > 0 ? stream->avg_frame_rate : stream->r_frame_rate;
        struct ux_index_track desc = {lane, codec, p->width, p->height,
            fps.den > 0 ? (int)av_rescale_rnd(fps.num, 1000, fps.den, AV_ROUND_NEAR_INF) : 0,
            p->sample_rate, p->ch_layout.nb_channels, p->extradata_size, p->extradata,
            lane == 0 ? stream_transform(p) : 0};
        if (!track(index, &desc)) {
            if (lane == 0) { status = AVERROR_INVALIDDATA; goto done; }
            stream->discard = AVDISCARD_ALL;
            continue;
        }
        selected[lane] = (int)i;
    }
    if (selected[0] < 0) { status = AVERROR_STREAM_NOT_FOUND; goto done; }
    s->packet = av_packet_alloc();
    if (!s->packet) { status = AVERROR(ENOMEM); goto done; }
    int64_t remaining = 768LL * 1024 * 1024;
    int64_t deadline = av_gettime_relative() + 7000000;
    unsigned packets = 0;
    for (;;) {
        if (!active(user)) { status = AVERROR_EXIT; break; }
        if (remaining <= 0 || packets >= 600000 || av_gettime_relative() > deadline) {
            status = AVERROR(EFBIG); break;
        }
        status = av_read_frame(s->format, s->packet);
        if (status == AVERROR_EOF && !s->io->error) { status = 0; break; }
        if (status < 0) break;
        AVPacket *p = s->packet;
        int lane = p->stream_index == selected[0] ? 0 : p->stream_index == selected[1] ? 1 : -1;
        if (lane >= 0) {
            AVRational units = s->format->streams[p->stream_index]->time_base;
            if (p->size <= 0 || p->size > MAX_PACKET || p->pos < 0 || p->dts == AV_NOPTS_VALUE
                || av_packet_get_side_data(p, AV_PKT_DATA_ENCRYPTION_INFO, NULL)
                || av_packet_get_side_data(p, AV_PKT_DATA_NEW_EXTRADATA, NULL)) {
                status = AVERROR_INVALIDDATA; break;
            }
            int64_t dts = av_rescale_q(p->dts, units, AV_TIME_BASE_Q);
            struct ux_index_packet entry = { lane, p->size, !!(p->flags & AV_PKT_FLAG_KEY), p->pos, dts,
                p->pts == AV_NOPTS_VALUE ? dts : av_rescale_q(p->pts, units, AV_TIME_BASE_Q),
                av_rescale_q(p->duration, units, AV_TIME_BASE_Q) };
            if (!packet(index, &entry)) { status = AVERROR_INVALIDDATA; break; }
            remaining -= p->size;
            ++packets;
        }
        av_packet_unref(p);
    }
    char summary[144];
    snprintf(summary, sizeof(summary), "compatibility packets=%u io_status=%d", packets, s->io->error);
    log(summary);
done:
    report(s, "ISO BMFF compatibility index", status, -1, NULL);
    ux_ff_close(s);
    return status;
}

int ux_ff_probe(void *user, ux_read read, ux_seek seek, ux_active active, ux_report log) {
    struct ux_ff *s = calloc(1, sizeof(*s));
    if (!s) return AVERROR(ENOMEM);
    s->user = user;
    s->read = read;
    s->seek = seek;
    s->active = active;
    s->report = log;
    s->probe_left = 4 * 1024 * 1024;
    int status = AVERROR(ENOMEM);
    uint8_t *buffer = av_malloc(32768);
    if (!buffer) goto done;
    s->io = avio_alloc_context(buffer, 32768, 0, s, read_buffer, NULL, seek_buffer);
    if (!s->io) { av_free(buffer); goto done; }
    s->format = avformat_alloc_context();
    if (!s->format) goto done;
    s->format->flags |= AVFMT_FLAG_CUSTOM_IO;
    s->format->pb = s->io;
    s->format->max_streams = 12;
    s->format->max_index_size = 512 * 1024;
    s->format->probesize = 256 * 1024;
    s->format->interrupt_callback = (AVIOInterruptCB){ interrupted, s };
    status = avformat_open_input(&s->format, NULL, NULL, NULL);
    report(s, "metadata-only avformat_open_input", status, -1, NULL);
    if (status < 0) goto done;
    char line[480];
    snprintf(line, sizeof(line), "metadata-only container=%s streams=%u",
             s->format->iformat->name, s->format->nb_streams);
    log(line);
    for (unsigned i = 0; i < s->format->nb_streams && active(user); ++i) {
        AVStream *stream = s->format->streams[i];
        AVCodecParameters *p = stream->codecpar;
        const char *type = av_get_media_type_string(p->codec_type);
        const char *pixel = p->codec_type == AVMEDIA_TYPE_VIDEO ? av_get_pix_fmt_name(p->format) : NULL;
        const AVPixFmtDescriptor *desc = pixel ? av_pix_fmt_desc_get(p->format) : NULL;
        int depth = p->bits_per_raw_sample > 0 ? p->bits_per_raw_sample
            : desc ? desc->comp[0].depth : 0;
        AVRational fps = stream->avg_frame_rate.num > 0 ? stream->avg_frame_rate : stream->r_frame_rate;
        snprintf(line, sizeof(line),
            "metadata-only stream=%u type=%s codec=%s codec_tag=0x%08x profile=%d level=%d bit_depth=%d pixel=%s dimensions=%dx%d fps=%d/%d channels=%d sample_rate=%d",
            i, type ? type : "unknown", avcodec_get_name(p->codec_id), p->codec_tag,
            p->profile, p->level, depth, pixel ? pixel : "unknown", p->width, p->height,
            fps.num, fps.den, p->ch_layout.nb_channels, p->sample_rate);
        log(line);
    }
done:
    ux_ff_close(s);
    return status;
}

static int open_codec(struct ux_ff *s, int stream, int lane) {
    AVCodecParameters *p = s->format->streams[stream]->codecpar;
    const AVCodec *codec = avcodec_find_decoder(p->codec_id);
    s->streams[lane] = stream;
    if (!codec) { report(s, "avcodec_find_decoder", AVERROR_DECODER_NOT_FOUND, lane, NULL); return 0; }
    AVCodecContext *ctx = avcodec_alloc_context3(codec);
    if (!ctx) { report(s, "avcodec_alloc_context3", AVERROR(ENOMEM), lane, NULL); return 0; }
    int status = avcodec_parameters_to_context(ctx, p);
    if (status < 0) {
        report(s, "avcodec_parameters_to_context", status, lane, NULL);
        avcodec_free_context(&ctx);
        return 0;
    }
    ctx->pkt_timebase = s->format->streams[stream]->time_base;
    ctx->thread_count = 1;
    ctx->max_pixels = MAX_PIXELS;
    ctx->err_recognition = AV_EF_CAREFUL;
    status = avcodec_open2(ctx, codec, NULL);
    if (status < 0) {
        report(s, "avcodec_open2", status, lane, NULL);
        avcodec_free_context(&ctx);
        return 0;
    }
    s->codecs[lane] = ctx;
    report(s, "avcodec_open2", 0, lane, NULL);
    return 1;
}

struct ux_ff *ux_ff_open(void *user, ux_read read, ux_seek seek, ux_active active,
                         ux_report log, int video_only, struct ux_media_info *info, int *status) {
    *status = -1;
    struct ux_ff *s = calloc(1, sizeof(*s));
    if (!s) return NULL;
    s->user = user;
    s->read = read;
    s->seek = seek;
    s->active = active;
    s->report = log;
    s->probe_left = PROBE_BUDGET;
    s->streams[0] = s->streams[1] = -1;
    s->receiving = -1;
    uint8_t *buffer = av_malloc(32768);
    if (!buffer) goto fail;
    s->io = avio_alloc_context(buffer, 32768, 0, s, read_buffer, NULL, seek_buffer);
    if (!s->io) { av_free(buffer); goto fail; }
    s->format = avformat_alloc_context();
    if (!s->format) goto fail;
    s->format->flags |= AVFMT_FLAG_CUSTOM_IO;
    s->format->pb = s->io;
    s->format->max_streams = 12;
    s->format->max_index_size = 2 * 1024 * 1024;
    s->format->max_probe_packets = 192;
    s->format->probesize = 1024 * 1024;
    s->format->max_analyze_duration = AV_TIME_BASE;
    s->format->interrupt_callback = (AVIOInterruptCB){ interrupted, s };
    int opened = avformat_open_input(&s->format, NULL, NULL, NULL);
    report(s, "avformat_open_input", opened, -1, NULL);
    if (opened < 0) {
        *status = s->io->error == AVERROR(EIO) ? -4 : -1;
        goto fail;
    }
    int video = av_find_best_stream(s->format, AVMEDIA_TYPE_VIDEO, -1, -1, NULL, 0);
    if (video < 0) { report(s, "av_find_best_stream(video)", video, -1, NULL); goto fail; }
    AVStream *stream = s->format->streams[video];
    enum AVCodecID id = stream->codecpar->codec_id;
    int vc1 = id == AV_CODEC_ID_WMV3 || id == AV_CODEC_ID_VC1;
    if (id != AV_CODEC_ID_MPEG4 && id != AV_CODEC_ID_MJPEG && id != AV_CODEC_ID_WMV1 && !vc1) {
        *status = -2;
        goto fail;
    }
    // AVI headers carry the known legacy geometry. Probe the codec only for
    // formats that need it, after checking the initial advertised dimensions.
    int w = stream->codecpar->width, h = stream->codecpar->height;
    if (w < 0 || h < 0 || w > 720 || h > 720 || (int64_t)w * h > MAX_PIXELS) {
        *status = -5;
        goto fail;
    }
    if (!w || !h || !stream->avg_frame_rate.num) {
        int probed = avformat_find_stream_info(s->format, NULL);
        report(s, "avformat_find_stream_info", probed, -1, NULL);
        if (probed < 0) goto fail;
        w = stream->codecpar->width;
        h = stream->codecpar->height;
    }
    AVRational rate = av_guess_frame_rate(s->format, stream, NULL);
    if (rate.num <= 0 || rate.den <= 0) rate = stream->avg_frame_rate;
    int64_t fps = rate.den > 0 ? av_rescale_rnd(rate.num, 1000, rate.den, AV_ROUND_NEAR_INF) : 0;
    if (w < 1 || h < 1 || w > 720 || h > 720 || (int64_t)w * h > MAX_PIXELS) {
        *status = -5;
        goto fail;
    }
    if (fps < 1000 || fps > 30000) { *status = -6; goto fail; }
    // Keep an absolute VGA ceiling while allowing the known 30 fps Canon
    // and 25 fps Windows Media formats to reach the playback scheduler.
    int64_t pixel_rate = (int64_t)MAX_PIXELS *
        (id == AV_CODEC_ID_MJPEG ? 30000 : vc1 ? 25000 : 15000);
    int bitrate = id == AV_CODEC_ID_MJPEG ? 18000000 : 12000000;
    int64_t duration = FFMAX(s->format->duration, 0);
    if (!duration && stream->duration > 0) {
        duration = av_rescale_q(stream->duration, stream->time_base, AV_TIME_BASE_Q);
    }
    int64_t actual_bitrate = s->format->bit_rate;
    if (actual_bitrate <= 0 && duration > 0) {
        int64_t size = avio_size(s->io);
        if (size > 0) actual_bitrate = av_rescale(size, 8LL * AV_TIME_BASE, duration);
    }
    if ((int64_t)w * h * fps > pixel_rate || actual_bitrate > bitrate) {
        *status = -3;
        goto fail;
    }
    s->width = w;
    s->height = h;
    s->video_interval = av_rescale(1000000, 1000, fps);
    s->video_fps_milli = (int)fps;
    s->video_pixel_rate = pixel_rate;
    s->origin = s->format->start_time == AV_NOPTS_VALUE ? 0 : s->format->start_time;
    s->asf = !strcmp(s->format->iformat->name, "asf");
    if (!open_codec(s, video, 0)) goto fail;
    int audio = av_find_best_stream(s->format, AVMEDIA_TYPE_AUDIO, -1, video, NULL, 0);
    info->audio = 0;
    if (audio >= 0 && !video_only) {
        AVCodecParameters *p = s->format->streams[audio]->codecpar;
        info->audio_codec = p->codec_id;
        info->audio = p->ch_layout.nb_channels <= 8 && p->sample_rate <= 192000
            && open_codec(s, audio, 1) ? 1 : -1;
        if (info->audio != 1) s->streams[1] = -1;
    }
    s->packet = av_packet_alloc();
    s->frame = av_frame_alloc();
    s->audio = info->audio == 1 ? av_malloc(AUDIO_SAMPLES * 4) : NULL;
    if (!s->packet || !s->frame || (info->audio == 1 && !s->audio)) goto fail;
    s->probe_left = -1;
    info->width = w;
    info->height = h;
    info->fps_milli = (int)fps;
    info->codec = id == AV_CODEC_ID_MPEG4 ? 1 : id == AV_CODEC_ID_MJPEG ? 2
        : id == AV_CODEC_ID_WMV1 ? 3 : id == AV_CODEC_ID_WMV3 ? 4 : 5;
    info->turns = stream_transform(stream->codecpar);
    info->duration_us = duration;
    info->bitrate = actual_bitrate;
    av_strlcpy(info->container, s->format->iformat->name, sizeof(info->container));
    *status = 0;
    return s;
fail:
    ux_ff_close(s);
    return NULL;
}

static int make_audio(struct ux_ff *s, AVFrame *f, int offset, int count) {
    int rate = f->sample_rate;
    if (rate < 8000 || rate > 192000 || f->ch_layout.nb_channels < 1
        || f->ch_layout.nb_channels > 8 || f->nb_samples < 1
        || f->nb_samples > rate * 4) return report(s, "PCM frame limits", AVERROR_INVALIDDATA, 1, f);
    int lanes = av_sample_fmt_is_planar(f->format) ? f->ch_layout.nb_channels : 1;
    int stride = av_get_bytes_per_sample(f->format) * (lanes == 1 ? f->ch_layout.nb_channels : 1);
    const uint8_t *input[8];
    if (stride <= 0 || !f->extended_data) return report(s, "PCM sample format", AVERROR_INVALIDDATA, 1, f);
    for (int i = 0; i < lanes; ++i) {
        if (!f->extended_data[i]) return report(s, "PCM sample planes", AVERROR_INVALIDDATA, 1, f);
        input[i] = f->extended_data[i] + offset * stride;
    }
    if (!s->resample || rate != s->audio_rate || f->format != s->audio_format
        || av_channel_layout_compare(&s->audio_layout, &f->ch_layout)) {
        AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO;
        swr_free(&s->resample);
        av_channel_layout_uninit(&s->audio_layout);
        int result = av_channel_layout_copy(&s->audio_layout, &f->ch_layout);
        if (result < 0) return report(s, "av_channel_layout_copy", result, 1, f);
        result = swr_alloc_set_opts2(&s->resample, &stereo, AV_SAMPLE_FMT_S16, OUTPUT_HZ,
                                    &s->audio_layout, f->format, rate, 0, NULL);
        if (result < 0) return report(s, "swr_alloc_set_opts2", result, 1, f);
        result = swr_init(s->resample);
        if (result < 0) return report(s, "swr_init", result, 1, f);
        s->audio_rate = rate;
        s->audio_format = f->format;
    }
    int samples = swr_convert(s->resample, &s->audio, AUDIO_SAMPLES, input, count);
    return samples < 0 ? report(s, "swr_convert", samples, 1, f) : samples;
}

static int planar_frame(const AVFrame *f, struct ux_media_frame *out) {
    int layout;
    switch (f->format) {
    case AV_PIX_FMT_YUV420P: case AV_PIX_FMT_YUVJ420P: layout = 1; break;
    case AV_PIX_FMT_YUV422P: case AV_PIX_FMT_YUVJ422P: layout = 2; break;
    case AV_PIX_FMT_YUV444P: case AV_PIX_FMT_YUVJ444P: layout = 3; break;
    default: return 0;
    }
    if (f->colorspace != AVCOL_SPC_UNSPECIFIED && f->colorspace != AVCOL_SPC_BT709
        && f->colorspace != AVCOL_SPC_SMPTE170M && f->colorspace != AVCOL_SPC_BT470BG) return 0;
    int full = f->color_range == AVCOL_RANGE_JPEG || f->format == AV_PIX_FMT_YUVJ420P
        || f->format == AV_PIX_FMT_YUVJ422P || f->format == AV_PIX_FMT_YUVJ444P;
    int left = f->chroma_location == AVCHROMA_LOC_LEFT || f->chroma_location == AVCHROMA_LOC_TOPLEFT
        || f->chroma_location == AVCHROMA_LOC_BOTTOMLEFT
        || (!full && f->chroma_location == AVCHROMA_LOC_UNSPECIFIED);
    int vertical = f->chroma_location == AVCHROMA_LOC_TOPLEFT || f->chroma_location == AVCHROMA_LOC_TOP ? 1
        : f->chroma_location == AVCHROMA_LOC_BOTTOMLEFT || f->chroma_location == AVCHROMA_LOC_BOTTOM ? 2 : 0;
    out->layout = layout;
    out->flags = full | ((f->colorspace == AVCOL_SPC_BT709) << 1) | (left << 2) | (vertical << 3);
    for (int p = 0; p < 3; ++p) {
        out->planes[p] = f->data[p];
        out->strides[p] = f->linesize[p];
    }
    out->data = f->data[0];
    return 1;
}

static int make_video(struct ux_ff *s, AVFrame *f, int allow_planar, struct ux_media_frame *out) {
    if (f->width < 1 || f->height < 1 || f->width > 720 || f->height > 720
        || (int64_t)f->width * f->height > MAX_PIXELS
        || (int64_t)f->width * f->height * s->video_fps_milli > s->video_pixel_rate) {
        return report(s, "Decoded video geometry", AVERROR_INVALIDDATA, 0, f);
    }
    if (allow_planar && planar_frame(f, out)) return 0;
    if (!s->video) {
        s->video = av_malloc(MAX_PIXELS * 4 + AV_INPUT_BUFFER_PADDING_SIZE);
        if (!s->video) return report(s, "Video conversion buffer", AVERROR(ENOMEM), 0, f);
    }
    s->scale = sws_getCachedContext(s->scale, f->width, f->height, f->format,
                                    f->width, f->height, AV_PIX_FMT_RGBA,
                                    SWS_FAST_BILINEAR, NULL, NULL, NULL);
    if (!s->scale) return report(s, "sws_getCachedContext", AVERROR(EINVAL), 0, f);
    int matrix = f->colorspace == AVCOL_SPC_BT709 ? SWS_CS_ITU709
        : f->colorspace == AVCOL_SPC_BT2020_NCL ? SWS_CS_BT2020
        : f->colorspace == AVCOL_SPC_SMPTE240M ? SWS_CS_SMPTE240M : SWS_CS_ITU601;
    const int *coefficients = sws_getCoefficients(matrix);
    if (f->color_range != AVCOL_RANGE_UNSPECIFIED) {
        sws_setColorspaceDetails(s->scale, coefficients, f->color_range == AVCOL_RANGE_JPEG,
                                  coefficients, 1, 0, 1 << 16, 1 << 16);
    }
    uint8_t *planes[4] = { s->video };
    int strides[4] = { f->width * 4 };
    int rows = sws_scale(s->scale, (const uint8_t *const *)f->data, f->linesize, 0, f->height,
                         planes, strides);
    return rows == f->height ? 0 : report(s, "sws_scale", rows < 0 ? rows : AVERROR_INVALIDDATA, 0, f);
}

int ux_ff_planar_rgba(int layout, int flags, int width, int height, const uint8_t *const planes[3], uint8_t *output) {
    if (layout < 1 || layout > 3 || width < 1 || height < 1 || width > 720 || height > 720
        || (int64_t)width * height > MAX_PIXELS) return 0;
    const enum AVPixelFormat formats[] = { AV_PIX_FMT_YUV420P, AV_PIX_FMT_YUV422P, AV_PIX_FMT_YUV444P };
    struct SwsContext *scale = sws_getContext(width, height, formats[layout - 1], width, height,
        AV_PIX_FMT_RGBA, SWS_FAST_BILINEAR, NULL, NULL, NULL);
    if (!scale) return 0;
    const int *coefficients = sws_getCoefficients(flags & 2 ? SWS_CS_ITU709 : SWS_CS_ITU601);
    sws_setColorspaceDetails(scale, coefficients, flags & 1, coefficients, 1, 0, 1 << 16, 1 << 16);
    int chroma = layout == 3 ? width : (width + 1) / 2;
    const uint8_t *input[4] = {planes[0], planes[1], planes[2], NULL};
    int stride[4] = {width, chroma, chroma, 0};
    uint8_t *dst[4] = {output};
    int dst_stride[4] = {width * 4};
    int rows = sws_scale(scale, input, stride, 0, height, dst, dst_stride);
    sws_freeContext(scale);
    return rows == height;
}

static int disable_audio(struct ux_ff *s) {
    avcodec_free_context(&s->codecs[1]);
    av_frame_unref(s->frame);
    s->streams[1] = -1;
    s->audio_pending = 0;
    s->receiving = -1;
    return -7;
}

static int audio_output(struct ux_ff *s, struct ux_media_frame *out, int samples, int64_t begin) {
    if (!samples) return 0;
    out->pts_us = s->audio_anchor + av_rescale(s->audio_output_samples, AV_TIME_BASE, OUTPUT_HZ);
    s->audio_output_samples += samples;
    s->pts[1] = s->audio_anchor + av_rescale(s->audio_output_samples, AV_TIME_BASE, OUTPUT_HZ);
    out->data = s->audio;
    out->samples = samples;
    out->bytes = samples * 4;
    out->duration_us = s->pts[1] - out->pts_us;
    out->decode_us = s->audio_decode_us;
    s->audio_decode_us = 0;
    out->convert_us = av_gettime_relative() - begin;
    return 2;
}

static int emit_audio(struct ux_ff *s, struct ux_media_frame *out) {
    AVFrame *f = s->frame;
    int64_t begin = av_gettime_relative();
    int chunk = FFMIN(f->nb_samples - s->audio_offset, FFMAX(1, f->sample_rate / 10));
    int samples = make_audio(s, f, s->audio_offset, chunk);
    if (samples < 0) return disable_audio(s);
    s->audio_offset += chunk;
    if (s->audio_offset >= f->nb_samples) {
        s->audio_pending = 0;
        av_frame_unref(f);
    }
    return audio_output(s, out, samples, begin);
}

static int defer_video(struct ux_ff *s) {
    if (s->deferred_len >= ASF_PACKET_CAP) return 0;
    AVPacket *packet = av_packet_alloc();
    if (!packet) return 0;
    av_packet_move_ref(packet, s->packet);
    int index = (s->deferred_head + s->deferred_len++) % ASF_PACKET_CAP;
    s->deferred_video[index] = packet;
    s->deferred_bytes += packet->size;
    return 1;
}

static int next_deferred_video(struct ux_ff *s) {
    if (!s->deferred_len) return 0;
    AVPacket **front = &s->deferred_video[s->deferred_head];
    AVPacket *packet = *front;
    int64_t stamp = packet->dts;
    if (stamp != AV_NOPTS_VALUE) {
        AVRational time = s->format->streams[s->streams[0]]->time_base;
        stamp = av_rescale_q(stamp, time, AV_TIME_BASE_Q);
    }
    if (!s->eof && s->streams[1] >= 0 && s->deferred_len < ASF_PACKET_CAP
        && s->deferred_bytes < ASF_BYTE_CAP && stamp != AV_NOPTS_VALUE && stamp > s->origin
        && (uint64_t)stamp - (uint64_t)s->origin > (uint64_t)s->pts[1] + 120000) return 0;
    s->deferred_len--;
    s->deferred_head = (s->deferred_head + 1) % ASF_PACKET_CAP;
    s->deferred_bytes -= packet->size;
    av_packet_move_ref(s->packet, packet);
    av_packet_free(front);
    return 1;
}

int ux_ff_next(struct ux_ff *s, struct ux_media_frame *out, int allow_planar) {
    if (s->retained_video) {
        av_frame_unref(s->frame);
        s->retained_video = 0;
    }
    for (int step = 0; step < 4096 && s->active(s->user); ++step) {
        if (s->audio_pending) {
            int audio = emit_audio(s, out);
            if (audio) return audio;
            continue;
        }
        if (s->receiving >= 0) {
            int lane = s->receiving;
            int64_t begin = av_gettime_relative();
            int got = avcodec_receive_frame(s->codecs[lane], s->frame);
            if (got == AVERROR(EAGAIN) || got == AVERROR_EOF) {
                s->receiving = -1;
                continue;
            }
            if (got < 0) {
                report(s, "avcodec_receive_frame", got, lane, NULL);
                if (lane == 1) return disable_audio(s);
                if (got == AVERROR_INVALIDDATA && ++s->video_errors <= 12) { s->receiving = -1; continue; }
                return -1;
            }
            out->decode_us = s->packet_us + av_gettime_relative() - begin;
            s->packet_us = 0;
            begin = av_gettime_relative();
            AVFrame *f = s->frame;
            int64_t ts = f->best_effort_timestamp;
            AVRational time = s->format->streams[s->streams[lane]]->time_base;
            if (ts != AV_NOPTS_VALUE) {
                ts = av_rescale_q(ts, time, AV_TIME_BASE_Q);
                if (ts < s->origin || ts - (uint64_t)s->origin > 7ULL * 24 * 3600 * AV_TIME_BASE) {
                    ts = s->pts[lane];
                } else {
                    ts -= s->origin;
                }
            } else {
                ts = s->pts[lane];
            }
            out->pts_us = ts;
            if (lane == 0) {
                if (!s->video_frames++) report(s, "First decoded picture", 0, 0, f);
                if (make_video(s, f, allow_planar, out) < 0) return -1;
                s->video_errors = 0;
                if (!out->layout) out->data = s->video;
                out->width = f->width;
                out->height = f->height;
                out->bytes = f->width * f->height * 4;
                out->duration_us = f->duration > 0 ? av_rescale_q(f->duration, time, AV_TIME_BASE_Q)
                                                    : s->video_interval;
            } else {
                s->audio_decode_us += out->decode_us;
                if (!s->audio_frames++) report(s, "First decoded PCM", 0, 1, f);
                if (!s->audio_timeline || llabs(ts - s->audio_input_end) > 4000) {
                    if (s->audio_timeline) swr_free(&s->resample);
                    s->audio_timeline = 1;
                    s->audio_anchor = ts;
                    s->audio_output_samples = 0;
                }
                s->audio_input_end = ts + av_rescale(f->nb_samples, AV_TIME_BASE, FFMAX(1, f->sample_rate));
                s->audio_offset = 0;
                s->audio_pending = 1;
                continue;
            }
            if (out->duration_us <= 0 || out->duration_us > AV_TIME_BASE) {
                out->duration_us = lane == 0 ? s->video_interval : av_rescale(out->samples, AV_TIME_BASE, OUTPUT_HZ);
            }
            s->pts[lane] = ts + out->duration_us;
            out->convert_us = av_gettime_relative() - begin;
            if (out->layout) s->retained_video = 1;
            else av_frame_unref(f);
            return lane + 1;
        }
        int deferred = next_deferred_video(s);
        if (s->eof && !deferred) {
            while (s->drain < 2) {
                int lane = s->drain++;
                if (s->codecs[lane] && avcodec_send_packet(s->codecs[lane], NULL) == 0) {
                    s->receiving = lane;
                    break;
                }
            }
            if (s->receiving < 0) {
                if (s->codecs[1] && s->resample) {
                    int64_t begin = av_gettime_relative();
                    int samples = swr_convert(s->resample, &s->audio, AUDIO_SAMPLES, NULL, 0);
                    if (samples > 0) return audio_output(s, out, samples, begin);
                }
                char summary[192];
                snprintf(summary, sizeof(summary),
                    "Demux EOF drained container=%s video_frames=%d audio_frames=%d",
                    s->format->iformat->name, s->video_frames, s->audio_frames);
                s->report(summary);
                return 0;
            }
            continue;
        }
        int got = deferred ? 0 : av_read_frame(s->format, s->packet);
        if (got == AVERROR_EOF) {
            if (s->io->error && s->io->error != AVERROR_EOF) {
                report(s, "av_read_frame (AVIO)", s->io->error, -1, NULL);
                return -4;
            }
            s->eof = 1;
            continue;
        }
        if (got < 0) {
            report(s, "av_read_frame", got, -1, NULL);
            return got == AVERROR(EIO) || s->io->error == AVERROR(EIO) ? -4 : -1;
        }
        int lane = s->packet->stream_index == s->streams[0] ? 0
                  : s->packet->stream_index == s->streams[1] ? 1 : -1;
        if (lane >= 0) {
            if (s->packet->size < 0 || s->packet->size > MAX_PACKET) {
                report(s, "Compressed packet size", AVERROR(EFBIG), lane, NULL);
                av_packet_unref(s->packet);
                return lane == 1 ? disable_audio(s) : -1;
            }
            // ASF can store video well ahead of the audio for the same time.
            // Hold compressed packets to keep PCM flowing through the scheduler.
            if (!deferred && lane == 0 && s->asf && s->streams[1] >= 0) {
                if (!defer_video(s)) return AVERROR(ENOMEM);
                continue;
            }
            int64_t begin = av_gettime_relative();
            int sent = avcodec_send_packet(s->codecs[lane], s->packet);
            s->packet_us = av_gettime_relative() - begin;
            if (sent < 0) {
                report(s, "avcodec_send_packet", sent, lane, NULL);
                av_packet_unref(s->packet);
                if (lane == 1) return disable_audio(s);
                if (sent == AVERROR_INVALIDDATA && ++s->video_errors <= 12) continue;
                return -1;
            }
            s->receiving = lane;
        }
        av_packet_unref(s->packet);
    }
    return -1;
}

int ux_ff_seek(struct ux_ff *s, int64_t us) {
    s->io->error = 0;
    s->io->eof_reached = 0;
    if (us < 0 || us > 7LL * 24 * 3600 * AV_TIME_BASE
        || s->origin > INT64_MAX - us
        || av_seek_frame(s->format, -1, us + s->origin, AVSEEK_FLAG_BACKWARD) < 0) return 0;
    for (int lane = 0; lane < 2; ++lane) {
        if (s->codecs[lane]) avcodec_flush_buffers(s->codecs[lane]);
        s->pts[lane] = us;
    }
    reset_deferred(s);
    if (s->retained_video) {
        av_frame_unref(s->frame);
        s->retained_video = 0;
    }
    swr_free(&s->resample);
    av_frame_unref(s->frame);
    av_packet_unref(s->packet);
    s->receiving = -1;
    s->audio_pending = s->audio_offset = 0;
    s->audio_decode_us = 0;
    s->audio_timeline = 0;
    s->eof = s->drain = 0;
    return 1;
}

void ux_ff_configure(void) {
    av_log_set_level(AV_LOG_QUIET);
    av_max_alloc(32 * 1024 * 1024);
}
