$ErrorActionPreference = 'SilentlyContinue'
Add-Type -AssemblyName PresentationFramework,PresentationCore,WindowsBase

# The progress window while the app updates: the app's own dial (07b §10)
# floating alone on the desktop. The ring has one segment per step that really
# happens; nothing here claims a percentage. With Windows' animation effects
# off everything stands still.
$stageFile    = '__STAGE_FILE__'
$versionBadge = '__VERSION_BADGE__'
$allowMotion  = $true
try { $allowMotion = [bool][System.Windows.SystemParameters]::ClientAreaAnimation } catch {}

# at: the segment that is being worked on.
$stages = @{
    closing      = @{ at = 0; title = 'Closing Optimizer' }
    installing   = @{ at = 1; title = 'Installing the update' }
    relaunching  = @{ at = 2; title = 'Starting Optimizer' }
    failed       = @{ title = 'Update not installed'; meta = 'Opening Optimizer again' }
    reopenFailed = @{ title = "Optimizer didn't open"; meta = 'Open it from the Start menu' }
    stillOpen    = @{ title = 'Optimizer is still open'; meta = 'Close it and try again' }
}

# Geometry around the middle of a 400 x 400 window.
$inv = [System.Globalization.CultureInfo]::InvariantCulture
function Get-Point([double]$r, [double]$deg) {
    $t = $deg * [Math]::PI / 180
    [string]::Format($inv, '{0:0.##},{1:0.##}', 200 + $r * [Math]::Cos($t), 200 + $r * [Math]::Sin($t))
}
function Get-Arc([double]$from, [double]$to) {
    "M$(Get-Point 136 $from) A136,136 0 0 1 $(Get-Point 136 $to)"
}
$tickCount = 90
$ticks = -join (0..($tickCount - 1) | ForEach-Object { "M$(Get-Point 151 ($_ * 4 - 90)) L$(Get-Point 158 ($_ * 4 - 90)) " })
# The light that runs along the marks: brightest in front, fading behind.
$comet = -join (0..21 | ForEach-Object {
    $o = [string]::Format($inv, '{0:0.###}', [Math]::Pow(1 - $_ / 22, 1.7))
    "<Path Data='M$(Get-Point 151 (-90 - $_ * 4)) L$(Get-Point 158 (-90 - $_ * 4))' Stroke='#FF6A2B' StrokeThickness='1.9' StrokeStartLineCap='Round' StrokeEndLineCap='Round' Opacity='$o'/>"
})
$arcs = 0..2 | ForEach-Object { Get-Arc (-90 + $_ * 120 + 3.5) (-90 + ($_ + 1) * 120 - 3.5) }
$track = -join ($arcs | ForEach-Object { "<Path Data='$_' Stroke='#21FFFFFF' StrokeThickness='5.5' StrokeStartLineCap='Round' StrokeEndLineCap='Round'/>" })
$lit = -join (0..2 | ForEach-Object {
    "<Grid x:Name='Seg$_' Opacity='0'>
       <Path x:Name='Glow$_' Data='$($arcs[$_])' Stroke='#FF6A2B' StrokeThickness='6' Opacity='0.7' StrokeStartLineCap='Round' StrokeEndLineCap='Round'><Path.Effect><BlurEffect Radius='14'/></Path.Effect></Path>
       <Path x:Name='Line$_' Data='$($arcs[$_])' Stroke='#FF6A2B' StrokeThickness='5.5' StrokeStartLineCap='Round' StrokeEndLineCap='Round'/>
     </Grid>"
})

