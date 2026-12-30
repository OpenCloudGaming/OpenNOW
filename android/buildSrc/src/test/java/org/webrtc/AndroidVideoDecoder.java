package org.webrtc;

/** Models the calls made for every hardware-decoded texture output. */
public class AndroidVideoDecoder {
    public boolean textureMode = true;
    public boolean failHelper;
    public int codecInitializations;
    public int codecReleases;
    private boolean running;
    private VideoDecoder.Callback callback;
    private SurfaceTextureHelper surfaceTextureHelper;

    public VideoCodecStatus initDecode(VideoDecoder.Settings settings, VideoDecoder.Callback callback) {
        this.callback = callback;
        if (textureMode) {
            surfaceTextureHelper = createSurfaceTextureHelper();
            surfaceTextureHelper.startListening(this);
        }
        return initDecodeInternal(settings.width, settings.height);
    }

    private SurfaceTextureHelper createSurfaceTextureHelper() {
        return failHelper ? null : new SurfaceTextureHelper();
    }

    private VideoCodecStatus initDecodeInternal(int width, int height) {
        codecInitializations++;
        running = true;
        return VideoCodecStatus.OK;
    }

    public VideoCodecStatus release() {
        if (running) {
            running = false;
            codecReleases++;
        }
        if (surfaceTextureHelper != null) {
            surfaceTextureHelper.stopListening();
            surfaceTextureHelper.dispose();
            surfaceTextureHelper = null;
        }
        callback = null;
        return VideoCodecStatus.OK;
    }

    public VideoDecoder.Callback getCallback() { return callback; }
    public SurfaceTextureHelper getHelper() { return surfaceTextureHelper; }

    private final MediaCodecWrapper codec = new MediaCodecWrapper();
    private final Object renderedTextureMetadataLock = new Object();
    private DecodedTextureMetadata renderedTextureMetadata;
    public int submissions;
    public int discards;
    public int consumedIndex;

    public static final class DecodedTextureMetadata {
        public final int index;
        public DecodedTextureMetadata(int index) { this.index = index; }
    }

    public void deliverTextureFrame(int index, android.media.MediaCodec.BufferInfo info, int rotation, Integer time) {
        synchronized (renderedTextureMetadataLock) {
            if (renderedTextureMetadata != null) {
                discards++;
                return;
            }
            surfaceTextureHelper.setTextureSize(1376, 640);
            surfaceTextureHelper.setFrameRotation(rotation);
            renderedTextureMetadata = new DecodedTextureMetadata(index);
            submissions++;
        }
    }

    public void onFrame(VideoFrame frame) {
        synchronized (renderedTextureMetadataLock) {
            consumedIndex = renderedTextureMetadata.index;
            renderedTextureMetadata = null;
        }
    }
}
