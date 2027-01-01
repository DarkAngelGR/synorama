# Notch - a small "island" at the top of the screen.
# No network access, no admin rights, no injection into other programs.
# Reads: the current song (Windows media controls), volume, CPU and memory use, and
# the size of the front window (only to hide during full screen).
param([string]$Snapshot)   # -Snapshot <folder> saves pictures of each state, then exits

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase, System.Runtime.WindowsRuntime

$mutex = New-Object Threading.Mutex($false, 'Local\NotchIsland')
if (-not $Snapshot -and -not $mutex.WaitOne(0)) { return }   # already running

Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;

[Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioEndpointVolume {
    int f1(); int f2(); int f3(); int f4();
    int SetMasterVolumeLevelScalar(float level, ref Guid ctx);
    int f6();
    int GetMasterVolumeLevelScalar(out float level);
    int f8(); int f9(); int f10(); int f11();
    int SetMute([MarshalAs(UnmanagedType.Bool)] bool mute, ref Guid ctx);
    int GetMute([MarshalAs(UnmanagedType.Bool)] out bool mute);
}
[Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice { int Activate(ref Guid iid, int ctx, IntPtr p, [MarshalAs(UnmanagedType.IUnknown)] out object o); }
[Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator { int f1(); int GetDefaultAudioEndpoint(int flow, int role, out IMMDevice device); }
[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumerator { }

public static class Native {
    static IAudioEndpointVolume Endpoint() {
        IMMDevice d; object o; Guid iid = typeof(IAudioEndpointVolume).GUID;
        var e = (IMMDeviceEnumerator)new MMDeviceEnumerator();
        Marshal.ThrowExceptionForHR(e.GetDefaultAudioEndpoint(0, 1, out d));
        Marshal.ThrowExceptionForHR(d.Activate(ref iid, 23, IntPtr.Zero, out o));
        return (IAudioEndpointVolume)o;
    }
    public static float GetVolume() { float v; Endpoint().GetMasterVolumeLevelScalar(out v); return v; }
    public static void SetVolume(float v) { Guid g = Guid.Empty; Endpoint().SetMasterVolumeLevelScalar(Math.Max(0f, Math.Min(1f, v)), ref g); }
    public static bool GetMute() { bool m; Endpoint().GetMute(out m); return m; }
    public static void ToggleMute() { var ep = Endpoint(); bool m; ep.GetMute(out m); Guid g = Guid.Empty; ep.SetMute(!m, ref g); }

    [StructLayout(LayoutKind.Sequential)] struct MemStatus { public uint Length, Load; public ulong a, b, c, d, e, f, g; }
    [DllImport("kernel32.dll")] static extern bool GlobalMemoryStatusEx(ref MemStatus s);
    public static int Memory() { var s = new MemStatus(); s.Length = (uint)Marshal.SizeOf(s); GlobalMemoryStatusEx(ref s); return (int)s.Load; }

    [DllImport("kernel32.dll")] static extern bool GetSystemTimes(out long idle, out long kernel, out long user);
    static long lastIdle, lastTotal;
    public static int Cpu() {
        long i, k, u; GetSystemTimes(out i, out k, out u);
        long total = k + u, dt = total - lastTotal, di = i - lastIdle;
        lastIdle = i; lastTotal = total;
        return dt <= 0 ? 0 : (int)Math.Round(100.0 * (dt - di) / dt);
    }

    [StructLayout(LayoutKind.Sequential)] struct Rect { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] struct MonitorInfo { public int Size; public Rect Monitor, Work; public uint Flags; }
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr h, uint flags);
    [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr m, ref MonitorInfo i);
    [DllImport("shell32.dll")] static extern int SHQueryUserNotificationState(out int state);

    // True when a game, video or presentation covers the main screen.
    public static bool IsFullScreen() {
        int state; if (SHQueryUserNotificationState(out state) == 0 && (state == 3 || state == 4)) return true;
        IntPtr h = GetForegroundWindow(); if (h == IntPtr.Zero) return false;
        var name = new StringBuilder(64); GetClassName(h, name, 64);
        string c = name.ToString(); if (c == "Progman" || c == "WorkerW" || c == "Shell_TrayWnd") return false;
        var info = new MonitorInfo(); info.Size = Marshal.SizeOf(info);
        if (!GetMonitorInfo(MonitorFromWindow(h, 2), ref info) || (info.Flags & 1) == 0) return false;
        Rect r; GetWindowRect(h, out r); Rect m = info.Monitor;
        return r.L <= m.L && r.T <= m.T && r.R >= m.R && r.B >= m.B;
    }

    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
    [DllImport("user32.dll")] static extern int SetWindowLong(IntPtr h, int i, int v);
    // Never take keyboard focus, and stay out of Alt+Tab.
    public static void MakeOverlay(IntPtr h) { SetWindowLong(h, -20, GetWindowLong(h, -20) | 0x08000000 | 0x00000080); }
}
'@

# ---------- window ----------
[xml]$xaml = @'
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Title="Notch" Width="440" Height="220" WindowStyle="None" AllowsTransparency="True"
        Background="Transparent" Topmost="True" ShowInTaskbar="False" ShowActivated="False"
        ResizeMode="NoResize" FontFamily="Segoe UI Variable Text, Segoe UI" TextOptions.TextFormattingMode="Display">
  <Window.Resources>
    <Style x:Key="Btn" TargetType="Button">
      <Setter Property="Foreground" Value="White"/>
      <Setter Property="FontFamily" Value="Segoe Fluent Icons, Segoe MDL2 Assets"/>
      <Setter Property="FontSize" Value="14"/>
      <Setter Property="Width" Value="32"/>
      <Setter Property="Height" Value="28"/>
      <Setter Property="Focusable" Value="False"/>
      <Setter Property="Cursor" Value="Hand"/>
      <Setter Property="Template">
        <Setter.Value>
          <ControlTemplate TargetType="Button">
            <Border x:Name="bg" Background="Transparent" CornerRadius="14">
              <ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/>
            </Border>
            <ControlTemplate.Triggers>
              <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="bg" Property="Background" Value="#33FFFFFF"/></Trigger>
              <Trigger Property="IsPressed" Value="True"><Setter TargetName="bg" Property="Background" Value="#55FFFFFF"/></Trigger>
            </ControlTemplate.Triggers>
          </ControlTemplate>
        </Setter.Value>
      </Setter>
    </Style>
  </Window.Resources>
  <Grid>
    <Border x:Name="Island" Width="96" Height="28" VerticalAlignment="Top" HorizontalAlignment="Center" Margin="0,2,0,0"
            Background="#FF000000" BorderBrush="#26FFFFFF" BorderThickness="1" CornerRadius="14" ClipToBounds="True">
      <Grid>
        <TextBlock x:Name="IdleClock" Foreground="White" FontSize="13" FontWeight="SemiBold"
                   HorizontalAlignment="Center" VerticalAlignment="Center"/>

        <Grid x:Name="Compact" Visibility="Collapsed" Margin="6,0,8,0">
          <Grid.ColumnDefinitions><ColumnDefinition Width="Auto"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
          <Border Width="20" Height="20" CornerRadius="6" Background="#FF2C2C2E"><Border x:Name="SmallArt" CornerRadius="6"/></Border>
          <TextBlock x:Name="SmallTitle" Grid.Column="1" Foreground="White" FontSize="12" Margin="8,0"
                     VerticalAlignment="Center" TextTrimming="CharacterEllipsis"/>
          <TextBlock x:Name="SmallClock" Grid.Column="2" Foreground="#FF98989F" FontSize="12" VerticalAlignment="Center"/>
        </Grid>

        <Grid x:Name="Expanded" Visibility="Collapsed" Width="378" Margin="0,14,0,0" VerticalAlignment="Top">
          <StackPanel>
            <DockPanel>
              <TextBlock x:Name="BigClock" DockPanel.Dock="Right" Foreground="White" FontSize="24" FontWeight="SemiBold"/>
              <TextBlock x:Name="DateText" Foreground="#FF98989F" FontSize="13" VerticalAlignment="Center"/>
            </DockPanel>

            <Grid x:Name="Media" Margin="0,10,0,0">
              <Grid.ColumnDefinitions><ColumnDefinition Width="Auto"/><ColumnDefinition Width="*"/><ColumnDefinition Width="Auto"/></Grid.ColumnDefinitions>
              <Border Width="44" Height="44" CornerRadius="10" Background="#FF2C2C2E"><Border x:Name="BigArt" CornerRadius="10"/></Border>
              <StackPanel Grid.Column="1" Margin="12,0" VerticalAlignment="Center">
                <TextBlock x:Name="Title" Foreground="White" FontSize="13" FontWeight="SemiBold" TextTrimming="CharacterEllipsis"/>
                <TextBlock x:Name="Artist" Foreground="#FF98989F" FontSize="12" TextTrimming="CharacterEllipsis"/>
              </StackPanel>
              <StackPanel Grid.Column="2" Orientation="Horizontal">
                <Button x:Name="Prev" Style="{StaticResource Btn}" Content="&#xE892;"/>
                <Button x:Name="Play" Style="{StaticResource Btn}" Content="&#xE768;"/>
                <Button x:Name="Next" Style="{StaticResource Btn}" Content="&#xE893;"/>
              </StackPanel>
            </Grid>

            <DockPanel Margin="0,12,0,0">
              <Button x:Name="Mute" Style="{StaticResource Btn}" Content="&#xE767;" Margin="-7,0,6,0"/>
              <TextBlock x:Name="VolText" DockPanel.Dock="Right" Foreground="#FF98989F" FontSize="12" Width="40" TextAlignment="Right" VerticalAlignment="Center"/>
              <Grid x:Name="VolBar" Background="Transparent" Height="20" Cursor="Hand">
                <Border Height="6" CornerRadius="3" Background="#FF3A3A3C"/>
                <Border x:Name="VolFill" Height="6" CornerRadius="3" Background="White" HorizontalAlignment="Left"/>
              </Grid>
            </DockPanel>

            <TextBlock x:Name="Stats" Foreground="#FF98989F" FontSize="12" Margin="0,8,0,0" HorizontalAlignment="Center"/>
          </StackPanel>
        </Grid>
      </Grid>
    </Border>
  </Grid>
</Window>
'@

$win = [Windows.Markup.XamlReader]::Load((New-Object Xml.XmlNodeReader $xaml))
$ui = @{}
foreach ($n in 'Island','IdleClock','Compact','SmallArt','SmallTitle','SmallClock','Expanded','BigClock','DateText','Media','BigArt','Title','Artist','Prev','Play','Next','Mute','VolText','VolBar','VolFill','Stats') {
    $ui[$n] = $win.FindName($n)
}

# ---------- current song ----------
$asTask = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
} | Select-Object -First 1
function Wait-WinRT($operation, [type]$resultType) {
    $task = $asTask.MakeGenericMethod($resultType).Invoke($null, @($operation))
    if ($task.Wait(400)) { $task.Result }
}
$script:manager = $null
try {
    $mt = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime]
    $script:manager = Wait-WinRT ($mt::RequestAsync()) $mt
} catch { }

$script:song = $null
$script:artKey = ''

function Get-AlbumArt($thumbnail) {
    try {
        $type = [Windows.Storage.Streams.IRandomAccessStreamWithContentType, Windows.Storage.Streams, ContentType = WindowsRuntime]
        $stream = Wait-WinRT ($thumbnail.OpenReadAsync()) $type
        # PowerShell sees the stream as a bare COM object, so call this through reflection.
        $inputType = [Windows.Storage.Streams.IInputStream, Windows.Storage.Streams, ContentType = WindowsRuntime]
        $method = [System.IO.WindowsRuntimeStreamExtensions].GetMethod('AsStreamForRead', [type[]]@($inputType))
        $net = $method.Invoke($null, @($stream))
        $copy = New-Object IO.MemoryStream
        $net.CopyTo($copy); $copy.Position = 0
        $image = New-Object Windows.Media.Imaging.BitmapImage
        $image.BeginInit(); $image.CacheOption = 'OnLoad'; $image.DecodePixelWidth = 96; $image.StreamSource = $copy; $image.EndInit()
        $brush = New-Object Windows.Media.ImageBrush $image
        $brush.Stretch = 'UniformToFill'
        return $brush
    } catch { return $null }
}

function Update-Song {
    $script:song = $null
    if (-not $script:manager) { return }
    try {
        $session = $script:manager.GetCurrentSession()
        if (-not $session) { return }
        $pt = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties, Windows.Media.Control, ContentType = WindowsRuntime]
        $p = Wait-WinRT ($session.TryGetMediaPropertiesAsync()) $pt
        if (-not $p -or -not $p.Title) { return }
        $script:song = @{ Session = $session; Title = $p.Title; Artist = $p.Artist; Playing = ("$($session.GetPlaybackInfo().PlaybackStatus)" -eq 'Playing') }
        $key = "$($p.Title)|$($p.Artist)"
        if ($key -ne $script:artKey) {
            $art = if ($p.Thumbnail) { Get-AlbumArt $p.Thumbnail }
            $ui.SmallArt.Background = $art; $ui.BigArt.Background = $art
            if ($art) { $script:artKey = $key }   # otherwise try again next second
        }
    } catch { }
}

