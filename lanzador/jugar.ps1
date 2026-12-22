# Abre el juego con el motor de esta carpeta (motor propio de Hyper30X), con ajustes propios.
# Va dentro de "motor\"; lo llama el boton "Jugar ....cmd" de la carpeta de la version. Las cuentas y los textos estan en piezas.ps1.
# Para probarlo sin tocar la partida de verdad: -Datos <copia de la carpeta de datos> -Guion <guion de mando> -Segundos <cierra a los N s>.
# -Comprobar: dice que abriria y con que, sin abrir nada. -SinAvisos: sin preguntas antes de abrir.
param([string]$Datos = '', [string]$Guion = '', [int]$Segundos = 0, [switch]$Comprobar, [switch]$SinAvisos)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
. (Join-Path $PSScriptRoot 'piezas.ps1')
$motor = $PSScriptRoot
$paquete = Split-Path $motor -Parent
$titulo = Split-Path $paquete -Leaf
$callado = $SinAvisos -or $Comprobar -or $Segundos -gt 0
function Avisar([string]$texto) { [void][System.Windows.Forms.MessageBox]::Show($texto, $titulo) }
function Preguntar([string]$texto) { [System.Windows.Forms.MessageBox]::Show($texto, $titulo, 'YesNo', 'Question') -eq 'Yes' }

$exe = Get-ChildItem -LiteralPath $motor -Filter '*.exe' -Force | Select-Object -First 1
if (-not $exe) { Avisar "No encuentro el motor en $motor."; exit 1 }
$ini = Join-Path $motor 'arranque.ini'
$a = Read-Arranque $ini
# Cada edicion es para una marca de tarjeta. Con otra se avisa: puede andar, pero no con lo suyo.
$tarjetas = @(Get-Tarjetas)
if (-not $callado -and -not (Test-Tarjeta $tarjetas $a.tarjeta) -and -not (Preguntar (Get-TextoTarjeta $tarjetas $a.tarjeta))) { exit 0 }
$escalado = Get-Escalado $tarjetas $a.tarjeta
# La primera vez (o si el juego se movio) se pregunta donde esta.
if (-not (Find-Juego $a.juego) -and -not $Comprobar) {
  $d = New-Object System.Windows.Forms.FolderBrowserDialog
  $d.Description = 'Elige la carpeta de tu copia del juego (la que tiene game_scarlett_master.exe)'; $d.ShowNewFolderButton = $false
  $elegida = ''
  while (-not $elegida) {
    if ($d.ShowDialog() -ne 'OK') { exit 1 }
    $elegida = Find-Juego $d.SelectedPath
    if (-not $elegida) { Avisar 'En esa carpeta no esta game_scarlett_master.exe. Elige otra.' }
  }
  Set-Juego $ini $elegida; $a = Read-Arranque $ini
}
if (-not (Find-Juego $a.juego)) { Avisar "No encuentro el juego en '$($a.juego)'."; exit 1 }
$juego = Join-Path $a.juego 'game_scarlett_master.exe'

# Las piezas de Microsoft, AMD, NVIDIA y SDL se bajan la primera vez, preguntando.
$faltan = @(Get-PiezasFaltan $motor $escalado)
if ($faltan.Count -and -not $Comprobar) {
  if (-not (Preguntar (Get-TextoPiezas $faltan))) { exit 1 }
  Start-Process powershell.exe -ArgumentList ('-NoProfile -ExecutionPolicy Bypass -File "{0}" -Destination "{1}" -Components {2}' -f (Join-Path $motor 'get-runtimes.ps1'), $motor, ($faltan -join ',')) -Wait
  if (@(Get-PiezasFaltan $motor $escalado).Count) { Avisar 'No se pudieron bajar. Revisa tu conexion y abre el juego otra vez.'; exit 1 }
}

# Un solo motor a la vez: dos a la vez se pisan la partida.
$otros = Get-Process -ErrorAction SilentlyContinue | Where-Object {
  $_.Name -eq 'vodka' -or $_.Name -eq 'larp' -or $_.Name -eq $exe.BaseName
}
if ($otros -and -not $Comprobar) { Avisar 'El juego ya esta abierto: cierralo primero.'; exit 1 }

