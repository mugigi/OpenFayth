package org.openfayth.game;

import android.app.AlertDialog;
import android.content.Context;
import android.hardware.input.InputManager;
import android.os.Build;
import android.os.Bundle;
import android.system.ErrnoException;
import android.system.Os;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

import org.libsdl.app.SDLActivity;

import java.io.File;

/** Runs the native game in its own ":game" process. */
public class GameActivity extends SDLActivity implements InputManager.InputDeviceListener {
    static final String EXTRA_VULKAN = "vulkan";
    static final String EXTRA_HAPTICS = "haptics";
    static final String EXTRA_OPACITY = "opacity";
    static final String EXTRA_SNAPSHOT = "snapshot";

    private TouchControls controls;

    @Override
    protected String[] getLibraries() {
        return new String[] {"SDL2", "main"};
    }

    /** The engine of an update, loaded instead of the one of the APK. */
    private File newerEngine;

    @Override
    public void loadLibraries() {
        newerEngine = Engine.toLoad(this);
        if (newerEngine != null) {
            org.libsdl.app.SDL.loadLibrary("SDL2", this);
            try {
                System.load(newerEngine.getAbsolutePath());
                return;
            } catch (UnsatisfiedLinkError e) {
                android.util.Log.e("OpenFayth", "update refused by the system", e);
                Engine.forget(this);
                newerEngine = null;
            }
        }
        super.loadLibraries();
    }

    @Override
    protected String getMainSharedObject() {
        return newerEngine != null ? newerEngine.getAbsolutePath() : super.getMainSharedObject();
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        setEnvironment();   // before SDL and the game read it
        super.onCreate(savedInstanceState);
        if (mBrokenLibraries) return;

        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        if (Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams params = getWindow().getAttributes();
            params.layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            getWindow().setAttributes(params);
        }
        clearBars();
        immersive();
        keepClearOfBars();
        // The AYN Odin 2 Portal shows its bar again while the game starts, then keeps a black strip in its place.
        // Cause and remedy first found by ZeldaWWHDRecomp (#212) and spirit-tracks-recomp (#57).
        for (int delay : new int[] {500, 1500}) getWindow().getDecorView().postDelayed(this::immersive, delay);
        for (int delay : new int[] {2500, 4500, 7500}) getWindow().getDecorView().postDelayed(this::freeCoveredScreen, delay);

        // Ten seconds without a crash: the update is good.
        if (newerEngine != null) getWindow().getDecorView().postDelayed(() -> Engine.works(this), 10_000);

        controls = new TouchControls(this, getIntent().getBooleanExtra(EXTRA_HAPTICS, true),
                getIntent().getIntExtra(EXTRA_OPACITY, 50));
        mLayout.addView(controls, new ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        ((InputManager) getSystemService(Context.INPUT_SERVICE)).registerInputDeviceListener(this, null);
        // Leave SDL a moment to start before plugging the virtual gamepad in.
        controls.postDelayed(() -> {
            if (hasPhysicalGamepad()) controls.conceal();
            else controls.reveal();
        }, 800);
    }

    private void setEnvironment() {
        File files = Storage.folder(this);
        // The card was just removed: the game then says that its disc image is missing.
        if (files == null) files = getExternalFilesDir(null);
        try {
            String data = files.getAbsolutePath();
            // Relative paths used by the game (logs, shaders, snapshots) belong in the app folder, not "/".
            // libmain changes into FFX_DATA_DIR before starting the game.
            Os.setenv("FFX_ISO", new File(files, "FFX.iso").getAbsolutePath(), true);
            Os.setenv("HOME", data, true);
            Os.setenv("FFX_DATA_DIR", data, true);
            Os.setenv("FFX_SETTINGS", new File(files, "settings.txt").getAbsolutePath(), true);
            Os.setenv("FFX_MC_DIR", new File(files, "memcard0").getAbsolutePath(), true);
            Os.setenv("FFX_STATES", new File(files, "states").getAbsolutePath(), true);
            Os.setenv("FFX_WITHOUT_LAUNCHER", "1", true);
            Os.setenv("FFX_KEEP_LOGS", SetupActivity.keepLogs(this) ? "1" : "0", true);
            Os.setenv("FFX_PLAY_QUIT_PAD", "1", true);
            // Otherwise SDL asks Android for a window with its bars, and some devices keep their room.
            Os.setenv("FFX_PLAY_FULLSCREEN", "1", true);
            if (getIntent().getBooleanExtra(EXTRA_VULKAN, false)) Os.unsetenv("FFX_GLES");
            else Os.setenv("FFX_GLES", "1", true);
            String snapshot = getIntent().getStringExtra(EXTRA_SNAPSHOT);
            if (snapshot != null) Os.setenv("FFX_SNAPSHOT_LOAD", snapshot, true);
            else Os.unsetenv("FFX_SNAPSHOT_LOAD");
            // The game looks for desktop SDL names by default; Android ships libSDL2.so.
            Os.setenv("FFX_PLAY_SDL", "libSDL2.so", true);
            // SDL hints, read from the environment: no accelerometer joystick, landscape only.
            Os.setenv("SDL_ACCELEROMETER_AS_JOYSTICK", "0", true);
            Os.setenv("SDL_IOS_ORIENTATIONS", "LandscapeLeft LandscapeRight", true);
        } catch (ErrnoException e) {
            throw new IllegalStateException("Cannot set the game environment", e);
        }
    }

    /** The game draws on the whole screen, behind the bars too: one that stays has no background of its own. */
    @SuppressWarnings("deprecation")
    private void clearBars() {
        android.view.Window window = getWindow();
        window.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
        window.setStatusBarColor(android.graphics.Color.TRANSPARENT);
        window.setNavigationBarColor(android.graphics.Color.TRANSPARENT);
        if (Build.VERSION.SDK_INT >= 29) {
            window.setStatusBarContrastEnforced(false);
            window.setNavigationBarContrastEnforced(false);
        }
        if (Build.VERSION.SDK_INT >= 30) window.setDecorFitsSystemWindows(false);
    }

    /** If a bar still takes a part of the screen, shows it and hides it again: then the system gives the room back. */
    private void freeCoveredScreen() {
        if (Build.VERSION.SDK_INT < 30 || isFinishing() || !hasWindowFocus() || isInMultiWindowMode()) return;
        View decor = getWindow().getDecorView();
        android.util.DisplayMetrics screen = new android.util.DisplayMetrics();
        getWindowManager().getDefaultDisplay().getRealMetrics(screen);
        WindowInsets insets = decor.getRootWindowInsets();
        boolean covered = decor.getHeight() < screen.heightPixels || mSurface.getHeight() < screen.heightPixels
                || insets != null && insets.isVisible(WindowInsets.Type.navigationBars());
        WindowInsetsController bars = getWindow().getInsetsController();
        if (!covered || bars == null) return;
        android.util.Log.i("OpenFayth", "screen covered: window " + decor.getHeight() + ", surface " + mSurface.getHeight()
                + ", screen " + screen.heightPixels);
        bars.show(WindowInsets.Type.systemBars());
        decor.postDelayed(this::immersive, 150);
    }

    private void immersive() {
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        if (Build.VERSION.SDK_INT >= 30) {
            WindowInsetsController bars = getWindow().getInsetsController();
            if (bars == null) return;
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        }
    }

    /** Some handhelds keep their navigation bar on screen: the game then uses the room left, instead of being cut by the bar. */
    private void keepClearOfBars() {
        if (Build.VERSION.SDK_INT < 30) return;
        mLayout.setOnApplyWindowInsetsListener((view, insets) -> {
            // Zero for the bars that are hidden, or shown for a moment by a swipe.
            android.graphics.Insets room = insets.getInsets(WindowInsets.Type.systemBars());
            view.setPadding(room.left, room.top, room.right, room.bottom);
            return insets;
        });
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            immersive();
            // After a dialog, the bar can come back a little later.
            getWindow().getDecorView().postDelayed(this::immersive, 500);
        }
        else if (controls != null) controls.releaseAll();
    }

