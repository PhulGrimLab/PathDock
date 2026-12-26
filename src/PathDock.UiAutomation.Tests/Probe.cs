using System.Windows.Automation;

namespace PathDock.UiAutomation.Tests;

/// <summary>진단용: F2를 눌러 본 뒤 앱의 최상위 창 목록과 앱 로그를 출력한다. 사용: --probe-f2</summary>
public static class Probe
{
    public static void RunF2(string dataDir, string folder, string keys)
    {
        File.WriteAllText(Path.Combine(folder, "probe.txt"), "x");
        using var app = AppDriver.Launch(dataDir);
        app.SelectListItem("probe.txt");
        app.PressKeys(keys);
        Thread.Sleep(3000);
        foreach (AutomationElement w in AutomationElement.RootElement.FindAll(TreeScope.Children, Condition.TrueCondition))
        {
            if (w.Current.ProcessId == app.ProcessId)
            {
                Console.WriteLine($"TOPLEVEL name='{w.Current.Name}' class='{w.Current.ClassName}'");
            }
        }
        foreach (AutomationElement c in app.Window.FindAll(TreeScope.Children, Condition.TrueCondition))
        {
            Console.WriteLine($"WINCHILD type={c.Current.ControlType.ProgrammaticName} name='{c.Current.Name}' class='{c.Current.ClassName}'");
        }
        foreach (string f in Directory.GetFiles(Path.Combine(dataDir, "logs")))
        {
            using var fs = new FileStream(f, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
            Console.WriteLine(new StreamReader(fs).ReadToEnd());
        }
    }

    /// <summary>진단용: 정보 창을 열어 창 하나만 PNG로 저장한다. 사용: --shot-about 출력경로.png</summary>
    public static void ShotAbout(string dataDir, string pngPath)
    {
        using var app = AppDriver.Launch(dataDir);
        app.Click("AboutButton");
        AutomationElement dlg = app.FindDialog("PathDock 정보");
        Thread.Sleep(600);
        Native.CaptureWindow(new IntPtr(dlg.Current.NativeWindowHandle), pngPath);
        Console.WriteLine("저장: " + pngPath);
    }

    /// <summary>진단/증거용: 이미지 보기 모드를 켜고 두 번째 이미지를 골라 메인 창을 PNG로 저장한다. 사용: --shot-imageview 출력경로.png</summary>
    public static void ShotImageView(string dataDir, string pngPath)
    {
        using var app = AppDriver.Launch(dataDir);
        ((WindowPattern)app.Window.GetCurrentPattern(WindowPattern.Pattern)).SetWindowVisualState(WindowVisualState.Maximized);
        app.Toggle("ImageViewButton");
        app.WaitUntil(() => app.Find("ImageViewInfo").Current.Name.Contains('×'), "큰 그림이 안 나옴");
        ((SelectionItemPattern)app.FindThumbnail(app.Find("ImageViewer").Current.Name).GetCurrentPattern(SelectionItemPattern.Pattern)).Select();
        app.Click("ImageZoom200");
        Thread.Sleep(1500); // 썸네일 읽기가 끝나길 기다린다.
        app.Activate();
        Native.CaptureWindow(new IntPtr(app.Window.Current.NativeWindowHandle), pngPath);
        Console.WriteLine("저장: " + pngPath);
    }
    /// <summary>진단용: 슬라이더 막대를 실제 마우스로 끌어 배율/그려진 크기를 출력한다. 사용: --probe-slider 출력경로.png</summary>
    public static void ProbeSlider(string dataDir, string pngPath)
    {
        using var app = AppDriver.Launch(dataDir);
        ((WindowPattern)app.Window.GetCurrentPattern(WindowPattern.Pattern)).SetWindowVisualState(WindowVisualState.Maximized);
        app.Select("LayoutSingleButton");
        app.Toggle("ImageViewButton");
        app.WaitUntil(() => app.Exists("ImageZoomPercent") && app.Find("ImageViewInfo").Current.Name.Contains('×'), "준비 안 됨");
        Thread.Sleep(1000);
        app.Click("ImageZoom400");
        Thread.Sleep(800);
        Thread.Sleep(1500);
        var hwnd = new IntPtr(app.Window.Current.NativeWindowHandle);
        app.Activate();
        System.Windows.Rect s = app.Find("ImageZoomSlider").Current.BoundingRectangle;
        Console.WriteLine($"slider rect {s} start {app.Find("ImageZoomPercent").Current.Name}");
        int y = (int)(s.Top + s.Height / 2);
        double[] fr = { };
        foreach (double f in fr)
        {
            double cur = ((RangeValuePattern)app.Find("ImageZoomSlider").GetCurrentPattern(RangeValuePattern.Pattern)).Current.Value;
            int fromX = (int)(s.Left + 10 + (s.Width - 20) * cur);
            int toX = (int)(s.Left + 10 + (s.Width - 20) * f);
            app.Activate();
            Native.Drag(hwnd, fromX, y, toX, y);
            Thread.Sleep(500);
            double val = ((RangeValuePattern)app.Find("ImageZoomSlider").GetCurrentPattern(RangeValuePattern.Pattern)).Current.Value;
            var r = app.Find("ImageViewer").Current.BoundingRectangle;
            Console.WriteLine($"drag {cur:0.00}->{f:0.00}: slider={val:0.000} percent={app.Find("ImageZoomPercent").Current.Name} img={r.Width:0}x{r.Height:0} px={app.Find("ImageViewer").Current.HelpText} mini={(app.Exists("ImageMiniMap") ? app.Find("ImageMiniMap").Current.Name : "-")} vr={app.Find("ImageViewer").Current.BoundingRectangle}");
        }
        app.Activate();
        Native.CaptureWindow(hwnd, pngPath);
    }
}