# En NVIDIA, el controlador necesita un ajuste solo para este programa: sin el, el juego puede cerrarse. Lo pone el motor, y la
# primera vez hace falta el permiso de administrador (sale con 2). Cada arranque mira que siga puesto.
$ajusteOfrecido = Join-Path $paquete 'tu-configuracion\ajuste-nvidia-ofrecido.txt'
if (-not $callado -and $a.tarjeta -eq 'nvidia' -and -not (Test-Path -LiteralPath $ajusteOfrecido)) {
  $np = Start-Process -FilePath $exe.FullName -ArgumentList 'nvprofile' -WindowStyle Hidden -Wait -PassThru
  if ($np.ExitCode -eq 2) {
    $hecho = $false
    if (Preguntar (Get-TextoAjusteNvidia)) {
      try { $hecho = (Start-Process -FilePath $exe.FullName -ArgumentList 'nvprofile' -Verb RunAs -WindowStyle Hidden -Wait -PassThru).ExitCode -eq 0 } catch { }
    }
    # Quien dijo que no (o no dio el permiso) no vuelve a ver la pregunta.
    if (-not $hecho) {
      New-Item -ItemType Directory -Force (Split-Path $ajusteOfrecido -Parent) | Out-Null
      Set-Content -LiteralPath $ajusteOfrecido -Value (Get-Date -Format 's') -Encoding ascii
    }
  }
}

# Con OpenWinCache, las lecturas guardadas viven en el disco rapido si "Preparar PC" las fijo: se ofrece una sola vez.
$owc = Get-OpenWinCache $a.openwincache
$conCache = Test-CuidaDisco $owc $a.lecturas
$ofrecido = Join-Path $paquete 'tu-configuracion\preparar-pc-ofrecido.txt'
if (-not $callado -and $conCache -and -not (Test-Clavada $owc $a.lecturas) -and -not (Test-Path -LiteralPath $ofrecido)) {
  New-Item -ItemType Directory -Force (Split-Path $ofrecido -Parent) | Out-Null
  Set-Content -LiteralPath $ofrecido -Value (Get-Date -Format 's') -Encoding ascii
  if (Preguntar (Get-TextoOfrecer)) {
    Start-Process powershell.exe -ArgumentList ('-NoProfile -ExecutionPolicy Bypass -File "{0}"' -f (Join-Path $motor 'preparar-pc.ps1')) -Wait
  }
}
# Si la memoria total no alcanza, se dice antes de abrir y no a mitad de la partida.
if (-not $callado) {
  $m = Get-Memoria; $falta = Get-FaltaMemoria $m.maximo $m.enUso
  if ($falta -gt 0 -and -not (Preguntar (Get-TextoMemoria $falta (Get-ProgramasGrandes) (Test-FaltaReiniciar (Get-Paginacion))))) { exit 0 }
}

