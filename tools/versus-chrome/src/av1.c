// The AV1 that Chrome also uses, set up like Chrome does for calls.

#include <aom/aom_decoder.h>
#include <aom/aom_encoder.h>
#include <aom/aomcx.h>
#include <aom/aomdx.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct maker {
    aom_codec_ctx_t codec;
    aom_codec_enc_cfg_t config;
    aom_image_t image;
    int64_t at;
};

// Every second picture is a layer of its own that nothing builds on. The others get a little more than half of the bits.
static void share(struct maker *it) {
    unsigned kilobits = it->config.rc_target_bitrate;
    aom_svc_params_t layers = {.number_spatial_layers = 1, .number_temporal_layers = 2};
    for (int layer = 0; layer < 2; layer++) {
        layers.max_quantizers[layer] = it->config.rc_max_quantizer;
        layers.min_quantizers[layer] = it->config.rc_min_quantizer;
        layers.framerate_factor[layer] = 2 - layer;
        layers.layer_target_bitrate[layer] = layer ? kilobits : kilobits * 6 / 10;
    }
    layers.scaling_factor_num[0] = layers.scaling_factor_den[0] = 1;
    aom_codec_control(&it->codec, AV1E_SET_SVC_PARAMS, &layers);
}

struct maker *maker_new(unsigned width, unsigned height, unsigned kilobits) {
    struct maker *it = calloc(1, sizeof *it);
    aom_codec_enc_cfg_t *c = &it->config;
    if (aom_codec_enc_config_default(aom_codec_av1_cx(), c, AOM_USAGE_REALTIME)) return free(it), NULL;
    c->g_w = width;
    c->g_h = height;
    c->g_threads = 4;
    c->g_timebase.num = 1;
    c->g_timebase.den = 90000;
    c->g_lag_in_frames = 0;
    c->g_error_resilient = 0;
    c->kf_mode = AOM_KF_DISABLED;
    c->rc_end_usage = AOM_CBR;
    c->rc_target_bitrate = kilobits;
    c->rc_dropframe_thresh = 0;
    c->rc_min_quantizer = 10;
    c->rc_max_quantizer = 56;
    c->rc_undershoot_pct = 50;
    c->rc_overshoot_pct = 50;
    c->rc_buf_initial_sz = 600;
    c->rc_buf_optimal_sz = 600;
    c->rc_buf_sz = 1000;
    if (aom_codec_enc_init(&it->codec, aom_codec_av1_cx(), c, 0)) return free(it), NULL;
    aom_codec_ctx_t *e = &it->codec;
    aom_codec_control(e, AOME_SET_CPUUSED, width * height > 640 * 360 ? 10 : 9);
    aom_codec_control(e, AV1E_SET_ENABLE_CDEF, 1);
    aom_codec_control(e, AV1E_SET_ENABLE_TPL_MODEL, 0);
    aom_codec_control(e, AV1E_SET_DELTAQ_MODE, 0);
    aom_codec_control(e, AV1E_SET_ENABLE_ORDER_HINT, 0);
    aom_codec_control(e, AV1E_SET_AQ_MODE, 3);
    aom_codec_control(e, AOME_SET_MAX_INTRA_BITRATE_PCT, 300);
    aom_codec_control(e, AV1E_SET_COEFF_COST_UPD_FREQ, 3);
    aom_codec_control(e, AV1E_SET_MODE_COST_UPD_FREQ, 3);
    aom_codec_control(e, AV1E_SET_MV_COST_UPD_FREQ, 3);
    aom_codec_control(e, AV1E_SET_TILE_COLUMNS, width >= 1280 ? 1 : 0);
    aom_codec_control(e, AV1E_SET_ROW_MT, 1);
    aom_codec_control(e, AV1E_SET_ENABLE_OBMC, 0);
    aom_codec_control(e, AV1E_SET_NOISE_SENSITIVITY, 0);
    aom_codec_control(e, AV1E_SET_ENABLE_WARPED_MOTION, 0);
    aom_codec_control(e, AV1E_SET_ENABLE_GLOBAL_MOTION, 0);
    aom_codec_control(e, AV1E_SET_ENABLE_REF_FRAME_MVS, 0);
    aom_codec_control(e, AV1E_SET_ENABLE_PALETTE, 0);
    aom_codec_control(e, AV1E_SET_ENABLE_ANGLE_DELTA, 0);
    aom_codec_control(e, AV1E_SET_ENABLE_CFL_INTRA, 0);
    aom_codec_control(e, AV1E_SET_ENABLE_SMOOTH_INTRA, 0);
    aom_codec_control(e, AV1E_SET_ENABLE_FILTER_INTRA, 0);
    aom_codec_control(e, AV1E_SET_INTRA_DEFAULT_TX_ONLY, 1);
    share(it);
    return it;
}

