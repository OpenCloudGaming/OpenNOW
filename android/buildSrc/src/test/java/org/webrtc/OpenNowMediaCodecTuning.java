package org.webrtc;

import android.media.MediaCodec;

public final class OpenNowMediaCodecTuning {
    public static boolean dropSupersededTexture(MediaCodecWrapper codec, int index, MediaCodec.BufferInfo info) {
        return codec != null && index == 7 && info != null;
    }
}
