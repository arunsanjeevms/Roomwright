# Installs, repairs and removes the program for a student's PC with the real installer,
# and checks that nothing is left behind.
#
# This changes the PC: it adds a service and a firewall rule, and takes them away again.
# Run it as an administrator, only on a PC that is there for tests:
#
#   powershell -ExecutionPolicy Bypass -File check-student.ps1 -Setup RoomwrightSetup.exe
#       -Enrolment "Room 12.rwenrol" -ThisPcIsForTests

param(
    [Parameter(Mandatory)][string]$Setup,
    [Parameter(Mandatory)][string]$Enrolment,
    [switch]$ThisPcIsForTests
)

$ErrorActionPreference = 'Stop'
if (-not $ThisPcIsForTests) { throw 'This changes the PC. Add -ThisPcIsForTests if that is all right.' }
$identity = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
if (-not $identity.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'This needs an administrator.'
}
$Setup = (Resolve-Path $Setup).Path
$Enrolment = (Resolve-Path $Enrolment).Path
$service = 'RoomwrightStudent'
$title = 'Roomwright student PC'
$folder = "$env:ProgramFiles\Roomwright"
$data = "$env:ProgramData\Roomwright"
$entry = "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$service"
$programs = 'roomwright-student', 'roomwright-agent'
$script:failed = 0

function Test-That([string]$What, [bool]$Good, [string]$Detail = '') {
    if (-not $Good) { $script:failed++ }
    '{0}  {1}{2}' -f $(if ($Good) { 'ok  ' } else { 'FAIL' }), $What, $(if ($Detail) { ": $Detail" })
}

function Invoke-Silently([string]$Program, [string]$Options) {
    (Start-Process $Program -ArgumentList $Options -PassThru -Wait).ExitCode
}

function Wait-Until([scriptblock]$Condition, [int]$Seconds = 20) {
    $end = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $end) {
        if (& $Condition) { return $true }
        Start-Sleep -Milliseconds 250
    }
    [bool](& $Condition)
}

function Get-ServiceId { (Get-CimInstance Win32_Service -Filter "Name='$service'").ProcessId }

# By number, because some of them have no name that this PC knows.
function Get-Rules([string]$Path) {
    (Get-Acl $Path).GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])
}

# Who may do more than look at a folder, apart from Windows and administrators.
function Get-Writers([string]$Path) {
    $trusted = 'S-1-5-18', 'S-1-5-32-544', 'S-1-3-0',
        'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
    $write = [Security.AccessControl.FileSystemRights]'WriteData, AppendData, Delete, ChangePermissions, TakeOwnership'
    foreach ($rule in Get-Rules $Path) {
        $who = $rule.IdentityReference.Value
        if ($rule.AccessControlType -eq 'Allow' -and $who -notin $trusted -and ($rule.FileSystemRights -band $write)) { $who }
    }
    # An owner can always change the rules.
    $owner = (Get-Acl $Path).GetOwner([Security.Principal.SecurityIdentifier]).Value
    if ($owner -notin $trusted) { "owner $owner" }
}

if ((Get-Service $service -ErrorAction SilentlyContinue) -or (Test-Path $folder) -or (Test-Path $data)) {
    throw 'Roomwright is here already. Remove it first.'
}

