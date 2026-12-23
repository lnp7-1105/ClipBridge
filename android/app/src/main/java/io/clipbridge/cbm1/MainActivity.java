package io.clipbridge.cbm1;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.content.Context;
import android.graphics.Typeface;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.PersistableBundle;
import android.os.SystemClock;
import android.text.InputFilter;
import android.text.InputType;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import java.net.URI;
import java.util.List;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;

public final class MainActivity extends Activity {
    private static final String SENSITIVE = "android.content.extra.IS_SENSITIVE";
    private static final String CLIP_LABEL = "剪桥";
    private static final Protocol.Clock CLOCK = new Protocol.Clock() {
        @Override public long seconds() { return System.currentTimeMillis() / 1000; }
        @Override public long elapsedMillis() { return SystemClock.elapsedRealtime(); }
    };

    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private volatile boolean resumed;
    private volatile long generation;
    private boolean busy;
    private boolean paired;
    private boolean storeFailed;
    private boolean destroyed;
    private String interruptedMessage;
    private PairStore store;
    private OfflineSpake spake;
    private ClipboardManager clipboard;
    private EditText origin;
    private EditText code;
    private TextView state;
    private Button pairButton;
    private Button exchangeButton;
    private Button historyButton;
    private Button forgetButton;
    private Button cancelButton;
    private LinearLayout items;
    private ScrollView scroll;
    private LinearLayout root;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        store = new PairStore(this);
        clipboard = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);

        scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        final int padding = Math.round(20 * getResources().getDisplayMetrics().density);
        root.setPadding(padding, padding, padding, padding);
        root.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        root.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
        root.setSaveFromParentEnabled(false);
        scroll.addView(root);
        scroll.setOnApplyWindowInsetsListener((v, insets) -> {
            v.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                    insets.getSystemWindowInsetRight(), insets.getSystemWindowInsetBottom());
            return insets;
        });
        setContentView(scroll);

        TextView title = text("剪桥 Android 实验", 25);
        title.setTypeface(null, Typeface.BOLD);
        root.addView(title);
        root.addView(text("在电脑上添加手机并等待核准，再输入 HTTPS origin 和六位码。"
                + "两部获授权的手机都可能交换到电脑当前的剪贴板。历史权限由电脑控制。", 16));
        origin = editor("HTTPS origin（含可选端口）",
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI
                | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS, 512);
        code = editor("六位码", InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_VARIATION_PASSWORD, 6);
        code.setImeOptions(android.view.inputmethod.EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING);
        pairButton = button(root, "开始配对", this::pair);
        exchangeButton = button(root, "交换当前剪贴板", this::exchange);
        historyButton = button(root, "读取历史列表", this::history);
        forgetButton = button(root, "忘记本机配对", this::confirmForget);
        cancelButton = button(root, "取消本次操作", this::cancel);
        state = text("正在检查本机配对…", 16);
        state.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        root.addView(state);
        items = new LinearLayout(this);
        items.setOrientation(LinearLayout.VERTICAL);
        root.addView(items);
        updateControls();
    }

    @Override
    protected void onResume() {
        super.onResume();
        resumed = true;
        if (!busy) refresh();
    }

    @Override
    protected void onPause() {
        resumed = false;
        generation++;
        if (spake != null) spake.close();
        code.setText("");
        items.removeAllViews();
        if (busy) {
            interruptedMessage = "已离开前台。若已提交操作，请在电脑核对结果。";
            state.setText(interruptedMessage);
        }
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        destroyed = true;
        worker.shutdownNow();
        super.onDestroy();
    }

    private void refresh() {
        launch("正在检查本机配对…", guard -> {
            Wire.Pairing record = store.load();
            boolean exists = record != null;
            if (record != null) record.clear();
            return () -> {
                paired = exists;
                storeFailed = false;
                state.setText(interruptedMessage != null ? interruptedMessage
                        : exists ? "已配对。仅在当前页面手动操作。" : "还未配对。");
                interruptedMessage = null;
            };
        }, error -> {
            paired = false;
            storeFailed = true;
            state.setText(error);
        });
    }

    private void pair() {
        final URI address;
        final String digits = code.getText().toString();
        try {
            address = Relay.origin(origin.getText().toString().trim());
            if (!Wire.CODE.matcher(digits).matches()) throw new Problem("请输入完整六位码，保留开头的零。");
        } catch (Problem e) {
            state.setText(e.message);
            return;
        }
        code.setText("");
        ((InputMethodManager) getSystemService(INPUT_METHOD_SERVICE))
                .hideSoftInputFromWindow(code.getWindowToken(), 0);
        launch("正在核对数字配对…", guard -> {
            OfflineSpake local = new OfflineSpake(this, guard);
            onMain(guard, () -> { spake = local; return null; });
            Protocol.pair(address, digits, Relay.connect(address, guard), local,
                    record -> store.save(record, guard), CLOCK, guard);
            return () -> {
                paired = true;
                state.setText("配对已确认并保存。");
                origin.setText("");
            };
        });
    }

    private void exchange() {
        items.removeAllViews();
        launch("正在交换。请让剪桥保持前台。", guard -> {
            withPair(guard, (record, endpoint) -> {
                Protocol.exchange(record, endpoint, new Protocol.Clipboard() {
                    @Override public Protocol.Snapshot read() throws Problem {
                        return onMain(guard, MainActivity.this::readClipboard);
                    }
                    @Override public void unchanged(Protocol.Snapshot original) throws Problem {
                        onMain(guard, () -> { requireUnchanged(original); return null; });
                    }
                    @Override public void replace(Protocol.Snapshot original, String text) throws Problem {
                        onMain(guard, () -> {
                            requireUnchanged(original);
                            writeClipboard(text);
                            return null;
                        });
                    }
                }, CLOCK, guard);
                return null;
            });
            return () -> state.setText("交换成功。两端回执与手机写入均已核对。");
        });
    }

    private void history() {
        items.removeAllViews();
        launch("正在验证历史预览…", guard -> {
            List<Protocol.HistoryItem> rows = withPair(guard,
                    (record, endpoint) -> Protocol.list(record, endpoint, CLOCK, guard));
            return () -> {
                state.setText(rows.isEmpty() ? "没有可读取的历史。" : "选择一条历史以读取正文。");
                for (Protocol.HistoryItem row : rows) {
                    button(items, row.preview(), () -> historyBody(row));
                }
            };
        });
    }

    private void historyBody(Protocol.HistoryItem row) {
        items.removeAllViews();
        launch("正在验证历史正文…", guard -> {
            String content = withPair(guard,
                    (record, endpoint) -> Protocol.body(record, endpoint, row, CLOCK, guard));
            return () -> {
                state.setText("历史正文已验证。");
                button(items, "复制这条正文", () -> {
                    try {
                        writeClipboard(content);
                        state.setText("已复制并核对剪贴板。");
                    } catch (Problem e) {
                        state.setText(e.message);
                    }
                });
                items.addView(text(content, 16));
            };
        });
    }

    private void confirmForget() {
        if (busy) return;
        items.removeAllViews();
        state.setText("此操作清除本机记录。请先在电脑上撤销 Android 对应的新增槽。");
        button(items, "确认清除本机记录", () -> {
            items.removeAllViews();
            launch("正在清除本机记录…", guard -> {
                guard.check();
                store.forget();
                return () -> {
                    paired = false;
                    storeFailed = false;
                    state.setText("本机记录已清除。电脑上的撤销状态请在电脑确认。");
                };
            });
        });
    }

    private Protocol.Snapshot readClipboard() throws Problem {
        requireFocus();
        try {
            ClipData data = clipboard.getPrimaryClip();
            if (data == null || data.getItemCount() != 1) throw invalidClip();
            ClipDescription description = data.getDescription();
            ClipData.Item item = data.getItemAt(0);
            if (description.getMimeTypeCount() != 1
                    || !ClipDescription.MIMETYPE_TEXT_PLAIN.equals(description.getMimeType(0))
                    || item.getText() == null || item.getHtmlText() != null || item.getIntent() != null
                    || item.getUri() != null) {
                throw invalidClip();
            }
            PersistableBundle extra = description.getExtras();
            String label = description.getLabel() == null ? "" : description.getLabel().toString();
            return new Protocol.Snapshot(item.getText().toString(), description.getTimestamp(), label,
                    extra != null && extra.getBoolean(SENSITIVE));
        } catch (RuntimeException e) {
            throw new Problem("系统未允许读取剪贴板。");
        }
    }

    private static Problem invalidClip() {
        return new Problem("请先复制一项纯文本。");
    }

    private void requireUnchanged(Protocol.Snapshot original) throws Problem {
        if (!original.equals(readClipboard())) throw new Problem("手机剪贴板已变化，已停止交换。");
    }

    private void writeClipboard(String text) throws Problem {
        requireFocus();
        try {
            ClipData data = ClipData.newPlainText(CLIP_LABEL, text);
            PersistableBundle extra = new PersistableBundle();
            extra.putBoolean(SENSITIVE, true);
            data.getDescription().setExtras(extra);
            clipboard.setPrimaryClip(data);
            Protocol.Snapshot checked = readClipboard();
            if (!checked.text().equals(text) || !checked.label().equals(CLIP_LABEL) || !checked.sensitive()) {
                throw new Problem("系统剪贴板回读不一致，请手动核对。");
            }
        } catch (RuntimeException e) {
            throw new Problem("无法确认手机剪贴板已写入。");
        }
    }

    private void requireFocus() throws Problem {
        if (!resumed || !hasWindowFocus()) throw new Problem("请让剪桥保持在前台。");
    }

    private void cancel() {
        generation++;
        if (spake != null) spake.close();
        interruptedMessage = "已请求取消。若已经提交，请在电脑核对结果。";
        state.setText(interruptedMessage);
        cancelButton.setEnabled(false);
    }

    @FunctionalInterface private interface Work { Runnable run(Relay.Guard guard) throws Problem; }
    @FunctionalInterface private interface Failure { void show(String message); }
    @FunctionalInterface private interface Local<T> { T run() throws Problem; }
    @FunctionalInterface private interface Paired<T> {
        T run(Wire.Pairing record, Relay.Endpoint endpoint) throws Problem;
    }

    private <T> T withPair(Relay.Guard guard, Paired<T> action) throws Problem {
        guard.check();
        Wire.Pairing record = store.load();
        if (record == null) throw new Problem("请先完成配对。");
        try {
            return action.run(record, Relay.connect(record.origin, guard));
        } finally {
            record.clear();
        }
    }

    private <T> T onMain(Relay.Guard guard, Local<T> action) throws Problem {
        FutureTask<T> task = new FutureTask<>(() -> {
            guard.check();
            return action.run();
        });
        main.post(task);
        try {
            return task.get(2, TimeUnit.SECONDS);
        } catch (ExecutionException e) {
            if (e.getCause() instanceof Problem p) throw p;
            throw new Problem("无法访问前台界面。");
        } catch (TimeoutException e) {
            throw new Problem("前台界面暂未响应。");
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new Problem("操作已取消。");
        } finally {
            task.cancel(false);
        }
    }

    private void launch(String progress, Work action) {
        launch(progress, action, state::setText);
    }

    private void launch(String progress, Work action, Failure failure) {
        if (busy || !resumed) return;
        busy = true;
        final long token = ++generation;
        state.setText(progress);
        updateControls();
        Relay.Guard active = () -> {
            if (!resumed || generation != token || Thread.currentThread().isInterrupted()) {
                throw new Problem("操作已取消。");
            }
        };
        worker.execute(() -> {
            Runnable ui;
            try {
                active.check();
                ui = action.run(active);
            } catch (Problem e) {
                ui = () -> failure.show(e.message);
            } catch (RuntimeException e) {
                ui = () -> failure.show("本机操作失败。若已提交请求，请在电脑核对结果。");
            }
            final Runnable result = ui;
            main.post(() -> {
                if (destroyed) return;
                busy = false;
                if (spake != null) {
                    spake.close();
                    spake = null;
                }
                if (token == generation && resumed) result.run();
                else if (resumed) refresh();
                updateControls();
            });
        });
    }

    private void updateControls() {
        origin.setEnabled(!busy && !paired && !storeFailed);
        code.setEnabled(!busy && !paired && !storeFailed);
        pairButton.setEnabled(!busy && !paired && !storeFailed);
        exchangeButton.setEnabled(!busy && paired);
        historyButton.setEnabled(!busy && paired);
        forgetButton.setEnabled(!busy && (paired || storeFailed));
        cancelButton.setEnabled(busy);
        cancelButton.setVisibility(busy ? View.VISIBLE : View.GONE);
    }

    private TextView text(String value, int size) {
        TextView view = new TextView(this);
        view.setTextSize(size);
        view.setText(value);
        view.setSaveEnabled(false);
        return view;
    }

    private EditText editor(String hint, int inputType, int max) {
        EditText field = new EditText(this);
        field.setSingleLine(true);
        field.setInputType(inputType);
        field.setHint(hint);
        field.setSaveEnabled(false);
        field.setFilters(new InputFilter[]{new InputFilter.LengthFilter(max)});
        root.addView(field);
        return field;
    }

    private Button button(LinearLayout parent, String label, Runnable onClick) {
        Button button = new Button(this);
        button.setText(label);
        button.setAllCaps(false);
        button.setSaveEnabled(false);
        button.setOnClickListener(view -> { if (!busy || view == cancelButton) onClick.run(); });
        parent.addView(button);
        return button;
    }
}
