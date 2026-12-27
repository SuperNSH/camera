package dev.supernsh.camera;

import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.graphics.BitmapFactory;
import android.graphics.ImageFormat;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CameraMetadata;
import android.hardware.camera2.CaptureFailure;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.media.MediaRecorder;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.SystemClock;
import android.util.Log;
import android.util.Range;
import android.util.Size;
import android.view.Surface;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

final class Session {
    private static final long OPEN_MS = 8000;
    private static final long CONFIGURE_MS = 8000;
    private static final long CAPTURE_MS = 10000;
    private static final long FIRST_FRAME_MS = 1000;
    private static final long SETTLE_MS = 2000;
    private static final int SETTLE_FRAMES = 4;
    private static final int PREVIEW_AREA = 640 * 480;
    private static final int VIDEO_AREA = 1280 * 720;
    private static final int DEFAULT_FPS = 30;

    final int token;
    private final Context context;
    private final String id;
    private final Orientation orientation;
    private final HandlerThread thread;
    private final Handler handler;
    private final Object frameSignal = new Object();

    private CameraCharacteristics characteristics;
    private volatile CameraDevice device;
    private volatile int lost = CameraBridge.OK;
    private CameraCaptureSession capture;
    private ImageReader preview;
    private ImageReader still;
    private Recorder recorder;
    private Range<Integer> frameRate;
    private boolean interrupted;
    private int lockedOrientation = -1;

    private volatile int previews;
    private volatile Frame latest;
    private volatile long frames;

    private static final class Frame {
        final int width;
        final int height;
        final byte[] y;
        final byte[] u;
        final byte[] v;

        Frame(Image image) {
            width = image.getWidth();
            height = image.getHeight();
            Image.Plane[] planes = image.getPlanes();
            y = packed(planes[0], width, height);
            u = packed(planes[1], (width + 1) / 2, (height + 1) / 2);
            v = packed(planes[2], (width + 1) / 2, (height + 1) / 2);
        }

        private static byte[] packed(Image.Plane plane, int width, int height) {
            ByteBuffer buffer = plane.getBuffer();
            int row = plane.getRowStride();
            int step = plane.getPixelStride();
            byte[] out = new byte[width * height];
            for (int line = 0; line < height; line++) {
                if (step == 1) {
                    buffer.position(line * row);
                    buffer.get(out, line * width, width);
                } else {
                    for (int column = 0; column < width; column++) {
                        out[line * width + column] = buffer.get(line * row + column * step);
                    }
                }
            }
            return out;
        }
    }

    Session(Context context, String id, int token) {
        this.context = context;
        this.id = id;
        this.token = token;
        orientation = new Orientation(context);
        thread = new HandlerThread("nsh-camera");
        thread.start();
        handler = new Handler(thread.getLooper());
    }

    void ensureRunning() throws Exception {
        if (!Lifecycle.inForeground()) throw new CameraBridge.Failure(CameraBridge.INTERRUPTED);
        if (lost != CameraBridge.OK) release();
        if (device != null) return;
        try {
            openDevice();
            int[] size = largestWithin(sizes(ImageFormat.YUV_420_888), PREVIEW_AREA);
            preview = ImageReader.newInstance(size[0], size[1], ImageFormat.YUV_420_888, 3);
            preview.setOnImageAvailableListener(this::onFrame, handler);
            Size photo = largest(sizes(ImageFormat.JPEG));
            still = ImageReader.newInstance(photo.getWidth(), photo.getHeight(), ImageFormat.JPEG, 2);
            configure();
            repeat();
        } catch (Exception error) {
            int reason = lost;
            release();
            if (reason != CameraBridge.OK) throw new CameraBridge.Failure(reason);
            throw error;
        }
    }

    void releaseIfLost() {
        if (lost != CameraBridge.OK) release();
    }

    void release() {
        if (recorder != null) {
            recorder.discard();
            recorder = null;
            interrupted = true;
        }
        CameraDevice closing = device;
        device = null;
        lost = CameraBridge.OK;
        if (capture != null) {
            capture.close();
            capture = null;
        }
        if (closing != null) closing.close();
        if (preview != null) {
            preview.close();
            preview = null;
        }
        if (still != null) {
            still.close();
            still = null;
        }
        frameRate = null;
        latest = null;
        frames = 0;
    }

    void close() {
        release();
        thread.quitSafely();
    }

    void startPreview() throws Exception {
        ensureRunning();
        if (previews == 0) latest = null;
        previews++;
    }

    void stopPreview() {
        if (previews > 0) previews--;
    }

