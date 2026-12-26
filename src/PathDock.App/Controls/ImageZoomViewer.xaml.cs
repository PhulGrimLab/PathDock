using System.Windows.Automation;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using PathDock.Core.Localization;

namespace PathDock.App.Controls;

/// <summary>
/// 이미지 확대/축소 보기 컨트롤. Owner: FileListView(이미지 보기 모드, 폴더 칸마다 하나), Lifetime: 그 칸과 같음. UI 스레드 전용.
/// 기능: 마우스 휠 확대/축소(커서 위치 기준), 확대 상태에서 끌어서 이동, 더블클릭으로 맞춤 ↔ 100%,
/// 아래 배율 막대(기본 배율 버튼 + 로그 눈금 슬라이더 + 퍼센트), 확대 시 오른쪽 위의 작은 뷰(전체 중 보이는 부분 표시, 누르거나 끌어서 이동).
/// 배율은 "원본 그림 한 픽셀이 화면 몇 픽셀로 보이는가"(1.0 = 100%)이며, 맞춤 배율이 최소·<see cref="MaxZoom"/>이 최대다.
/// 화면에 보이는 그림이 원본보다 낮은 해상도로 읽힌 것이면 확대 때 <see cref="HigherResolutionRequested"/>로 더 큰 그림을 요청한다(같은 그림당 한 번).
/// 그림이 바뀌면(<see cref="ImageKey"/>) 맞춤으로 돌아가고, 같은 그림의 해상도 교체(썸네일→큰 그림→고해상도)에는 배율과 위치를 유지한다.
/// </summary>
public partial class ImageZoomViewer : UserControl
{
    /// <summary>가장 크게 확대할 배율(800%). 이보다 크면 화면 그리기 비용만 늘고 얻는 것이 없다.</summary>
    public const double MaxZoom = 8.0;

    /// <summary>고해상도로 읽을 때 가로 상한(px). 매우 큰 원본도 이 크기까지만 읽어 메모리를 제한한다.</summary>
    public const int MaxDecodeWidth = 6000;

    private const double WheelStepBase = 1.0015;   // 휠 한 칸(Delta 120)당 약 1.2배
    private const double FitTolerance = 1.001;     // 맞춤 배율의 이 배수 이하면 "맞춤 상태"로 본다.
    private const double MiniMapMaxWidth = 140;
    private const double MiniMapMaxHeight = 100;
    private const double PixelatedFromZoom = 2.0;  // 이 배율 이상이면 픽셀이 보이도록 보간하지 않는다.
    private const double HigherResolutionSlack = 1.02;

    public static readonly DependencyProperty SourceProperty = DependencyProperty.Register(
        nameof(Source), typeof(BitmapSource), typeof(ImageZoomViewer), new PropertyMetadata(null, OnImageChanged));

    public static readonly DependencyProperty PixelWidthProperty = DependencyProperty.Register(
        nameof(PixelWidth), typeof(int), typeof(ImageZoomViewer), new PropertyMetadata(0, OnImageChanged));

    public static readonly DependencyProperty PixelHeightProperty = DependencyProperty.Register(
        nameof(PixelHeight), typeof(int), typeof(ImageZoomViewer), new PropertyMetadata(0, OnImageChanged));

    public static readonly DependencyProperty ImageKeyProperty = DependencyProperty.Register(
        nameof(ImageKey), typeof(string), typeof(ImageZoomViewer), new PropertyMetadata(null, OnKeyChanged));

    public static readonly DependencyProperty ImageNameProperty = DependencyProperty.Register(
        nameof(ImageName), typeof(string), typeof(ImageZoomViewer), new PropertyMetadata(null, OnAutomationChanged));

    public static readonly DependencyProperty AutomationSuffixProperty = DependencyProperty.Register(
        nameof(AutomationSuffix), typeof(string), typeof(ImageZoomViewer), new PropertyMetadata(string.Empty, OnAutomationChanged));

