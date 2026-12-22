# Prepara esta PC para el juego, una sola vez: fija las texturas guardadas en el disco rápido (con OpenWinCache) y agranda el
# archivo de apoyo de la memoria. Dice lo que va a hacer y pregunta antes. -Simular: solo lo dice. -Deshacer: lo deja como estaba.
param([switch]$Simular, [switch]$Deshacer, [switch]$ConPermiso)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'piezas.ps1')
$paquete = Split-Path $PSScriptRoot -Parent
$guardado = Join-Path $paquete 'tu-configuracion\antes-de-preparar.json'
$cli = Join-Path $env:ProgramFiles 'OpenWinCache\openwincache-cli.exe'
$a = Read-Arranque (Join-Path $PSScriptRoot 'arranque.ini')
if (-not $a.juego) { Write-Host 'Primero abre "Jugar" (el que está junto a este) y elige la carpeta de tu juego.'; [void](Read-Host 'Presiona Enter para cerrar'); exit 1 }

function Terminar([int]$codigo, [string]$texto) {
  Write-Host ''; Write-Host $texto
  if (-not $Simular) { [void](Read-Host 'Presiona Enter para cerrar') }
  exit $codigo
}
function Pedir-Permiso([string]$con) {
  Write-Host ''; Write-Host 'Windows te va a pedir permiso de administrador: di que Sí.'
  try { Start-Process powershell.exe -Verb RunAs -ArgumentList ('-NoProfile -ExecutionPolicy Bypass -File "{0}" -ConPermiso {1}' -f $PSCommandPath, $con); exit 0 }
  catch { Terminar 1 'No diste el permiso: no se cambió nada.' }
}
function Poner-Paginacion([string]$nombre, [int]$inicial, [int]$maximo) {
  $pf = Get-CimInstance Win32_PageFileSetting | Where-Object { $_.Name -eq $nombre }
  if (-not $pf) { throw "Windows ya no tiene puesto $nombre." }
  Set-CimInstance -InputObject $pf -Property @{ InitialSize = [uint32]$inicial; MaximumSize = [uint32]$maximo }
}
# Copia la carpeta al disco rápido y muestra cuánto va; OpenWinCache lo cuenta en inglés, aquí solo se lee su porcentaje.
function Copiar-Lecturas([string]$carpeta) {
  $sale = [IO.Path]::GetTempFileName()
  $p = Start-Process -FilePath $cli -ArgumentList ('prewarm "{0}"' -f $carpeta) -RedirectStandardOutput $sale -NoNewWindow -PassThru
  $null = $p.Handle
  while (-not $p.WaitForExit(1000)) {
    $f = New-Object IO.FileStream $sale, 'Open', 'Read', 'ReadWrite'; $t = (New-Object IO.StreamReader $f).ReadToEnd(); $f.Dispose()
    $v = [regex]::Matches($t, '\((\d+)%\)'); if ($v.Count) { Write-Host ("`r    {0} %  " -f $v[$v.Count - 1].Groups[1].Value) -NoNewline }
  }
  Write-Host "`r    100 %  "; Remove-Item -LiteralPath $sale -Force
  if ($p.ExitCode -ne 0) { throw "OpenWinCache contestó con un error ($($p.ExitCode))." }
}
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
try { $Host.UI.RawUI.WindowTitle = 'Preparar PC - Lite' } catch {}
[void](Quitar-PausaPorClic)

if ($Deshacer) {
  if (-not (Test-Path -LiteralPath $guardado)) { Terminar 0 'No hay nada que deshacer: "Preparar PC" no cambió nada en esta PC.' }
  $antes = [IO.File]::ReadAllText($guardado) | ConvertFrom-Json
  if ($antes.fijo) { Write-Host '- Dejar de fijar las texturas guardadas en el disco rápido.' }
  if ($antes.inicialMb) { Write-Host ("- Volver el archivo de apoyo de la memoria a {0} (vale desde que reinicies la PC)." -f (Format-Gb ($antes.inicialMb / 1024))) }
  if ($Simular) { Terminar 0 'Es solo una simulación: no se cambió nada.' }
  if (-not $ConPermiso -and (Read-Host '¿Lo hago? (S/N)') -notmatch '^\s*[sS]') { Terminar 0 'Está bien: no se cambió nada.' }
  if (-not $admin) { Pedir-Permiso '-Deshacer' }
  if ($antes.fijo -and (Test-Path -LiteralPath $cli)) {
    $regla = Get-Fijada ([pscustomobject]@{ fijadas = @(Read-ReglasOwc (& $cli rule list)) }) $a.lecturas
    if ($regla) { & $cli rule remove $regla.id | Out-Null; if ($LASTEXITCODE -ne 0) { Terminar 1 'OpenWinCache no dejó quitar la regla.' } }
  }
  if ($antes.inicialMb) { Poner-Paginacion $antes.nombre $antes.inicialMb $antes.maximoMb }
  Remove-Item -LiteralPath $guardado -Force
  Terminar 0 'Listo: quedó como estaba.'
}