    @Override
    public void onSystemUiVisibilityChange(int visibility) {
        // SDL may leave full screen when it creates its window: go back.
        if ((visibility & View.SYSTEM_UI_FLAG_FULLSCREEN) == 0) {
            getWindow().getDecorView().postDelayed(this::immersive, 500);
        }
    }

    private static boolean isGamepad(InputDevice device) {
        if (device == null || device.isVirtual()) return false;
        int sources = device.getSources();
        boolean pad = (sources & InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD
                || (sources & InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK;
        return pad && device.hasKeys(KeyEvent.KEYCODE_BUTTON_A)[0];
    }

    private static boolean hasPhysicalGamepad() {
        for (int id : InputDevice.getDeviceIds()) {
            if (isGamepad(InputDevice.getDevice(id))) return true;
        }
        return false;
    }

    private void physicalGamepadUsed(InputDevice device) {
        if (controls != null && isGamepad(device)) controls.conceal();
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (mBrokenLibraries) return super.dispatchKeyEvent(event);
        if (event.getKeyCode() == KeyEvent.KEYCODE_BACK && !isGamepad(event.getDevice())) {
            // Never leave the game by accident.
            if (event.getAction() == KeyEvent.ACTION_UP) confirmQuit();
            return true;
        }
        if (event.getAction() == KeyEvent.ACTION_DOWN) physicalGamepadUsed(event.getDevice());
        return super.dispatchKeyEvent(event);
    }

    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        if (event.getDevice() != null
                && (event.getSource() & InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK) {
            for (InputDevice.MotionRange range : event.getDevice().getMotionRanges()) {
                if (Math.abs(event.getAxisValue(range.getAxis())) > 0.5f
                        && range.getMin() < 0f) {
                    physicalGamepadUsed(event.getDevice());
                    break;
                }
            }
        }
        return super.dispatchGenericMotionEvent(event);
    }

    private void confirmQuit() {
        new AlertDialog.Builder(this)
                .setMessage("Quit the game? Unsaved progress will be lost.")
                .setPositiveButton("Quit", (dialog, which) -> {
                    Engine.works(this);   // closed by the player, not by a crash
                    finish();
                })
                .setNegativeButton("Keep playing", null)
                .show();
    }

    @Override
    public void onInputDeviceAdded(int deviceId) {
        physicalGamepadUsed(InputDevice.getDevice(deviceId));
    }

    @Override
    public void onInputDeviceRemoved(int deviceId) {
        if (controls != null && !hasPhysicalGamepad()) controls.reveal();
    }

    @Override
    public void onInputDeviceChanged(int deviceId) {
    }

    @Override
    protected void onPause() {
        if (controls != null) controls.releaseAll();
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        ((InputManager) getSystemService(Context.INPUT_SERVICE)).unregisterInputDeviceListener(this);
        super.onDestroy();
        // The native code is not meant to run twice in one process.
        System.exit(0);
    }
}
