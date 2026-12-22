# Piezas del arranque de Lite-AMD: cuentas y archivos. Aquí no se abre ninguna ventana ni se cambia nada de Windows.
# Las usan jugar.ps1 y preparar-pc.ps1; probar-guiones.ps1 las prueba.

# Lo que el motor necesita saber (lo escribe el armado de la versión): "clave=valor" por línea.
function Read-Arranque([string]$archivo) {
  $a = @{}
  foreach ($l in [IO.File]::ReadAllLines($archivo)) {
    if ($l -match '^\s*([a-z_]+)\s*=\s*(.*?)\s*$') { $a[$Matches[1]] = [Environment]::ExpandEnvironmentVariables($Matches[2]) }
  }
  $a
}

# La carpeta elegida y la de las lecturas guardadas, que va en el mismo disco del juego. Lo demás del archivo queda igual.
function Set-Juego([string]$archivo, [string]$juego) {
  $juego = $juego.TrimEnd('\'); $lecturas = [IO.Path]::Combine([IO.Path]::GetPathRoot("$juego\"), 'Lite-AMD-lecturas')
  $l = foreach ($x in [IO.File]::ReadAllLines($archivo)) {
    if ($x -match '^\s*juego\s*=') { "juego=$juego" }
    elseif ($x -match '^\s*lecturas\s*=\s*$') { "lecturas=$lecturas" }
    else { $x }
  }
  [IO.File]::WriteAllLines($archivo, [string[]]$l)
}
# El juego puede estar en la carpeta elegida o una más adentro.
function Find-Juego([string]$carpeta) {
  if (-not $carpeta) { return '' }
  if (Test-Path -LiteralPath (Join-Path $carpeta 'game_scarlett_master.exe')) { return $carpeta }
  $d = Get-ChildItem -LiteralPath $carpeta -Directory -ErrorAction SilentlyContinue | Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'game_scarlett_master.exe') } | Select-Object -First 1
  if ($d) { $d.FullName } else { '' }
}

# Las piezas de otros que el motor necesita a su lado y no van en el zip. Las baja get-runtimes.ps1 (el del motor base), que comprueba
# la suma y la firma de cada archivo.
function Get-PiezasFaltan([string]$motor) {
  $de = [ordered]@{ D3D12 = @('D3D12\D3D12Core.dll'); SDL3 = @('SDL3.dll')
    FSR = 'loader', 'upscaler', 'framegeneration' | ForEach-Object { "fsr\amd_fidelityfx_${_}_dx12.dll" } }
  foreach ($k in 'D3D12', 'FSR', 'SDL3') { if (@($de[$k] | Where-Object { -not (Test-Path -LiteralPath (Join-Path $motor $_)) }).Count) { $k } }
}
function Get-TextoPiezas([string[]]$faltan) {
  $n = @{ D3D12 = 'Direct3D 12 (Microsoft), 35 MB'; FSR = 'FidelityFX (AMD), 88 MB'; SDL3 = 'SDL3 (libsdl.org), 1 MB' }
  $mb = @{ D3D12 = 35; FSR = 88; SDL3 = 1 }; $suma = ($faltan | ForEach-Object { $mb[$_] } | Measure-Object -Sum).Sum
  "Faltan piezas que no van en el zip porque son de otros:`n`n" + (($faltan | ForEach-Object { '  - ' + $n[$_] }) -join "`n") +
  "`n`nSe bajan una sola vez de sus páginas oficiales ($suma MB) y se comprueba que sean las correctas. Al bajarlas aceptas sus licencias, que quedan junto a ellas.`n`n¿Bajarlas ahora?"
}

function Format-Gb([double]$gb) { $gb.ToString('0.0', [Globalization.CultureInfo]::InvariantCulture).Replace('.', ',') + ' GB' }