# Lo mismo que pone el lanzador al darle a Jugar, con tus opciones de siempre.
$topeOwc = 0; if ($conCache) { $topeOwc = $owc.gb }
$v = [ordered]@{
  LITE_EDITION = $a.tarjeta
  LARP_LOG = 'info'; NO_COLOR = '1'
  # Cada tiron largo se anota con lo que lo sujeto.
  LARP_LOG_HITCH_DETAIL = '1'
  LARP_GAME_DIR = $a.juego; LARP_CACHE_DIR = $a.cache; LARP_DATA_DIR = $a.datos
  LARP_SHADER_REPLACE = Join-Path $motor 'shader-replace'
  LARP_DLSS_PATH = Join-Path $motor 'dlss'; LARP_FSR_PATH = Join-Path $motor 'fsr'; LARP_XESS_PATH = Join-Path $motor 'xess'
  LARP_MNK_BINDINGS = Join-Path $a.juego 'bindings.ini'
  LARP_STREAMLINE_DIR = Join-Path $motor 'streamline'
  LARP_RESOLUTION = $a.resolucion; LARP_RT = 'hardware'; LARP_ULTRAWIDE = '0'
  LARP_SUBRENDER_WORKERS = $a.trabajadores; LARP_LAZY_PIPELINES = '0'; LARP_PERF_OVERLAY = '0'
  LARP_DS_TRIGGER_STRENGTH = 'strong'
  # Los ajustes de este motor van en un archivo suyo, junto a la partida: los otros motores siguen con los de siempre.
  VODKA_SETTINGS_FILE = $a.ajustes
  # Las lecturas guardadas del disco duro. El motor decide solo si hacen falta (el disco de OpenWinCache cuenta como disco
  # duro) y lo anota en el registro. Con OpenWinCache no crecen mas de lo que cabe fijo en su copia del SSD.
  LARP_KEPT_READS_DIR = $a.lecturas; LARP_KEPT_READS_GB = "$(Get-TopeLecturas $topeOwc)"
  # El vidrio de los autos va apagado (como hace el motor base en las RX 6000): encendido, hay tarjetas que se cuelgan.
  LARP_AMD_GLASS_PREPASS = '0'
  # La ventana con una cola propia en toda partida, para que F1/F2 muestren la generacion pareja.
  LARP_SHOW_QUEUE = '1'
  # Las texturas ya descomprimidas (en C:): 12 GB como mucho, la parte sin comprimir 3, y C: nunca con menos de 8 libres.
  LARP_DSTORAGE_CACHE_GB = '12'; LARP_DSTORAGE_ZLIB_CAP_MB = '3072'; LARP_KEEP_MIN_FREE_MB = '8192'
}
# Las que maneja este arranque se quitan antes, para que no se cuele un valor de otra partida; tambien las que traban
# una opcion del menu F10 (con ellas puestas, F1 y F2 no hacen nada). Las demas tuyas siguen.
$manejadas = 'LARP_LOG','LARP_GAME_DIR','LARP_CACHE_DIR','LARP_DATA_DIR','LARP_SHADER_REPLACE','LARP_DLSS_PATH','LARP_FSR_PATH',
  'LARP_XESS_PATH','LARP_MNK_BINDINGS','LARP_OVERLAY_THEME','LARP_RESOLUTION','LARP_RT','LARP_ULTRAWIDE','LARP_OWNED',
  'LARP_SUBRENDER_WORKERS','LARP_LAZY_PIPELINES','LARP_PERF_OVERLAY','LARP_HIDE_PIPELINE_BANNER','LARP_GAME_LANGUAGE',
  'LARP_NO_TEARING','LARP_VSYNC','LARP_ASYNC_COMPUTE','LARP_WEATHER_FIX','LARP_RAIN_FIX','LARP_DS_TRIGGERS','LARP_DS_HAPTICS',
  'LARP_DS_TRIGGER_STRENGTH','LARP_DS_LIGHTBAR','LARP_KEPT_MIPS_MB','LARP_DSTORAGE_CACHE_GB','LARP_MIP_BIAS','LARP_DLSS_PRESET',
  'LARP_DLSS_INT8','LARP_DLSS_INT8_DIR','LARP_DLSS_INT8_FG','LARP_MFG_UNLOCKER','LARP_XESS_FG','LARP_STREAMLINE_DIR','LARP_MODS_DIR',
  'LARP_NO_LETTERBOX','LARP_DUALSENSE','LARP_DS_SDL','LARP_D3D12_DRED','LARP_INPUT_SCRIPT','LARP_CAPTURE','LARP_KEPT_READS_GB',
  'LARP_KEPT_READS','LARP_KEPT_READS_DIR','LARP_SHOW_QUEUE','LARP_AMD_GLASS_PREPASS','LARP_DSTORAGE_ZLIB_CAP_MB','LARP_KEEP_MIN_FREE_MB',
  'LARP_FRAME_GENERATION','LARP_FRAME_GENERATOR','LARP_UPSCALER','LARP_UPSCALER_SCALE','LARP_DISPLAY_MODE','LARP_FRAME_PACING',
  'LARP_HDR','LARP_HDR_PAPER_WHITE','LARP_FRAME_RATE','LARP_SHARPENING','LARP_SHARPENER','LARP_RR','LARP_REFLEX','LARP_FRAME_WARP_MAX_DEG',
  'LARP_TEXTURE_DETAIL','LARP_DEPTH_OF_FIELD','LARP_FIRST_PERSON','LARP_COLOR_FILTER','LARP_VIGNETTE','LARP_AIM_VIGNETTE','LARP_DARK_EDGES',
  'LARP_HEAT_HAZE','LARP_DRAW_SCALE','LARP_CROWD_DENSITY','LARP_TRAFFIC_DENSITY','LARP_PANEL_SCALE','LARP_PANEL_KEY','LARP_PANEL_POSITION',
  'LARP_MENU_SCALE','LARP_OVERLAY_OPACITY','LARP_SWAPCHAIN_BUFFERS','VODKA_SETTINGS_FILE','LITE_EDITION'