# ---------- drawing ----------
$script:open = $false

function Set-Size([double]$width, [double]$height, [double]$radius) {
    if ($Snapshot) { $ui.Island.Width = $width; $ui.Island.Height = $height }
    else {
        foreach ($pair in @(@([Windows.FrameworkElement]::WidthProperty, $width), @([Windows.FrameworkElement]::HeightProperty, $height))) {
            $a = New-Object Windows.Media.Animation.DoubleAnimation $pair[1], ([Windows.Duration][TimeSpan]::FromMilliseconds(220))
            $a.EasingFunction = New-Object Windows.Media.Animation.CubicEase
            $ui.Island.BeginAnimation($pair[0], $a)
        }
    }
    $ui.Island.CornerRadius = New-Object Windows.CornerRadius $radius
}

function Update-Volume {
    try {
        $v = [Native]::GetVolume(); $muted = [Native]::GetMute()
        $ui.VolText.Text = if ($muted) { 'Muted' } else { '{0}%' -f [math]::Round($v * 100) }
        $ui.VolFill.Width = [math]::Max(0, $ui.VolBar.ActualWidth * $v)
        $ui.VolFill.Opacity = if ($muted) { 0.35 } else { 1 }
        $ui.Mute.Content = [string][char]$(if ($muted) { 0xE74F } else { 0xE767 })
    } catch { $ui.VolText.Text = '-' }
}

