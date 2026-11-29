using System.ComponentModel;
using System.Windows.Data;
using System.Windows.Media.Imaging;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using PathDock.Core.Localization;

namespace PathDock.App.ViewModels;

/// <summary>
/// 이미지 보기 모드: 현재 폴더의 이미지 파일만 왼쪽에 세로 썸네일 목록으로 보이고, 고른 이미지를 폴더 칸 대부분을 채워 크게 보여준다.
/// Owner: ExplorerViewModel(영역마다 하나), Lifetime: 앱 전체. UI 스레드 전용. 큰 그림은 스레드 풀에서 읽고 결과만 UI 스레드에서 반영한다
/// (여러 번 빠르게 고르면 <see cref="_viewLoadVersion"/>으로 늦게 도착한 이전 결과를 버린다).
/// </summary>
public sealed partial class ExplorerViewModel
{
    /// <summary>썸네일 목록의 원본: <see cref="Items"/> 중 이미지 파일만(정렬은 파일 목록과 같다). 파일 목록의 검색 필터와는 별개의 뷰다.</summary>
    public ICollectionView ImageItems { get; }

    /// <summary>이미지 보기 모드가 켜져 있는지(폴더 이동해도 유지된다).</summary>
    [ObservableProperty]
    private bool _isImageViewMode;

    /// <summary>썸네일 목록에서 고른 이미지(큰 그림으로 보여줄 대상). 모드가 꺼지면 null.</summary>
    [ObservableProperty]
    private FileItemViewModel? _selectedImage;

    /// <summary>큰 그림. 읽는 동안에는 썸네일을 대신 보여주고, 다 읽으면 큰 그림으로 바뀐다.</summary>
    [ObservableProperty]
    private BitmapSource? _viewedImage;

    /// <summary>큰 그림의 원본 가로·세로 픽셀 수(확대 배율 계산 기준). 아직 모르면 0.</summary>
    [ObservableProperty]
    private int _viewedPixelWidth;

    [ObservableProperty]
    private int _viewedPixelHeight;

    /// <summary>큰 그림 아래 줄 문구. 예: "3 / 75 · 1920×1080 · 239.2 KB". 이미지가 없으면 빈 문자열.</summary>
    [ObservableProperty]
    private string _viewedImageInfo = string.Empty;

    /// <summary>현재 폴더에 이미지가 하나라도 있는지(없으면 안내 문구를 보인다).</summary>
    public bool HasImages => ImageCount > 0;

    /// <summary>현재 폴더의 이미지 수.</summary>
    public int ImageCount => Items.Count(i => i.IsImageFile);

    private int _viewLoadVersion;

    /// <summary>머리글의 이미지 보기 버튼: 모드를 켜고 끈다.</summary>
    [RelayCommand]
    private void ToggleImageView() => IsImageViewMode = !IsImageViewMode;

    partial void OnIsImageViewModeChanged(bool value)
    {
        OnPropertyChanged(nameof(HasImages));
        if (value)
        {
            // 켤 때: 파일 목록에서 고른 항목이 이미지면 그것을, 아니면 첫 이미지를 고른다.
            SelectedImage = SelectedItem is { IsImageFile: true } picked ? picked : FirstImage();
        }
        else
        {
            SelectedImage = null; // 끄면 큰 그림 메모리를 놓는다.
        }
    }

    partial void OnSelectedImageChanged(FileItemViewModel? value)
    {
        _ = ShowImageAsync(value);
    }

    private FileItemViewModel? FirstImage() => Items.FirstOrDefault(i => i.IsImageFile);

    /// <summary>
    /// 폴더 목록이 바뀐 직후(이동·새로 고침) 호출. 모드가 켜져 있으면 같은 파일이 아직 있을 때 그대로 고르고(새로 고침 시 위치 유지),
    /// 없으면 첫 이미지를 고른다. 꺼져 있으면 아무것도 하지 않는다(else: 큰 그림은 이미 놓았음).
    /// </summary>
    /// <param name="keepPath">목록을 바꾸기 전에 고른 이미지의 전체 경로(없으면 null).</param>
    private void OnListingApplied(string? keepPath)
    {
        OnPropertyChanged(nameof(HasImages));
        if (!IsImageViewMode)
        {
            return;
        }
        FileItemViewModel? same = keepPath is null ? null : Items.FirstOrDefault(i => i.IsImageFile && string.Equals(i.FullPath, keepPath, StringComparison.OrdinalIgnoreCase));
        SelectedImage = same ?? FirstImage();
    }