$xaml = @"
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"
        xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
        Width="400" Height="400"
        WindowStyle="None" ResizeMode="NoResize"
        AllowsTransparency="True" Background="Transparent"
        Topmost="False" ShowActivated="False" ShowInTaskbar="True"
        Title="Updating OSSI Optimizer"
        WindowStartupLocation="CenterScreen"
        TextOptions.TextFormattingMode="Ideal">
  <Grid x:Name="Dial" Width="400" Height="400" Opacity="0" RenderTransformOrigin="0.5,0.5">
    <Grid.RenderTransform><ScaleTransform x:Name="DialScale"/></Grid.RenderTransform>

    <Ellipse Width="340" Height="340" Fill="#0B0B0D">
      <Ellipse.Effect><DropShadowEffect BlurRadius="34" ShadowDepth="12" Direction="270" Color="#000000" Opacity="0.55"/></Ellipse.Effect>
    </Ellipse>
    <Ellipse Width="340" Height="340">
      <Ellipse.Fill>
        <RadialGradientBrush Center="0.5,0.62" GradientOrigin="0.5,0.62" RadiusX="0.56" RadiusY="0.56">
          <GradientStop x:Name="Warm0" Color="#52FF6A2B" Offset="0"/>
          <GradientStop x:Name="Warm1" Color="#1FFF6A2B" Offset="0.6"/>
          <GradientStop x:Name="Warm2" Color="#00FF6A2B" Offset="1"/>
        </RadialGradientBrush>
      </Ellipse.Fill>
    </Ellipse>
    <Ellipse Width="340" Height="340" StrokeThickness="1">
      <Ellipse.Stroke>
        <LinearGradientBrush StartPoint="0,0" EndPoint="0,1">
          <GradientStop Color="#38FFFFFF" Offset="0"/>
          <GradientStop Color="#12FFFFFF" Offset="0.5"/>
        </LinearGradientBrush>
      </Ellipse.Stroke>
    </Ellipse>

    <Path Data="$ticks" Stroke="#2BFFFFFF" StrokeThickness="1.2" StrokeStartLineCap="Round" StrokeEndLineCap="Round"/>
    <Grid x:Name="Comet" Width="400" Height="400" RenderTransformOrigin="0.5,0.5">
      <Grid.RenderTransform><RotateTransform x:Name="CometTurn"/></Grid.RenderTransform>
      $comet
    </Grid>
    $track
    $lit

    <Ellipse Width="236" Height="236" Fill="#B80D0D10">
      <Ellipse.Effect><DropShadowEffect BlurRadius="30" ShadowDepth="12" Direction="270" Color="#000000" Opacity="0.8"/></Ellipse.Effect>
    </Ellipse>
    <Ellipse Width="236" Height="236" StrokeThickness="1.2">
      <Ellipse.Fill>
        <RadialGradientBrush Center="0.5,0" GradientOrigin="0.5,0" RadiusX="1.1" RadiusY="1">
          <GradientStop Color="#24FFFFFF" Offset="0"/>
          <GradientStop Color="#0AFFFFFF" Offset="0.56"/>
          <GradientStop Color="#04FFFFFF" Offset="1"/>
        </RadialGradientBrush>
      </Ellipse.Fill>
      <Ellipse.Stroke>
        <LinearGradientBrush StartPoint="0,0" EndPoint="0,1">
          <GradientStop Color="#4DFFFFFF" Offset="0"/>
          <GradientStop Color="#0FFFFFFF" Offset="0.4"/>
          <GradientStop x:Name="Rim" Color="#66FF6A2B" Offset="1"/>
        </LinearGradientBrush>
      </Ellipse.Stroke>
    </Ellipse>

    <StackPanel Width="190" VerticalAlignment="Center" HorizontalAlignment="Center">
      <Grid Width="44" Height="44" HorizontalAlignment="Center">
        <Viewbox x:Name="Mark">
          <Canvas Width="20" Height="20">
            <Path Data="M2.4 13.3 L10 17.8 L17.6 13.3" Stroke="#F5F5F6" StrokeThickness="1.6"
                  StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" Opacity="0.35"/>
            <Path Data="M2.4 9.9 L10 14.4 L17.6 9.9" Stroke="#F5F5F6" StrokeThickness="1.6"
                  StrokeStartLineCap="Round" StrokeEndLineCap="Round" StrokeLineJoin="Round" Opacity="0.6"/>
            <Path Data="M10 2 L17.6 6.5 L10 11 L2.4 6.5 Z" Fill="#FF6A2B" Stroke="#FF6A2B"
                  StrokeThickness="1" StrokeLineJoin="Round"/>
          </Canvas>
        </Viewbox>
        <Viewbox x:Name="Problem" Width="36" Height="36" Visibility="Collapsed">
          <Canvas Width="20" Height="20">
            <Path Data="M10 2.2 A7.8 7.8 0 1 1 9.99 2.2 Z M10 6.2 L10 10.8 M10 13.7 L10 13.75" Stroke="#FF3D55" StrokeThickness="1.5"
                  StrokeStartLineCap="Round" StrokeEndLineCap="Round"/>
          </Canvas>
        </Viewbox>
      </Grid>
      <TextBlock x:Name="StageText" Margin="0,14,0,0"
                 FontFamily="Segoe UI Variable Display, Segoe UI" FontSize="17" FontWeight="SemiBold"
                 Foreground="#F5F5F6" TextAlignment="Center" TextWrapping="Wrap"/>
      <TextBlock x:Name="Meta" Margin="0,5,0,0"
                 FontFamily="Segoe UI Variable Text, Segoe UI" FontSize="12.5" Foreground="#ADFFFFFF"
                 TextAlignment="Center" TextWrapping="Wrap"/>
    </StackPanel>
  </Grid>
