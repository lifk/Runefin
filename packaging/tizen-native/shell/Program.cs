using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using ElmSharp;
using Tizen.Applications;

namespace RunefinTizen;

internal static class Keys
{
    internal const int Up = 1;
    internal const int Down = 2;
    internal const int Left = 3;
    internal const int Right = 4;
    internal const int Ok = 5;
    internal const int Back = 6;
    internal const int PlayPause = 7;
    internal const int Rewind = 8;
    internal const int FastForward = 9;
    internal const int Menu = 10;
    internal const int Info = 11;
    internal const int Exit = 12;
    internal const int ChannelUp = 13;
    internal const int ChannelDown = 14;

    internal static int ForKeyName(string? name) => name switch
    {
        "Left" or "KP_Left" => Left,
        "Right" or "KP_Right" => Right,
        "Up" or "KP_Up" => Up,
        "Down" or "KP_Down" => Down,
        "Return" or "KP_Enter" or "Select" => Ok,
        "Back" or "XF86Back" => Back,
        "XF86AudioPlay" or "XF86AudioPause" or "XF86AudioPlayPause" or "XF86AudioMedia" => PlayPause,
        "XF86AudioRewind" or "XF86AudioPrev" => Rewind,
        "XF86AudioForward" or "XF86AudioNext" => FastForward,
        "Menu" or "XF86Menu" => Menu,
        "Info" or "XF86Info" => Info,
        "Exit" or "XF86Exit" => Exit,
        "XF86ChannelUp" or "ChannelUp" => ChannelUp,
        "XF86ChannelDown" or "ChannelDown" => ChannelDown,
        _ => 0,
    };
}

internal sealed class ShellApp : CoreUIApplication
{
    private Window? window;
    private Label? errorLabel;
    private IntPtr display;
    private IntPtr surface;
    private IntPtr animator;
    private readonly HashSet<string> heldKeys = new(StringComparer.Ordinal);
    private bool running;
    private bool paused;
    private int width = 1920;
    private int height = 1080;
    private float scale = 1.5f;

    protected override void OnCreate()
    {
        base.OnCreate();
        window = new Window("Runefin");
        window.BackgroundColor = Color.Black;
        window.KeyDown += OnKeyDown;
        window.KeyUp += OnKeyUp;
        window.Resized += (_, _) => Resize();
        window.CloseRequested += (_, _) => Shutdown();
        window.Show();
        window.PullUp();
        window.Active();
        ReadSize();

        var config = new RunefinTizenConfig
        {
            Width = (uint)width,
            Height = (uint)height,
            Scale = scale,
            BigScreen = 1,
        };
        try
        {
            var code = SurfaceProbe.runefin_tizen_surface(window.Handle, out display, out surface);
            if (code != 0)
            {
                ShowError($"surface code={code}");
                return;
            }
            code = RunefinNative.runefin_tizen_start(display, surface, ref config);
            if (code != 0)
            {
                ShowError("start: " + RunefinNative.Error());
                return;
            }
            running = true;
            // A frame blocks in GLES present for ~20 ms. EcoreAnimator's 1/60 s tick is then
            // always overdue, so Ecore's main loop never polls Evas input (keys arrived ~20 s
            // late). A zero-interval Ecore timer yields to the main loop's fd poll each pass.
            animator = EcoreMainloop.AddTimer(0.0, OnAnimatorTick);
        }
        catch (Exception error)
        {
            ShowError(error.GetType().Name + ": " + error.Message);
        }
    }

    protected override void OnPause()
    {
        if (running)
        {
            paused = true;
            RunefinNative.runefin_tizen_pause();
        }
        base.OnPause();
    }

    protected override void OnResume()
    {
        base.OnResume();
        window?.PullUp();
        window?.Active();
        if (running)
        {
            RunefinNative.runefin_tizen_resume();
            paused = false;
        }
    }

    protected override void OnTerminate()
    {
        Shutdown();
        base.OnTerminate();
    }

    private bool OnAnimatorTick()
    {
        if (running && !paused)
            RunefinNative.runefin_tizen_frame();
        return true;
    }

    private void OnKeyDown(object? sender, EvasKeyEventArgs e)
    {
        if (!running)
            return;
        var code = Keys.ForKeyName(e.KeyName);
        if (code == 0)
            return;
        var repeat = heldKeys.Contains(e.KeyName) ? 1 : 0;
        heldKeys.Add(e.KeyName);
        RunefinNative.runefin_tizen_key(code, 1, repeat);
    }

    private void OnKeyUp(object? sender, EvasKeyEventArgs e)
    {
        if (!running)
            return;
        heldKeys.Remove(e.KeyName);
        var code = Keys.ForKeyName(e.KeyName);
        if (code != 0)
            RunefinNative.runefin_tizen_key(code, 0, 0);
    }

    private void ReadSize()
    {
        if (window is null)
            return;
        var geometry = window.Geometry;
        if (geometry.Width > 0 && geometry.Height > 0)
        {
            width = geometry.Width;
            height = geometry.Height;
            scale = Math.Clamp(height / 720f, 1.0f, 4.0f);
        }
    }

    private void Resize()
    {
        var oldWidth = width;
        var oldHeight = height;
        ReadSize();
        if (running && (width != oldWidth || height != oldHeight))
        {
            RunefinNative.runefin_tizen_resize(width, height);
            RunefinNative.runefin_tizen_frame();
        }
    }

    private void Shutdown()
    {
        if (animator != IntPtr.Zero)
        {
            EcoreMainloop.RemoveTimer(animator);
            animator = IntPtr.Zero;
        }
        if (running)
        {
            running = false;
            RunefinNative.runefin_tizen_stop();
        }
        heldKeys.Clear();
        errorLabel?.Unrealize();
        errorLabel = null;
        window?.Unrealize();
        window = null;
    }

    private void ShowError(string text)
    {
        if (window is null)
            return;
        Console.Error.WriteLine("Runefin: " + text);
        window.BackgroundColor = Color.Black;
        var labelWidth = Math.Max(200, width - 160);
        errorLabel = new Label(window)
        {
            Color = Color.White,
            SlideMode = LabelSlideMode.None,
            LineWrapType = WrapType.Mixed,
            LineWrapWidth = labelWidth,
        };
        errorLabel.Text = text;
        errorLabel.Move(80, 80);
        errorLabel.Resize(labelWidth, Math.Min(900, Math.Max(300, height - 160)));
        errorLabel.Show();
    }

    private static void Main(string[] args) => new ShellApp().Run(args);
}

[StructLayout(LayoutKind.Sequential)]
internal struct RunefinTizenConfig
{
    public uint Width;
    public uint Height;
    public float Scale;
    public int BigScreen;
}

internal static class SurfaceProbe
{
    [DllImport("librunefin_surface.so")]
    internal static extern int runefin_tizen_surface(IntPtr window, out IntPtr display, out IntPtr surface);
}

internal static class RunefinNative
{
    [DllImport("librunefin_tizen.so")]
    internal static extern int runefin_tizen_start(IntPtr display, IntPtr window, ref RunefinTizenConfig config);

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_frame();

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_resize(int width, int height);

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_key(int code, int pressed, int repeat);

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_pointer(int x, int y, int action);

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_video_rect(int x, int y, int width, int height, int visible);

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_pause();

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_resume();

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_stop();

    [DllImport("librunefin_tizen.so")]
    private static extern IntPtr runefin_tizen_last_error();

    internal static string Error()
    {
        var pointer = runefin_tizen_last_error();
        return pointer == IntPtr.Zero ? "(no error text)" : Marshal.PtrToStringUTF8(pointer) ?? "(unreadable error)";
    }
}
