package android.app;

public final class ActivityThread {
    public static native ActivityThread systemMain();

    public native ContextImpl getSystemContext();
}
