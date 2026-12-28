# Pone la cámara y la quita con el exe de verdad, y mira qué deja. Hace falta ser administrador: lo usa el CI.
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = "Stop"
$carpeta = Join-Path $env:ProgramFiles "Reflex Webcam"
$entrada = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Reflex Webcam"

function Invoke-App([string]$programa, [string]$orden) {
    $p = Start-Process $programa $orden -PassThru -Wait
    if ($p.ExitCode -ne 0) { throw "$orden ha acabado con 0x$('{0:X8}' -f $p.ExitCode)" }
}
function Assert-That([bool]$bien, [string]$que) {
    if (-not $bien) { throw "Mal: $que" }
    Write-Host "Bien: $que"
}
function Get-Camera {
    Get-ChildItem "HKLM:\SOFTWARE\Classes\CLSID" -ErrorAction SilentlyContinue | Where-Object { (Get-ItemProperty -LiteralPath $_.PSPath -ErrorAction SilentlyContinue).'(default)' -eq "Reflex Webcam" }
}

Assert-That (-not (Test-Path $carpeta)) "antes no hay nada"
foreach ($vez in 1..2) {
    Invoke-App $Exe "--registrar-camara"
    $camara = @(Get-Camera)
    Assert-That ($camara.Count -eq 1) "la cámara está apuntada ($vez)"
    $dll = (Get-ItemProperty -LiteralPath "$($camara[0].PSPath)\InprocServer32").'(default)'
    Assert-That ((Test-Path $dll) -and $dll.StartsWith($carpeta)) "su DLL está en Archivos de programa"
    $datos = Get-ItemProperty $entrada
    Assert-That ($datos.DisplayName -eq "Reflex Webcam") "sale en Aplicaciones instaladas"
    Assert-That ($datos.UninstallString -eq "`"$carpeta\ReflexWebcam.exe`" --desinstalar") "y sabe desinstalarse"
    Assert-That (@(Get-ChildItem $carpeta).Count -eq 2) "solo la DLL y la copia de la app"
}
# Con la copia, como desde Aplicaciones instaladas: ella misma se queda apartada hasta reiniciar.
Invoke-App "$carpeta\ReflexWebcam.exe" "--quitar-camara"
Assert-That (@(Get-Camera).Count -eq 0) "la cámara ya no está"
Assert-That (-not (Test-Path $entrada)) "ni la entrada"
$quedan = @(Get-ChildItem $carpeta -ErrorAction SilentlyContinue | Where-Object Name -notlike "quitada-*")
Assert-That ($quedan.Count -eq 0) "ni archivos con su nombre"
# Se puede volver a poner sin reiniciar, y quitar del todo desde fuera.
Invoke-App $Exe "--registrar-camara"
Assert-That (Test-Path "$carpeta\ReflexWebcam.exe") "se puede volver a poner"
Invoke-App $Exe "--quitar-camara"
Assert-That (-not (Test-Path $entrada)) "y a quitar"
