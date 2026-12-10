$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$word = '{000209FF-0000-0000-C000-000000000046}'
$powerpoint = '{91493441-5A91-11CF-8700-00AA0060263B}'

# Inspect the effective CLSID registration, not a file association/ProgID (other
# suites can claim both). Use that same CLSID, not a fresh ProgID lookup, to export.
# https://learn.microsoft.com/windows/win32/com/localserver32
function Test-OfficeServer($clsid, $name) {
    # Activation below reads the registry view of this process, so check that view only.
    $view = if ([Environment]::Is64BitProcess) { 'Registry64' } else { 'Registry32' }
    $root = [Microsoft.Win32.RegistryKey]::OpenBaseKey('ClassesRoot', $view)
    try {
        $prefix = "CLSID\$clsid"
        # Another suite can take the class over.
        foreach ($override in 'TreatAs','AutoTreatAs') {
            if ($root.OpenSubKey("$prefix\$override")) { return $false }
        }
        # Office's own entry is the system marshaler, or an empty key left by its
        # .NET interop registration. Another suite's would name its own library.
        $inproc = $root.OpenSubKey("$prefix\InprocServer32")
        if ($inproc) {
            try {
                $server = [string]$inproc.GetValue('')
                if ($server -and [IO.Path]::GetFileName($server) -ine 'oleaut32.dll') { return $false }
            } finally { $inproc.Dispose() }
        }
        $key = $root.OpenSubKey("$prefix\LocalServer32")
        if (!$key) { return $false }
        try {
            $exe = $key.GetValue('ServerExecutable')
            if (!$exe) {
                $cmd = $key.GetValue('')
                if ($cmd -notmatch '^\s*"([^"]+)"' -and $cmd -notmatch '^\s*(.+?\.exe)(?:\s|$)') { return $false }
                $exe = $Matches[1]
            }
            if ([IO.Path]::GetFileName($exe) -ine $name -or ![IO.File]::Exists($exe)) { return $false }
            return [Diagnostics.FileVersionInfo]::GetVersionInfo($exe).CompanyName -eq 'Microsoft Corporation'
        } finally { $key.Dispose() }
    } finally { $root.Dispose() }
}

function Get-OfficePath([string]$path) {
    # Rust canonicalization can return a verbatim path that Office will not parse.
    if ($path.StartsWith('\\?\UNC\', [StringComparison]::OrdinalIgnoreCase)) { return '\\' + $path.Substring(8) }
    if ($path -match '^\\\\\?\\[A-Za-z]:\\') { return $path.Substring(4) }
    return $path
}

function Export-Word($source, $target) {
    # Word is SingleUse: a new invisible process, never the user's session.
    # https://learn.microsoft.com/office/vba/api/word.documents.opennorepairdialog
    $running = @([Diagnostics.Process]::GetProcessesByName('WINWORD') | ForEach-Object Id)
    $app = [Activator]::CreateInstance([type]::GetTypeFromCLSID($word))
    $doc = $null
    $private = $false
    try {
        if ($app.Visible -or $app.UserControl -or $app.Documents.Count -ne 0) { throw '无法取得独立的 Word 会话。' }
        $private = $true
        # Name the server for the launcher, which ends it if it stalls or prompts.
        $started = @([Diagnostics.Process]::GetProcessesByName('WINWORD') | Where-Object { $running -notcontains $_.Id })
        if ($started.Count -eq 1) { [IO.File]::WriteAllText($env:OMPDF_OFFICE_OWNER, [string]$started[0].Id) }
        $app.AutomationSecurity = 3 # msoAutomationSecurityForceDisable
        $app.DisplayAlerts = 0 # wdAlertsNone
        # Read-only and without a password. Later arguments are left out on purpose:
        # a write password makes Word report every DOC as corrupted.
        $doc = $app.Documents.OpenNoRepairDialog($source, $false, $true, $false, '', '', $false)
        $doc.ExportAsFixedFormat($target, 17, $false) # wdExportFormatPDF
    } finally {
        try {
            if ($null -ne $doc) { $doc.Close(0) } # wdDoNotSaveChanges
        } finally {
            # A dismissed prompt can leave this instance showing an empty window. It is
            # still ours as long as it holds no documents.
            if ($private -and $app.Documents.Count -eq 0) { $app.Quit(0) }
        }
    }
}

function Export-PowerPoint($source, $target) {
    # PowerPoint is MultiUse: CreateInstance may return somebody else's process.
    # https://learn.microsoft.com/en-us/troubleshoot/microsoft-365-apps/office-suite-issues/getobject-createobject-behavior
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    $busy = 'PowerPoint 正在使用中。请先保存工作并退出 PowerPoint，再转换此文件。'
    if ([Diagnostics.Process]::GetProcessesByName('POWERPNT') | Where-Object SessionId -eq $session) { throw $busy }
    $app = [Activator]::CreateInstance([type]::GetTypeFromCLSID($powerpoint))
    # Close the launch race: require one COM-launched, invisible server with no
    # presentations. Never set Visible, touch windows, or call PowerPoint.Quit.
    $servers = @(Get-CimInstance Win32_Process -Filter "Name='POWERPNT.EXE' AND SessionId=$session")
    if ($servers.Count -ne 1 -or $servers[0].CommandLine -notmatch '(?:^|\s)[-/](?:Embedding|Automation)(?:\s|$)' -or
        $app.Visible -or $app.Presentations.Count -ne 0 -or $app.Windows.Count -ne 0) { throw $busy }
    # Name the server for the launcher, which ends it if it stalls or prompts.
    [IO.File]::WriteAllText($env:OMPDF_OFFICE_OWNER, [string]$servers[0].ProcessId)
    $alerts = $app.DisplayAlerts
    $security = $app.AutomationSecurity
    $deck = $null
    try {
        $app.DisplayAlerts = 1 # ppAlertsNone
        try {
            $app.AutomationSecurity = 3 # msoAutomationSecurityForceDisable
            # https://learn.microsoft.com/office/vba/api/powerpoint.presentations.open
            $deck = $app.Presentations.Open($source, -1, -1, 0) # read-only, untitled copy, hidden
        } finally { $app.AutomationSecurity = $security }
        $deck.SaveAs($target, 32) # ppSaveAsPDF; the deck is an untitled copy
    } finally {
        try { if ($null -ne $deck) { $deck.Close() } }
        finally { $app.DisplayAlerts = $alerts }
    }
}

try {
    switch ($env:OMPDF_OFFICE_MODE) {
        'detect' {
            $mask = 0
            if (Test-OfficeServer $word 'WINWORD.EXE') { $mask += 1 }
            if (Test-OfficeServer $powerpoint 'POWERPNT.EXE') { $mask += 2 }
            [Console]::WriteLine($mask)
        }
        'Word' {
            if (!(Test-OfficeServer $word 'WINWORD.EXE')) { throw '找不到已注册的 Microsoft Word。' }
            Export-Word (Get-OfficePath $env:OMPDF_OFFICE_SOURCE) (Get-OfficePath $env:OMPDF_OFFICE_TARGET)
        }
        'PowerPoint' {
            if (!(Test-OfficeServer $powerpoint 'POWERPNT.EXE')) { throw '找不到已注册的 Microsoft PowerPoint。' }
            Export-PowerPoint (Get-OfficePath $env:OMPDF_OFFICE_SOURCE) (Get-OfficePath $env:OMPDF_OFFICE_TARGET)
        }
        default { throw '未知的 Office 操作。' }
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.GetBaseException().Message)
    exit 1
}
