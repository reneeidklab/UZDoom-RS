// Cross-platform presentation and input effects for horror mods.
extend class Object
{
	static native void SetWindowPosition(int x, int y);
	static native void ResizeWindow(int width, int height);
	static native void SetWindowTitle(String title);
	static native void SetWindowFullscreen(bool enabled);
	static native void RestoreWindow();
	static native void SetInputReversed(bool enabled);
	static native void FakeInput(int forward, int side);
}