function Update-View {
    $now = Get-Date
    $time = $now.ToString('HH:mm')
    $ui.IdleClock.Text = $time; $ui.SmallClock.Text = $time; $ui.BigClock.Text = $time
    $song = $script:song
    if ($song) {
        $ui.SmallTitle.Text = $song.Title
        $ui.Title.Text = $song.Title; $ui.Artist.Text = $song.Artist
        $ui.Play.Content = [string][char]$(if ($song.Playing) { 0xE769 } else { 0xE768 })
    }
    $showCompact = -not $script:open -and $song -and $song.Playing
    $ui.Expanded.Visibility = if ($script:open) { 'Visible' } else { 'Collapsed' }
    $ui.Compact.Visibility = if ($showCompact) { 'Visible' } else { 'Collapsed' }
    $ui.IdleClock.Visibility = if (-not $script:open -and -not $showCompact) { 'Visible' } else { 'Collapsed' }

    if ($script:open) {
        $ui.DateText.Text = $now.ToString('dddd, d MMMM')
        $ui.Media.Visibility = if ($song) { 'Visible' } else { 'Collapsed' }
        $ui.Stats.Text = 'CPU {0}%      Memory {1}%' -f [Native]::Cpu(), [Native]::Memory()
        Set-Size 408 $(if ($song) { 184 } else { 130 }) 26
    }
    elseif ($showCompact) { Set-Size 260 30 15 }
    else { Set-Size 96 28 14 }
    if ($script:open) { $win.UpdateLayout(); Update-Volume }
}

