package org.openfayth.game;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.Context;
import android.content.Intent;
import android.provider.OpenableColumns;
import android.database.Cursor;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.SeekBar;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.RandomAccessFile;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;

/** Launcher: brings the player's disc image into the app, then starts the game. */
public class SetupActivity extends Activity {
    private static final int PICK_DISC = 1, PICK_EXTRAS = 2, PICK_SAVES = 3;
    private static final long RESUME_MAX_AGE_MS = 60_000;
    /** A second automatic restart this soon after the previous one is a loop. */
    private static final long RESUME_MIN_INTERVAL_MS = 10_000;
    private static final String KEEP_LOGS = "keepLogs";
    private static final String CHECK_UPDATES = "check-updates";
    private static final int LOG_LIMIT = 200 * 1024;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Runnable refresh = this::show;
    private SharedPreferences settings;
    private boolean filesScreen;
    private boolean launching;
    private ProgressBar bar;
    private TextView progressText;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        settings = getSharedPreferences("settings", MODE_PRIVATE);
        filesScreen = state != null && state.getBoolean("files");
    }

    @Override
    protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putBoolean("files", filesScreen);
    }

    @Override
    protected void onResume() {
        super.onResume();
        show();
        if (folder() != null) restartOnSavedState();
    }

    @Override
    protected void onPause() {
        handler.removeCallbacksAndMessages(null);
        launching = false;
        super.onPause();
    }

    @Override
    public void onBackPressed() {
        if (filesScreen) {
            filesScreen = false;
            show();
        } else {
            super.onBackPressed();
        }
    }

    private File folder() {
        return Storage.folder(this);
    }

    private boolean hasDisc() {
        return new File(folder(), "FFX.iso").length() > ImportJob.MIN_DISC_SIZE;
    }

    /** The game asks to be restarted on a saved state by writing its path into resume.txt (empty: from the start). */
    private void restartOnSavedState() {
        File request = new File(folder(), "resume.txt");
        if (!request.isFile()) return;
        long age = System.currentTimeMillis() - request.lastModified();
        String path = null;
        try (FileInputStream in = new FileInputStream(request)) {
            byte[] data = new byte[4096];
            int n = in.read(data);
            path = n > 0 ? new String(data, 0, n, StandardCharsets.UTF_8).trim() : "";
        } catch (IOException e) {
            toast("Cannot read the restart request.");
        }
        // Deleted before launching, so one request starts the game at most once.
        if (!request.delete() || age > RESUME_MAX_AGE_MS || path == null || !hasDisc()
                || !path.isEmpty() && (!new File(path).isAbsolute() || !new File(path).exists())) {
            return;
        }
        long now = SystemClock.elapsedRealtime();
        long last = settings.getLong("lastRestart", -RESUME_MIN_INTERVAL_MS);
        if (now >= last && now - last < RESUME_MIN_INTERVAL_MS) return;
        settings.edit().putLong("lastRestart", now).apply();
        play(path.isEmpty() ? null : path);
    }

    /** Starts the game once the previous ":game" process is gone. */
    private void play(String snapshot) {
        if (launching) return;
        launching = true;
        startGameWhenFree(snapshot, 25);
    }

    private void startGameWhenFree(String snapshot, int attempts) {
        int old = gameProcess();
        if (old != 0) {
            if (attempts > 0) {
                handler.postDelayed(() -> startGameWhenFree(snapshot, attempts - 1), 200);
                return;
            }
            android.os.Process.killProcess(old);
        }
        Intent intent = new Intent(this, GameActivity.class)
                .putExtra(GameActivity.EXTRA_VULKAN, settings.getBoolean("vulkan", false))
                .putExtra(GameActivity.EXTRA_HAPTICS, settings.getBoolean("haptics", true))
                .putExtra(GameActivity.EXTRA_OPACITY, settings.getInt("opacity", 50));
        if (snapshot != null) intent.putExtra(GameActivity.EXTRA_SNAPSHOT, snapshot);
        startActivity(intent);
    }

    private int gameProcess() {
        ActivityManager manager = (ActivityManager) getSystemService(ACTIVITY_SERVICE);
        List<ActivityManager.RunningAppProcessInfo> processes = manager.getRunningAppProcesses();
        if (processes != null) {
            for (ActivityManager.RunningAppProcessInfo p : processes) {
                if (p.processName.equals(getPackageName() + ":game")) return p.pid;
            }
        }
        return 0;
    }

    // ---- Screens ----

    private void show() {
        handler.removeCallbacks(refresh);
        ImportJob job = ImportJob.current;
        if (job != null && !job.finished) {
            if (bar == null || !bar.isAttachedToWindow()) showProgress();
            updateProgress(job);
            handler.postDelayed(refresh, 250);
            return;
        }
        getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        bar = null;
        if (job != null) {
            ImportJob.current = null;
            toast(job.error != null ? job.error : "Copy finished.");
        }
        if (folder() == null) showNoCard();
        else if (filesScreen) showFiles();
        else if (hasDisc()) showHome();
        else showWelcome();
    }

    private void showWelcome() {
        LinearLayout page = page();
        text(page, "OpenFayth", 30);
        text(page, "To play, pick YOUR OWN disc image (.iso) of the European version of "
                + "Final Fantasy X for PlayStation 2.", 16);
        text(page, "No game data comes with this app. The file is copied into the app's own folder "
                + "(about 4.5 GB of free space needed).", 14);
        if (Storage.sdCard(this) != null) check(page, "Keep the game and saves on the SD card", Storage.ON_SD, false);
        button(page, "Choose my disc image", () -> pick(PICK_DISC));
        button(page, "Settings", () -> openFiles());
    }

    /** The game was put on an SD card which is no longer there. */
    private void showNoCard() {
        LinearLayout page = page();
        text(page, "OpenFayth", 30);
        text(page, "The SD card holding your game is not available. Insert it, then try again.", 16);
        button(page, "Try again", this::show);
        button(page, "Use the internal storage instead", () -> {
            settings.edit().putBoolean(Storage.ON_SD, false).apply();
            show();
        });
    }

    private void showHome() {
        LinearLayout page = page();
        text(page, "OpenFayth", 30);
        Button play = button(page, "Play", () -> play(null));
        play.setTextSize(24);
        play.setOnLongClickListener(v -> {
            openFiles();
            return true;
        });
        button(page, "Settings", () -> openFiles());
        if (getSharedPreferences("settings", MODE_PRIVATE).getBoolean(CHECK_UPDATES, true)) {
            LinearLayout home = page;
            Updates.ask(this, version -> {
                Button[] update = new Button[1];
                update[0] = button(home, "Update to OpenFayth " + version, () -> askUpdate(version, update[0]));
            });
        }
        text(page, "Version " + Engine.version(this), 12);
        if (Engine.failed(this)) toast("The update did not work: the previous version was put back.");
    }

    private void askUpdate(String version, Button button) {
        new android.app.AlertDialog.Builder(this)
                .setMessage("Download and install OpenFayth " + version + "? Your saves and settings are kept.")
                .setPositiveButton("Update", (dialog, which) -> update(version, button))
                .setNegativeButton("Later", null)
                .show();
    }

    private void update(String version, Button button) {
        int game = gameProcess();
        if (game != 0) {
            toast("Quit the game first.");
            return;
        }
        button.setEnabled(false);
        button.setText("Downloading…");
        new Thread(() -> {
            String message;
            boolean page = false;
            try {
                Engine.install(getApplicationContext(), version,
                        n -> runOnUiThread(() -> button.setText("Downloading… " + n + " %")));
                message = "OpenFayth " + version + " is installed.";
            } catch (Engine.Incompatible e) {
                message = "This version must be made again with OpenFayth Setup, on your computer.";
                page = true;
            } catch (Exception e) {
                android.util.Log.e("OpenFayth", "update", e);
                message = "The update failed. Nothing was changed.";
            }
            String text = message;
            boolean open = page;
            runOnUiThread(() -> {
                toast(text);
                if (isDestroyed()) return;
                if (open) Updates.open(this);
                show();
            });
        }).start();
    }

    private void openFiles() {
        filesScreen = true;
        show();
    }

    private void showFiles() {
        LinearLayout[] halves = halves("Settings");
        LinearLayout page = halves[0];
        File[] files = folder().listFiles();
        StringBuilder list = new StringBuilder();
        if (files != null) {
            for (File f : files) {
                if (f.getName().equals("FFX.iso") || ImportJob.isExtraName(f.getName())) {
                    list.append(f.getName()).append("  (").append(ImportJob.gigabytes(f.length())).append(")\n");
                }
            }
        }
        text(page, list.length() > 0 ? list.toString().trim() : "No disc image yet.", 14);
        button(page, hasDisc() ? "Replace the disc image" : "Choose my disc image", () -> pick(PICK_DISC));
        button(page, "Add language or Japanese voice files", () -> pick(PICK_EXTRAS));
        button(page, "Import a save (PCSX2, ARMSX2, Steam...)", () -> pick(PICK_SAVES));
        button(page, "Back", () -> {
            filesScreen = false;
            show();
        });
        page = halves[1];
        check(page, "Use Vulkan instead of OpenGL ES", "vulkan", false);
        check(page, "Check for updates (nothing is sent)", CHECK_UPDATES, true);
        check(page, "Vibrate on touch buttons", "haptics", true);
        opacity(page);
        button(page, "Licences and credits", this::showLicences);
        check(page, "Keep a log of each run (helps the project; nothing is sent)", KEEP_LOGS, logsAgreed(this));
        button(page, "Share last log", this::shareLog);
    }

    static boolean keepLogs(Context context) {
        return context.getSharedPreferences("settings", MODE_PRIVATE).getBoolean(KEEP_LOGS, logsAgreed(context));
    }

    /** The choice made in OpenFayth Setup, until it is changed here. */
    private static boolean logsAgreed(Context context) {
        try (InputStream in = context.getAssets().open("keep-logs")) {
            return true;
        } catch (IOException e) {
            return false;
        }
    }

    private void showProgress() {
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        LinearLayout page = page();
        text(page, "Copying", 24);
        progressText = text(page, "", 14);
        bar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        bar.setMax(1000);
        page.addView(bar, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT));
        text(page, "Keep this screen open until the copy ends.", 14);
        button(page, "Cancel", () -> {
            if (ImportJob.current != null) ImportJob.current.cancelled = true;
        });
    }

    private void updateProgress(ImportJob job) {
        boolean known = job.total > 0;
        bar.setIndeterminate(!known);
        if (known) bar.setProgress((int) (job.done * 1000 / job.total));
        progressText.setText(job.name + "\n" + ImportJob.gigabytes(job.done)
                + (known ? " of " + ImportJob.gigabytes(job.total) : ""));
    }

    // ---- File picking and log sharing ----

    private void pick(int request) {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType("*/*")
                .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, request != PICK_DISC);
        startActivityForResult(intent, request);
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (result != RESULT_OK || data == null) return;
        List<Uri> sources = new ArrayList<>();
        ClipData clip = data.getClipData();
        if (clip != null) {
            for (int i = 0; i < clip.getItemCount(); i++) sources.add(clip.getItemAt(i).getUri());
        } else if (data.getData() != null) {
            sources.add(data.getData());
        }
        if (request == PICK_SAVES) copySaves(sources);
        else if (!sources.isEmpty()) ImportJob.begin(this, sources, request == PICK_DISC);
    }

    /** The game reads what is in this folder when it starts (import_saves.rs), and says what it found. */
    private void copySaves(List<Uri> sources) {
        File folder = new File(folder(), "import");
        folder.mkdirs();
        new Thread(() -> {
            int copied = 0;
            for (Uri source : sources) {
                String name = "";
                try (Cursor c = getContentResolver().query(source, new String[] { OpenableColumns.DISPLAY_NAME }, null, null, null)) {
                    if (c != null && c.moveToFirst() && c.getString(0) != null) name = c.getString(0);
                }
                // Only the end of the name matters to the game.
                name = copied + "-" + name.replaceAll("[^A-Za-z0-9._-]", "_");
                try (InputStream in = getContentResolver().openInputStream(source);
                        OutputStream out = new FileOutputStream(new File(folder, name))) {
                    byte[] buffer = new byte[1 << 16];
                    int n;
                    while (in != null && (n = in.read(buffer)) > 0) out.write(buffer, 0, n);
                    copied++;
                } catch (IOException e) {
                    new File(folder, name).delete();
                }
            }
            String done = copied > 0 ? "Ready: press Play, the game adds them." : "These files cannot be read.";
            runOnUiThread(() -> toast(done));
        }).start();
    }

    private void showLicences() {
        String text;
        try (InputStream in = getAssets().open("licenses/NOTICE.txt")) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buffer = new byte[16384];
            int n;
            while ((n = in.read(buffer)) > 0) out.write(buffer, 0, n);
            text = new String(out.toByteArray(), StandardCharsets.UTF_8);
        } catch (IOException e) {
            text = "Licence file missing from the APK.";
        }
        TextView view = new TextView(this);
        view.setText(text);
        view.setTextSize(12);
        view.setTextColor(Color.WHITE);
        view.setTextIsSelectable(true);
        view.setPadding(dp(16), dp(16), dp(16), dp(16));
        ScrollView scroll = new ScrollView(this);
        scroll.addView(view);
        new AlertDialog.Builder(this)
                .setTitle("Licences and credits")
                .setView(scroll)
                .setPositiveButton("Close", null)
                .show();
    }

    private void shareLog() {
        File newest = null;
        File[] files = folder().listFiles();
        if (files != null) {
            for (File f : files) {
                String n = f.getName();
                if (n.startsWith("log_ms_") && n.endsWith(".txt")
                        && (newest == null || f.lastModified() > newest.lastModified())) {
                    newest = f;
                }
            }
        }
        if (newest == null) {
            toast("No log yet.");
            return;
        }
        try (RandomAccessFile file = new RandomAccessFile(newest, "r")) {
            int length = (int) Math.min(file.length(), LOG_LIMIT);
            byte[] data = new byte[length];
            file.seek(file.length() - length);
            file.readFully(data);
            Intent send = new Intent(Intent.ACTION_SEND)
                    .setType("text/plain")
                    .putExtra(Intent.EXTRA_SUBJECT, newest.getName())
                    .putExtra(Intent.EXTRA_TEXT, new String(data, StandardCharsets.UTF_8));
            startActivity(Intent.createChooser(send, "Share last log"));
        } catch (IOException | RuntimeException e) {
            toast("Cannot share the log: " + e.getMessage());
        }
    }

    // ---- Small view helpers ----

    private LinearLayout page() {
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.setGravity(Gravity.CENTER);
        int pad = dp(20);
        column.setPadding(pad, pad, pad, pad);
        ScrollView scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.setFitsSystemWindows(true);
        scroll.setBackgroundColor(Color.rgb(14, 20, 36));
        scroll.addView(column);
        setContentView(scroll);
        return column;
    }

    /** A title over two columns: the screen is always in landscape. */
    private LinearLayout[] halves(String title) {
        LinearLayout page = page();
        text(page, title, 24);
        LinearLayout row = new LinearLayout(this);
        page.addView(row, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT));
        LinearLayout[] halves = new LinearLayout[2];
        for (int k = 0; k < 2; k++) {
            halves[k] = new LinearLayout(this);
            halves[k].setOrientation(LinearLayout.VERTICAL);
            halves[k].setGravity(Gravity.CENTER_HORIZONTAL);
            row.addView(halves[k], new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        }
        return halves;
    }

    private TextView text(LinearLayout page, String value, int size) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(Color.WHITE);
        view.setGravity(Gravity.CENTER);
        view.setPadding(0, dp(8), 0, dp(8));
        view.setMaxWidth(dp(600));
        page.addView(view, wrap());
        return view;
    }

    private Button button(LinearLayout page, String label, Runnable action) {
        Button view = new Button(this);
        view.setText(label);
        view.setAllCaps(false);
        view.setMinWidth(dp(240));
        view.setOnClickListener(v -> action.run());
        page.addView(view, wrap());
        return view;
    }

    private void check(LinearLayout page, String label, String key, boolean fallback) {
        CheckBox box = new CheckBox(this);
        box.setText(label);
        box.setTextColor(Color.WHITE);
        box.setChecked(settings.getBoolean(key, fallback));
        box.setOnCheckedChangeListener((v, on) -> settings.edit().putBoolean(key, on).apply());
        page.addView(box, wrap());
    }

    /** Touch controls opacity, with a sample button that shows the result at once. */
    private void opacity(LinearLayout page) {
        TextView label = text(page, "", 16);
        SeekBar bar = new SeekBar(this);
        bar.setMax(100);
        TextView sample = text(page, "START", 16);
        sample.setPadding(dp(18), dp(8), dp(18), dp(8));
        SeekBar.OnSeekBarChangeListener change = new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar view, int value, boolean fromUser) {
                label.setText("Touch buttons opacity: " + value + " %");
                sample.setTextColor(Math.min(255, 0xDC * value / 50) << 24 | 0xFFFFFF);
                sample.setBackgroundColor(Math.min(255, 0x66 * value / 50) << 24 | 0xFFFFFF);
                if (fromUser) settings.edit().putInt("opacity", value).apply();
            }

            @Override
            public void onStartTrackingTouch(SeekBar view) {
            }

            @Override
            public void onStopTrackingTouch(SeekBar view) {
            }
        };
        bar.setOnSeekBarChangeListener(change);
        page.addView(bar, new LinearLayout.LayoutParams(dp(260), ViewGroup.LayoutParams.WRAP_CONTENT));
        int saved = settings.getInt("opacity", 50);
        bar.setProgress(saved);
        change.onProgressChanged(bar, saved, false);
    }

    private static LinearLayout.LayoutParams wrap() {
        return new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT);
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }

    private void toast(String message) {
        Toast.makeText(this, message, Toast.LENGTH_LONG).show();
    }
}