$owc = Get-OpenWinCache $a.openwincache
$pg = Get-Paginacion
$datos = Join-Path $a.lecturas 'data.bin'
$gb = 0.0; if (Test-Path -LiteralPath $datos) { $gb = (Get-Item -LiteralPath $datos).Length / 1GB }
$plan = Get-PlanPC -owc $owc -carpeta $a.lecturas -lecturasGb $gb -automatica $pg.automatica -inicialMb $pg.inicialMb -maximoMb $pg.maximoMb -actualMb $pg.actualMb -libreGb $pg.libreGb
Write-Host 'PREPARAR PC'; Write-Host ''
foreach ($n in $plan.notas) { Write-Host "  $n" }
if (-not $plan.pasos.Count) { Terminar 0 'No falta nada: ya puedes jugar.' }
Write-Host ''; Write-Host 'Esto es lo que falta:'
foreach ($p in $plan.pasos) { Write-Host "  - $($p.texto)" }
if ($Simular) { Terminar 0 'Es solo una simulación: no se cambió nada.' }
Write-Host ''; Write-Host 'Se puede volver atrás con "Preparar PC.cmd" /deshacer.'
if (-not $ConPermiso -and (Read-Host '¿Lo hago? (S/N)') -notmatch '^\s*[sS]') { Terminar 0 'Está bien: no se cambió nada.' }
if (-not $admin) { Pedir-Permiso '' }

# Lo que había se guarda una sola vez: abrirlo de nuevo no pisa los valores de antes.
$antes = [pscustomobject]@{ fijo = $false; nombre = ''; inicialMb = 0; maximoMb = 0 }
if (Test-Path -LiteralPath $guardado) { $antes = [IO.File]::ReadAllText($guardado) | ConvertFrom-Json }
function Guardar-Antes { New-Item -ItemType Directory -Force (Split-Path $guardado -Parent) | Out-Null; [IO.File]::WriteAllText($guardado, ($antes | ConvertTo-Json)) }
$mal = 0; $reiniciar = $false
foreach ($p in $plan.pasos) {
  Write-Host ''; Write-Host $p.texto
  try {
    switch ($p.que) {
      'clavar' {
        New-Item -ItemType Directory -Force $a.lecturas | Out-Null
        & $cli rule add-pin-dir $a.lecturas | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "OpenWinCache contestó con un error ($LASTEXITCODE)." }
        $hasta = (Get-Date).AddSeconds(10)
        while (-not (Test-Clavada (Get-OpenWinCache $a.openwincache) $a.lecturas)) { if ((Get-Date) -gt $hasta) { throw 'OpenWinCache no guardó la regla.' }; Start-Sleep -Milliseconds 300 }
        $antes.fijo = $true; Guardar-Antes
      }
      'precargar' { if ($gb -gt 0) { Copiar-Lecturas $a.lecturas } }
      'paginacion' {
        if (-not $antes.inicialMb) { $antes.nombre = $pg.nombre; $antes.inicialMb = $pg.inicialMb; $antes.maximoMb = $pg.maximoMb; Guardar-Antes }
        Poner-Paginacion $pg.nombre $p.inicialMb $p.maximoMb; $reiniciar = $true
      }
    }
    Write-Host '    Hecho.'
  } catch { $mal++; Write-Host "    No se pudo: $($_.Exception.Message)" }
}
$fin = 'Listo.'; if ($mal) { $fin = 'Terminé, pero algo no se pudo (está dicho arriba).' }
if ($reiniciar) { $fin += ' Reinicia la PC cuando puedas para que valga el archivo de apoyo.' }
Terminar ([int]($mal -gt 0)) $fin
