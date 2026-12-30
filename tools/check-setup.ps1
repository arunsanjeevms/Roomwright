# Installs, updates, closes and removes the teacher console with the real installer,
# and checks that nothing is left behind. It opens a few windows for a moment.
#
# A student's PC needs an administrator. Without one, this checks that nothing happens.
# The rest is in STUDENT_PC_CHECKS.md, for a PC that may be changed.
#
# Use: powershell -ExecutionPolicy Bypass -File tools/check-setup.ps1 [installer]
#
# It stops without touching anything if Roomwright is installed or open already.

param([string]$Setup = "$PSScriptRoot\..\dist\RoomwrightSetup.exe")

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Window {
    [StructLayout(LayoutKind.Sequential)] public struct Edges { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Edges edges);
}
'@
$Setup = (Resolve-Path $Setup).Path
$folder = "$env:LOCALAPPDATA\Programs\Roomwright"
$console = "$folder\roomwright-console.exe"
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Roomwright'
$startMenu = [Environment]::GetFolderPath('Programs')
$desktop = [Environment]::GetFolderPath('Desktop')
$shortcuts = "$startMenu\Roomwright.lnk", "$startMenu\Roomwright practice class.lnk"
$script:failed = 0

function Test-That([string]$What, [bool]$Good, [string]$Detail = '') {
    if (-not $Good) { $script:failed++ }
    '{0}  {1}{2}' -f $(if ($Good) { 'ok  ' } else { 'FAIL' }), $What, $(if ($Detail) { ": $Detail" })
}

function Get-DataList {
    Get-ChildItem "$env:LOCALAPPDATA\Roomwright" -Recurse -File -ErrorAction SilentlyContinue |
        ForEach-Object { '{0} {1} {2:o}' -f $_.FullName, $_.Length, $_.LastWriteTimeUtc }
}

function Invoke-Silently([string]$Program, [string[]]$Options) {
    $process = Start-Process $Program -ArgumentList $Options -PassThru -Wait
    $process.ExitCode
}

# winit has windows of its own. Only a real one has a title.
function Wait-Window($Process, [int]$Seconds = 25) {
    $end = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $end -and -not $Process.HasExited) {
        $Process.Refresh()
        if ($Process.MainWindowTitle) { return $Process.MainWindowTitle }
        Start-Sleep -Milliseconds 100
    }
    ''
}

# Whether no part of the window lies outside the screen or under the taskbar.
function Test-InView($Process) {
    $edges = New-Object Window+Edges
    if (-not [Window]::GetWindowRect($Process.MainWindowHandle, [ref]$edges)) { return $false }
    $room = [System.Windows.Forms.Screen]::FromHandle($Process.MainWindowHandle).WorkingArea
    # Windows counts an invisible border as part of a window.
    $edge = 12
    $edges.Left -ge $room.Left - $edge -and $edges.Top -ge $room.Top - $edge -and
        $edges.Right -le $room.Right + $edge -and $edges.Bottom -le $room.Bottom + $edge
}

function Test-Ended($Process, [int]$Seconds = 12) {
    [bool]$Process.WaitForExit($Seconds * 1000)
}

# Presses a button or ticks a box the way a screen reader does.
function Invoke-Control($Process, [string]$Name, [int]$Seconds = 15) {
    $automation = [System.Windows.Automation.AutomationElement]
    $named = New-Object System.Windows.Automation.PropertyCondition($automation::NameProperty, $Name)
    $end = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $end) {
        $Process.Refresh()
        $window = $automation::FromHandle($Process.MainWindowHandle)
        $button = $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $named)
        if ($button -and $button.Current.IsEnabled) {
            $pattern = $null
            if ($button.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
                $pattern.Toggle()
            } else {
                $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
            }
            return $true
        }
        Start-Sleep -Milliseconds 200
    }
    $false
}

if ((Test-Path $entry) -or (Test-Path $console)) { throw 'Roomwright is installed. Remove it first.' }
if (Get-Process roomwright-console -ErrorAction SilentlyContinue) { throw 'Roomwright is open. Close it first.' }
$dataBefore = Get-DataList
$desktopBefore = Test-Path "$desktop\Roomwright.lnk"
$identity = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$isAdministrator = $identity.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)

