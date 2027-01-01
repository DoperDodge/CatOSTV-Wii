package catostv;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.ActivityThread;
import android.app.UiAutomation;
import android.app.UiAutomationConnection;
import android.content.Context;
import android.content.pm.PackageManager;
import android.graphics.Rect;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Display;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * The Wii hands inside Android.
 *
 * <p>TV apps are made for a remote: an arrow moves the focus, OK presses what has it. Many of their
 * cards and buttons don't know a finger or a mouse at all. This looks at the app in front the way a
 * screen reader does, tells CatosTV what lies under each hand, and gives it the focus when A is
 * pressed there; CatosTV then presses OK. Everything else (websites, games, apps for a phone) gets
 * a real finger from CatosTV.
 *
 * <p>It is started by CatosTV while a hand is used in Android
 * (/usr/local/lib/catostv/android-hand), as the user "shell", and ends with its input. It knows
 * places and nothing else: no text of an app is read, kept or passed on.
 *
 * <p>In, a line each; places are shares of the screen (0 to 1), N is the number of the hand:
 *
 * <pre>
 *   at N X Y    the hand points there
 *   off N       it is gone
 *   aim N X Y   A was pressed there: give the focus to what is there
 *   click N     press that (after "aimed N click")
 *   hold N X Y X2 Y2   A is held down at X Y, and the hand has moved on: take hold of the list
 *   drag N X Y  it is here now (after "held N list")
 *   drop N      A is let go of
 * </pre>
 *
 * Out:
 *
 * <pre>
 *   ready
 *   spot N LEFT TOP RIGHT BOTTOM   what the hand is on
 *   spot N          nothing to press
 *   spot N finger   nothing that this has to help with: use a finger
 *   aimed N ok      it has the focus: press OK
 *   aimed N click   it takes no focus: say "click"
 *   aimed N touch   nothing: use a finger
 *   held N list     the list moves with the hand
 *   held N finger   there is none: use a finger
 * </pre>
 */
public final class Hand implements UiAutomation.OnAccessibilityEventListener {
    /** The app in front is not looked at more often than this (milliseconds). */
    private static final long EVERY = 250;

    /** An app with more than this is not gone through to its end. */
    private static final int MOST = 1500;

    /** What fills more of the screen than this is the page and no button. */
    private static final double PAGE = 0.7;

    /** Something to press in something to press of nearly its size is the same thing. */
    private static final double SAME = 0.75;

    /** A list goes on to the next thing once the hand has moved by this much of one. */
    private static final double FOLLOWS = 0.6;

    /** A list that hasn't moved so long after it was asked to (milliseconds) won't, and how often. */
    private static final long PATIENCE = 120;

    private static final int TRIES = 12;

    /** What a list of Android TV's toolkit says it is. */
    private static final String LIST = "android.widget.GridView";

    private static final int EVENTS =
            AccessibilityEvent.TYPE_WINDOWS_CHANGED
                    | AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED
                    | AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED
                    | AccessibilityEvent.TYPE_VIEW_SCROLLED
                    | AccessibilityEvent.TYPE_VIEW_FOCUSED;

    /** Something to press. */
    private static final class Spot {
        final AccessibilityNodeInfo node;
        final Rect at;

        /** It wants a finger: a web page, a slider. */
        final boolean finger;

        Spot(AccessibilityNodeInfo node, Rect at, boolean finger) {
            this.node = node;
            this.at = at;
            this.finger = finger;
        }
    }

    /** A window, and what there is to press in it in the order it is painted. */
    private static final class Window {
        final Rect at = new Rect();
        final List<Spot> spots = new ArrayList<>();
        AccessibilityNodeInfo root;

        /** Everything in it is made for a finger. */
        boolean finger;
    }

    /** A list that a hand has hold of. It moves from one thing in it to the next. */
    private static final class Grip {
        final AccessibilityNodeInfo list;
        final boolean across;

        /** Where the hand was, as far as the list has come along (pixels). */
        float at;

        /** From one thing to the next. */
        final int step;

        /** It was asked to move and has not yet, or it has before. */
        boolean waits;
        boolean moves;

        Grip(AccessibilityNodeInfo list, boolean across, float at, int step) {
            this.list = list;
            this.across = across;
            this.at = at;
            this.step = step;
        }
    }

    private final UiAutomation ui;
    private final PackageManager packages;
    private final Handler handler;
    private final Rect screen;

    /** The topmost first. */
    private List<Window> windows = new ArrayList<>();

    /** Something changed since they were looked at, which was then. */
    private boolean stale = true;

    private long looked;
    private boolean waiting;