# ---------- snapshot mode: save pictures of each state and exit ----------
if ($Snapshot) {
    $root = $win.Content
    $size = New-Object Windows.Size 440, 220
    function Save-Picture($name) {
        $root.Measure($size); $root.Arrange((New-Object Windows.Rect $size)); $root.UpdateLayout()
        Update-View
        $root.Measure($size); $root.Arrange((New-Object Windows.Rect $size)); $root.UpdateLayout()
        if ($script:open) { Update-Volume; $root.UpdateLayout() }
        $bmp = New-Object Windows.Media.Imaging.RenderTargetBitmap 880, 440, 192, 192, ([Windows.Media.PixelFormats]::Pbgra32)
        $bmp.Render($root)
        $enc = New-Object Windows.Media.Imaging.PngBitmapEncoder
        $enc.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($bmp))
        $file = [IO.File]::Create((Join-Path $Snapshot "$name.png")); $enc.Save($file); $file.Close()
    }
    [void][Native]::Cpu(); Start-Sleep -Milliseconds 500
    Update-Song
    "media controls available: $([bool]$script:manager)"
    "song found: $([bool]$script:song)"
    "album art loaded: $($null -ne $ui.BigArt.Background)"
    "volume: $([math]::Round([Native]::GetVolume() * 100))  muted: $([Native]::GetMute())"
    "memory: $([Native]::Memory())  full screen now: $([Native]::IsFullScreen())"
    $real = $script:song
    $script:song = $null;  Save-Picture 'idle'
    $script:song = if ($real) { $real } else { @{ Title = 'Example song'; Artist = 'Example artist'; Playing = $true } }
    $script:song.Playing = $true
    Save-Picture 'playing'
    $script:open = $true;  Save-Picture 'open'
    return
}

