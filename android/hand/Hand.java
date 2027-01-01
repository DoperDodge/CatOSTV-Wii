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
import android.os.IBinder;
import android.os.Looper;
import android.os.ServiceManager;
import android.os.SystemClock;
import android.view.Display;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import android.view.inputmethod.InputMethodManager;
import java.io.BufferedReader;
import java.io.File;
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
 * <p>It also tells when a press led to a text box, for CatosTV's keyboard: that one works with a
 * hand, Android TV's own does not.
 *
 * <p>Its argument is the command that switches Android's own keyboards off.
 *
 * <p>It is started by CatosTV while a hand is used in Android
 * (/usr/local/lib/catostv/android-hand), as the user "shell", and ends with its input, or when
 * Android's own system does. It knows places and nothing else: no text of an app is read, kept or
 * passed on.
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
 *   touch N X Y   a finger touches the screen there, without any help
 *   ok          a remote's OK was pressed without a hand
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
 *   aimed N short   the same, and it knows no long press
 *   aimed N click   it takes no focus: say "click"
 *   aimed N touch   nothing: use a finger
 *   held N list     the list moves with the hand
 *   held N finger   there is none: use a finger
 *   box LEFT TOP RIGHT BOTTOM         a press led to this text box: it wants a keyboard
 *   box LEFT TOP RIGHT BOTTOM lines   the same, and it takes several lines
 *   nobox           nobody writes there any more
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

    /** A list that stands still for so long (milliseconds) has come to rest. */
    private static final long RESTS = 200;

    /** A text box that gets the focus so long after a press (milliseconds) gets it by that press. */
    private static final long WRITES = 3000;

    /**
     * Each thing in a web page costs a question, and the page says nothing by itself. So all of it
     * is gone through only so long after a press and after the time before, and only for so long
     * (milliseconds).
     */
    private static final long SEARCHES = 750;

    private static final long SEARCH = 300;

    /** What a list of Android TV's toolkit says it is. */
    private static final String LIST = "android.widget.GridView";

    /** What a web page in an app says it is. */
    private static final String WEB_PAGE = "android.webkit.WebView";

    private static final int EVENTS =
            AccessibilityEvent.TYPE_WINDOWS_CHANGED
                    | AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED
                    | AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED
                    | AccessibilityEvent.TYPE_VIEW_SCROLLED
                    | AccessibilityEvent.TYPE_VIEW_FOCUSED
                    | AccessibilityEvent.TYPE_VIEW_CLICKED;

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

    /** One of the things in a list. */
    private static final class Thing {
        final AccessibilityNodeInfo node;
        final Rect at = new Rect();

        /** Its number in the list, and where its middle is (pixels). */
        final int number;
        final float middle;

        Thing(AccessibilityNodeInfo node, boolean across) {
            this.node = node;
            node.getBoundsInScreen(at);
            AccessibilityNodeInfo.CollectionItemInfo item = node.getCollectionItemInfo();
            number = item == null ? -1 : across ? item.getColumnIndex() : item.getRowIndex();
            middle = across ? at.exactCenterX() : at.exactCenterY();
        }
    }

    /**
     * A list that a hand has hold of. Such a list brings what has the focus to one and the same place
     * as far as it can, so it is the focus that moves it along.
     */
    private static final class Grip {
        final AccessibilityNodeInfo list;
        final boolean across;

        /** What the hand took hold of: its number, and where its middle is, seen from the hand. */
        int thing;
        float middle;

        /** From the middle of one thing to that of the next (pixels). */
        float step;

        /** Where the middle of what has the focus comes to rest. */
        float keeps;

        /** What was given the focus last. */
        int focus = -1;

        /** Where the list is, since when, and whether somebody will look again. */
        float seen = Float.NaN;
        long since;
        boolean watched;

        /** The hand has moved on since. */
        boolean behind;

        Grip(AccessibilityNodeInfo list, boolean across) {
            this.list = list;
            this.across = across;
        }

        /** What of it is there now. */
        List<Thing> things() {
            List<Thing> things = new ArrayList<>();
            int count = list.refresh() ? list.getChildCount() : 0;
            for (int i = 0; i < count; i++) {
                AccessibilityNodeInfo child = list.getChild(i);
                if (child != null && child.refresh()) {
                    Thing thing = new Thing(child, across);
                    if (thing.number >= 0) {
                        things.add(thing);
                    }
                }
            }
            things.sort((a, b) -> Integer.compare(a.number, b.number));
            return things;
        }

        /** It can go on, or back. */
        boolean moves(boolean on, List<Thing> things) {
            if (!list.getActionList().contains(on ? on(across) : back(across))) {
                return false;
            }
            Rect at = new Rect();
            list.getBoundsInScreen(at);
            AccessibilityNodeInfo.CollectionInfo all = list.getCollectionInfo();
            int count = all == null ? -1 : across ? all.getColumnCount() : all.getRowCount();
            Thing end = things.get(on ? things.size() - 1 : 0);
            // The focus could still go on, but the list is at its end.
            return on
                    ? end.number != count - 1
                            || (across ? end.at.right > at.right : end.at.bottom > at.bottom)
                    : end.number != 0 || (across ? end.at.left < at.left : end.at.top < at.top);
        }
    }

    /** A press, which may lead to a text box. */
    private static final class Press {
        final float[] at;

        /** The text box that had the focus already. */
        final AccessibilityNodeInfo before;

        final long until = SystemClock.uptimeMillis() + WRITES;

        Press(float[] at, AccessibilityNodeInfo before) {
            this.at = at;
            this.before = before;
        }
    }

    /** Android's own system, as it runs now. */
    private static IBinder system;

    private final UiAutomation ui;
    private final PackageManager packages;
    private final InputMethodManager keyboards;

    /** The command that switches them off. */
    private final String off;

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

    /** Where what was given the focus was before; that can move a list. */
    private final Map<Integer, Rect> aimed = new HashMap<>();

    private final Map<Integer, Grip> grips = new HashMap<>();

    /** The last press, until it has led to a text box. */
    private Press press;

    /** The text box that CatosTV's keyboard writes in. */
    private AccessibilityNodeInfo box;

    /** The one that had the focus when this looked last. */
    private AccessibilityNodeInfo last;

    /** When all of a web page is gone through again at the earliest. */
    private long searches;

    /** Somebody will have another look at it. */
    private boolean asks;

    /** Packages, and whether they are made for a finger. */
    private final Map<String, Boolean> forFingers = new HashMap<>();

    public static void main(String[] args) throws Exception {
        Looper.prepareMainLooper();
        // Android can start that anew while everything else goes on. Nothing here works with the
        // new one, but the next of these does.
        system = ServiceManager.getService("accessibility");
        system.linkToDeath(() -> System.exit(1), 0);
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

        InputMethodManager keyboards = context.getSystemService(InputMethodManager.class);
        Hand hand = new Hand(ui, packages, keyboards, args[0]);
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

    private Hand(
            UiAutomation ui, PackageManager packages, InputMethodManager keyboards, String off) {
        this.ui = ui;
        this.packages = packages;
        this.keyboards = keyboards;
        this.off = off;
        handler = new Handler(Looper.getMainLooper());
        screen = new Rect();
        Display display = android.hardware.display.DisplayManagerGlobal.getInstance().getRealDisplay(0);
        android.graphics.Point size = new android.graphics.Point();
        display.getRealSize(size);
        screen.set(0, 0, size.x, size.y);
    }

    @Override
    public void onAccessibilityEvent(AccessibilityEvent event) {
        boolean clicked = event.getEventType() == AccessibilityEvent.TYPE_VIEW_CLICKED;
        AccessibilityNodeInfo source = clicked ? event.getSource() : null;
        handler.post(
                () -> {
                    if (source != null && source.isEditable()) {
                        // By OK on any remote.
                        last = source;
                        press(null);
                    }
                    stale = true;
                    look();
                    write();
                });
    }

    private void heard(String[] words) {
        try {
            int n = words.length > 1 ? Integer.parseInt(words[1]) : 0;
            switch (words[0]) {
                case "at":
                    hands.put(n, place(words));
                    look();
                    break;
                case "off":
                    hands.remove(n);
                    told.remove(n);
                    aims.remove(n);
                    aimed.remove(n);
                    grips.remove(n);
                    break;
                case "aim":
                    hands.put(n, place(words));
                    press(place(words));
                    say("aimed " + n + " " + aim(n));
                    break;
                case "touch":
                    press(place(words));
                    break;
                case "ok":
                    press(null);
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
                    follow(n);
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

    /**
     * A is pressed there (or OK, and nobody knows where). What was written in so far counts only if
     * this leads to it again.
     */
    private void press(float[] at) {
        keyboardsOff();
        press = new Press(at, at == null ? null : focused(null, false));
        box = null;
        searches = SystemClock.uptimeMillis() + SEARCHES;
        write();
    }

    /**
     * Android's own keyboards are off while this runs, but Android switches one on again whenever
     * it finds none, which it does at the end of any app.
     */
    private void keyboardsOff() {
        if (keyboards.getEnabledInputMethodList().isEmpty()) {
            return;
        }
        File none = new File("/dev/null");
        try {
            new ProcessBuilder("/system/bin/sh", "-c", off)
                    .redirectInput(none)
                    .redirectOutput(none)
                    .redirectError(ProcessBuilder.Redirect.INHERIT)
                    .start();
        } catch (IOException e) {
            System.err.println("hand: " + e);
        }
    }

    /** Say which text box wants the keyboard, if that is another one now. */
    private void write() {
        long now = SystemClock.uptimeMillis();
        if (press != null && now > press.until) {
            press = null;
        }
        if (press == null && box == null || asks) {
            return;
        }
        // (Not every app says that the focus is somewhere else.)
        asks = true;
        handler.postDelayed(
                () -> {
                    asks = false;
                    write();
                },
                EVERY);
        boolean all = box != null || now >= searches;
        if (all) {
            searches = now + SEARCHES;
        }
        AccessibilityNodeInfo focus = focused(press == null ? null : press.at, all);
        if (focus == null) {
            if (box != null) {
                say("nobox");
            }
            box = null;
            return;
        }
        Rect at = new Rect();
        focus.getBoundsInScreen(at);
        if (focus.equals(box)
                || press != null
                        && press.at != null
                        && focus.equals(press.before)
                        && !contains(at, press.at)) {
            return;
        }
        box = focus;
        press = null;
        say(
                "box"
                        + share(at.left, screen.width())
                        + share(at.top, screen.height())
                        + share(at.right, screen.width())
                        + share(at.bottom, screen.height())
                        + (focus.isMultiLine() ? " lines" : ""));
    }

    /**
     * The text box that has the focus. A web page doesn't say which one in it that is: it may be
     * the same as last time or what lies under the press, and if not and with `all`, one somewhere
     * in the page.
     */
    private AccessibilityNodeInfo focused(float[] press, boolean all) {
        AccessibilityNodeInfo focus = ui.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
        if (focus != null
                && (WEB_PAGE.equals(String.valueOf(focus.getClassName())) || !stillHas(focus))) {
            // That is what was heard last, and a web page says nothing more once nobody has asked
            // it anything for a few seconds.
            ui.clearCache();
            focus = ui.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
        }
        if (focus == null || focus.isEditable()) {
            return last = focus;
        }
        boolean here = last != null && last.getWindowId() == focus.getWindowId();
        if (here && stillHas(last)) {
            return last;
        }
        AccessibilityNodeInfo found =
                press == null ? null : writable(focus, press, Long.MAX_VALUE, new HashSet<>());
        long until = SystemClock.uptimeMillis() + SEARCH;
        Set<Object> seen = new HashSet<>();
        // The next one in a form is not far away.
        AccessibilityNodeInfo near = all && here && last.refresh() ? last : null;
        while (found == null && near != null && !near.equals(focus)) {
            found = writable(near, null, until, seen);
            near = near.getParent();
        }
        if (found == null && all) {
            found = writable(focus, null, until, seen);
        }
        if (found != null) {
            last = found;
        }
        return found;
    }

    /** Ask the app itself whether that has the focus. */
    private static boolean stillHas(AccessibilityNodeInfo node) {
        return node.refresh() && node.isFocused() && node.isVisibleToUser();
    }

    /** That, or what in it has the focus (and lies there). */
    private static AccessibilityNodeInfo writable(
            AccessibilityNodeInfo node, float[] there, long until, Set<Object> seen) {
        if (SystemClock.uptimeMillis() > until || !node.isVisibleToUser()) {
            return null;
        }
        if (there != null) {
            Rect at = new Rect();
            node.getBoundsInScreen(at);
            if (!contains(at, there)) {
                return null;
            }
        }
        if (!seen.add(node)) {
            return null;
        }
        if (node.isFocused() && node.isEditable()) {
            return node;
        }
        for (int i = 0; i < node.getChildCount(); i++) {
            AccessibilityNodeInfo child = node.getChild(i);
            AccessibilityNodeInfo found =
                    child == null ? null : writable(child, there, until, seen);
            if (found != null) {
                return found;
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
        boolean finger = kind.equals(WEB_PAGE) || kind.equals("android.widget.SeekBar");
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

    /** A film, and nothing else on the screen. */
    private static boolean isFilm(Window window) {
        return window != null && !window.finger && window.spots.isEmpty();
    }

    /** Give the focus to what is under the hand, and say how it is pressed. */
    private String aim(int n) {
        aims.remove(n);
        aimed.remove(n);
        gather();
        if (isFilm(window(hands.get(n)))) {
            // That may be what was heard last of an app which has just opened.
            ui.clearCache();
            gather();
        }
        Window window = window(hands.get(n));
        if (isFilm(window)) {
            // A remote has OK for that.
            return "ok";
        }
        Spot spot = under(window, hands.get(n));
        if (spot == null || spot.finger) {
            return "touch";
        }
        AccessibilityNodeInfo node = spot.node;
        if (hasFocus(node)
                || node.isFocusable()
                        && node.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
                        && node.refresh()
                        && hasFocus(node)) {
            aimed.put(n, spot.at);
            return takesLong(node) ? "ok" : "short";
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
        AccessibilityNodeInfo list = list(window(from), from, across);
        if (list == null) {
            // A page that has just come knows its lists only now.
            gather();
            list = list(window(from), from, across);
        }
        if (list == null) {
            return false;
        }
        Grip grip = new Grip(list, across);
        List<Thing> things = grip.things();
        Thing held = near(things, from, across);
        if (held == null) {
            return false;
        }
        Rect at = new Rect();
        list.getBoundsInScreen(at);
        grip.keeps = across ? at.exactCenterX() : at.exactCenterY();
        float middle = held.middle;
        Rect was = aimed.get(n);
        for (Thing thing : things) {
            if (was != null && hasFocus(thing.node)) {
                held = thing;
                middle = across ? was.exactCenterX() : was.exactCenterY();
            }
        }
        Thing first = things.get(0);
        Thing last = things.get(things.size() - 1);
        grip.thing = held.number;
        grip.middle = middle - from[across ? 0 : 1];
        grip.step =
                last.number > first.number
                        ? (last.middle - first.middle) / (last.number - first.number)
                        : across ? held.at.width() : held.at.height();
        if (grip.step < 1) {
            return false;
        }
        grips.put(n, grip);
        hands.put(n, to);
        drag(n);
        return true;
    }

    private static AccessibilityNodeInfo list(Window window, float[] hand, boolean across) {
        return window == null || window.finger ? null : list(window.root, hand, across);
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
        if (!LIST.contentEquals(String.valueOf(node.getClassName())) || !node.refresh()) {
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

    /** The thing in a list that is nearest to a hand. */
    private static Thing near(List<Thing> things, float[] hand, boolean across) {
        Thing near = null;
        double least = Double.MAX_VALUE;
        for (Thing thing : things) {
            double along = Math.abs(thing.middle - hand[across ? 0 : 1]);
            double beside = across ? hand[1] - thing.at.centerY() : hand[0] - thing.at.centerX();
            // (A list may have several things side by side.)
            double far = along + Math.abs(beside) / 100;
            if (far < least) {
                least = far;
                near = thing;
            }
        }
        return near;
    }

    /** The hand is somewhere else now. Only where it is in the end counts. */
    private void follow(int n) {
        Grip grip = grips.get(n);
        if (grip != null && !grip.behind) {
            grip.behind = true;
            handler.post(
                    () -> {
                        grip.behind = false;
                        if (grips.get(n) == grip) {
                            drag(n);
                        }
                    });
        }
    }

    /** The list comes along, one thing at a time. */
    private void drag(int n) {
        Grip grip = grips.get(n);
        if (grip == null) {
            return;
        }
        float[] hand = hands.get(n);
        List<Thing> things = grip.things();
        Thing near = near(things, hand, grip.across);
        if (near == null) {
            return;
        }
        // Where what the hand took hold of should be, where it is (it may be out of sight), and
        // what has to have the focus for it to get there.
        float should = hand[grip.across ? 0 : 1] + grip.middle;
        float is = near.middle + (grip.thing - near.number) * grip.step;
        float off = (is - should) / grip.step;
        long now = SystemClock.uptimeMillis();
        if (!(Math.abs(is - grip.seen) < 1)) {
            grip.seen = is;
            grip.since = now;
        }
        boolean rests = now - grip.since >= RESTS;
        if (Math.abs(off) > FOLLOWS && grip.moves(off > 0, things)) {
            float focus = grip.thing + (grip.keeps - should) / grip.step;
            if (rests && Math.round(focus) == grip.focus) {
                // That one has it. So this list brings it somewhere else.
                grip.keeps += off * grip.step;
                focus += off;
            }
            int first = things.get(0).number;
            int last = things.get(things.size() - 1).number;
            int next = Math.max(first, Math.min(last, Math.round(focus)));
            if (next != grip.focus) {
                things.removeIf(thing -> thing.number != next);
                if (!things.isEmpty()) {
                    Thing thing = near(things, hand, grip.across);
                    focus(thing.node, grip.across ? thing.middle : hand[0], thing.at.centerY());
                }
                grip.focus = next;
                grip.since = now;
                rests = false;
            }
        }
        // It takes a while to come along, and more of it is there then.
        if (!rests && !grip.watched) {
            grip.watched = true;
            handler.postDelayed(
                    () -> {
                        grip.watched = false;
                        if (grips.get(n) == grip) {
                            drag(n);
                        }
                    },
                    RESTS / 4);
        }
    }

    /** Give the focus to this, or to something in it (the nearest to this place first). */
    private static boolean focus(AccessibilityNodeInfo node, float x, float y) {
        if (hasFocus(node)
                || node.isFocusable() && node.performAction(AccessibilityNodeInfo.ACTION_FOCUS)) {
            return true;
        }
        List<AccessibilityNodeInfo> children = new ArrayList<>();
        for (int i = 0; i < node.getChildCount(); i++) {
            AccessibilityNodeInfo child = node.getChild(i);
            if (child != null && child.isVisibleToUser()) {
                children.add(child);
            }
        }
        children.sort((a, b) -> Double.compare(distance(a, x, y), distance(b, x, y)));
        for (AccessibilityNodeInfo child : children) {
            if (focus(child, x, y)) {
                return true;
            }
        }
        return false;
    }

    private static double distance(AccessibilityNodeInfo node, float x, float y) {
        Rect at = new Rect();
        node.getBoundsInScreen(at);
        float across = x - Math.max(at.left, Math.min(at.right, x));
        return Math.hypot(across, y - Math.max(at.top, Math.min(at.bottom, y)));
    }

    /** Does it do something else when OK is held down? */
    private static boolean takesLong(AccessibilityNodeInfo node) {
        AccessibilityNodeInfo focus = node.findFocus(AccessibilityNodeInfo.FOCUS_INPUT);
        return node.isLongClickable() || focus != null && focus.isLongClickable();
    }

    private static boolean hasFocus(AccessibilityNodeInfo node) {
        return node.isFocused() || node.findFocus(AccessibilityNodeInfo.FOCUS_INPUT) != null;
    }
}
