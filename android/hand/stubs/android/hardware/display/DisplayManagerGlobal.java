package android.hardware.display;

public final class DisplayManagerGlobal {
    public static native DisplayManagerGlobal getInstance();

    public native android.view.Display getRealDisplay(int id);
}
