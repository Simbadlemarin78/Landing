# Landing - boucle de developpement locale
#
# Lancee par Jean (double-clic sur DEV-RUNNER.cmd a la racine du projet).
# N'execute QUE la liste fixe d'actions ci-dessous, demandees via un fichier
# .dev\requests\<id>.txt dont le contenu est le nom de l'action.
# Journaux : .dev\logs\<id>.log   Resultats : .dev\results\<id>.json
# Fermer cette fenetre arrete tout.

$ErrorActionPreference = 'Continue'
$Root = Split-Path -Parent $PSScriptRoot
$Dev  = Join-Path $Root '.dev'
$Req  = Join-Path $Dev 'requests'
$Logs = Join-Path $Dev 'logs'
$Res  = Join-Path $Dev 'results'
foreach ($d in @($Dev, $Req, $Logs, $Res)) { New-Item -ItemType Directory -Force -Path $d | Out-Null }

$Allowed = @('env', 'install', 'test', 'check', 'build', 'run', 'stop', 'bundle', 'clean-app-data')

function Update-PathFromRegistry {
    $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $user = [Environment]::GetEnvironmentVariable('Path', 'User')
    $env:Path = "$machine;$user;$env:USERPROFILE\.cargo\bin"
}

function Invoke-Logged([string]$CommandLine, [string]$Log) {
    Push-Location $Root
    Add-Content -Path $Log -Value "> $CommandLine" -Encoding UTF8
    cmd.exe /d /c "$CommandLine >> `"$Log`" 2>&1"
    $code = $LASTEXITCODE
    Pop-Location
    return $code
}

function Stop-Landing {
    Get-Process -Name 'landing' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 400
}

function Invoke-Action([string]$Action, [string]$Log) {
    Update-PathFromRegistry
    switch ($Action) {
        'env' {
            $lines = @()
            $lines += "date: $(Get-Date -Format o)"
            $lines += "os: $([Environment]::OSVersion.VersionString)"
            $cs = Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue
            $cpu = Get-CimInstance Win32_Processor -ErrorAction SilentlyContinue | Select-Object -First 1
            if ($cs) { $lines += "ram_gb: $([math]::Round($cs.TotalPhysicalMemory / 1GB, 1))" }
            if ($cpu) { $lines += "cpu: $($cpu.Name) ($($cpu.NumberOfLogicalProcessors) threads)" }
            $drive = Get-PSDrive -Name C -ErrorAction SilentlyContinue
            if ($drive) { $lines += "c_free_gb: $([math]::Round($drive.Free / 1GB, 1))" }
            $lines += "downloads: $((New-Object -ComObject Shell.Application).NameSpace('shell:Downloads').Self.Path)"
            $lines += "onedrive: $env:OneDrive"
            Set-Content -Path $Log -Value $lines -Encoding UTF8
            foreach ($t in @('rustc --version', 'cargo --version', 'rustup show active-toolchain', 'node --version', 'npm --version', 'git --version')) {
                Invoke-Logged $t $Log | Out-Null
            }
            $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
            if (Test-Path $vswhere) {
                $vc = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
                Add-Content -Path $Log -Value "msvc: $vc" -Encoding UTF8
            } else {
                Add-Content -Path $Log -Value 'msvc: vswhere introuvable' -Encoding UTF8
            }
            $wv = Get-ItemProperty -Path 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue
            Add-Content -Path $Log -Value "webview2: $($wv.pv)" -Encoding UTF8
            return 0
        }
        'install' { return (Invoke-Logged 'npm install --no-fund --no-audit' $Log) }
        'test'    { return (Invoke-Logged 'cargo test -p landing-core --color never' $Log) }
        'check'   { return (Invoke-Logged 'cargo check -p landing --color never --message-format short' $Log) }
        'build'   {
            Stop-Landing
            return (Invoke-Logged 'npx tauri build --debug --no-bundle --ci' $Log)
        }
        'run'     {
            Stop-Landing
            $exe = Join-Path $Root 'target\debug\landing.exe'
            if (-not (Test-Path $exe)) { Set-Content -Path $Log -Value "introuvable: $exe" -Encoding UTF8; return 1 }
            $env:LANDING_DEV_LOG = Join-Path $Dev 'app.log'
            Set-Content -Path $env:LANDING_DEV_LOG -Value '' -Encoding UTF8
            Start-Process -FilePath $exe -WorkingDirectory $Root
            Set-Content -Path $Log -Value "lance: $exe" -Encoding UTF8
            return 0
        }
        'stop'    { Stop-Landing; Set-Content -Path $Log -Value 'arrete' -Encoding UTF8; return 0 }
        'bundle'  {
            Stop-Landing
            return (Invoke-Logged 'npx tauri build --ci' $Log)
        }
        'clean-app-data' {
            Stop-Landing
            $data = Join-Path $env:APPDATA 'app.landing.desktop'
            if (Test-Path $data) {
                $backup = "$data.bak-$(Get-Date -Format yyyyMMdd-HHmmss)"
                Rename-Item -Path $data -NewName (Split-Path $backup -Leaf)
                Set-Content -Path $Log -Value "donnees deplacees vers $backup" -Encoding UTF8
            } else {
                Set-Content -Path $Log -Value 'aucune donnee' -Encoding UTF8
            }
            return 0
        }
    }
    return 2
}

$Host.UI.RawUI.WindowTitle = 'Landing - boucle de dev'
Write-Host ''
Write-Host '  Landing - boucle de developpement' -ForegroundColor Cyan
Write-Host '  Laisse cette fenetre ouverte pendant qu''on travaille. La fermer arrete tout.' -ForegroundColor Gray
Write-Host "  Actions autorisees : $($Allowed -join ', ')" -ForegroundColor Gray
Write-Host ''

while ($true) {
    $requests = Get-ChildItem -Path $Req -Filter '*.txt' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime
    foreach ($r in $requests) {
        $id = $r.BaseName
        $action = ''
        try { $action = (Get-Content -Path $r.FullName -Raw -ErrorAction Stop).Trim() } catch { continue }
        Remove-Item -Path $r.FullName -Force -ErrorAction SilentlyContinue
        $log = Join-Path $Logs "$id.log"
        Set-Content -Path $log -Value '' -Encoding UTF8
        $start = Get-Date
        if ($Allowed -notcontains $action) {
            Set-Content -Path $log -Value "action refusee : $action" -Encoding UTF8
            $code = 2
            Write-Host "  [refuse] $action" -ForegroundColor Red
        } else {
            Write-Host "  [$(Get-Date -Format HH:mm:ss)] $action ..." -ForegroundColor Yellow
            $code = Invoke-Action $action $log
            $secs = [math]::Round(((Get-Date) - $start).TotalSeconds)
            if ($code -eq 0) { $color = 'Green' } else { $color = 'Red' }
            Write-Host "  [$(Get-Date -Format HH:mm:ss)] $action termine (code $code, $secs s)" -ForegroundColor $color
        }
        $result = [ordered]@{ id = $id; action = $action; exitCode = $code; started = $start.ToString('o'); finished = (Get-Date).ToString('o') }
        Set-Content -Path (Join-Path $Res "$id.json") -Value ($result | ConvertTo-Json) -Encoding UTF8
    }
    Start-Sleep -Milliseconds 700
}