try {
    '--- Install'
    Test-That 'a missing file is refused' ((Invoke-Silently $Setup '--student --silent --enrol "C:\no such file.rwenrol"') -eq 1)
    Test-That 'and leaves nothing' (-not ((Test-Path $folder, $entry) -contains $true) -and -not (Get-Service $service -ErrorAction SilentlyContinue))
    $order = "--student --silent --enrol `"$Enrolment`""
    $time = Measure-Command { $script:code = Invoke-Silently $Setup $order }
    Test-That 'it succeeds' ($script:code -eq 0) ('exit code {0} after {1:n1} s' -f $script:code, $time.TotalSeconds)
    $names = (Get-ChildItem $folder -Name | Sort-Object) -join ', '
    Test-That 'exactly four files' ($names -eq 'LICENSE.txt, roomwright-agent.exe, roomwright-student.exe, roomwright-uninstall.exe') $names
    $writers = @(Get-Writers $folder) + @(Get-ChildItem $folder | ForEach-Object { Get-Writers $_.FullName })
    Test-That 'users cannot change the programs' ($writers.Count -eq 0) ($writers -join ', ')
    $listed = Get-ItemProperty $entry
    Test-That 'listed under installed apps' ($listed.DisplayName -eq $title) $listed.DisplayVersion

    '--- The service'
    $known = Get-CimInstance Win32_Service -Filter "Name='$service'"
    Test-That 'it runs' ($known.State -eq 'Running') $known.State
    Test-That 'it starts with the PC' ($known.StartMode -eq 'Auto') $known.StartMode
    Test-That 'its path is in quotation marks' ($known.PathName -eq "`"$folder\roomwright-student.exe`" service") $known.PathName
    Test-That 'it has a name and a description' ($known.DisplayName -eq $title -and $known.Description) $known.Description
    Test-That 'it waits for consoles' (Wait-Until { Get-NetTCPConnection -State Listen -OwningProcess (Get-ServiceId) -ErrorAction SilentlyContinue })
    $rule = Get-NetFirewallRule -DisplayName $title -ErrorAction SilentlyContinue
    $program = ($rule | Get-NetFirewallApplicationFilter).Program
    Test-That 'one firewall rule, for this program only' (@($rule).Count -eq 1 -and $program -eq "$folder\roomwright-student.exe") $program
    $who = @(Get-Rules "$data\Student" | ForEach-Object { $_.IdentityReference.Value } | Sort-Object -Unique)
    Test-That 'only Windows and administrators can open its data' (($who -join ' ') -eq 'S-1-5-18 S-1-5-32-544') ($who -join ' ')
    Test-That 'the sign beside the clock has its program' (Wait-Until { Get-Process roomwright-agent -ErrorAction SilentlyContinue })

    '--- Once more'
    $before = Get-ServiceId
    Test-That 'a script may run again' ((Invoke-Silently $Setup $order) -eq 0)
    Test-That 'and then changes nothing' ((Get-ServiceId) -eq $before)
    Get-Process roomwright-agent | Stop-Process -Force
    Test-That 'the student''s part comes back' (Wait-Until { Get-Process roomwright-agent -ErrorAction SilentlyContinue })
    Stop-Process -Id $before -Force
    Test-That 'the service comes back' (Wait-Until { $now = Get-ServiceId; $now -and $now -ne $before } 30)
    Stop-Service $service
    Test-That 'it can be stopped, with the student''s part' (Wait-Until { -not (Get-Process $programs -ErrorAction SilentlyContinue) })
    Test-That 'the installer starts it again' ((Invoke-Silently $Setup $order) -eq 0 -and (Get-Service $service).Status -eq 'Running')

    '--- Remove'
    $uninstall = [regex]::Match($listed.QuietUninstallString, '^"([^"]+)"\s*(.*)$')
    $code = Invoke-Silently $uninstall.Groups[1].Value $uninstall.Groups[2].Value
    Test-That 'it succeeds' ($code -eq 0) "exit code $code"
    Test-That 'no service' (Wait-Until { -not (Get-Service $service -ErrorAction SilentlyContinue) })
    Test-That 'no programs running' (Wait-Until { -not (Get-Process $programs -ErrorAction SilentlyContinue) })
    Test-That 'no firewall rule' (-not (Get-NetFirewallRule -DisplayName $title -ErrorAction SilentlyContinue))
    Test-That 'no folders' (-not ((Test-Path $folder, $data) -contains $true))
    $logs = Get-ChildItem 'C:\Users\*\AppData\Local\Roomwright\Student' -ErrorAction SilentlyContinue
    Test-That 'no logs in the users'' folders' (-not $logs) ($logs -join ', ')
    Test-That 'not listed any more' (-not (Test-Path $entry))
} finally {
    # Only after something went wrong.
    if (Test-Path "$folder\roomwright-uninstall.exe") {
        [void](Invoke-Silently "$folder\roomwright-uninstall.exe" '--student --silent --anyway')
    }
}
if ($script:failed) { "$($script:failed) checks failed"; exit 1 }
'Everything is fine'
