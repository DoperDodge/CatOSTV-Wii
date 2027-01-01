package android.app;

public final class UiAutomation {
    public static final int FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES = 1;

    public interface OnAccessibilityEventListener {
        void onAccessibilityEvent(android.view.accessibility.AccessibilityEvent event);
    }

    public UiAutomation(android.os.Looper looper, IUiAutomationConnection connection) {}

    public native void connect(int flags);

    public native void disconnect();

    public native android.accessibilityservice.AccessibilityServiceInfo getServiceInfo();

    public native void setServiceInfo(android.accessibilityservice.AccessibilityServiceInfo info);

    public native void setOnAccessibilityEventListener(OnAccessibilityEventListener listener);

    public native java.util.List<android.view.accessibility.AccessibilityWindowInfo> getWindows();

    public native android.view.accessibility.AccessibilityNodeInfo findFocus(int kind);

    public native boolean clearCache();
}