    /// <summary>화면에 그릴 그림(해상도가 원본보다 낮을 수 있다).</summary>
    public BitmapSource? Source { get => (BitmapSource?)GetValue(SourceProperty); set => SetValue(SourceProperty, value); }

    /// <summary>원본 그림의 가로 픽셀 수(배율 계산 기준). 0이면 그림 없음.</summary>
    public int PixelWidth { get => (int)GetValue(PixelWidthProperty); set => SetValue(PixelWidthProperty, value); }

    /// <summary>원본 그림의 세로 픽셀 수.</summary>
    public int PixelHeight { get => (int)GetValue(PixelHeightProperty); set => SetValue(PixelHeightProperty, value); }

    /// <summary>그림을 구분하는 값(파일 경로). 바뀌면 맞춤으로 되돌린다.</summary>
    public string? ImageKey { get => (string?)GetValue(ImageKeyProperty); set => SetValue(ImageKeyProperty, value); }

    /// <summary>UI Automation 이름(파일 이름).</summary>
    public string? ImageName { get => (string?)GetValue(ImageNameProperty); set => SetValue(ImageNameProperty, value); }

    /// <summary>여러 칸이 동시에 보일 때 UI Automation ID가 겹치지 않도록 붙이는 접미사.</summary>
    public string AutomationSuffix { get => (string)GetValue(AutomationSuffixProperty); set => SetValue(AutomationSuffixProperty, value); }

    /// <summary>더 큰 해상도의 그림이 필요할 때(요청할 가로 픽셀 수). 같은 그림에 대해 한 번만 발생한다.</summary>
    public event Action<int>? HigherResolutionRequested;

    private double _zoom = 1;          // 현재 배율(화면 픽셀 / 원본 픽셀)
    private double _fitZoom = 1;       // 창에 맞춘 배율(최소 배율)
    private bool _isFit = true;        // 맞춤 상태인지(창 크기가 바뀌면 맞춤 배율을 다시 따른다)
    private double _offsetX, _offsetY; // 그림 왼쪽 위의 그림 영역 안 위치(DIP)
    private bool _updatingSlider;
    private bool _panning;
    private Point _panStart;
    private bool _miniMapDragging;
    private string? _requestedKey;

    public ImageZoomViewer()
    {
        InitializeComponent();
        ApplyAutomation();
    }

    private static void OnImageChanged(DependencyObject d, DependencyPropertyChangedEventArgs e) => ((ImageZoomViewer)d).Relayout();

