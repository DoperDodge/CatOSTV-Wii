package android.view.accessibility;

public class AccessibilityNodeInfo {
    public static final int ACTION_FOCUS = 0x1;
    public static final int ACTION_CLICK = 0x10;
    public static final int FOCUS_INPUT = 1;

    public native CharSequence getPackageName();

    public native CharSequence getClassName();

    public native int getChildCount();

    public native AccessibilityNodeInfo getChild(int i);

    public native AccessibilityNodeInfo getParent();

    public native int getWindowId();

    public native int getDrawingOrder();

    public native void getBoundsInScreen(android.graphics.Rect bounds);

    public native boolean isVisibleToUser();

    public native boolean isEnabled();

    public native boolean isClickable();

    public native boolean isLongClickable();

    public native boolean isFocusable();

    public native boolean isFocused();

    public native boolean isScrollable();

    public native boolean isEditable();

    public native boolean isMultiLine();

    public native AccessibilityNodeInfo findFocus(int kind);

    public native boolean performAction(int action);

    public native boolean refresh();

    public native java.util.List<AccessibilityAction> getActionList();

    public native CollectionInfo getCollectionInfo();

    public native CollectionItemInfo getCollectionItemInfo();

    public static final class CollectionInfo {
        private CollectionInfo() {}

        public native int getRowCount();

        public native int getColumnCount();
    }

    public static final class CollectionItemInfo {
        private CollectionItemInfo() {}

        public native int getRowIndex();

        public native int getColumnIndex();
    }

    public static final class AccessibilityAction {
        public static final AccessibilityAction ACTION_SCROLL_UP = new AccessibilityAction();
        public static final AccessibilityAction ACTION_SCROLL_LEFT = new AccessibilityAction();
        public static final AccessibilityAction ACTION_SCROLL_DOWN = new AccessibilityAction();
        public static final AccessibilityAction ACTION_SCROLL_RIGHT = new AccessibilityAction();

        private AccessibilityAction() {}

        public native int getId();
    }
}
