$ErrorActionPreference = 'Continue'
$f = 'D:\qemu-setup.exe'

Unblock-File -LiteralPath $f -ErrorAction SilentlyContinue
$streams = (Get-Item -LiteralPath $f -Stream *).Stream
Write-Output "streams after unblock: $($streams -join ',')"

$p = Start-Process -FilePath $f -ArgumentList '/S','/D=D:\qemu' -Wait -PassThru
Write-Output "installer exit code: $($p.ExitCode)"

if (Test-Path 'D:\qemu\qemu-system-x86_64.exe') {
    Write-Output "QEMU_OK"
} else {
    Write-Output "QEMU_NOT_FOUND"
}