void maker_tune(struct maker *it, unsigned kilobits) {
    it->config.rc_target_bitrate = kilobits;
    aom_codec_enc_config_set(&it->codec, &it->config);
    share(it);
}

// Returns the size of the picture, which stays where it is until the next one.
size_t maker_make(struct maker *it, uint8_t *i420, unsigned pace, int whole, int loose, const uint8_t **out) {
    unsigned w = it->config.g_w, h = it->config.g_h;
    aom_img_wrap(&it->image, AOM_IMG_FMT_I420, w, h, 1, i420);
    aom_enc_frame_flags_t flags = whole ? AOM_EFLAG_FORCE_KF : 0;
    aom_svc_layer_id_t layer = {.temporal_layer_id = loose};
    // All look at the picture in the first place, and only those that others build on are put there.
    aom_svc_ref_frame_config_t look = {.reference = {1}, .refresh = {!loose}};
    aom_codec_control(&it->codec, AV1E_SET_SVC_LAYER_ID, &layer);
    aom_codec_control(&it->codec, AV1E_SET_SVC_REF_FRAME_CONFIG, &look);
    unsigned lasts = 90000 / pace;
    if (aom_codec_encode(&it->codec, &it->image, it->at, lasts, flags)) return 0;
    it->at += lasts;
    aom_codec_iter_t iter = NULL;
    const aom_codec_cx_pkt_t *packet;
    while ((packet = aom_codec_get_cx_data(&it->codec, &iter)))
        if (packet->kind == AOM_CODEC_CX_FRAME_PKT) {
            *out = packet->data.frame.buf;
            return packet->data.frame.sz;
        }
    return 0;
}

void maker_free(struct maker *it) {
    aom_codec_destroy(&it->codec);
    free(it);
}

aom_codec_ctx_t *opener_new(void) {
    aom_codec_ctx_t *it = calloc(1, sizeof *it);
    aom_codec_dec_cfg_t config = {4, 0, 0, 1};
    return aom_codec_dec_init(it, aom_codec_av1_dx(), &config, 0) ? (free(it), NULL) : it;
}

// Writes the picture to `out`, which has room for `most` bytes. Returns width << 16 | height, or 0.
unsigned opener_open(aom_codec_ctx_t *it, const uint8_t *data, size_t size, uint8_t *out, size_t most) {
    if (aom_codec_decode(it, data, size, NULL)) {
        const char *more = aom_codec_error_detail(it);
        printf("%s: %s\n", aom_codec_error(it), more ? more : "");
        return 0;
    }
    aom_codec_iter_t iter = NULL;
    aom_image_t *image = aom_codec_get_frame(it, &iter);
    if (!image) return 0;
    unsigned w = image->d_w, h = image->d_h;
    if ((size_t)w * h * 3 / 2 > most) return 0;
    for (int plane = 0; plane < 3; plane++) {
        unsigned pw = plane ? (w + 1) / 2 : w, ph = plane ? (h + 1) / 2 : h;
        for (unsigned y = 0; y < ph; y++, out += pw)
            memcpy(out, image->planes[plane] + y * image->stride[plane], pw);
    }
    return w << 16 | h;
}

void opener_free(aom_codec_ctx_t *it) {
    aom_codec_destroy(it);
    free(it);
}