$carpetaDatos = $a.datos; if ($Datos) { $carpetaDatos = $Datos }
$deAjustes = Join-Path $carpetaDatos $a.titulo
if (-not $Comprobar) {
  # La primera vez se copia la partida que haya de otro motor de los mismos; esa no se toca.
  if (-not $Datos) { [void](Copy-Partida (Find-PartidaDeAntes $a.titulo) $deAjustes) }
  $base = 'settings.ini'; if ($a.ajustes_de) { $base = $a.ajustes_de }
  [void](New-AjustesPropios (Join-Path $deAjustes $base) (Join-Path $deAjustes $a.ajustes) $escalado)
}

# El registro de cada partida, en "registros\" de la version (se guardan las 20 ultimas).
$reg = Join-Path $paquete 'registros'
if (-not $Comprobar) {
  New-Item -ItemType Directory -Force $reg | Out-Null
  Get-ChildItem -LiteralPath $reg -Filter 'partida-*.log' | Sort-Object Name -Descending | Select-Object -Skip 38 | Remove-Item -Force
}
$cuando = Get-Date -Format 'yyyy-MM-dd_HH-mm-ss'
$err = Join-Path $reg "partida-$cuando.log"; $out = Join-Path $reg "partida-$cuando.salida.log"

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = Join-Path $env:SystemRoot 'System32\cmd.exe'
$psi.Arguments = '/d /c ""{0}" run "{1}" --execute --console {2} -- -skipToIIS > "{3}" 2> "{4}""' -f $exe.FullName, $juego, $a.consola, $out, $err
$psi.WorkingDirectory = $motor
$psi.UseShellExecute = $false
$psi.CreateNoWindow = $true
foreach ($k in @($psi.EnvironmentVariables.Keys)) { if ($manejadas -contains $k.ToUpperInvariant()) { $psi.EnvironmentVariables.Remove($k) } }
foreach ($k in $v.Keys) { $psi.EnvironmentVariables[$k] = $v[$k] }
if ($Datos) { $psi.EnvironmentVariables['LARP_DATA_DIR'] = $Datos }
if ($Guion) { $psi.EnvironmentVariables['LARP_INPUT_SCRIPT'] = $Guion }
if ($Comprobar) {
  "motor: $($exe.FullName)"; "orden: $($psi.FileName) $($psi.Arguments)"; "carpeta: $($psi.WorkingDirectory)"
  foreach ($k in @($psi.EnvironmentVariables.Keys | Where-Object { $_ -match '^(LITE|LARP|VODKA|VKD3D)_' } | Sort-Object)) { "$k=$($psi.EnvironmentVariables[$k])" }
  exit 0
}
$p = [Diagnostics.Process]::Start($psi)
if ($Segundos -gt 0) {
  # Solo en las pruebas: cierra el motor que abrio (por su id), no otro.
  if (-not $p.WaitForExit($Segundos * 1000)) {
    $hijo = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" | Where-Object { $_.Name -eq $exe.Name }
    foreach ($h in $hijo) { Stop-Process -Id $h.ProcessId -Force -Confirm:$false }
  }
  $p.WaitForExit(); "codigo $($p.ExitCode); registro $err"; exit 0
}
$p.WaitForExit()
if ($p.ExitCode -ne 0) { Avisar (Get-TextoCierre $p.ExitCode $err) }