    private static void OnKeyChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        var viewer = (ImageZoomViewer)d;
        viewer._isFit = true; // 다른 그림: 맞춤으로 시작한다.
        viewer._requestedKey = null; // 그림이 바뀌면 고해상도 요청 기록도 지운다(A→B→A에서도 다시 요청).
        viewer.Relayout();
    }

    private static void OnAutomationChanged(DependencyObject d, DependencyPropertyChangedEventArgs e) => ((ImageZoomViewer)d).ApplyAutomation();

    /// <summary>UI Automation ID/이름을 붙인다(접미사나 파일 이름이 바뀔 때마다).</summary>
    private void ApplyAutomation()
    {
        string s = AutomationSuffix ?? string.Empty;
        AutomationProperties.SetAutomationId(Img, "ImageViewer" + s);
        AutomationProperties.SetName(Img, ImageName ?? string.Empty);
        AutomationProperties.SetAutomationId(MiniImg, "ImageMiniMap" + s);
        AutomationProperties.SetAutomationId(ZoomSlider, "ImageZoomSlider" + s);
        AutomationProperties.SetName(ZoomSlider, Loc.T("확대 배율", "Zoom level"));
        AutomationProperties.SetAutomationId(PercentText, "ImageZoomPercent" + s);
        AutomationProperties.SetAutomationId(FitButton, "ImageZoomFit" + s);
        AutomationProperties.SetAutomationId(Zoom50Button, "ImageZoom50" + s);
        AutomationProperties.SetAutomationId(Zoom100Button, "ImageZoom100" + s);
        AutomationProperties.SetAutomationId(Zoom200Button, "ImageZoom200" + s);
        AutomationProperties.SetAutomationId(Zoom400Button, "ImageZoom400" + s);
    }

    private double Dpi => VisualTreeHelper.GetDpi(this).DpiScaleX;

    /// <summary>가장 작게 줄일 배율: 맞춤 배율과 100% 중 작은 쪽(작은 그림은 맞춤이 100%보다 커도 50%·100%로 줄일 수 있다).</summary>
    private double MinZoom => Math.Min(_fitZoom, 1.0);

    private bool HasImage => PixelWidth > 0 && PixelHeight > 0;

    // ----- 배치 계산 -----

    /// <summary>
    /// 현재 배율·위치를 그림 영역 크기에 맞춰 다시 계산해 화면에 반영한다(그림/크기/배율이 바뀔 때마다).
    /// 그림이 영역보다 작으면 가운데에 두고, 크면 가장자리가 비지 않게 위치를 제한한다.
    /// </summary>
    private void Relayout()
    {
        double vw = Viewport.ActualWidth, vh = Viewport.ActualHeight;
        Img.Source = Source;
        MiniImg.Source = Source;
        AutomationProperties.SetHelpText(Img, Source is null ? string.Empty : Source.PixelWidth.ToString()); // 지금 그려진 그림의 가로 해상도(진단/시험용)
        if (!HasImage || vw <= 0 || vh <= 0)
        {
            // 그림이 없거나 아직 크기를 모르는 상태: 요소는 UI Automation에 남기되 크기 0으로 둔다.
            Img.Width = 0;
            Img.Height = 0;
            MiniMap.Visibility = Visibility.Collapsed;
            UpdateBar();
            return;
        }

        double dpi = Dpi;
        _fitZoom = Math.Min(vw * dpi / PixelWidth, vh * dpi / PixelHeight);
        double maxZoom = Math.Max(MaxZoom, _fitZoom);
        _zoom = _isFit ? _fitZoom : Math.Clamp(_zoom, MinZoom, maxZoom);

        double w = PixelWidth * _zoom / dpi, h = PixelHeight * _zoom / dpi;
        Img.Width = w;
        Img.Height = h;
        _offsetX = w <= vw ? (vw - w) / 2 : Math.Clamp(_offsetX, vw - w, 0);
        _offsetY = h <= vh ? (vh - h) / 2 : Math.Clamp(_offsetY, vh - h, 0);
        Pan.X = _offsetX;
        Pan.Y = _offsetY;
        RenderOptions.SetBitmapScalingMode(Img, _zoom >= PixelatedFromZoom ? BitmapScalingMode.NearestNeighbor : BitmapScalingMode.HighQuality);

        UpdateBar();
        UpdateMiniMap(w, h, vw, vh);
        RequestHigherResolutionIfNeeded();
    }

    /// <summary>배율 막대(퍼센트, 슬라이더 위치)를 현재 배율로 갱신한다.</summary>
    private void UpdateBar()
    {
        string percent = $"{Math.Round(_zoom * 100):0}%";
        PercentText.Text = HasImage ? percent : string.Empty;
        AutomationProperties.SetName(PercentText, PercentText.Text);
        double maxZoom = Math.Max(MaxZoom, _fitZoom);
        bool canZoom = HasImage && maxZoom > MinZoom * FitTolerance;
        ZoomSlider.IsEnabled = canZoom;
        _updatingSlider = true;
        ZoomSlider.Value = canZoom ? Math.Clamp(Math.Log(_zoom / MinZoom) / Math.Log(maxZoom / MinZoom), 0, 1) : 0;
        _updatingSlider = false;
    }

    /// <summary>작은 뷰: 그림 일부만 보일 때 나타나고, 보이는 부분을 사각형으로 표시한다.</summary>
    private void UpdateMiniMap(double w, double h, double vw, double vh)
    {
        bool zoomed = w > vw + 0.5 || h > vh + 0.5;
        if (!zoomed)
        {
            MiniMap.Visibility = Visibility.Collapsed;
            return;
        }
        // 작은 뷰는 그림 영역의 일부(최대 약 30%)만 차지하게 한다: 좁은 칸에서 확대한 그림을 가리지 않도록.
        double maxW = Math.Min(MiniMapMaxWidth, vw * 0.3), maxH = Math.Min(MiniMapMaxHeight, vh * 0.3);
        if (maxW < 36 || maxH < 28)
        {
            MiniMap.Visibility = Visibility.Collapsed; // 칸이 너무 작아 작은 뷰를 둘 자리가 없다.
            return;
        }
        double scale = Math.Min(maxW / PixelWidth, maxH / PixelHeight);
        double mw = Math.Max(8, Math.Round(PixelWidth * scale)), mh = Math.Max(8, Math.Round(PixelHeight * scale));
        MiniImg.Width = mw;
        MiniImg.Height = mh;
        double left = Math.Max(0, -_offsetX) / w, top = Math.Max(0, -_offsetY) / h;
        double right = Math.Min(w, vw - _offsetX) / w, bottom = Math.Min(h, vh - _offsetY) / h;
        Canvas.SetLeft(MiniView, left * mw);
        Canvas.SetTop(MiniView, top * mh);
        MiniView.Width = Math.Max(2, (right - left) * mw);
        MiniView.Height = Math.Max(2, (bottom - top) * mh);
        AutomationProperties.SetName(MiniImg, $"{left:0.00},{top:0.00},{right - left:0.00},{bottom - top:0.00}");
        MiniMap.Visibility = Visibility.Visible;
    }

    /// <summary>확대 상태에서 화면에 그려진 그림이 필요한 해상도보다 낮으면 더 큰 그림을 요청한다(같은 그림당 한 번).</summary>
    private void RequestHigherResolutionIfNeeded()
    {
        if (_isFit || Source is not { } src || ImageKey is not { } key || key == _requestedKey)
        {
            return; // 맞춤 상태에서는 기본 큰 그림으로 충분하다. 이미 요청했으면 반복하지 않는다.
        }
        int needed = (int)Math.Ceiling(PixelWidth * Math.Min(_zoom, 1.0));
        if (src.PixelWidth < PixelWidth && src.PixelWidth * HigherResolutionSlack < needed)
        {
            _requestedKey = key;
            HigherResolutionRequested?.Invoke(Math.Min(PixelWidth, MaxDecodeWidth));
        }
        else
        {
            // 이미 충분한 해상도.
        }
    }

    // ----- 배율 바꾸기 -----

    /// <summary>
    /// 배율을 바꾼다. <paramref name="anchor"/>(그림 영역 안 위치, DIP) 아래의 그림 점이 그 자리에 머물도록 위치를 조정한다.
    /// 맞춤 배율 근처면 맞춤 상태로 돌아간다.
    /// </summary>
    private void ZoomAt(double newZoom, Point anchor)
    {
        if (!HasImage || Viewport.ActualWidth <= 0)
        {
            return;
        }
        newZoom = Math.Clamp(newZoom, MinZoom, Math.Max(MaxZoom, _fitZoom));
        double ratio = newZoom / _zoom;
        _offsetX = anchor.X - (anchor.X - _offsetX) * ratio;
        _offsetY = anchor.Y - (anchor.Y - _offsetY) * ratio;
        _zoom = newZoom;
        _isFit = newZoom <= _fitZoom * FitTolerance && newZoom * FitTolerance >= _fitZoom;
        Relayout();
    }

    private Point ViewportCenter => new(Viewport.ActualWidth / 2, Viewport.ActualHeight / 2);

    private void ZoomFit()
    {
        _isFit = true;
        Relayout();
    }

    private void OnViewportSizeChanged(object sender, SizeChangedEventArgs e) => Relayout();

    private void OnFitClick(object sender, RoutedEventArgs e) => ZoomFit();

    private void OnPresetClick(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { Tag: string tag } && double.TryParse(tag, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out double z))
        {
            ZoomAt(z, ViewportCenter);
        }
    }

    private void OnSliderValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (_updatingSlider || !HasImage)
        {
            return; // 코드가 막대를 갱신하는 중이거나 그림이 없을 때는 사용자 조작이 아니다.
        }
        double maxZoom = Math.Max(MaxZoom, _fitZoom);
        ZoomAt(MinZoom * Math.Pow(maxZoom / MinZoom, e.NewValue), ViewportCenter);
    }

    private void OnViewportMouseWheel(object sender, MouseWheelEventArgs e)
    {
        ZoomAt(_zoom * Math.Pow(WheelStepBase, e.Delta), e.GetPosition(Viewport));
        e.Handled = true;
    }

    // ----- 끌어서 이동 / 더블클릭 -----

    private void OnViewportMouseDown(object sender, MouseButtonEventArgs e)
    {
        if (!HasImage)
        {
            return;
        }
        if (e.ClickCount == 2)
        {
            // 더블클릭: 맞춤이면 클릭한 곳을 100%로, 확대 중이면 맞춤으로.
            if (_isFit)
            {
                ZoomAt(1.0, e.GetPosition(Viewport));
            }
            else
            {
                ZoomFit();
            }
            return;
        }
        _panning = true;
        _panStart = e.GetPosition(Viewport);
        Viewport.CaptureMouse();
        Viewport.Cursor = Cursors.SizeAll;
    }

    private void OnViewportMouseMove(object sender, MouseEventArgs e)
    {
        if (!_panning)
        {
            return;
        }
        Point p = e.GetPosition(Viewport);
        _offsetX += p.X - _panStart.X;
        _offsetY += p.Y - _panStart.Y;
        _panStart = p;
        Relayout(); // 위치 제한은 Relayout이 한다.
    }

    private void OnViewportMouseUp(object sender, MouseButtonEventArgs e)
    {
        if (_panning)
        {
            _panning = false;
            Viewport.ReleaseMouseCapture();
            Viewport.Cursor = null;
        }
    }

    // ----- 작은 뷰 -----

    private void OnMiniMapMouseDown(object sender, MouseButtonEventArgs e)
    {
        _miniMapDragging = true;
        MiniMap.CaptureMouse();
        CenterOnMiniMapPoint(e.GetPosition(MiniMapContent));
        e.Handled = true; // 뒤의 그림 영역이 끌기를 시작하지 않게 한다.
    }

    private void OnMiniMapMouseMove(object sender, MouseEventArgs e)
    {
        if (_miniMapDragging)
        {
            CenterOnMiniMapPoint(e.GetPosition(MiniMapContent));
            e.Handled = true;
        }
    }

    private void OnMiniMapMouseUp(object sender, MouseButtonEventArgs e)
    {
        if (_miniMapDragging)
        {
            _miniMapDragging = false;
            MiniMap.ReleaseMouseCapture();
            e.Handled = true;
        }
    }

    /// <summary>작은 뷰의 한 점(전체 그림에서의 비율)이 그림 영역 가운데에 오도록 이동한다.</summary>
    private void CenterOnMiniMapPoint(Point p)
    {
        if (MiniImg.Width <= 0 || MiniImg.Height <= 0)
        {
            return;
        }
        double nx = Math.Clamp(p.X / MiniImg.Width, 0, 1), ny = Math.Clamp(p.Y / MiniImg.Height, 0, 1);
        _offsetX = Viewport.ActualWidth / 2 - nx * Img.Width;
        _offsetY = Viewport.ActualHeight / 2 - ny * Img.Height;
        Relayout();
    }
}
