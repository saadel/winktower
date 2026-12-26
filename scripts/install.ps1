$ErrorActionPreference = "Stop"

$Repo = "saadel/winktower"
$ZipName = "towerd-windows-x86_64.zip"
$Url = "https://github.com/$Repo/releases/latest/download/$ZipName"
$InstallDir = Join-Path $env:LOCALAPPDATA "winktower\bin"
$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("winktower-" + [Guid]::NewGuid().ToString("N"))

try {
    New-Item -ItemType Directory -Force -Path $TempDir | Out-Null
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

    $ZipPath = Join-Path $TempDir $ZipName
    Write-Host "Downloading $ZipName..."
    Invoke-WebRequest -Uri $Url -OutFile $ZipPath

    Expand-Archive -Path $ZipPath -DestinationPath $TempDir -Force
    Copy-Item -Path (Join-Path $TempDir "towerd.exe") -Destination (Join-Path $InstallDir "towerd.exe") -Force
    Write-Host "Installed $InstallDir\towerd.exe"

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if (-not $UserPath) { $UserPath = "" }
    $Parts = $UserPath -split ";" | Where-Object { $_ -ne "" }
    if ($Parts -notcontains $InstallDir) {
        $NewPath = ($Parts + $InstallDir) -join ";"
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        $env:Path = "$env:Path;$InstallDir"
        Write-Host "Added $InstallDir to your User PATH (restart your terminal to pick it up everywhere)."
    }

    Write-Host ""
    Write-Host "Next steps:"
    Write-Host "  towerd serve          # start the local daemon + Browser PWA"
    Write-Host "  towerd connect --all  # wire your coding agents"
    Write-Host "  towerd pair --qr      # scan from your phone camera"
}
finally {
    if (Test-Path $TempDir) { Remove-Item -Recurse -Force $TempDir }
}