    byte[] frame() throws Exception {
        ensureRunning();
        long until = SystemClock.elapsedRealtime() + FIRST_FRAME_MS;
        Frame frame;
        synchronized (frameSignal) {
            while ((frame = latest) == null) {
                long left = until - SystemClock.elapsedRealtime();
                if (left <= 0) throw new CameraBridge.Failure(CameraBridge.MISSING);
                frameSignal.wait(left);
            }
        }
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        DataOutputStream data = CameraBridge.ok(out);
        data.writeByte(orientation.current());
        data.writeShort(uprightDegrees(orientation.degrees()));
        data.writeInt(frame.width);
        data.writeInt(frame.height);
        data.write(frame.y);
        data.write(frame.u);
        data.write(frame.v);
        return out.toByteArray();
    }

    byte[] photo(int width, int height, boolean heif) throws Exception {
        ensureRunning();
        int format = ImageFormat.JPEG;
        if (heif) {
            if (Build.VERSION.SDK_INT < 29) throw new CameraBridge.Failure(CameraBridge.FORMAT);
            format = ImageFormat.HEIC;
        }
        Size[] offered = sizes(format);
        if (offered.length == 0) throw new CameraBridge.Failure(CameraBridge.FORMAT);
        Size size = width == 0 ? largest(offered) : exact(offered, width, height);
        if (still.getImageFormat() != format
                || still.getWidth() != size.getWidth()
                || still.getHeight() != size.getHeight()) {
            if (recorder != null) throw new CameraBridge.Failure(CameraBridge.FORMAT);
            ImageReader previous = still;
            still = ImageReader.newInstance(size.getWidth(), size.getHeight(), format, 2);
            previous.close();
            configure();
            repeat();
        }
        waitForFrames(frames < SETTLE_FRAMES ? SETTLE_FRAMES : frames + 1);

        final AtomicReference<byte[]> taken = new AtomicReference<>();
        final CountDownLatch done = new CountDownLatch(1);
        Image stale;
        while ((stale = still.acquireNextImage()) != null) stale.close();
        still.setOnImageAvailableListener(
                reader -> {
                    try (Image image = reader.acquireNextImage()) {
                        if (image == null) return;
                        ByteBuffer buffer = image.getPlanes()[0].getBuffer();
                        byte[] bytes = new byte[buffer.remaining()];
                        buffer.get(bytes);
                        taken.set(bytes);
                        done.countDown();
                    } catch (IllegalStateException closed) {
                        done.countDown();
                    }
                },
                handler);
        int turned = orientation.current();
        CaptureRequest.Builder request = device.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE);
        request.addTarget(still.getSurface());
        focus(request);
        request.set(CaptureRequest.JPEG_ORIENTATION, uprightDegrees(orientation.degrees()));
        capture.capture(
                request.build(),
                new CameraCaptureSession.CaptureCallback() {
                    @Override
                    public void onCaptureFailed(
                            CameraCaptureSession session, CaptureRequest failed, CaptureFailure failure) {
                        done.countDown();
                    }
                },
                handler);
        boolean finished = done.await(CAPTURE_MS, TimeUnit.MILLISECONDS);
        still.setOnImageAvailableListener(null, null);
        byte[] bytes = taken.get();
        if (!finished || bytes == null) {
            throw new CameraBridge.Failure(lost != CameraBridge.OK ? lost : CameraBridge.FAILED);
        }
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(bytes, 0, bytes.length, bounds);
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        DataOutputStream data = CameraBridge.ok(out);
        data.writeByte(turned);
        data.writeInt(bounds.outWidth > 0 ? bounds.outWidth : size.getWidth());
        data.writeInt(bounds.outHeight > 0 ? bounds.outHeight : size.getHeight());
        data.write(bytes);
        return out.toByteArray();
    }

    void startRecording(int width, int height, int fps, boolean audio, int locked) throws Exception {
        ensureRunning();
        if (recorder != null) throw new CameraBridge.Failure(CameraBridge.BUSY);
        if (audio
                && context.checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                        != PackageManager.PERMISSION_GRANTED) {
            throw new CameraBridge.Failure(CameraBridge.AUDIO_PERMISSION);
        }
        Size[] offered = map().getOutputSizes(MediaRecorder.class);
        if (offered == null || offered.length == 0) throw new CameraBridge.Failure(CameraBridge.FORMAT);
        Size size = width == 0 ? videoSize(offered) : exact(offered, width, height);
        Range<Integer> rate = rateFor(fps, size);
        int turn = locked < 0 ? orientation.degrees() : orientation.degreesOf(locked);
        Recorder starting =
                new Recorder(context, size, fps == 0 ? DEFAULT_FPS : fps, audio, uprightDegrees(turn));
        try {
            recorder = starting;
            frameRate = rate;
            configure();
            repeat();
            starting.start(frames);
        } catch (Exception error) {
            recorder = null;
            starting.discard();
            restore();
            throw error;
        }
        lockedOrientation = locked;
        interrupted = false;
    }

    int recordingOrientation() {
        return lockedOrientation < 0 ? orientation.current() : lockedOrientation;
    }

    byte[] stopRecording() throws Exception {
        if (!Lifecycle.inForeground() || lost != CameraBridge.OK) release();
        Recorder finishing = recorder;
        if (finishing == null) {
            interrupted = false;
            throw new CameraBridge.Failure(CameraBridge.INTERRUPTED);
        }
        waitForFrames(finishing.firstFrame + SETTLE_FRAMES);
        finishing.waitForData();
        recorder = null;
        String video = null;
        try {
            stopRepeating();
            video = finishing.stop();
        } finally {
            if (video == null) finishing.discard();
            else finishing.release();
            restore();
        }
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        DataOutputStream data = CameraBridge.ok(out);
        data.writeInt(finishing.size.getWidth());
        data.writeInt(finishing.size.getHeight());
        data.write(video.getBytes(StandardCharsets.UTF_8));
        return out.toByteArray();
    }

    void cancelRecording() {
        interrupted = false;
        Recorder cancelled = recorder;
        if (cancelled == null) return;
        recorder = null;
        stopRepeating();
        cancelled.discard();
        restore();
    }

    private void stopRepeating() {
        try {
            if (capture != null) capture.stopRepeating();
        } catch (CameraAccessException | IllegalStateException error) {
            Log.w(CameraBridge.TAG, "cannot stop the camera stream", error);
        }
    }

    private void restore() {
        frameRate = null;
        if (device == null) return;
        try {
            configure();
            repeat();
        } catch (Exception error) {
            Log.w(CameraBridge.TAG, "cannot resume the camera stream", error);
            release();
        }
    }

    private void openDevice() throws Exception {
        CameraManager manager = context.getSystemService(CameraManager.class);
        if (manager == null) throw new CameraBridge.Failure(CameraBridge.UNAVAILABLE);
        if (!Arrays.asList(manager.getCameraIdList()).contains(id)) {
            throw new CameraBridge.Failure(CameraBridge.MISSING);
        }
        characteristics = manager.getCameraCharacteristics(id);
        final CountDownLatch done = new CountDownLatch(1);
        final AtomicReference<CameraDevice> opened = new AtomicReference<>();
        final AtomicReference<Boolean> abandoned = new AtomicReference<>(false);
        manager.openCamera(
                id,
                new CameraDevice.StateCallback() {
                    @Override
                    public void onOpened(CameraDevice camera) {
                        synchronized (abandoned) {
                            if (abandoned.get()) camera.close();
                            else opened.set(camera);
                        }
                        done.countDown();
                    }

                    @Override
                    public void onDisconnected(CameraDevice camera) {
                        gone(camera, CameraBridge.BUSY);
                        done.countDown();
                    }

                    @Override
                    public void onError(CameraDevice camera, int error) {
                        gone(camera, CameraBridge.statusOfDevice(error));
                        done.countDown();
                    }

                    private void gone(CameraDevice camera, int reason) {
                        synchronized (abandoned) {
                            if (opened.get() == null || device == camera) lost = reason;
                        }
                        camera.close();
                        Lifecycle.post(() -> CameraBridge.lost(Session.this));
                    }
                },
                handler);
        boolean answered = done.await(OPEN_MS, TimeUnit.MILLISECONDS);
        synchronized (abandoned) {
            device = opened.get();
            if (device == null) abandoned.set(true);
        }
        if (lost != CameraBridge.OK) throw new CameraBridge.Failure(lost);
        if (!answered || device == null) throw new CameraBridge.Failure(CameraBridge.FAILED);
    }

    @SuppressWarnings("deprecation")
    private void configure() throws Exception {
        List<Surface> surfaces = new ArrayList<>();
        surfaces.add(preview.getSurface());
        surfaces.add(still.getSurface());
        if (recorder != null) surfaces.add(recorder.surface);
        final CountDownLatch done = new CountDownLatch(1);
        final AtomicReference<CameraCaptureSession> configured = new AtomicReference<>();
        capture = null;
        device.createCaptureSession(
                surfaces,
                new CameraCaptureSession.StateCallback() {
                    @Override
                    public void onConfigured(CameraCaptureSession session) {
                        configured.set(session);
                        done.countDown();
                    }

                    @Override
                    public void onConfigureFailed(CameraCaptureSession session) {
                        done.countDown();
                    }
                },
                handler);
        boolean answered = done.await(CONFIGURE_MS, TimeUnit.MILLISECONDS);
        capture = configured.get();
        if (capture == null) {
            throw new CameraBridge.Failure(answered ? CameraBridge.FORMAT : CameraBridge.FAILED);
        }
    }

    private void repeat() throws CameraAccessException {
        CaptureRequest.Builder request =
                device.createCaptureRequest(
                        recorder == null ? CameraDevice.TEMPLATE_PREVIEW : CameraDevice.TEMPLATE_RECORD);
        request.addTarget(preview.getSurface());
        if (recorder != null) request.addTarget(recorder.surface);
        focus(request);
        if (frameRate != null) request.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, frameRate);
        capture.setRepeatingRequest(request.build(), null, handler);
    }

    private void focus(CaptureRequest.Builder request) {
        int[] modes = characteristics.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES);
        if (modes == null) return;
        for (int mode : modes) {
            if (mode == CameraMetadata.CONTROL_AF_MODE_CONTINUOUS_PICTURE) {
                request.set(CaptureRequest.CONTROL_AF_MODE, mode);
                return;
            }
        }
    }

    private void onFrame(ImageReader reader) {
        try (Image image = reader.acquireLatestImage()) {
            if (image == null) return;
            if (previews > 0 || latest == null) latest = new Frame(image);
            synchronized (frameSignal) {
                frames++;
                frameSignal.notifyAll();
            }
        } catch (IllegalStateException closed) {
            Log.d(CameraBridge.TAG, "a frame arrived while the camera was closing");
        }
    }

    private void waitForFrames(long count) throws InterruptedException {
        long until = SystemClock.elapsedRealtime() + SETTLE_MS;
        synchronized (frameSignal) {
            while (frames < count) {
                long left = until - SystemClock.elapsedRealtime();
                if (left <= 0) return;
                frameSignal.wait(left);
            }
        }
    }

    private int uprightDegrees(int displayDegrees) {
        Integer sensor = characteristics.get(CameraCharacteristics.SENSOR_ORIENTATION);
        Integer facing = characteristics.get(CameraCharacteristics.LENS_FACING);
        int mounted = sensor == null ? 0 : sensor;
        if (facing == null || facing == CameraMetadata.LENS_FACING_EXTERNAL) return mounted;
        int sign = facing == CameraMetadata.LENS_FACING_FRONT ? 1 : -1;
        return (mounted + sign * displayDegrees + 360) % 360;
    }

    private StreamConfigurationMap map() throws CameraBridge.Failure {
        StreamConfigurationMap map =
                characteristics.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
        if (map == null) throw new CameraBridge.Failure(CameraBridge.FORMAT);
        return map;
    }

    private Size[] sizes(int format) throws CameraBridge.Failure {
        Size[] sizes = map().getOutputSizes(format);
        return sizes == null ? new Size[0] : sizes;
    }

    private static long area(Size size) {
        return (long) size.getWidth() * size.getHeight();
    }

    private static Size largest(Size[] sizes) throws CameraBridge.Failure {
        Size best = null;
        for (Size size : sizes) {
            if (best == null || area(size) > area(best)) best = size;
        }
        if (best == null) throw new CameraBridge.Failure(CameraBridge.FORMAT);
        return best;
    }

    private static int[] largestWithin(Size[] sizes, long limit) throws CameraBridge.Failure {
        Size best = null;
        Size smallest = null;
        for (Size size : sizes) {
            if (area(size) <= limit && (best == null || area(size) > area(best))) best = size;
            if (smallest == null || area(size) < area(smallest)) smallest = size;
        }
        if (best == null) best = smallest;
        if (best == null) throw new CameraBridge.Failure(CameraBridge.FORMAT);
        return new int[] {best.getWidth(), best.getHeight()};
    }

    private static Size videoSize(Size[] sizes) throws CameraBridge.Failure {
        Size wide = null;
        for (Size size : sizes) {
            boolean sixteenByNine = size.getWidth() * 9 == size.getHeight() * 16;
            if (sixteenByNine && area(size) <= VIDEO_AREA && (wide == null || area(size) > area(wide))) {
                wide = size;
            }
        }
        if (wide != null) return wide;
        int[] size = largestWithin(sizes, VIDEO_AREA);
        return new Size(size[0], size[1]);
    }

    private static Size exact(Size[] sizes, int width, int height) throws CameraBridge.Failure {
        for (Size size : sizes) {
            if (size.getWidth() == width && size.getHeight() == height) return size;
        }
        throw new CameraBridge.Failure(CameraBridge.FORMAT);
    }

    private Range<Integer> rateFor(int fps, Size size) throws CameraBridge.Failure {
        if (fps == 0) return null;
        long fastest = map().getOutputMinFrameDuration(MediaRecorder.class, size);
        if (fastest > 0 && 1_000_000_000L / fastest < fps) {
            throw new CameraBridge.Failure(CameraBridge.FORMAT);
        }
        Range<Integer>[] ranges =
                characteristics.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES);
        Range<Integer> best = null;
        if (ranges != null) {
            for (Range<Integer> range : ranges) {
                if (range.getUpper() == fps && (best == null || range.getLower() > best.getLower())) {
                    best = range;
                }
            }
        }
        if (best == null) throw new CameraBridge.Failure(CameraBridge.FORMAT);
        return best;
    }
}
