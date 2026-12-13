using System;
using System.Runtime.InteropServices;
using ElmSharp;
using Tizen.Applications;

namespace Probe;

internal sealed class ProbeApp : CoreUIApplication
{
    private Window window;
    private Label label;

    protected override void OnCreate()
    {
        base.OnCreate();
        window = new Window("Runefin Probe");
        window.Show();

        string text = null;
        try
        {
            var code = SurfaceProbe.runefin_tizen_surface(window.Handle, out var display, out var surface);
            if (code != 0)
            {
                text = $"surface code={code}";
            }
            else
            {
                var started = WgpuProbe.runefin_tizen_start(display, surface, 1920, 1080);
                if (started != 0)
                {
                    text = "wgpu start: " + WgpuProbe.Error();
                }
                else
                {
                    var framed = WgpuProbe.runefin_tizen_frame();
                    if (framed != 0) text = "wgpu frame: " + WgpuProbe.Error();
                }
            }
        }
        catch (Exception error)
        {
            text = "err " + error.GetType().Name + ": " + error.Message;
        }

        if (text != null)
        {
            window.BackgroundColor = Color.Black;
            label = new Label(window) { Text = text, Color = Color.White };
            label.Move(80, 80);
            label.Resize(1800, 300);
            label.Show();
        }
    }

    protected override void OnTerminate()
    {
        label?.Unrealize();
        window?.Unrealize();
        base.OnTerminate();
    }

    private static void Main(string[] args) => new ProbeApp().Run(args);
}

internal static class SurfaceProbe
{
    [DllImport("librunefin_tizen.so")]
    internal static extern int runefin_tizen_surface(IntPtr window, out IntPtr display, out IntPtr surface);
}

internal static class WgpuProbe
{
    [DllImport("libwgpu_probe.so")]
    internal static extern int runefin_tizen_start(IntPtr display, IntPtr surface, uint width, uint height);

    [DllImport("libwgpu_probe.so")]
    internal static extern int runefin_tizen_frame();

    [DllImport("libwgpu_probe.so")]
    private static extern IntPtr runefin_tizen_error();

    internal static string Error()
    {
        var pointer = runefin_tizen_error();
        return pointer == IntPtr.Zero ? "(no error text)" : Marshal.PtrToStringUTF8(pointer) ?? "(unreadable error)";
    }
}
