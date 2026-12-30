package org.webrtc;

import static org.junit.Assert.*;

import android.media.MediaCodec;
import android.media.MediaFormat;
import java.lang.reflect.Proxy;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import org.junit.Test;

public class TextureBacklogTest {
  private final ArrayDeque<Integer> ready = new ArrayDeque<>();
  private final List<Long> timeouts = new ArrayList<>();
  private final List<Integer> rendered = new ArrayList<>();
  private final List<Integer> skipped = new ArrayList<>();
  private int specialFlags;
  private boolean rejectPoll;
  private int flags(int index) { return index == 3 ? specialFlags : 0; }
  private int superseded;
  private boolean backlog = true;

  private MediaCodecWrapper decoder() throws Exception {
    MediaCodecWrapper delegate = (MediaCodecWrapper) Proxy.newProxyInstance(
        MediaCodecWrapper.class.getClassLoader(), new Class<?>[]{MediaCodecWrapper.class},
        (proxy, method, args) -> {
          switch (method.getName()) {
            case "dequeueOutputBuffer":
              timeouts.add((long) args[1]);
              if (rejectPoll && (long) args[1] == 0) throw new IllegalStateException("busy");
              if (ready.isEmpty()) return MediaCodec.INFO_TRY_AGAIN_LATER;
              int index = ready.remove();
              if (index >= 0) {
                MediaCodec.BufferInfo info = (MediaCodec.BufferInfo) args[0];
                info.offset = index;
                info.size = index + 1;
                info.presentationTimeUs = index * 16667L;
                info.flags = flags(index);
              }
              return index;
            case "releaseOutputBuffer":
              ((boolean) args[1] ? rendered : skipped).add((int) args[0]);
              return null;
            case "flush":
              ready.clear();
              return null;
            default:
              throw new AssertionError(method);
          }
        });
    MediaCodecWrapperFactory factory = (MediaCodecWrapperFactory) OpenNowMediaCodecTuning.wrapFactory(
        (MediaCodecWrapperFactory) name -> delegate, new OpenNowMediaCodecTuning.Tuning() {
          @Override public String selectCodecName(String name) { return name; }
          @Override public void configure(String name, MediaFormat format) {}
          @Override public void started(String name, OpenNowMediaCodecTuning.ParameterSetter setter) {}
          @Override public boolean checkTextureBacklog() { return backlog; }
          @Override public void textureSuperseded() { superseded++; }
        });
    return factory.createByCodecName("test");
  }

  private void deliver(MediaCodecWrapper codec, int expected) {
    MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
    assertEquals(expected, codec.dequeueOutputBuffer(info, 100000));
    if (expected < 0) return;
    assertEquals(expected, info.offset);
    assertEquals(expected + 1, info.size);
    assertEquals(expected * 16667L, info.presentationTimeUs);
    assertEquals(flags(expected), info.flags);
    if (!OpenNowMediaCodecTuning.dropSupersededTexture(codec, expected, info)) {
      codec.releaseOutputBuffer(expected, true);
    }
  }

  @Test public void firstFrameAndSteadyDeliveryNeverPollAhead() throws Exception {
    MediaCodecWrapper codec = decoder();
    ready.addAll(List.of(1, 2, 3));
    deliver(codec, 1);
    backlog = false;
    deliver(codec, 2);
    deliver(codec, 3);
    assertEquals(List.of(1, 2, 3), rendered);
    assertEquals(List.of(100000L, 100000L, 100000L), timeouts);
  }

  @Test public void burstsPreferLatestWithoutWaitingOrStarvingPresentation() throws Exception {
    MediaCodecWrapper codec = decoder();
    ready.addAll(List.of(1, 2, 3, 4, 5, 6, 7));
    for (int i = 1; i <= 7; i++) deliver(codec, i);
    assertEquals(List.of(1, 5, 7), rendered);
    assertEquals(List.of(2, 3, 4, 6), skipped);
    assertEquals(4, superseded);
    assertEquals(List.of(100000L, 100000L, 0L, 0L, 0L, 100000L, 0L, 0L), timeouts);
  }

  @Test public void preservesFormatEventsAndNonIncreasingTimestamps() throws Exception {
    MediaCodecWrapper codec = decoder();
    ready.addAll(List.of(1, 4, 3, MediaCodec.INFO_OUTPUT_FORMAT_CHANGED, 5));
    for (int index : List.copyOf(ready)) deliver(codec, index);
    assertEquals(List.of(1, 4, 3, 5), rendered);
    assertTrue(skipped.isEmpty());
  }

  @Test public void rejectedPollKeepsCurrentOutputAndDisablesFurtherPolls() throws Exception {
    MediaCodecWrapper codec = decoder();
    ready.addAll(List.of(1, 2, 3));
    rejectPoll = true;
    for (int i = 1; i <= 3; i++) deliver(codec, i);
    assertEquals(List.of(1, 2, 3), rendered);
    assertEquals(List.of(100000L, 100000L, 0L, 100000L), timeouts);
  }

  @Test public void flushInvalidatesPeekAndRestoresFirstFrame() throws Exception {
    MediaCodecWrapper codec = decoder();
    ready.addAll(List.of(1, 2, 3));
    deliver(codec, 1);
    deliver(codec, 2);
    codec.flush();
    ready.addAll(List.of(4, 5));
    deliver(codec, 4);
    assertEquals(List.of(1, 4), rendered);
    assertEquals(List.of(2), skipped);
  }

  @Test public void specialBuffersNeverReplacePictures() throws Exception {
    for (int special : List.of(MediaCodec.BUFFER_FLAG_CODEC_CONFIG, MediaCodec.BUFFER_FLAG_END_OF_STREAM,
        MediaCodec.BUFFER_FLAG_PARTIAL_FRAME)) {
      MediaCodecWrapper codec = decoder();
      specialFlags = special;
      ready.addAll(List.of(1, 2, 3, 4));
      deliver(codec, 1);
      deliver(codec, 2);
      deliver(codec, 3);
      deliver(codec, 4);
      assertTrue(skipped.isEmpty());
    }
  }
}