</Window>
"@

$window = [System.Windows.Markup.XamlReader]::Parse($xaml)
if (-not $window) { exit 0 }
$dial  = $window.FindName('Dial')
$stage = $window.FindName('StageText')
$meta  = $window.FindName('Meta')
$opacity = [System.Windows.UIElement]::OpacityProperty
$easeOut = New-Object System.Windows.Media.Animation.ExponentialEase
$easeOut.Exponent = 6
$easeInOut = New-Object System.Windows.Media.Animation.SineEase
$easeInOut.EasingMode = 'EaseInOut'

function New-Move([double]$to, [int]$ms, $ease) {
    $move = New-Object System.Windows.Media.Animation.DoubleAnimation
    $move.To = $to
    $move.Duration = New-Object System.Windows.Duration ([TimeSpan]::FromMilliseconds($ms))
    $move.EasingFunction = $ease
    $move
}
function Set-Opacity($element, [double]$to) {
    if ($allowMotion) { $element.BeginAnimation($opacity, (New-Move $to 420 $easeOut)) } else { $element.Opacity = $to }
}

function Show-Stage([string]$name) {
    $now = $stages[$name]
    $stage.Text = $now.title
    if ($now.ContainsKey('at')) {
        $meta.Text = $versionBadge
        foreach ($i in 0..2) {
            $seg = $window.FindName("Seg$i")
            if ($i -ne $now.at) { Set-Opacity $seg $(if ($i -lt $now.at) { 1 } else { 0 }) }
            elseif (-not $allowMotion) { $seg.Opacity = 0.6 }
            else {
                # The step under way breathes until it is done.
                $breath = New-Move 1 900 $easeInOut
                $breath.From = 0.25
                $breath.AutoReverse = $true
                $breath.RepeatBehavior = [System.Windows.Media.Animation.RepeatBehavior]::Forever
                $seg.BeginAnimation($opacity, $breath)
            }
        }
        return
    }
    $meta.Text = $now.meta
    $red = [System.Windows.Media.ColorConverter]::ConvertFromString('#FF3D55')
    foreach ($i in 0..2) {
        foreach ($part in 'Glow', 'Line') {
            $window.FindName("$part$i").Stroke = New-Object System.Windows.Media.SolidColorBrush $red
        }
        Set-Opacity $window.FindName("Seg$i") 1
    }
    foreach ($part in 'Warm0', 'Warm1', 'Warm2', 'Rim') {
        $stop = $window.FindName($part)
        $stop.Color = [System.Windows.Media.Color]::FromArgb($stop.Color.A, $red.R, $red.G, $red.B)
    }
    $window.FindName('Mark').Visibility = 'Collapsed'
    $window.FindName('Problem').Visibility = 'Visible'
    Set-Opacity $window.FindName('Comet') 0
}

