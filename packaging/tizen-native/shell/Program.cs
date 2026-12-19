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
    private readonly Func<bool> onAnimatorTick;
    private readonly HashSet<string> heldKeys = new(StringComparer.Ordinal);
    private bool running;
    private bool paused;
    private int width = 1920;
    private int height = 1080;
    private float scale = 1.5f;

    public ShellApp()
    {
        onAnimatorTick = OnAnimatorTick;
    }

    protected override void OnCreate()
    {
        base.OnCreate();
        window = new Window("Runefin");
        // The in-app player leaves the video rect transparent so the AVPlay plane below shows
        // through; the rest of the app paints opaque backgrounds over it.
        window.Alpha = true;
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
            RunefinNative.runefin_tizen_set_player_window(window.Handle);
            running = true;
            // Rune's frame tick returns the delay until the next frame: 0 while animating, a
            // timer deadline, or an idle poll to notice worker wakes. Reschedule an Ecore timer
            // with that delay instead of continuously presenting a static screen.
            ScheduleNext(0);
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
            CancelTimer();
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
            RequestFrame();
        }
    }

    protected override void OnTerminate()
    {
        Shutdown();
        base.OnTerminate();
    }

    private bool OnAnimatorTick()
    {
        animator = IntPtr.Zero;
        if (!running)
            return false;
        var delay = paused ? 50 : RunefinNative.runefin_tizen_frame();
        ScheduleNext(delay);
        return false;
    }

    private void CancelTimer()
    {
        if (animator != IntPtr.Zero)
        {
            EcoreMainloop.RemoveTimer(animator);
            animator = IntPtr.Zero;
        }
    }

    private void ScheduleNext(int delayMs)
    {
        CancelTimer();
        animator = EcoreMainloop.AddTimer(Math.Max(0, delayMs) / 1000.0, onAnimatorTick);
    }

    // Input and resize do not wait for the idle poll: replace the timer with an immediate one.
    private void RequestFrame()
    {
        if (running && !paused)
            ScheduleNext(0);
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
        RequestFrame();
    }

    private void OnKeyUp(object? sender, EvasKeyEventArgs e)
    {
        if (!running)
            return;
        heldKeys.Remove(e.KeyName);
        var code = Keys.ForKeyName(e.KeyName);
        if (code != 0)
        {
            RunefinNative.runefin_tizen_key(code, 0, 0);
            RequestFrame();
        }
    }

    private void ReadSize()
    {
        if (window is null)
            return;
        var geometry = window.Geometry;
        var w = geometry.Width;
        var h = geometry.Height;
        if (w <= 1 || h <= 1)
        {
            // ElmSharp reports 1x1 before the TV's window manager applies the full-screen
            // geometry; use the screen size for the first surface so it starts at 1080p
            // instead of building the runtime at 1x1.
            var screen = window.ScreenSize;
            if (screen.Width > 1 && screen.Height > 1)
            {
                w = screen.Width;
                h = screen.Height;
            }
        }
        if (w > 0 && h > 0)
        {
            width = w;
            height = h;
            scale = Math.Clamp(h / 720f, 1.0f, 4.0f);
        }
    }

    private void Resize()
    {
        var oldWidth = width;
        var oldHeight = height;
        var oldScale = scale;
        ReadSize();
        if (running && (width != oldWidth || height != oldHeight || Math.Abs(scale - oldScale) > 0.001f))
        {
            RunefinNative.runefin_tizen_resize(width, height, scale);
            RequestFrame();
        }
    }

    private void Shutdown()
    {
        CancelTimer();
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
    internal static extern int runefin_tizen_frame();

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_resize(int width, int height, float scale);

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_key(int code, int pressed, int repeat);

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_pointer(int x, int y, int action);

    [DllImport("librunefin_tizen.so")]
    internal static extern void runefin_tizen_set_player_window(IntPtr window);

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