# --- OpenWinCache (github.com, GPL-3.0): copia en el SSD lo que se lee del disco duro. Su archivo de ajustes se puede leer sin permisos.
function Get-OpenWinCache([string]$config = '') {
  if (-not $config) { $config = Join-Path $env:ProgramData 'OpenWinCache\config.json' }
  $nada = [pscustomobject]@{ esta = $false; gb = 0; letras = @(); fijadas = @() }
  if (-not (Test-Path -LiteralPath $config)) { return $nada }
  try {
    $c = [IO.File]::ReadAllText($config) | ConvertFrom-Json -ErrorAction Stop
    # La 0.7.1 guarda la regla sola; se entiende también la forma que trae su estado.
    $fijadas = @(foreach ($r in @($c.rules)) {
      if ($r.PinFolder) { [pscustomobject]@{ carpeta = [string]$r.PinFolder } }
      elseif ($r.enabled -and $r.kind.PinFolder) { [pscustomobject]@{ carpeta = [string]$r.kind.PinFolder } }
    })
    [pscustomobject]@{ esta = $true; gb = [double]$c.cache_size_gb; letras = @($c.target_drive_letters); fijadas = $fijadas }
  } catch { $nada }
}
function Test-CuidaDisco($owc, [string]$ruta) { [bool]($owc.esta -and ($owc.letras -contains $ruta.Substring(0, 2))) }
function Get-Fijada($owc, [string]$carpeta) {
  $owc.fijadas | Where-Object { $_.carpeta.Replace('/', '\').TrimEnd('\') -eq $carpeta.TrimEnd('\') } | Select-Object -First 1
}
function Test-Clavada($owc, [string]$carpeta) { [bool](Get-Fijada $owc $carpeta) }
# Las carpetas fijadas con el número que hace falta para quitarlas: solo lo dice "openwincache-cli rule list".
function Read-ReglasOwc([string[]]$lineas) {
  foreach ($l in $lineas) {
    if ($l -match '^\s*#(\d+):\s*PinFolder\("(.*)"\)\s*\(enabled=true\)') { [pscustomobject]@{ id = [int]$Matches[1]; carpeta = $Matches[2].Replace('\\', '\') } }
  }
}

# Hasta cuántos GB crecen las lecturas guardadas: con OpenWinCache, tres cuartos de lo que su copia en el SSD puede guardar
# (usa el 90 % de su archivo), para que entren enteras y le quede lugar para lo demás; sin él, 40.
function Get-TopeLecturas([double]$cacheGb) {
  if ($cacheGb -le 0) { return 40 }
  [int][Math]::Min(40, [Math]::Floor($cacheGb * 0.9 * 0.75))
}

# --- Memoria total: la RAM más el archivo de apoyo que Windows tiene en el disco (pagefile.sys). Todo en GB.
function Get-Paginacion {
  $p = [pscustomobject]@{ automatica = $false; nombre = ''; inicialMb = 0; maximoMb = 0; actualMb = 0; libreGb = 0.0 }
  $p.automatica = [bool](Get-CimInstance Win32_ComputerSystem).AutomaticManagedPagefile
  $uso = @(Get-CimInstance Win32_PageFileUsage) | Select-Object -First 1
  $puesto = @(Get-CimInstance Win32_PageFileSetting) | Select-Object -First 1
  if ($uso) { $p.nombre = $uso.Name; $p.actualMb = [int]$uso.AllocatedBaseSize }
  if ($puesto) { $p.nombre = $puesto.Name; $p.inicialMb = [int]$puesto.InitialSize; $p.maximoMb = [int]$puesto.MaximumSize }
  if ($p.nombre) {
    $d = New-Object IO.DriveInfo $p.nombre.Substring(0, 1); $p.libreGb = $d.AvailableFreeSpace / 1GB
    # Cuando el tamaño lo maneja Windows: hasta tres veces la RAM, y no más de la octava parte del disco.
    if ($p.automatica -or $p.maximoMb -eq 0) {
      $ram = (Get-CimInstance Win32_OperatingSystem).TotalVisibleMemorySize / 1KB
      $p.maximoMb = [int][Math]::Max($p.actualMb, [Math]::Min([Math]::Max(3 * $ram, 4096), $d.TotalSize / 8MB)); $p.automatica = $true
    }
  }
  $p
}
function Get-MaximoMemoria([double]$limite, [double]$actual, [double]$maximo, [double]$libreDisco) {
  [Math]::Round($limite + [Math]::Min([Math]::Max([double]0, $maximo - $actual), [Math]::Max([double]0, $libreDisco - 1)), 1)
}
function Get-Memoria {
  $so = Get-CimInstance Win32_OperatingSystem; $p = Get-Paginacion
  $limite = $so.TotalVirtualMemorySize / 1MB
  [pscustomobject]@{
    ram = $so.TotalVisibleMemorySize / 1MB; limite = $limite; enUso = $limite - $so.FreeVirtualMemory / 1MB
    maximo = Get-MaximoMemoria ([Math]::Ceiling($limite * 10) / 10) ($p.actualMb / 1024) ($p.maximoMb / 1024) $p.libreGb
  }
}
# Lo que le falta al juego (pide hasta 26 GB) contando lo que el archivo de apoyo puede crecer solo.
function Get-FaltaMemoria([double]$maximo, [double]$enUso, [double]$juego = 26) { [Math]::Round([Math]::Max([double]0, $juego - ($maximo - $enUso)), 1) }

# El archivo de apoyo que puso "Preparar PC" vale desde el reinicio: hasta entonces sigue en el tamaño de antes.
function Test-FaltaReiniciar($paginacion) { [bool](-not $paginacion.automatica -and $paginacion.inicialMb -gt $paginacion.actualMb) }

# Los programas que más memoria piden, sin los de Windows (esos no se cierran).
function Get-ProgramasGrandes([int]$cuantos = 3) {
  $deWindows = 'Idle', 'System', 'Registry', 'Memory Compression', 'svchost', 'dwm', 'explorer', 'csrss', 'lsass', 'services', 'winlogon', 'wininit', 'fontdrvhost', 'MsMpEng'
  Get-Process | Where-Object { $deWindows -notcontains $_.ProcessName -and $_.Id -ne $PID } | Group-Object ProcessName | ForEach-Object {
    [pscustomobject]@{ nombre = $_.Name; gb = ($_.Group | Measure-Object PrivateMemorySize64 -Sum).Sum / 1GB }
  } | Sort-Object gb -Descending | Select-Object -First $cuantos
}
function Get-TextoMemoria([double]$falta, $programas, [bool]$reiniciar = $false) {
  $lista = (@($programas) | ForEach-Object { '{0} ({1})' -f $_.nombre, (Format-Gb $_.gb) }) -join ', '
  $antes = ''; if ($reiniciar) { $antes = "Reinicia la PC antes de jugar: lo que agrandó `"Preparar PC`" vale recién desde el reinicio.`n`n" }
  "Falta memoria total para jugar tranquilo: unos $(Format-Gb $falta).`n`nEs la RAM más el archivo de apoyo de Windows; no es el espacio libre de tus discos.`n`n" +
  $antes + "Lo que más ocupa ahora: $lista.`nSi cierras algo de eso, el juego va a andar mejor.`n`n¿Abrir el juego igual?"
}

# --- Ajustes propios: la primera vez se copian de los de siempre, en pantalla completa, con FSR (el de AMD) y sin generación de cuadros.
# F1 la prende. Los de siempre no se tocan: los usan los otros motores.
function New-AjustesPropios([string]$de, [string]$a) {
  if (Test-Path -LiteralPath $a) { return $false }
  if (Test-Path -LiteralPath $de) { $t = [IO.File]::ReadAllText($de) } else { $t = "[picture]`nupscaler = fsr`nupscaler_mode = quality`nframe_generator = fsr`n" }
  $fin = "`n"; if ($t.Contains("`r`n")) { $fin = "`r`n" }
  if ($t -notmatch '(?m)^\[picture\]') { $t = "[picture]$fin$fin$t" }
  foreach ($p in @(@('display_mode', 'borderless'), @('frame_generation', 'off'))) {
    if ($t -match "(?m)^$($p[0])\s*=") { $t = $t -replace "(?m)^($($p[0])\s*=\s*)[^\r\n]*", "`${1}$($p[1])" }
    else { $t = ([regex]'(?m)^(\[picture\][^\r\n]*\r?\n)').Replace($t, "`${1}$($p[0]) = $($p[1])$fin", 1) }
  }
  $t = $t -replace '(?m)^(upscaler\s*=\s*)(xess|dlss)(?=\s*$)', '${1}fsr'
  New-Item -ItemType Directory -Force (Split-Path $a -Parent) | Out-Null
  [IO.File]::WriteAllText($a, $t)
  $true
}

# --- Lo que "Preparar PC" haría en esta PC: los pasos que faltan, y por qué los otros no.
function Get-PlanPC($owc, [string]$carpeta, [double]$lecturasGb, [bool]$automatica, [int]$inicialMb, [int]$maximoMb, [int]$actualMb, [double]$libreGb) {
  $pasos = @(); $notas = @(); $quiere = 12288
  if (-not $owc.esta) { $notas += 'OpenWinCache no está en esta PC: las texturas guardadas se leen del disco duro.' }
  elseif (-not (Test-CuidaDisco $owc $carpeta)) { $notas += "OpenWinCache no cuida el disco de $carpeta." }
  elseif (Test-Clavada $owc $carpeta) { $notas += 'Las texturas guardadas ya están fijadas en el disco rápido.' }
  elseif ($lecturasGb -gt $owc.gb * 0.9) { $notas += "Las texturas guardadas ($(Format-Gb $lecturasGb)) no entran en el espacio de OpenWinCache." }
  else {
    $pasos += [pscustomobject]@{ que = 'clavar'; texto = "Fijar en el disco rápido las texturas guardadas ($carpeta), con OpenWinCache." }
    # Medido con el disco también ocupado en otra cosa: unos 25 MB por segundo.
    $min = [int][Math]::Ceiling([double]$lecturasGb * 1024 / 25 / 60); $cuanto = if ($min -le 1) { 'más o menos 1 minuto' } else { "unos $min minutos" }
    $pasos += [pscustomobject]@{ que = 'precargar'; texto = "Copiarlas ahora ($(Format-Gb $lecturasGb)): $cuanto; puedes seguir usando la PC." }
  }
  $crece = [Math]::Max(0, $quiere - $actualMb) / 1024
  if ($automatica) { $notas += 'El archivo de apoyo de la memoria lo maneja Windows: está bien así.' }
  elseif ($inicialMb -ge $quiere) { $notas += 'El archivo de apoyo de la memoria ya está en 12 GB o más.' }
  elseif ($inicialMb -le 0) { $notas += 'Esta PC no tiene archivo de apoyo de la memoria puesto a mano: no lo toco.' }
  elseif ($libreGb - $crece -lt 12) { $notas += "Hay poco espacio en ese disco ($(Format-Gb $libreGb) libres) para agrandar el archivo de apoyo de la memoria: no lo toco." }
  else {
    $pasos += [pscustomobject]@{ que = 'paginacion'; inicialMb = $quiere; maximoMb = [Math]::Max(16384, $maximoMb)
      texto = "Agrandar el archivo de apoyo de la memoria de $(Format-Gb ($inicialMb / 1024)) a 12 GB (ocupa $(Format-Gb $crece) más del disco). Vale desde que reinicies la PC." }
  }
  [pscustomobject]@{ pasos = [object[]]$pasos; notas = [object[]]$notas }
}

# --- Textos que el arranque muestra en ventanas.
function Get-TextoOfrecer {
  "Falta un paso, una sola vez, para que las texturas carguen del disco rápido.`n`n" +
  "Se abre `"Preparar PC`", te dice lo que va a hacer y Windows te pide permiso.`n`n¿Hacerlo ahora? (Con No, el juego se abre igual.)"
}
function Get-TextoCierre([int]$codigo, [string]$registro) {
  "El juego se cerró con un error (código $codigo).`n`nLo que pasó quedó anotado en:`n$registro"
}

# Con un clic dentro de la ventana, Windows la deja en pausa ("Seleccionar ...") y lo que hace parece colgado: se le quita eso.
function Abrir-Consola {
  if (-not ('Consola' -as [type])) {
    Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class Consola {
  [DllImport("kernel32.dll")] public static extern IntPtr GetStdHandle(int cual);
  [DllImport("kernel32.dll")] public static extern bool GetConsoleMode(IntPtr h, out uint modo);
  [DllImport("kernel32.dll")] public static extern bool SetConsoleMode(IntPtr h, uint modo);
}
'@
  }
  [Consola]::GetStdHandle(-10)
}
function Get-ModoConsola { $m = [uint32]0; if ([Consola]::GetConsoleMode((Abrir-Consola), [ref]$m)) { $m } else { 0 } }
function Set-ModoConsola([uint32]$modo) { [Consola]::SetConsoleMode((Abrir-Consola), $modo) }
function Quitar-PausaPorClic {
  try { [void](Abrir-Consola); $m = Get-ModoConsola; if (-not $m) { return $false }; Set-ModoConsola (($m -band 0xFFFFFFBF) -bor 0x80) } catch { $false }
}