# The taskbar shows the app's mark, not PowerShell's icon.
try {
    $mark = $window.FindName('Mark')
    $brush = New-Object System.Windows.Media.VisualBrush $mark.Child
    $visual = New-Object System.Windows.Media.DrawingVisual
    $draw = $visual.RenderOpen()
    $draw.DrawRectangle($brush, $null, (New-Object System.Windows.Rect 4, 4, 56, 56))
    $draw.Close()
    $icon = New-Object System.Windows.Media.Imaging.RenderTargetBitmap 64, 64, 96, 96, ([System.Windows.Media.PixelFormats]::Pbgra32)
    $mark.Child.Measure((New-Object System.Windows.Size 20, 20))
    $mark.Child.Arrange((New-Object System.Windows.Rect 0, 0, 20, 20))
    $icon.Render($visual)
    $window.Icon = $icon
} catch {}

$script:shown = 'closing'
Show-Stage 'closing'
if (-not $allowMotion) { $window.FindName('Comet').Opacity = 0 }

$window.Add_ContentRendered({
    if (-not $allowMotion) { $dial.Opacity = 1; return }
    Set-Opacity $dial 1
    $grow = New-Move 1 520 $easeOut
    $grow.From = 0.92
    $scale = $window.FindName('DialScale')
    $scale.BeginAnimation([System.Windows.Media.ScaleTransform]::ScaleXProperty, $grow)
    $scale.BeginAnimation([System.Windows.Media.ScaleTransform]::ScaleYProperty, $grow)
    # The light steps from mark to mark, so it always sits on one.
    $run = New-Object System.Windows.Media.Animation.DoubleAnimationUsingKeyFrames
    $run.Duration = New-Object System.Windows.Duration ([TimeSpan]::FromMilliseconds(2700))
    $run.RepeatBehavior = [System.Windows.Media.Animation.RepeatBehavior]::Forever
    foreach ($i in 0..($tickCount - 1)) {
        $key = New-Object System.Windows.Media.Animation.DiscreteDoubleKeyFrame ($i * 4), ([System.Windows.Media.Animation.KeyTime]::FromTimeSpan([TimeSpan]::FromMilliseconds($i * 30)))
        $null = $run.KeyFrames.Add($key)
    }
    $window.FindName('CometTurn').BeginAnimation([System.Windows.Media.RotateTransform]::AngleProperty, $run)
})

$script:closing = $false
function Close-Dial {
    if ($script:closing) { return }
    $script:closing = $true
    if (-not $allowMotion) { $window.Close(); return }
    $fade = New-Move 0 200 $easeOut
    $fade.Add_Completed({ $window.Close() })
    $dial.BeginAnimation($opacity, $fade)
}

$started = Get-Date
$timer = New-Object System.Windows.Threading.DispatcherTimer
$timer.Interval = [TimeSpan]::FromMilliseconds(180)
$timer.Add_Tick({
    # A safety net: the window never outlives the update by much.
    if (((Get-Date) - $started).TotalSeconds -gt 225) { $window.Close(); return }
    $name = $script:shown
    # The runner may be writing right now; only a missing file means it is over.
    try { $name = ([System.IO.File]::ReadAllText($stageFile)).Trim() } catch {
        if (-not (Test-Path -LiteralPath $stageFile)) { $name = 'done' }
    }
    if ($name -eq 'done') { Close-Dial; return }
    if ($name -ne $script:shown -and $stages.ContainsKey($name)) {
        $script:shown = $name
        Show-Stage $name
    }
})
$timer.Start()
$null = $window.ShowDialog()
