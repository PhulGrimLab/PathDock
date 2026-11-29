using System.ComponentModel;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using PathDock.App.ViewModels;
using PathDock.Core.Explorer;

namespace PathDock.App.Views;

/// <summary>
/// 현재 폴더 파일 목록 뷰. code-behind에는 UI 이벤트(머리글 클릭, 더블클릭, 단축키)를 ExplorerViewModel 명령으로
/// 전달하는 코드와 정렬 표시(▲▼) 갱신만 둔다. 로직은 모두 <see cref="ExplorerViewModel"/>에 있다.
/// </summary>
public partial class FileListView : UserControl
{
    public FileListView()
    {
        InitializeComponent();
        FileList.AddHandler(GridViewColumnHeader.ClickEvent, new RoutedEventHandler(OnColumnHeaderClick));
        DataContextChanged += OnDataContextChanged;
        FileList.SizeChanged += (_, _) => FitColumns();
        Loaded += (_, _) =>
        {
            Services.FontService.UiFontChanged += FitColumns;
            FitColumns();
        };
        Unloaded += (_, _) => Services.FontService.UiFontChanged -= FitColumns;
    }

    /// <summary>
    /// 날짜/크기/하위 항목 열은 글자 크기에 비례한 폭으로, 이름 열은 남는 폭을 채운다.
    /// 고정 폭이면 기본 창에서도 크기 열이 잘려 가로 스크롤이 필요했다.
    /// </summary>
    private void FitColumns()
    {
        double fs = TryFindResource("PdFontSize") is double d ? d : 12;
        ModifiedColumn.Width = Math.Round(fs * 10.7);
        SizeColumn.Width = Math.Round(fs * 7.3);
        CountColumn.Width = Math.Round(fs * 11);
        double available = FileList.ActualWidth - ModifiedColumn.Width - SizeColumn.Width - CountColumn.Width - SystemParameters.VerticalScrollBarWidth - 14;
        NameColumn.Width = Math.Max(110, available);
    }

