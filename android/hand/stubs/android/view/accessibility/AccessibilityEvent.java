package android.view.accessibility;

public final class AccessibilityEvent {
    public static final int TYPE_VIEW_CLICKED = 0x1;
    public static final int TYPE_VIEW_FOCUSED = 0x8;
    public static final int TYPE_WINDOW_STATE_CHANGED = 0x20;
    public static final int TYPE_WINDOW_CONTENT_CHANGED = 0x800;
    public static final int TYPE_VIEW_SCROLLED = 0x1000;
    public static final int TYPE_WINDOWS_CHANGED = 0x400000;

    public native int getEventType();

    public native AccessibilityNodeInfo getSource();
}