    private final Map<Integer, float[]> hands = new HashMap<>();
    private final Map<Integer, String> told = new HashMap<>();
    private final Map<Integer, AccessibilityNodeInfo> aims = new HashMap<>();
    private final Map<Integer, Grip> grips = new HashMap<>();

    /** Packages, and whether they are made for a finger. */
    private final Map<String, Boolean> forFingers = new HashMap<>();

    public static void main(String[] args) throws Exception {
        Looper.prepareMainLooper();
        // (Its own class is not public.)
        Context context = ActivityThread.systemMain().getSystemContext();
        PackageManager packages = context.getPackageManager();
        HandlerThread events = new HandlerThread("events");
        events.start();
        UiAutomation ui = new UiAutomation(events.getLooper(), new UiAutomationConnection());
        ui.connect(UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        AccessibilityServiceInfo info = ui.getServiceInfo();
        info.eventTypes = EVENTS;
        info.notificationTimeout = 50;
        info.flags |= AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS;
        ui.setServiceInfo(info);

        Hand hand = new Hand(ui, packages);
        ui.setOnAccessibilityEventListener(hand);
        Thread reader = new Thread(() -> read(hand), "input");
        reader.setDaemon(true);
        reader.start();
        say("ready");
        Looper.loop();
    }

    private static void read(Hand hand) {
        try {
            BufferedReader in = new BufferedReader(new InputStreamReader(System.in));
            for (String line = in.readLine(); line != null; line = in.readLine()) {
                String[] words = line.trim().split(" +");
                hand.handler.post(() -> hand.heard(words));
            }
        } catch (IOException e) {
            // The same as its end.
        }
        hand.handler.post(
                () -> {
                    hand.ui.disconnect();
                    System.exit(0);
                });
    }

    private static void say(String line) {
        System.out.println(line);
        System.out.flush();
    }

    private Hand(UiAutomation ui, PackageManager packages) {
        this.ui = ui;
        this.packages = packages;
        handler = new Handler(Looper.getMainLooper());
        screen = new Rect();
        Display display = android.hardware.display.DisplayManagerGlobal.getInstance().getRealDisplay(0);
        android.graphics.Point size = new android.graphics.Point();
        display.getRealSize(size);
        screen.set(0, 0, size.x, size.y);
    }

    @Override
    public void onAccessibilityEvent(AccessibilityEvent event) {
        handler.post(
                () -> {
                    stale = true;
                    look();
                });
    }

    private void heard(String[] words) {
        try {
            int n = Integer.parseInt(words[1]);
            switch (words[0]) {
                case "at":
                    hands.put(n, place(words));
                    look();
                    break;
                case "off":
                    hands.remove(n);
                    told.remove(n);
                    aims.remove(n);
                    grips.remove(n);
                    break;
                case "aim":
                    hands.put(n, place(words));
                    say("aimed " + n + " " + aim(n));
                    break;
                case "click":
                    AccessibilityNodeInfo node = aims.remove(n);
                    if (node != null) {
                        node.performAction(AccessibilityNodeInfo.ACTION_CLICK);
                    }
                    break;
                case "hold":
                    hands.put(n, place(words));
                    say("held " + n + (hold(n, place(words, 4)) ? " list" : " finger"));
                    break;
                case "drag":
                    hands.put(n, place(words));
                    drag(n);
                    break;
                case "drop":
                    grips.remove(n);
                    look();
                    break;
                default:
            }
        } catch (RuntimeException e) {
            // A line that is none, or an app that went away meanwhile.
            System.err.println("hand: " + e);
        }
    }

    private float[] place(String[] words) {
        return place(words, 2);
    }

    private float[] place(String[] words, int from) {
        return new float[] {
            Float.parseFloat(words[from]) * screen.width(),
            Float.parseFloat(words[from + 1]) * screen.height()
        };
    }

    /** Say what the hands are on, if that is not what was said last. */
    private void look() {
        if (hands.isEmpty()) {
            return;
        }
        long next = looked + EVERY - SystemClock.uptimeMillis();
        if (stale && next <= 0) {
            gather();
        } else if (stale && !waiting) {
            waiting = true;
            handler.postDelayed(
                    () -> {
                        waiting = false;
                        look();
                    },
                    next);
        }
        for (Map.Entry<Integer, float[]> hand : hands.entrySet()) {
            Window window = window(hand.getValue());
            Spot spot = under(window, hand.getValue());
            String words = "spot " + hand.getKey();
            if (window == null || window.finger || spot != null && spot.finger) {
                words += " finger";
            } else if (spot != null) {
                words += share(spot.at.left, screen.width()) + share(spot.at.top, screen.height());
                words += share(spot.at.right, screen.width()) + share(spot.at.bottom, screen.height());
            }
            if (!words.equals(told.put(hand.getKey(), words))) {
                say(words);
            }
        }
    }

    private static String share(int part, int whole) {
        return " " + Math.round(part * 10000.0 / whole) / 10000.0;
    }

    private static boolean contains(Rect r, float[] hand) {
        return r.contains(Math.round(hand[0]), Math.round(hand[1]));
    }

    /** The window a hand is on. */
    private Window window(float[] hand) {
        for (Window window : windows) {
            if (contains(window.at, hand)) {
                return window;
            }
        }
        return null;
    }

    /** What a hand is on there. */
    private static Spot under(Window window, float[] hand) {
        for (int i = window == null ? -1 : window.spots.size() - 1; i >= 0; i--) {
            if (contains(window.spots.get(i).at, hand)) {
                return window.spots.get(i);
            }
        }
        return null;
    }

    /** Look at the app in front. */
    private void gather() {
        stale = false;
        List<Window> found = new ArrayList<>();
        for (AccessibilityWindowInfo info : ui.getWindows()) {
            Window window = new Window();
            info.getBoundsInScreen(window.at);
            window.root = info.getRoot();
            window.finger = window.root == null || forFingers(window.root.getPackageName());
            if (!window.finger) {
                walk(window.root, null, window.spots, new HashSet<>());
            }
            found.add(window);
        }
        windows = found;
        looked = SystemClock.uptimeMillis();
    }

    /** All there is to press in `node`; `outer` is what it lies in. */
    private void walk(AccessibilityNodeInfo node, Spot outer, List<Spot> spots, Set<Object> seen) {
        if (!node.isVisibleToUser() || seen.size() >= MOST || !seen.add(node)) {
            return;
        }
        Rect at = new Rect();
        node.getBoundsInScreen(at);
        if (!at.intersect(screen)) {
            return;
        }
        String kind = String.valueOf(node.getClassName());
        boolean finger = kind.equals("android.webkit.WebView") || kind.equals("android.widget.SeekBar");
        boolean takes = node.isClickable() || node.isFocusable() && !node.isScrollable();
        if (finger || takes && node.isEnabled() && area(at) < PAGE * area(screen)) {
            if (outer == null || finger || area(at) < SAME * area(outer.at)) {
                outer = new Spot(node, at, finger);
                spots.add(outer);
            }
        }
        if (finger) {
            return;
        }
        List<AccessibilityNodeInfo> children = new ArrayList<>();
        for (int i = 0; i < node.getChildCount(); i++) {
            AccessibilityNodeInfo child = node.getChild(i);
            if (child != null) {
                children.add(child);
            }
        }
        children.sort((a, b) -> Integer.compare(a.getDrawingOrder(), b.getDrawingOrder()));
        for (AccessibilityNodeInfo child : children) {
            walk(child, outer, spots, seen);
        }
    }

    private static double area(Rect r) {
        return (double) r.width() * r.height();
    }

    /** Is it an app for a phone? (What is neither belongs to Android TV itself.) */
    private boolean forFingers(CharSequence name) {
        return forFingers.computeIfAbsent(
                String.valueOf(name),
                p ->
                        packages.getLeanbackLaunchIntentForPackage(p) == null
                                && packages.getLaunchIntentForPackage(p) != null);
    }

    /** Give the focus to what is under the hand, and say how it is pressed. */
    private String aim(int n) {
        aims.remove(n);
        gather();
        Window window = window(hands.get(n));
        Spot spot = under(window, hands.get(n));
        if (spot == null && window != null && !window.finger && window.spots.isEmpty()) {
            // A film, and nothing else on the screen: a remote has OK for that.
            return "ok";
        }
        if (spot == null || spot.finger) {
            return "touch";
        }
        AccessibilityNodeInfo node = spot.node;
        if (hasFocus(node)
                || node.isFocusable()
                        && node.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
                        && node.refresh()
                        && hasFocus(node)) {
            return "ok";
        }
        if (!node.isClickable()) {
            return "touch";
        }
        aims.put(n, node);
        return "click";
    }

    /** Take hold of the list that the hand is on, if there is one that moves that way. */
    private boolean hold(int n, float[] to) {
        float[] from = hands.get(n);
        boolean across = Math.abs(to[0] - from[0]) >= Math.abs(to[1] - from[1]);
        Window window = window(from);
        AccessibilityNodeInfo list =
                window == null || window.finger ? null : list(window.root, from, across);
        if (list == null) {
            return false;
        }
        grips.put(n, new Grip(list, across, from[across ? 0 : 1], step(list, from, across)));
        hands.put(n, to);
        drag(n);
        return true;
    }

    /** The innermost list there. */
    private static AccessibilityNodeInfo list(
            AccessibilityNodeInfo node, float[] hand, boolean across) {
        Rect at = new Rect();
        node.getBoundsInScreen(at);
        if (!node.isVisibleToUser() || !contains(at, hand)) {
            return null;
        }
        for (int i = node.getChildCount() - 1; i >= 0; i--) {
            AccessibilityNodeInfo child = node.getChild(i);
            AccessibilityNodeInfo found = child == null ? null : list(child, hand, across);
            if (found != null) {
                return found;
            }
        }
        // The lists of Android TV's own toolkit. Others follow a finger.
        if (!LIST.contentEquals(String.valueOf(node.getClassName()))) {
            return null;
        }
        List<AccessibilityNodeInfo.AccessibilityAction> can = node.getActionList();
        boolean moves = can.contains(back(across)) || can.contains(on(across));
        return moves ? node : null;
    }

    private static AccessibilityNodeInfo.AccessibilityAction back(boolean across) {
        return across
                ? AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_LEFT
                : AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_UP;
    }

    private static AccessibilityNodeInfo.AccessibilityAction on(boolean across) {
        return across
                ? AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_RIGHT
                : AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_DOWN;
    }

    /** How far it is there from one thing in the list to the next. */
    private int step(AccessibilityNodeInfo list, float[] hand, boolean across) {
        AccessibilityNodeInfo child = child(list, hand);
        Rect at = new Rect();
        if (child != null) {
            child.getBoundsInScreen(at);
        }
        int size = across ? at.width() : at.height();
        return size > 20 ? size : (across ? screen.width() : screen.height()) / 6;
    }

    /** The list comes along, one thing at a time. */
    private void drag(int n) {
        Grip grip = grips.get(n);
        while (grip != null && !grip.waits) {
            float left = hands.get(n)[grip.across ? 0 : 1] - grip.at;
            if (Math.abs(left) <= FOLLOWS * grip.step) {
                return;
            }
            AccessibilityNodeInfo.AccessibilityAction way =
                    left > 0 ? back(grip.across) : on(grip.across);
            int step = left > 0 ? grip.step : -grip.step;
            AccessibilityNodeInfo mark = child(grip.list, hands.get(n));
            if (mark == null || !grip.list.refresh() || !grip.list.getActionList().contains(way)) {
                // That was the end of it.
                grip.at += step;
                continue;
            }
            Rect was = new Rect();
            mark.getBoundsInScreen(was);
            grip.list.performAction(way.getId());
            if (grip.moves) {
                grip.at += step;
            } else {
                grip.waits = true;
                await(n, grip, way, step, mark, was, 1, SystemClock.uptimeMillis() + PATIENCE);
            }
        }
    }

    /**
     * What moves first is only what the list has selected, and nobody sees that. It is asked again
     * until the rest moves as well; then every step is one that can be seen.
     */
    private void await(
            int n,
            Grip grip,
            AccessibilityNodeInfo.AccessibilityAction way,
            int step,
            AccessibilityNodeInfo mark,
            Rect was,
            int tries,
            long until) {
        handler.postDelayed(
                () -> {
                    if (grips.get(n) != grip) {
                        return;
                    }
                    Rect is = new Rect();
                    if (mark.refresh()) {
                        mark.getBoundsInScreen(is);
                    }
                    grip.moves = !is.equals(was);
                    boolean again = SystemClock.uptimeMillis() >= until;
                    if (grip.moves || again && tries >= TRIES) {
                        grip.at += step;
                        grip.waits = false;
                        drag(n);
                    } else if (again) {
                        grip.list.performAction(way.getId());
                        long next = SystemClock.uptimeMillis() + PATIENCE;
                        await(n, grip, way, step, mark, was, tries + 1, next);
                    } else {
                        await(n, grip, way, step, mark, was, tries, until);
                    }
                },
                20);
    }

    /** What is in the list where the hand is, or else the first thing in it. */
    private static AccessibilityNodeInfo child(AccessibilityNodeInfo list, float[] hand) {
        AccessibilityNodeInfo first = null;
        for (int i = 0; i < list.getChildCount(); i++) {
            AccessibilityNodeInfo child = list.getChild(i);
            if (child == null) {
                continue;
            }
            Rect at = new Rect();
            child.getBoundsInScreen(at);
            if (contains(at, hand)) {
                return child;
            }
            first = first == null ? child : first;
        }
        return first;
    }

    private static boolean hasFocus(AccessibilityNodeInfo node) {
        return node.isFocused() || node.findFocus(AccessibilityNodeInfo.FOCUS_INPUT) != null;
    }
}
