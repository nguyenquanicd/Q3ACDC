# Install Q3ACDC from an unpacked release folder (Windows).
#   powershell -ExecutionPolicy Bypass -File install.ps1 [-Prefix <dir>] [-NoPath] [-Uninstall]
# Default prefix: %LOCALAPPDATA%\Programs\Q3ACDC. The bin folder is added to the
# user PATH (not the machine PATH) unless -NoPath is given; -Uninstall removes
# the files and that PATH entry.
param(
    [string]$Prefix = (Join-Path $env:LOCALAPPDATA 'Programs\Q3ACDC'),
    [switch]$NoPath,
    [switch]$Uninstall
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$bin = Join-Path $Prefix 'bin'

function Get-UserPath {
    $p = [Environment]::GetEnvironmentVariable('Path', 'User')
    if ($null -eq $p) { return @() }
    return @($p.Split(';') | Where-Object { $_ -ne '' })
}

function Set-UserPath([string[]]$parts) {
    [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
}

if ($Uninstall) {
    if (Test-Path $Prefix) {
        Remove-Item -Recurse -Force $Prefix
        Write-Output "removed $Prefix"
    }
    if (-not $NoPath) {
        $parts = Get-UserPath
        $kept = @($parts | Where-Object { $_.TrimEnd('\') -ne $bin.TrimEnd('\') })
        if ($kept.Count -ne $parts.Count) {
            Set-UserPath $kept
            Write-Output "removed $bin from the user PATH"
        }
    }
    exit 0
}

if (-not (Test-Path (Join-Path $here 'bin\q3acdc.exe'))) {
    throw "bin\q3acdc.exe not found next to install.ps1: run it from the unpacked release folder"
}
New-Item -ItemType Directory -Force -Path $bin | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $Prefix 'docs') | Out-Null
Copy-Item -Force (Join-Path $here 'bin\*') $bin
Copy-Item -Force (Join-Path $here 'docs\*') (Join-Path $Prefix 'docs')
Copy-Item -Force (Join-Path $here 'README.txt') $Prefix
Copy-Item -Force $MyInvocation.MyCommand.Path $Prefix
& (Join-Path $bin 'q3acdc.exe') version
if ($LASTEXITCODE -ne 0) { throw "installed q3acdc.exe does not run" }
Write-Output "installed to $Prefix"

if (-not $NoPath) {
    $parts = Get-UserPath
    if (-not ($parts | Where-Object { $_.TrimEnd('\') -eq $bin.TrimEnd('\') })) {
        Set-UserPath ($parts + $bin)
        Write-Output "added $bin to the user PATH (open a new terminal to use it)"
    }
}
