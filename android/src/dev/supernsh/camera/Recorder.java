package dev.supernsh.camera;

import android.content.Context;
import android.media.MediaRecorder;
import android.os.Build;
import android.os.SystemClock;
import android.util.Log;
import android.util.Size;
import android.view.Surface;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;

final class Recorder {
    private static final long SHORTEST_MS = 1000;
    private static final int AUDIO_BIT_RATE = 128_000;
    private static final int AUDIO_SAMPLE_RATE = 44_100;
    private static final int LOWEST_BIT_RATE = 1_000_000;

    final Size size;
    final Surface surface;
    long firstFrame;

    private final File file;
    private MediaRecorder media;
    private volatile boolean broken;
    private long startedAt;

    Recorder(Context context, Size size, int fps, boolean audio, int rotation) throws Exception {
        this.size = size;
        file = File.createTempFile(Lifecycle.TEMPORARY, ".mp4", context.getCacheDir());
        media = create(context);
        try {
            media.setOnErrorListener((recorder, what, extra) -> broken = true);
            if (audio) media.setAudioSource(MediaRecorder.AudioSource.CAMCORDER);
            media.setVideoSource(MediaRecorder.VideoSource.SURFACE);
            media.setOutputFormat(MediaRecorder.OutputFormat.MPEG_4);
            media.setVideoEncoder(MediaRecorder.VideoEncoder.H264);
            media.setVideoSize(size.getWidth(), size.getHeight());
            media.setVideoFrameRate(fps);
            long bits = (long) size.getWidth() * size.getHeight() * fps / 8;
            media.setVideoEncodingBitRate((int) Math.max(bits, LOWEST_BIT_RATE));
            if (audio) {
                media.setAudioEncoder(MediaRecorder.AudioEncoder.AAC);
                media.setAudioSamplingRate(AUDIO_SAMPLE_RATE);
                media.setAudioEncodingBitRate(AUDIO_BIT_RATE);
            }
            media.setOrientationHint(rotation);
            media.setOutputFile(file.getAbsolutePath());
            media.prepare();
            surface = media.getSurface();
        } catch (IOException | RuntimeException error) {
            Log.w(CameraBridge.TAG, "the encoder refused the recording", error);
            discard();
            throw new CameraBridge.Failure(CameraBridge.FORMAT);
        }
    }

    @SuppressWarnings("deprecation")
    private static MediaRecorder create(Context context) {
        return Build.VERSION.SDK_INT >= 31 ? new MediaRecorder(context) : new MediaRecorder();
    }

    void start(long frame) throws CameraBridge.Failure {
        try {
            media.start();
        } catch (RuntimeException error) {
            Log.w(CameraBridge.TAG, "cannot start recording", error);
            throw new CameraBridge.Failure(CameraBridge.BUSY);
        }
        firstFrame = frame;
        startedAt = SystemClock.elapsedRealtime();
    }

    void waitForData() throws InterruptedException {
        long left = startedAt + SHORTEST_MS - SystemClock.elapsedRealtime();
        if (left > 0) Thread.sleep(left);
    }

    byte[] stop() throws Exception {
        try {
            media.stop();
        } catch (RuntimeException error) {
            Log.w(CameraBridge.TAG, "the recording has no usable data", error);
            throw new CameraBridge.Failure(CameraBridge.FAILED);
        }
        if (broken) throw new CameraBridge.Failure(CameraBridge.FAILED);
        try (InputStream in = new FileInputStream(file)) {
            ByteArrayOutputStream out = new ByteArrayOutputStream((int) file.length());
            byte[] chunk = new byte[1 << 16];
            int read;
            while ((read = in.read(chunk)) > 0) out.write(chunk, 0, read);
            return out.toByteArray();
        }
    }

    void discard() {
        if (media != null) {
            media.release();
            media = null;
        }
        if (file.exists() && !file.delete()) Log.w(CameraBridge.TAG, "cannot delete " + file);
    }
}