$running = @()
try {
    '--- Install without a window'
    Test-That 'it succeeds' ((Invoke-Silently $Setup '--silent') -eq 0)
    $names = (Get-ChildItem $folder -Name | Sort-Object) -join ', '
    Test-That 'exactly four files' ($names -eq 'guide.html, LICENSE.txt, roomwright-console.exe, roomwright-uninstall.exe') $names
    Test-That 'both shortcuts' (-not ($shortcuts | Where-Object { -not (Test-Path $_) }))
    Test-That 'no shortcut on the desktop' ((Test-Path "$desktop\Roomwright.lnk") -eq $desktopBefore)
    $listed = Get-ItemProperty $entry
    Test-That 'listed under installed apps' ($listed.DisplayName -eq 'Roomwright teacher console') $listed.DisplayVersion
    Test-That 'an unknown option is refused' ((Invoke-Silently $Setup @('--silent', '--quick')) -eq 2)

    '--- Nothing for students without an administrator'
    if ($isAdministrator) {
        'skip  this runs as an administrator, so it would really happen'
    } else {
        Test-That 'the installer says so' ((Invoke-Silently $Setup @('--student', '--silent')) -eq 3)
        Test-That 'a file needs --student' ((Invoke-Silently $Setup @('--silent', '--enrol', 'x')) -eq 2)
        Test-That 'the uninstaller says so' ((Invoke-Silently "$folder\roomwright-uninstall.exe" @('--student', '--silent')) -eq 3)
        $student = "$PSScriptRoot\..\dist\payload\roomwright-student.exe"
        foreach ($command in 'install', 'check', 'remove') {
            Test-That "the student program refuses to $command" ((Invoke-Silently $student $command) -eq 1)
        }
        Test-That 'no service' (-not (Get-Service RoomwrightStudent -ErrorAction SilentlyContinue))
        Test-That 'no folders' (-not ((Test-Path "$env:ProgramFiles\Roomwright", "$env:ProgramData\Roomwright") -contains $true))
        Test-That 'not listed' (-not (Test-Path $entry.Replace('HKCU:', 'HKLM:').Replace('\Roomwright', '\RoomwrightStudent')))
    }

    '--- The practice class'
    # Tests that were stopped may have left some already.
    $old = @(Get-ChildItem $env:TEMP -Directory -Filter 'Roomwright *' | ForEach-Object Name)
    $practice = Start-Process $console '--practice' -PassThru
    $running += $practice
    Test-That 'its window opens' ((Wait-Window $practice) -like 'Practice class*')
    Test-That 'all of it can be seen' (Test-InView $practice)
    Start-Sleep 3
    $before = (Get-FileHash $console).Hash
    Test-That 'an update waits until it is closed' ((Invoke-Silently $Setup '--silent') -eq 1)
    Test-That 'the refused update changed nothing' ((Get-FileHash $console).Hash -eq $before)
    Test-That 'the refused update left nothing' (-not (Get-ChildItem $folder -Filter '*.new'))
    taskkill /pid $practice.Id | Out-Null
    Test-That 'it ends when all windows are asked to close' (Test-Ended $practice)
    $left = Get-ChildItem $env:TEMP -Directory -Filter 'Roomwright *' | ForEach-Object Name | Where-Object { $_ -notin $old }
    Test-That 'it leaves no folders behind' (-not $left) ($left -join ', ')

    '--- Update with the window'
    $window = Start-Process $Setup -PassThru
    $running += $window
    Test-That 'its window opens' ((Wait-Window $window) -eq 'Roomwright setup')
    # The desktop belongs to whoever uses this PC.
    Test-That 'the desktop shortcut can be refused' (Invoke-Control $window 'Put a shortcut on the desktop')
    Test-That 'Update can be pressed' (Invoke-Control $window 'Update')
    Test-That 'it says that it is done' (Invoke-Control $window 'Close')
    Test-That 'it ends' (Test-Ended $window)
    Test-That 'still no shortcut on the desktop' ((Test-Path "$desktop\Roomwright.lnk") -eq $desktopBefore)
    $window = Start-Process $Setup -PassThru
    $running += $window
    [void](Wait-Window $window)
    taskkill /pid $window.Id | Out-Null
    Test-That 'it ends when its window is asked to close' (Test-Ended $window)

    '--- Remove'
    $uninstall = [regex]::Match($listed.QuietUninstallString, '^"([^"]+)"\s*(.*)$')
    Test-That 'it succeeds' ((Invoke-Silently $uninstall.Groups[1].Value $uninstall.Groups[2].Value) -eq 0)
    Test-That 'the folder is gone' (-not (Test-Path $folder))
    Test-That 'the shortcuts are gone' (-not ($shortcuts | Where-Object { Test-Path $_ }))
    Test-That 'not listed any more' (-not (Test-Path $entry))
    Test-That 'the data folder is as it was' (((Get-DataList) -join "`n") -eq ($dataBefore -join "`n"))
} finally {
    $running | Where-Object { -not $_.HasExited } | ForEach-Object { $_.Kill(); [void]$_.WaitForExit(5000) }
    # Only after something went wrong.
    if (Test-Path "$folder\roomwright-uninstall.exe") {
        [void](Invoke-Silently "$folder\roomwright-uninstall.exe" '--silent')
    }
}
if ($script:failed) { "$($script:failed) checks failed"; exit 1 }
'Everything is fine'
