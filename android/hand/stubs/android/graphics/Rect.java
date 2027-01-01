package android.graphics;

public final class Rect {
    public int left;
    public int top;
    public int right;
    public int bottom;

    public native int width();

    public native int height();

    public native int centerX();

    public native int centerY();

    public native float exactCenterX();

    public native float exactCenterY();

    public native void set(int left, int top, int right, int bottom);

    public native boolean contains(int x, int y);

    public native boolean intersect(Rect other);
}
