package org.openfayth.game;

import android.content.ContentResolver;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.List;

/** Copies the chosen files into the app folder. Static, so it survives screen rotation. */
final class ImportJob extends Thread {
    static final long MIN_DISC_SIZE = 3_000_000_000L;
    private static final long SPARE = 64L << 20;

    static ImportJob current;

    private final ContentResolver resolver;
    private final File folder;
    private final List<Uri> sources;
    private final boolean disc;

    volatile long done, total;
    volatile String name = "";
    volatile String error;
    volatile boolean finished, cancelled;

    private ImportJob(Context context, List<Uri> sources, boolean disc) {
        this.resolver = context.getApplicationContext().getContentResolver();
        this.folder = Storage.folder(context.getApplicationContext());
        this.sources = sources;
        this.disc = disc;
    }

    static boolean running() {
        return current != null && !current.finished;
    }

    static void begin(Context context, List<Uri> sources, boolean disc) {
        if (running() || Storage.folder(context) == null) return;
        current = new ImportJob(context, sources, disc);
        current.start();
    }

    static boolean isExtraName(String name) {
        return name.matches("language-[A-Za-z0-9_.-]+\\.bin")
                || name.equals("japanese-voices.bin") || name.equals("voix-japonais.bin");
    }

    @Override
    public void run() {
        try {
            for (Uri source : sources) copy(source);
        } catch (IOException | RuntimeException e) {
            error = cancelled ? "Copy cancelled." : e.getMessage() != null ? e.getMessage() : e.toString();
        } finally {
            finished = true;
        }
    }

    private void copy(Uri source) throws IOException {
        String display = "";
        long size = -1;
        try (Cursor c = resolver.query(source, null, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int n = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                int s = c.getColumnIndex(OpenableColumns.SIZE);
                if (n >= 0 && c.getString(n) != null) display = c.getString(n);
                if (s >= 0 && !c.isNull(s)) size = c.getLong(s);
            }
        }
        String target = disc ? "FFX.iso" : display;
        if (!disc && !isExtraName(display)) {
            throw new IOException("\"" + display + "\" is not a language-*.bin or Japanese voices file.");
        }
        // Voice packs made with an earlier name are accepted too.
        if (!disc && display.equals("voix-japonais.bin")) target = "japanese-voices.bin";
        if (disc) {
            if (size >= 0 && size <= MIN_DISC_SIZE) {
                throw new IOException("This file is too small to be the game disc image.");
            }
            checkDiscSignature(source);
        }
        name = target;
        done = 0;
        total = Math.max(size, 0);

        File part = new File(folder, target + ".part");
        part.delete();
        long free = folder.getUsableSpace();
        if (size >= 0 && free < size + SPARE) {
            throw new IOException("Not enough free space: " + gigabytes(size + SPARE) + " needed, "
                    + gigabytes(free) + " available.");
        }
        boolean complete = false;
        try {
            try (InputStream in = open(source); FileOutputStream out = new FileOutputStream(part)) {
                byte[] buffer = new byte[1 << 20];
                int n;
                while ((n = in.read(buffer)) > 0) {
                    if (cancelled) throw new IOException("Copy cancelled.");
                    out.write(buffer, 0, n);
                    done += n;
                }
                out.getFD().sync();
            }
            if (size >= 0 && done != size) throw new IOException("The copy is incomplete.");
            if (disc && done <= MIN_DISC_SIZE) {
                throw new IOException("This file is too small to be the game disc image.");
            }
            if (!part.renameTo(new File(folder, target))) throw new IOException("Cannot rename the copy.");
            complete = true;
        } finally {
            if (!complete) part.delete();
        }
    }

    private InputStream open(Uri source) throws IOException {
        InputStream in = resolver.openInputStream(source);
        if (in == null) throw new IOException("Cannot open the chosen file.");
        return in;
    }

    /** An ISO 9660 image has "CD001" at offset 0x8001. */
    private void checkDiscSignature(Uri source) throws IOException {
        try (InputStream in = open(source)) {
            byte[] head = new byte[0x8006];
            int have = 0;
            while (have < head.length) {
                int n = in.read(head, have, head.length - have);
                if (n < 0) break;
                have += n;
            }
            if (have < head.length || !new String(head, 0x8001, 5, "US-ASCII").equals("CD001")) {
                throw new IOException("This is not a disc image (.iso).");
            }
        }
    }

    static String gigabytes(long bytes) {
        return String.format(java.util.Locale.US, "%.1f GB", bytes / 1e9);
    }
}
