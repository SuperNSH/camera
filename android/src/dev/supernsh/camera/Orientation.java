package dev.supernsh.camera;

import android.content.Context;
import android.graphics.Point;
import android.hardware.display.DisplayManager;
import android.view.Display;

final class Orientation {
    static final int PORTRAIT_UP = 0;
    static final int LANDSCAPE_LEFT = 1;
    static final int PORTRAIT_DOWN = 2;
    static final int LANDSCAPE_RIGHT = 3;

    private static final int[] PORTRAIT_DEVICE = {PORTRAIT_UP, LANDSCAPE_LEFT, PORTRAIT_DOWN, LANDSCAPE_RIGHT};
    private static final int[] LANDSCAPE_DEVICE = {LANDSCAPE_LEFT, PORTRAIT_UP, LANDSCAPE_RIGHT, PORTRAIT_DOWN};

    private final Display display;

    Orientation(Context context) {
        display = context.getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY);
    }

    int degrees() {
        return display.getRotation() * 90;
    }

    int current() {
        return table()[display.getRotation()];
    }

    int degreesOf(int orientation) {
        int[] table = table();
        for (int turn = 0; turn < table.length; turn++) {
            if (table[turn] == orientation) return turn * 90;
        }
        return 0;
    }

    private int[] table() {
        Point size = new Point();
        display.getRealSize(size);
        boolean portraitNow = size.y >= size.x;
        boolean unturned = display.getRotation() % 2 == 0;
        return portraitNow == unturned ? PORTRAIT_DEVICE : LANDSCAPE_DEVICE;
    }
}
