package dev.supernsh.camera;

import android.Manifest;
import android.app.admin.DevicePolicyManager;
import android.content.Context;
import android.content.pm.PackageManager;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CameraMetadata;
import android.os.Looper;
import android.util.Log;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;

public final class CameraBridge {
    static final String TAG = "nsh-camera";

    static final int OK = 0;
    static final int BUSY = 1;
    static final int MISSING = 2;
    static final int PERMISSION = 3;
    static final int FORMAT = 4;
    static final int INTERRUPTED = 5;
    static final int UNAVAILABLE = 6;
    static final int FAILED = 7;
    static final int AUDIO_PERMISSION = 8;

    private static final String REFUSALS = "dev.supernsh.camera.refusals";

    private static final Object LOCK = new Object();
    private static Session session;
    private static int lastToken;

    private CameraBridge() {}

    static final class Failure extends Exception {
        private static final long serialVersionUID = 1L;
        final int status;

        Failure(int status) {
            this.status = status;
        }
    }

    private interface Work {
        byte[] run() throws Exception;
    }

    public static boolean onMainThread() {
        return Looper.myLooper() == Looper.getMainLooper();
    }

    public static boolean policyDisabled(Context context) {
        DevicePolicyManager policy = context.getSystemService(DevicePolicyManager.class);
        return policy != null && policy.getCameraDisabled(null);
    }

    public static boolean refused(Context context, String permission) {
        return context.getSharedPreferences(REFUSALS, Context.MODE_PRIVATE).getBoolean(permission, false);
    }

    public static void setRefused(Context context, String permission, boolean refused) {
        context.getSharedPreferences(REFUSALS, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(permission, refused)
                .apply();
    }

    public static byte[] devices(Context context) {
        return reply(() -> {
            CameraManager manager = context.getSystemService(CameraManager.class);
            if (manager == null) throw new Failure(UNAVAILABLE);
            ByteArrayOutputStream list = new ByteArrayOutputStream();
            DataOutputStream entries = new DataOutputStream(list);
            int count = 0;
            for (String id : manager.getCameraIdList()) {
                CameraCharacteristics camera = manager.getCameraCharacteristics(id);
                if (!takesPictures(camera)) continue;
                byte[] name = id.getBytes(StandardCharsets.UTF_8);
                entries.writeShort(name.length);
                entries.write(name);
                Integer facing = camera.get(CameraCharacteristics.LENS_FACING);
                entries.writeByte(facing == null ? CameraMetadata.LENS_FACING_EXTERNAL : facing);
                count++;
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            DataOutputStream data = ok(out);
            data.writeShort(count);
            list.writeTo(data);
            return out.toByteArray();
        });
    }

    public static byte[] open(Context context, String id) {
        return reply(() -> {
            if (context.checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
                throw new Failure(PERMISSION);
            }
            if (session != null) throw new Failure(BUSY);
            Lifecycle.install(context);
            Session opened = new Session(context.getApplicationContext(), id, ++lastToken);
            try {
                opened.ensureRunning();
            } catch (Exception error) {
                opened.close();
                throw error;
            }
            session = opened;
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            ok(out).writeInt(opened.token);
            return out.toByteArray();
        });
    }

    public static byte[] photo(int token, int width, int height, boolean heif) {
        return reply(() -> require(token).photo(width, height, heif));
    }

    public static byte[] startPreview(int token) {
        return reply(() -> {
            require(token).startPreview();
            return status(OK);
        });
    }

    public static byte[] frame(int token) {
        return reply(() -> require(token).frame());
    }

    public static byte[] stopPreview(int token) {
        return reply(() -> {
            require(token).stopPreview();
            return status(OK);
        });
    }

    public static byte[] startRecording(
            int token, int width, int height, int fps, boolean audio, int orientation) {
        return reply(() -> {
            require(token).startRecording(width, height, fps, audio, orientation);
            return status(OK);
        });
    }

    public static byte[] recordingOrientation(int token) {
        return reply(() -> new byte[] {OK, (byte) require(token).recordingOrientation()});
    }

    public static byte[] stopRecording(int token) {
        return reply(() -> require(token).stopRecording());
    }

    public static byte[] cancelRecording(int token) {
        return reply(() -> {
            require(token).cancelRecording();
            return status(OK);
        });
    }

    public static byte[] close(int token) {
        return reply(() -> {
            require(token).close();
            session = null;
            return status(OK);
        });
    }

    static void background() {
        synchronized (LOCK) {
            if (session != null) session.release();
        }
    }

    static void lost(Session which) {
        synchronized (LOCK) {
            if (session == which) session.releaseIfLost();
        }
    }

    static DataOutputStream ok(ByteArrayOutputStream out) throws IOException {
        DataOutputStream data = new DataOutputStream(out);
        data.writeByte(OK);
        return data;
    }

    static int statusOfAccess(CameraAccessException error) {
        switch (error.getReason()) {
            case CameraAccessException.CAMERA_IN_USE:
            case CameraAccessException.MAX_CAMERAS_IN_USE:
                return BUSY;
            case CameraAccessException.CAMERA_DISCONNECTED:
                return MISSING;
            case CameraAccessException.CAMERA_DISABLED:
                return INTERRUPTED;
            default:
                return FAILED;
        }
    }

    static int statusOfDevice(int error) {
        switch (error) {
            case CameraDevice.StateCallback.ERROR_CAMERA_IN_USE:
            case CameraDevice.StateCallback.ERROR_MAX_CAMERAS_IN_USE:
                return BUSY;
            case CameraDevice.StateCallback.ERROR_CAMERA_DISABLED:
                return INTERRUPTED;
            default:
                return FAILED;
        }
    }

    private static boolean takesPictures(CameraCharacteristics camera) {
        int[] capabilities = camera.get(CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES);
        if (capabilities == null) return false;
        for (int capability : capabilities) {
            if (capability == CameraMetadata.REQUEST_AVAILABLE_CAPABILITIES_BACKWARD_COMPATIBLE) return true;
        }
        return false;
    }

    private static Session require(int token) throws Failure {
        if (session == null || session.token != token) throw new Failure(MISSING);
        return session;
    }

    private static byte[] status(int status) {
        return new byte[] {(byte) status};
    }

    private static byte[] reply(Work work) {
        synchronized (LOCK) {
            try {
                return work.run();
            } catch (Failure failure) {
                return status(failure.status);
            } catch (CameraAccessException error) {
                Log.w(TAG, "camera access failed", error);
                return status(statusOfAccess(error));
            } catch (SecurityException error) {
                Log.w(TAG, "camera permission refused", error);
                return status(PERMISSION);
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
                return status(FAILED);
            } catch (Exception error) {
                Log.w(TAG, "camera call failed", error);
                return status(FAILED);
            }
        }
    }
}
