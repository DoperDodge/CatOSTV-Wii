package android.content;

public abstract class Context {
    public native android.content.pm.PackageManager getPackageManager();

    public final native <T> T getSystemService(Class<T> what);
}