    /// <summary>고른 이미지를 큰 그림으로 읽어 보여준다. 읽을 수 없으면 썸네일(있다면)만 남기고 정보 줄에 알린다.</summary>
    private async Task ShowImageAsync(FileItemViewModel? item)
    {
        int version = ++_viewLoadVersion;
        _highResRequestedFor = null;
        if (item is null)
        {
            ViewedImage = null;
            ViewedPixelWidth = 0;
            ViewedPixelHeight = 0;
            ViewedImageInfo = string.Empty;
            return;
        }

        int number = ImageItems.Cast<object>().TakeWhile(o => !ReferenceEquals(o, item)).Count() + 1;
        string position = $"{number} / {ImageCount}";
        ViewedImage = item.Preview?.Image; // 큰 그림이 올 때까지 이미 읽은 썸네일을 임시로 보여준다(없으면 빈 화면).
        ViewedPixelWidth = item.Preview?.PixelWidth ?? 0;
        ViewedPixelHeight = item.Preview?.PixelHeight ?? 0;
        ViewedImageInfo = $"{position} · {Loc.T("불러오는 중…", "Loading…")}";

        Services.ImagePreview? large = await Services.ImagePreviewService.LoadLargeAsync(item.FullPath);
        if (version != _viewLoadVersion)
        {
            return; // 그사이 다른 이미지를 골랐다: 이 결과는 버린다.
        }
        if (large is null)
        {
            ViewedImageInfo = $"{position} · {Loc.T("이미지를 읽을 수 없습니다", "Could not read the image")}";
            return;
        }
        ApplyViewedImage(large);
        ViewedImageInfo = $"{position} · {large.InfoText}";
    }

    /// <summary>
    /// 읽은 그림을 보여준다. 확대 요청으로 읽은 고해상도 그림이 먼저 도착했다면 늦게 온 낮은 해상도 그림이 덮어쓰지 않도록,
    /// 지금 보이는 그림보다 가로 해상도가 낮으면 그림은 바꾸지 않고 원본 크기만 갱신한다.
    /// </summary>
    private void ApplyViewedImage(Services.ImagePreview loaded)
    {
        if (ViewedImage is null || loaded.Image.PixelWidth >= ViewedImage.PixelWidth)
        {
            ViewedImage = loaded.Image;
        }
        else
        {
            // 이미 더 선명한 그림이 보이는 중: 그대로 둔다.
        }
        ViewedPixelWidth = loaded.PixelWidth;
        ViewedPixelHeight = loaded.PixelHeight;
    }

    /// <summary>
    /// 확대 보기가 더 큰 해상도를 요청했을 때(뷰가 호출): 고른 이미지를 <paramref name="width"/>px(상한 <see cref="Controls.ImageZoomViewer.MaxDecodeWidth"/>)로 다시 읽어 교체한다.
    /// 그림당 한 번만 읽고, 읽는 사이 다른 이미지를 골랐으면 결과를 버린다.
    /// </summary>
    public async Task LoadHigherResolutionAsync(int width)
    {
        FileItemViewModel? item = SelectedImage;
        if (item is null || ReferenceEquals(_highResRequestedFor, item))
        {
            return;
        }
        _highResRequestedFor = item;
        int version = _viewLoadVersion;
        Services.ImagePreview? loaded = await Services.ImagePreviewService.LoadLargeAsync(item.FullPath, Math.Min(width, Controls.ImageZoomViewer.MaxDecodeWidth));
        if (loaded is null || version != _viewLoadVersion)
        {
            return; // 읽지 못했거나 다른 이미지로 넘어감: 지금 보이는 그림을 유지한다.
        }
        ApplyViewedImage(loaded);
    }

    private FileItemViewModel? _highResRequestedFor;
}
