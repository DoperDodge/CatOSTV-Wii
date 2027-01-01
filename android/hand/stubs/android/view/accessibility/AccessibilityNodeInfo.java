package android.view.accessibility;

public class AccessibilityNodeInfo {
    public static final int ACTION_FOCUS = 0x1;
    public static final int ACTION_CLICK = 0x10;
    public static final int FOCUS_INPUT = 1;

    public native CharSequence getPackageName();

    public native CharSequence getClassName();

    public native int getChildCount();

    public native AccessibilityNodeInfo getChild(int i);

    public native int getDrawingOrder();

    public native void getBoundsInScreen(android.graphics.Rect bounds);

    public native boolean isVisibleToUser();

    public native boolean isEnabled();

    public native boolean isClickable();

    public native boolean isFocusable();

    public native boolean isFocused();

    public native boolean isScrollable();

    public native AccessibilityNodeInfo findFocus(int kind);

    public native boolean performAction(int action);

    public native boolean refresh();

    public native java.util.List<AccessibilityAction> getActionList();

    public static final class AccessibilityAction {
        public static final AccessibilityAction ACTION_SCROLL_UP = new AccessibilityAction();
        public static final AccessibilityAction ACTION_SCROLL_LEFT = new AccessibilityAction();
        public static final AccessibilityAction ACTION_SCROLL_DOWN = new AccessibilityAction();
        public static final AccessibilityAction ACTION_SCROLL_RIGHT = new AccessibilityAction();

        private AccessibilityAction() {}

        public native int getId();
    }
}
