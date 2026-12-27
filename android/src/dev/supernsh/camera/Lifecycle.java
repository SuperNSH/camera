package dev.supernsh.camera;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.Application;
import android.content.Context;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import java.io.File;
import java.util.HashSet;
import java.util.Set;

final class Lifecycle implements Application.ActivityLifecycleCallbacks {
    static final String TEMPORARY = "nsh-camera-";

    private static Lifecycle installed;

    private final Set<Activity> started = new HashSet<>();
    private final Handler control;
    private volatile boolean foreground;

    private Lifecycle(boolean foreground) {
        this.foreground = foreground;
        HandlerThread thread = new HandlerThread("nsh-camera-control");
        thread.start();
        control = new Handler(thread.getLooper());
    }

    static synchronized void install(Context context) {
        if (installed != null) return;
        ActivityManager.RunningAppProcessInfo process = new ActivityManager.RunningAppProcessInfo();
        ActivityManager.getMyMemoryState(process);
        installed = new Lifecycle(
                process.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE);
        ((Application) context.getApplicationContext()).registerActivityLifecycleCallbacks(installed);
        File[] left = context.getCacheDir().listFiles((dir, name) -> name.startsWith(TEMPORARY));
        if (left == null) return;
        for (File file : left) file.delete();
    }

    static synchronized boolean inForeground() {
        return installed == null || installed.foreground;
    }

    static synchronized void post(Runnable work) {
        if (installed != null) installed.control.post(work);
    }

    @Override
    public void onActivityStarted(Activity activity) {
        started.add(activity);
        foreground = true;
    }

    @Override
    public void onActivityResumed(Activity activity) {
        started.add(activity);
        foreground = true;
    }

    @Override
    public void onActivityStopped(Activity activity) {
        started.remove(activity);
        if (!started.isEmpty() || activity.isChangingConfigurations()) return;
        foreground = false;
        control.post(CameraBridge::background);
    }

    @Override
    public void onActivityCreated(Activity activity, Bundle state) {}

    @Override
    public void onActivityPaused(Activity activity) {}

    @Override
    public void onActivitySaveInstanceState(Activity activity, Bundle state) {}

    @Override
    public void onActivityDestroyed(Activity activity) {
        started.remove(activity);
    }
}