    /// <summary>
    /// 썸네일 항목이 화면에 만들어질 때(가상화: 보이는 것만 만들어진다) 썸네일을 비동기로 읽는다. 읽는 사이 항목이 사라졌다면 결과를 바로 놓는다.
    /// 실패(손상·0바이트 등)하면 썸네일은 빈 칸으로 남고 앱은 계속 동작한다.
    /// </summary>
    private async void OnThumbLoaded(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { DataContext: FileItemViewModel item } element)
        {
            return;
        }
        try
        {
            await item.LoadPreviewAsync();
        }
        catch (Exception ex) when (ex is System.IO.IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            return; // 읽을 수 없는 파일: 썸네일 없이 둔다.
        }
        if (!element.IsLoaded)
        {
            item.Preview = null; // 읽는 사이 화면 밖으로 밀려난 항목: 메모리에 남기지 않는다.
        }
        else
        {
            // 아직 보이는 항목: 썸네일 유지.
        }
    }

    /// <summary>썸네일 항목이 화면 밖으로 밀려나면(가상화로 해제) 썸네일 그림을 놓아 수백~수천 장 폴더에서 메모리가 쌓이지 않게 한다. 다시 보이면 다시 읽는다.</summary>
    private void OnThumbUnloaded(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: FileItemViewModel item })
        {
            item.Preview = null;
        }
    }

    /// <summary>확대 보기가 더 선명한 그림을 요청하면 ViewModel이 큰 그림을 다시 읽게 한다(읽기는 비동기, 실패하면 지금 그림 유지).</summary>
    private async void OnZoomHigherResolutionRequested(int width)
    {
        if (Vm is { } vm)
        {
            try
            {
                await vm.LoadHigherResolutionAsync(width);
            }
            catch (Exception ex) when (ex is System.IO.IOException or UnauthorizedAccessException or InvalidOperationException or OutOfMemoryException)
            {
                // 고해상도로 읽지 못함(메모리 부족 등): 지금 보이는 그림으로 계속 쓴다.
            }
        }
    }

    private const double ThumbListMinWidth = 96;
    private const double ThumbListMaxWidth = 170;
    private const double ThumbListWidthRatio = 0.26;

    /// <summary>폴더 칸 폭에 비례해 썸네일 목록 폭을 정한다(좁은 칸에서도 큰 그림이 대부분을 차지하도록 최소·최대 폭으로 제한).</summary>
    private void OnImageViewSizeChanged(object sender, SizeChangedEventArgs e)
    {
        ImageThumbList.Width = Math.Clamp(Math.Round(e.NewSize.Width * ThumbListWidthRatio), ThumbListMinWidth, ThumbListMaxWidth);
    }

    private ExplorerViewModel? Vm => DataContext as ExplorerViewModel;

    /// <summary>ViewModel이 바뀌면 정렬 표시를 갱신하도록 변경 알림을 구독한다.</summary>
    private void OnDataContextChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        if (e.OldValue is INotifyPropertyChanged old)
        {
            old.PropertyChanged -= OnViewModelPropertyChanged;
        }
        if (e.NewValue is INotifyPropertyChanged now)
        {
            now.PropertyChanged += OnViewModelPropertyChanged;
        }
        UpdateColumnHeaders();
    }

    private void OnViewModelPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(ExplorerViewModel.NameHeader) or nameof(ExplorerViewModel.ModifiedHeader) or nameof(ExplorerViewModel.SizeHeader))
        {
            UpdateColumnHeaders();
        }
    }

    private void UpdateColumnHeaders()
    {
        if (Vm is not { } vm)
        {
            return;
        }
        NameColumn.Header = vm.NameHeader;
        ModifiedColumn.Header = vm.ModifiedHeader;
        SizeColumn.Header = vm.SizeHeader;
    }

    private void OnColumnHeaderClick(object sender, RoutedEventArgs e)
    {
        if (Vm is not { } vm || e.OriginalSource is not GridViewColumnHeader { Column: { } column })
        {
            return;
        }
        if (column == NameColumn)
        {
            vm.SortByCommand.Execute(SortKey.Name);
        }
        else if (column == ModifiedColumn)
        {
            vm.SortByCommand.Execute(SortKey.Modified);
        }
        else if (column == SizeColumn)
        {
            vm.SortByCommand.Execute(SortKey.Size);
        }
        else
        {
            // "하위 항목" 열은 정렬 기준이 아니다.
        }
    }

    private void FilterBox_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape && Vm is { } vm)
        {
            vm.FilterText = string.Empty;
            FileList.Focus();
            e.Handled = true;
        }
    }

    /// <summary>이름 칸 툴팁: 이미지는 썸네일, 텍스트는 앞 20줄을 읽어 보여주고, 그 밖의 항목이거나 읽을 수 없으면 열지 않는다.</summary>
    private async void OnNameToolTipOpening(object sender, ToolTipEventArgs e)
    {
        if (sender is not FrameworkElement { DataContext: FileItemViewModel item } element)
        {
            return;
        }
        if (!item.IsPreviewable)
        {
            e.Handled = true; // 미리보기 대상이 아니면 툴팁을 띄우지 않는다.
            return;
        }
        if (!await item.LoadPreviewAsync() && ToolTipService.GetToolTip(element) is ToolTip tip)
        {
            tip.IsOpen = false; // 손상되었거나 읽을 수 없는 이미지: 조용히 닫는다.
        }
    }

    private void FileList_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        Vm?.SetSelection(FileList.SelectedItems.OfType<FileItemViewModel>());
    }

    private void FileList_MouseDoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (Vm is { SelectedItem: { } item } vm)
        {
            vm.OpenItemCommand.Execute(item);
        }
        else
        {
            // 빈 영역 더블클릭: 동작 없음.
        }
    }

    /// <summary>목록 단축키: Ctrl+F=이름 필터, Ctrl+C/X/V=복사/잘라내기/붙여넣기, Enter=열기, Backspace=상위, F2=이름 변경, Delete=삭제, F5=새로 고침, Ctrl+Shift+N=새 폴더, Ctrl+H=숨김 파일 표시, Ctrl+Shift+C=경로 복사, Ctrl+Shift+V=터미널에 경로 입력, Alt+Enter=속성.</summary>
    private void FileList_KeyDown(object sender, KeyEventArgs e)
    {
        if (Vm is not { } vm)
        {
            return;
        }
        Key key = e.Key == Key.System ? e.SystemKey : e.Key; // Alt를 누른 채는 Key.System으로 오고 실제 키는 SystemKey에 있다.
        if (key == Key.Enter && Keyboard.Modifiers == ModifierKeys.Alt)
        {
            vm.ShowPropertiesCommand.Execute(null);
        }
        else if (key == Key.Enter && vm.SelectedItem is { } item)
        {
            vm.OpenItemCommand.Execute(item);
        }
        else if (e.Key == Key.C && Keyboard.Modifiers == (ModifierKeys.Control | ModifierKeys.Shift))
        {
            vm.CopyPathCommand.Execute(null);
        }
        else if (e.Key == Key.C && Keyboard.Modifiers == ModifierKeys.Control)
        {
            vm.CopySelectedCommand.Execute(null);
        }
        else if (e.Key == Key.X && Keyboard.Modifiers == ModifierKeys.Control)
        {
            vm.CutSelectedCommand.Execute(null);
        }
        else if (e.Key == Key.V && Keyboard.Modifiers == (ModifierKeys.Control | ModifierKeys.Shift))
        {
            vm.SendPathsToTerminalCommand.Execute(null);
        }
        else if (e.Key == Key.V && Keyboard.Modifiers == ModifierKeys.Control)
        {
            vm.PasteCommand.Execute(null);
        }
        else if (e.Key == Key.F && Keyboard.Modifiers == ModifierKeys.Control)
        {
            FilterBox.Focus();
            FilterBox.SelectAll();
        }
        else if (e.Key == Key.F2)
        {
            vm.RenameSelectedCommand.Execute(null);
        }
        else if (e.Key == Key.Delete)
        {
            vm.DeleteSelectedCommand.Execute(null);
        }
        else if (e.Key == Key.F5)
        {
            vm.RefreshCommand.Execute(null);
        }
        else if (e.Key == Key.H && Keyboard.Modifiers == ModifierKeys.Control)
        {
            vm.ToggleHiddenCommand.Execute(null);
        }
        else if (e.Key == Key.N && Keyboard.Modifiers == (ModifierKeys.Control | ModifierKeys.Shift))
        {
            vm.NewFolderCommand.Execute(null);
        }
        else if (e.Key == Key.Back)
        {
            vm.GoUpCommand.Execute(null);
        }
        else
        {
            return; // 그 밖의 키는 ListView 기본 동작.
        }
        e.Handled = true;
    }
}