# ---------- buttons, mouse, menu ----------
$ui.Prev.Add_Click({ if ($script:song) { [void]$script:song.Session.TrySkipPreviousAsync() } })
$ui.Next.Add_Click({ if ($script:song) { [void]$script:song.Session.TrySkipNextAsync() } })
$ui.Play.Add_Click({ if ($script:song) { [void]$script:song.Session.TryTogglePlayPauseAsync() } })
$ui.Mute.Add_Click({ [Native]::ToggleMute(); Update-Volume })

$setFromMouse = {
    param($s, $e)
    if ($e.LeftButton -eq 'Pressed' -and $ui.VolBar.ActualWidth -gt 0) {
        [Native]::SetVolume($e.GetPosition($ui.VolBar).X / $ui.VolBar.ActualWidth); Update-Volume
    }
}
$ui.VolBar.Add_MouseLeftButtonDown($setFromMouse)
$ui.VolBar.Add_MouseMove($setFromMouse)
$ui.Island.Add_MouseWheel({ param($s, $e) [Native]::SetVolume([Native]::GetVolume() + $(if ($e.Delta -gt 0) { 0.02 } else { -0.02 })); if ($script:open) { Update-Volume } })

# A short delay before closing stops the island flickering at its edges.
$closeTimer = New-Object Windows.Threading.DispatcherTimer
$closeTimer.Interval = [TimeSpan]::FromMilliseconds(350)
$closeTimer.Add_Tick({ $closeTimer.Stop(); if (-not $ui.Island.IsMouseOver) { $script:open = $false; Update-View } })
$ui.Island.Add_MouseEnter({ $closeTimer.Stop(); if (-not $script:open) { $script:open = $true; [void][Native]::Cpu(); Update-Song; Update-View } })
$ui.Island.Add_MouseLeave({ $closeTimer.Start() })

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$menu = New-Object Windows.Controls.ContextMenu
$startItem = New-Object Windows.Controls.MenuItem
$startItem.Header = 'Start with Windows'
$startItem.IsCheckable = $true
$startItem.IsChecked = [bool](Get-ItemProperty $runKey -Name Notch -ErrorAction SilentlyContinue)
$startItem.Add_Click({
    if ($startItem.IsChecked) {
        Set-ItemProperty $runKey Notch "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$PSCommandPath`""
    } else { Remove-ItemProperty $runKey -Name Notch -ErrorAction SilentlyContinue }
})
$quitItem = New-Object Windows.Controls.MenuItem
$quitItem.Header = 'Quit Notch'
$quitItem.Add_Click({ $win.Close() })
[void]$menu.Items.Add($startItem); [void]$menu.Items.Add($quitItem)
$ui.Island.ContextMenu = $menu

# ---------- run ----------
$win.Add_SourceInitialized({
    [Native]::MakeOverlay((New-Object Windows.Interop.WindowInteropHelper $win).Handle)
    $win.Left = ([Windows.SystemParameters]::PrimaryScreenWidth - $win.Width) / 2
    $win.Top = 0
})

$script:ticks = 0
$timer = New-Object Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromMilliseconds(500)
$timer.Add_Tick({
    try {
        if ([Native]::IsFullScreen()) { $win.Visibility = 'Hidden'; return }
        if ($win.Visibility -ne 'Visible') { $win.Visibility = 'Visible' }
        if (($script:ticks++ % 2) -eq 0) { Update-Song; Update-View }
    } catch { Add-Content "$env:TEMP\notch.log" "$(Get-Date -Format s) $_" }
})

$app = New-Object Windows.Application
$app.Add_DispatcherUnhandledException({ param($s, $e) Add-Content "$env:TEMP\notch.log" "$(Get-Date -Format s) $($e.Exception.Message)"; $e.Handled = $true })
$win.Add_Closed({ $timer.Stop() })
Update-Song; Update-View; $timer.Start()
[void]$app.Run($win)
