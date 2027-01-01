package org.openfayth.game;

import android.content.Context;
import android.os.Environment;

import java.io.File;

/** Where the disc image, the saves and the logs are kept: the app's folder of the internal storage or of the SD card. */
final class Storage {
    static final String ON_SD = "onSd";

    private Storage() {}

    /** The chosen folder, or null if it is on an SD card which is not there. */
    static File folder(Context context) {
        boolean onSd = context.getSharedPreferences("settings", Context.MODE_PRIVATE).getBoolean(ON_SD, false);
        return onSd ? sdCard(context) : context.getExternalFilesDir(null);
    }

    /** The app's folder on a removable card, or null. No permission is needed to use it. */
    static File sdCard(Context context) {
        File[] folders = context.getExternalFilesDirs(null);
        // The first one is the internal storage.
        for (int i = 1; i < folders.length; i++) {
            File f = folders[i];
            if (f != null && Environment.isExternalStorageRemovable(f)
                    && Environment.MEDIA_MOUNTED.equals(Environment.getExternalStorageState(f))) {
                return f;
            }
        }
        return null;
    }
}
