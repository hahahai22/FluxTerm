$ErrorActionPreference = 'Stop'
$base = "FluxTerm-$env:VERSION-windows-x64"
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target/release/fluxterm.exe "dist/$base.exe"
$stage = New-Item -ItemType Directory -Path "$env:RUNNER_TEMP/fluxterm-package"
Copy-Item "dist/$base.exe" "$stage/FluxTerm.exe"
Copy-Item README.md $stage
Compress-Archive -Path "$stage/*" -DestinationPath "dist/$base.zip"
Expand-Archive "dist/$base.zip" "$env:RUNNER_TEMP/check-package"
$exe = "$env:RUNNER_TEMP/check-package/FluxTerm.exe"
if ((Get-FileHash $exe).Hash -ne (Get-FileHash "dist/$base.exe").Hash) { throw 'ZIP mismatch' }
$p = Start-Process $exe -PassThru
Start-Sleep 7
if (!$p.HasExited) {
    Write-Host "Windows GUI process alive"
    Stop-Process -Id $p.Id
} else {
    Write-Warning "No interactive desktop or launch failed. Exit code $($p.ExitCode)"
}
