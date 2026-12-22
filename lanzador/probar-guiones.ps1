# Prueba los guiones de Lite-AMD y Lite-NVIDIA sin abrir el juego ni cambiar nada de Windows. Sale con 1 si algo falla.
$ErrorActionPreference = 'Stop'
$aqui = $PSScriptRoot
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("lite-guiones-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force $tmp | Out-Null
$script:mal = 0; $script:bien = 0
function Igual([string]$que, $sale, $espero) {
  if ("$sale" -ceq "$espero") { $script:bien++ } else { $script:mal++; "MAL  ${que}: sale '$sale', esperaba '$espero'" }
}
function Verdad([string]$que, [bool]$ok) { if ($ok) { $script:bien++ } else { $script:mal++; "MAL  $que" } }
function Prueba([string]$nombre, [scriptblock]$que) {
  try { & $que } catch { $script:mal++; "MAL  ${nombre}: $($_.Exception.Message)" }
}
if (Test-Path (Join-Path $aqui 'piezas.ps1')) { . (Join-Path $aqui 'piezas.ps1') }

# --- OpenWinCache: se lee de su propio archivo
function ConfigOwc([string]$nombre, [int]$gb, $reglas, [string[]]$letras = @('D:')) {
  $f = Join-Path $tmp $nombre
  @{ cache_size_gb = $gb; target_drive_letters = $letras; rules = @($reglas) } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $f -Encoding UTF8
  $f
}
$clavada = @{ id = 1; kind = @{ PinFolder = 'd:\lecturas\' }; enabled = $true }
$apagada = @{ id = 2; kind = @{ PinFolder = 'D:\Lecturas' }; enabled = $false }
$otra = @{ id = 3; kind = @{ ExcludeFolder = 'D:\Lecturas' }; enabled = $true }
# Así las guarda la 0.7.1 (visto en su config.json el 22-12): la regla sola, sin número ni estado.
$real = @{ PinFolder = 'D:\Lecturas' }; $realOtra = @{ ExcludeFolder = 'D:\Lecturas' }
Prueba 'sin OpenWinCache' {
  $o = Get-OpenWinCache (Join-Path $tmp 'no-existe.json')
  Igual 'sin archivo no esta' $o.esta $false
  Igual 'sin archivo no hay GB' $o.gb 0
}
Prueba 'con OpenWinCache' {
  $o = Get-OpenWinCache (ConfigOwc 'sin-reglas.json' 32 @())
  Igual 'esta' $o.esta $true; Igual 'GB' $o.gb 32
  Igual 'cuida D:' (Test-CuidaDisco $o 'D:\Lecturas') $true
  Igual 'no cuida C:' (Test-CuidaDisco $o 'C:\algo') $false
  Igual 'sin reglas no esta clavada' (Test-Clavada $o 'D:\Lecturas') $false
  Igual 'clavada, con otras mayusculas y barra al final' (Test-Clavada (Get-OpenWinCache (ConfigOwc 'c.json' 32 @($clavada))) 'D:\Lecturas') $true
  Igual 'una regla apagada no cuenta' (Test-Clavada (Get-OpenWinCache (ConfigOwc 'a.json' 32 @($apagada))) 'D:\Lecturas') $false
  Igual 'excluir no es clavar' (Test-Clavada (Get-OpenWinCache (ConfigOwc 'o.json' 32 @($otra))) 'D:\Lecturas') $false
  Igual 'clavada, como la guarda la 0.7.1' (Test-Clavada (Get-OpenWinCache (ConfigOwc 'r.json' 32 @($real))) 'D:\Lecturas') $true
  Igual 'excluir tampoco, como la guarda la 0.7.1' (Test-Clavada (Get-OpenWinCache (ConfigOwc 'ro.json' 32 @($realOtra))) 'D:\Lecturas') $false
}
Prueba 'las reglas que lista su programa' {
  $l = '#1: Extension("tmp") (enabled=true)', '#4: PinFolder("D:\\Lecturas") (enabled=true)', '#5: PinFolder("D:\\Otra (x)") (enabled=false)', '#6: ExcludeFolder("D:\\Lecturas") (enabled=true)', 'No rules'
  $r = @(Read-ReglasOwc $l)
  Igual 'solo las carpetas fijadas y prendidas' $r.Count 1
  Igual 'con su numero' $r[0].id 4; Igual 'y su carpeta' $r[0].carpeta 'D:\Lecturas'
  Igual 'ninguna' @(Read-ReglasOwc @()).Count 0
}
Prueba 'archivo roto' {
  $f = Join-Path $tmp 'roto.json'; 'no es json {' | Set-Content -LiteralPath $f
  Igual 'un archivo roto es como no tenerlo' (Get-OpenWinCache $f).esta $false
}

# --- Tope de las lecturas guardadas
Prueba 'tope' {
  Igual 'cache de 32 GB' (Get-TopeLecturas 32) 21
  Igual 'cache de 64 GB no pasa de 40' (Get-TopeLecturas 64) 40
  Igual 'cache de 16 GB' (Get-TopeLecturas 16) 10
  Igual 'sin OpenWinCache' (Get-TopeLecturas 0) 40
}

# --- Memoria total
Prueba 'memoria' {
  Igual 'crece hasta el maximo del archivo' (Get-MaximoMemoria 35.9 4 16 30) 47.9
  Igual 'no crece mas que lo libre del disco (menos 1 GB)' (Get-MaximoMemoria 35.9 4 16 6) 40.9
  Igual 'archivo ya en su maximo' (Get-MaximoMemoria 47.9 16 16 30) 47.9
  Igual 'disco lleno' (Get-MaximoMemoria 35.9 4 16 0.5) 35.9
  Igual 'alcanza' (Get-FaltaMemoria 47.9 17) 0
  Igual 'falta' (Get-FaltaMemoria 47.9 25) 3.1
  Igual 'gigas con coma' (Format-Gb 3.14) '3,1 GB'
  $m = Get-Memoria
  Verdad 'la memoria de esta PC se puede leer' ($m.limite -gt 1 -and $m.enUso -gt 0.5 -and $m.enUso -le $m.limite -and $m.maximo -ge $m.limite -and $m.ram -gt 1)
}
Prueba 'texto de memoria' {
  $t = Get-TextoMemoria 3.1 @(@{ nombre = 'uno'; gb = 2.5 }, @{ nombre = 'dos'; gb = 1.0 })
  Verdad 'dice memoria total' ($t -match 'memoria total'); Verdad 'dice cuanto' ($t -match '3,1 GB')
  Verdad 'nombra los programas' ($t -match 'uno \(2,5 GB\)' -and $t -match 'dos \(1,0 GB\)')
  Verdad 'aclara que no es el espacio del disco' ($t -match 'no es el espacio libre')
  $p = @(Get-ProgramasGrandes 3); Verdad 'los mas grandes, de mayor a menor' ($p.Count -eq 3 -and $p[0].gb -ge $p[1].gb -and $p[1].gb -ge $p[2].gb)
}

Prueba 'falta reiniciar para que valga el archivo de apoyo' {
  function Archivo([bool]$auto, [int]$pedido, [int]$ahora) { [pscustomobject]@{ automatica = $auto; inicialMb = $pedido; actualMb = $ahora } }
  Igual 'pedido 12 GB y sigue en 4' (Test-FaltaReiniciar (Archivo $false 12288 4096)) $true
  Igual 'ya vale' (Test-FaltaReiniciar (Archivo $false 12288 12288)) $false
  Igual 'ya crecio mas de lo pedido' (Test-FaltaReiniciar (Archivo $false 12288 14000)) $false
  Igual 'lo maneja Windows' (Test-FaltaReiniciar (Archivo $true 12288 4096)) $false
  $t = Get-TextoMemoria 3.1 @(@{ nombre = 'uno'; gb = 2.5 }) $true
  Verdad 'el aviso pide reiniciar y dice por que' ($t -match 'Reinicia la PC' -and $t -match '"Preparar PC"')
  Verdad 'sin nada pendiente no lo pide' ((Get-TextoMemoria 3.1 @(@{ nombre = 'uno'; gb = 2.5 })) -notmatch 'Reinicia')
  Verdad 'el arranque lo mira' ([IO.File]::ReadAllText((Join-Path $aqui 'jugar.ps1')) -match 'Get-TextoMemoria \$falta \(Get-ProgramasGrandes\) \(Test-FaltaReiniciar \(Get-Paginacion\)\)')
}

# --- Ajustes propios
Prueba 'ajustes propios' {
  $de = Join-Path $tmp 'settings.ini'; $a = Join-Path $tmp 'ajustes-lite-amd.ini'; $amd = Get-Escalado @('AMD Radeon RX 6950 XT') 'amd'
  $texto = "[picture]`ndisplay_mode = windowed`nupscaler = xess`nupscaler_mode = ultra quality`nframe_generation = 4x`nframe_generator = fsr`ntexture_detail = full`n`n[untested]`nalgo = 1`n"
  [IO.File]::WriteAllText($de, $texto)
  Igual 'los crea' (New-AjustesPropios $de $a $amd) $true
  $espero = "[picture]`ndisplay_mode = borderless`nupscaler = fsr`nupscaler_mode = ultra quality`nframe_generation = off`nframe_generator = fsr`ntexture_detail = full`n`n[untested]`nalgo = 1`n"
  Igual 'cambia solo tres' ([IO.File]::ReadAllText($a)) $espero
  Igual 'el compartido queda igual' ([IO.File]::ReadAllText($de)) $texto
  [IO.File]::WriteAllText($a, 'mio')
  Igual 'si ya estan no los toca' (New-AjustesPropios $de $a) $false
  Igual 'y siguen como estaban' ([IO.File]::ReadAllText($a)) 'mio'
}
Prueba 'ajustes propios sin compartidos' {
  $a = Join-Path $tmp 'nuevos.ini'
  Igual 'los crea igual' (New-AjustesPropios (Join-Path $tmp 'no-hay.ini') $a) $true
  $t = [IO.File]::ReadAllText($a)
  Verdad 'pantalla completa, fsr y sin generacion' ($t -match 'display_mode = borderless' -and $t -match 'upscaler = fsr' -and $t -match 'frame_generation = off')
}
Prueba 'ajustes propios agregan lo que falta' {
  $de = Join-Path $tmp 'corto.ini'; $a = Join-Path $tmp 'corto-propio.ini'
  [IO.File]::WriteAllText($de, "[picture]`r`nupscaler = dlss`r`n")
  [void](New-AjustesPropios $de $a); $t = [IO.File]::ReadAllText($a)
  Verdad 'agrega pantalla completa y generacion apagada' ($t -match 'display_mode = borderless' -and $t -match 'frame_generation = off')
  Verdad 'dlss no sirve en AMD: fsr' ($t -match 'upscaler = fsr' -and $t -notmatch 'dlss')
}
Prueba 'ajustes propios en NVIDIA' {
  $de = Join-Path $tmp 'nv.ini'; [IO.File]::WriteAllText($de, "[picture]`nupscaler = fsr`nframe_generator = fsr`n")
  $a = Join-Path $tmp 'nv-50.ini'; [void](New-AjustesPropios $de $a (Get-Escalado @('NVIDIA GeForce RTX 5070') 'nvidia')); $t = [IO.File]::ReadAllText($a)
  Verdad 'RTX 50: DLSS para las dos cosas' ($t -match '(?m)^upscaler = dlss$' -and $t -match '(?m)^frame_generator = dlss$')
  $a = Join-Path $tmp 'nv-30.ini'; [void](New-AjustesPropios $de $a (Get-Escalado @('NVIDIA GeForce RTX 3060') 'nvidia')); $t = [IO.File]::ReadAllText($a)
  Verdad 'RTX 30: DLSS y los cuadros con FSR' ($t -match '(?m)^upscaler = dlss$' -and $t -match '(?m)^frame_generator = fsr$')
  [IO.File]::WriteAllText($de, "[picture]`nupscaler = off`n"); $a = Join-Path $tmp 'nv-off.ini'
  [void](New-AjustesPropios $de $a (Get-Escalado @('NVIDIA GeForce RTX 5070') 'nvidia'))
  Verdad 'quien no agranda la imagen sigue asi' ([IO.File]::ReadAllText($a) -match '(?m)^upscaler = off$')
}
# --- La tarjeta
Prueba 'la tarjeta y lo que puede' {
  $casos = @{ 'NVIDIA GeForce RTX 4060 Laptop GPU' = 'dlss/dlss'; 'NVIDIA GeForce RTX 5090' = 'dlss/dlss'; 'NVIDIA GeForce RTX 4070 Ti SUPER' = 'dlss/dlss'
    'NVIDIA GeForce RTX 2060' = 'dlss/fsr'; 'NVIDIA GeForce RTX 3080 Ti' = 'dlss/fsr'; 'Quadro RTX 4000' = 'dlss/fsr'; 'NVIDIA RTX 4000 Ada Generation' = 'dlss/dlss'
    'NVIDIA RTX PRO 6000 Blackwell' = 'dlss/dlss'; 'NVIDIA GeForce GTX 1080 Ti' = 'fsr/fsr' }
  foreach ($k in $casos.Keys) { $e = Get-Escalado @('Intel(R) UHD Graphics', $k) 'nvidia'; Igual $k "$($e.imagen)/$($e.cuadros)" $casos[$k] }
  $e = Get-Escalado @('NVIDIA GeForce RTX 5090') 'amd'; Igual 'la edicion de AMD siempre FSR' "$($e.imagen)/$($e.cuadros)" 'fsr/fsr'
  Igual 'AMD en AMD' (Test-Tarjeta @('AMD Radeon RX 6950 XT') 'amd') $true; Igual 'NVIDIA en AMD' (Test-Tarjeta @('NVIDIA GeForce RTX 3060') 'amd') $false
  Igual 'NVIDIA en NVIDIA' (Test-Tarjeta @('Intel(R) UHD Graphics', 'NVIDIA GeForce RTX 3060') 'nvidia') $true; Igual 'AMD en NVIDIA' (Test-Tarjeta @('AMD Radeon RX 6950 XT') 'nvidia') $false
  Igual 'sin tarjeta reconocida' (Test-Tarjeta @() 'amd') $false
  $t = Get-TextoTarjeta @('NVIDIA GeForce RTX 3060') 'amd'; Verdad 'dice cual tiene y cual le sirve' ($t -match 'RTX 3060' -and $t -match 'Lite-NVIDIA')
  Verdad 'y al reves' ((Get-TextoTarjeta @('AMD Radeon RX 580') 'nvidia') -match 'Lite-AMD')
  Verdad 'la de esta PC se puede leer' (@(Get-Tarjetas).Count -ge 1)
}
# --- La partida de antes se copia una vez y no se toca
Prueba 'la partida de antes' {
  $r = Join-Path $tmp 'otro-motor'; $v = Join-Path $r '7952987A'; $n = Join-Path $tmp 'Lite-Universal\partidas\7952987A'
  Igual 'sin nada, nada' (Find-PartidaDeAntes '7952987A' @($r)) ''; Igual 'y no copia' (Copy-Partida '' $n) $false
  New-Item -ItemType Directory -Force (Join-Path $v 'saves\uno'), (Join-Path $v 'saves-backup-1'), (Join-Path $v 'temp') | Out-Null
  [IO.File]::WriteAllText((Join-Path $v 'saves\uno\partida'), 'cien por ciento'); [IO.File]::WriteAllText((Join-Path $v 'settings.ini'), '[picture]'); [IO.File]::WriteAllText((Join-Path $v 'crashes.log'), 'x')
  Igual 'la encuentra' (Find-PartidaDeAntes '7952987A' @((Join-Path $tmp 'no-hay'), $r)) $v
  Igual 'la copia' (Copy-Partida $v $n) $true
  Igual 'entera' ([IO.File]::ReadAllText((Join-Path $n 'saves\uno\partida'))) 'cien por ciento'
  Igual 'con sus ajustes' (Test-Path (Join-Path $n 'settings.ini')) $true
  Igual 'sin las copias viejas' (@(Get-ChildItem $n -Name | Sort-Object) -join ',') 'saves,settings.ini'
  Igual 'no queda nada a medias' (Test-Path "$n.copiando") $false
  Igual 'la de antes sigue entera' (@(Get-ChildItem $v -Name | Sort-Object) -join ',') 'crashes.log,saves,saves-backup-1,settings.ini,temp'
  [IO.File]::WriteAllText((Join-Path $n 'saves\uno\partida'), 'mas adelante')
  Igual 'la segunda vez no copia' (Copy-Partida $v $n) $false; Igual 'y no pisa lo jugado' ([IO.File]::ReadAllText((Join-Path $n 'saves\uno\partida'))) 'mas adelante'
  $c = Join-Path $tmp 'cortada\7952987A'; New-Item -ItemType Directory -Force "$c.copiando\saves" | Out-Null; [IO.File]::WriteAllText("$c.copiando\sobra", 'x')
  Igual 'una copia cortada se hace de nuevo' (Copy-Partida $v $c) $true; Igual 'sin restos' (Test-Path (Join-Path $c 'sobra')) $false
}

# --- Que haria "Preparar PC"
function Plan($o, $extra) {
  $d = @{ owc = $o; carpeta = 'D:\Lecturas'; lecturasGb = 17; automatica = $false; inicialMb = 4096; maximoMb = 16384; actualMb = 4096; libreGb = 29.7 }
  if ($extra) { foreach ($k in $extra.Keys) { $d[$k] = $extra[$k] } }
  Get-PlanPC @d
}
Prueba 'plan' {
  $sin = Get-OpenWinCache (ConfigOwc 'p1.json' 32 @()); $con = Get-OpenWinCache (ConfigOwc 'p2.json' 32 @($clavada)); $no = Get-OpenWinCache (Join-Path $tmp 'nada.json')
  $p = Plan $sin
  Igual 'todo por hacer' (($p.pasos | ForEach-Object { $_.que }) -join ',') 'clavar,precargar,paginacion'
  $pg = $p.pasos | Where-Object { $_.que -eq 'paginacion' }; Igual 'archivo de apoyo 12 a 16 GB' "$($pg.inicialMb)/$($pg.maximoMb)" '12288/16384'
  Igual 'ya clavada: no repite la regla' ((Plan $con).pasos.que -join ',') 'paginacion'
  Verdad 'dice cuanto tarda la copia (17 GB, medido: 25 MB por segundo) y que se puede usar la PC' (($p.pasos | Where-Object { $_.que -eq 'precargar' }).texto -match 'unos 12 minutos; puedes seguir usando la PC')
  Verdad 'nunca dice 0 minutos' (((Plan $sin @{ lecturasGb = 0.2 }).pasos | Where-Object { $_.que -eq 'precargar' }).texto -match '1 minuto;')
  Igual 'ya hecho todo: nada' @((Plan $con @{ inicialMb = 12288; actualMb = 12288 }).pasos).Count 0
  Igual 'con 13 GB libres no toca el archivo de apoyo' (((Plan $sin @{ libreGb = 13 }).pasos | ForEach-Object { $_.que }) -join ',') 'clavar,precargar'
  Verdad 'y dice por que' (((Plan $sin @{ libreGb = 13 }).notas -join ' ') -match 'poco espacio')
  Igual 'justo 12 GB de sobra: si' (((Plan $con @{ libreGb = 20 }).pasos | ForEach-Object { $_.que }) -join ',') 'paginacion'
  Igual 'lo maneja Windows: no se toca' @((Plan $con @{ automatica = $true }).pasos).Count 0
  Igual 'sin OpenWinCache' (((Plan $no).pasos | ForEach-Object { $_.que }) -join ',') 'paginacion'
  Igual 'un maximo mas grande se respeta' ((Plan $con @{ maximoMb = 32768 }).pasos | Where-Object { $_.que -eq 'paginacion' }).maximoMb 32768
  $chica = Get-OpenWinCache (ConfigOwc 'p3.json' 8 @())
  Igual 'si las lecturas no entran en la cache no las clava' (((Plan $chica).pasos | ForEach-Object { $_.que }) -join ',') 'paginacion'
}

# --- Un clic en la ventana no la deja en pausa
Prueba 'un clic no pausa la ventana' {
  $sale = Join-Path $tmp 'modo.txt'
  $g = Join-Path $tmp 'modo.ps1'
  [IO.File]::WriteAllText($g, (". '{0}'`r`n" -f (Join-Path $aqui 'piezas.ps1')) + "`$antes = Set-ModoConsola 0x1E7`r`n`$r = Quitar-PausaPorClic`r`n[IO.File]::WriteAllText('$sale', ('{0} {1}' -f `$r, (Get-ModoConsola)))`r`n", (New-Object Text.UTF8Encoding $true))
  $p = Start-Process powershell.exe -ArgumentList ('-NoProfile -ExecutionPolicy Bypass -File "{0}"' -f $g) -WindowStyle Hidden -PassThru; [void]$p.WaitForExit(20000)
  $dice, $modo = [IO.File]::ReadAllText($sale) -split ' '
  Igual 'dice que lo quito' $dice 'True'
  Igual 'sin la pausa por clic (0x40)' ([int]$modo -band 0x40) 0
  Igual 'lo demas queda' ([int]$modo -band 0x1A7) 0x1A7
  Verdad 'la usa Preparar PC' ([IO.File]::ReadAllText((Join-Path $aqui 'preparar-pc.ps1')) -match '(?m)^\[void\]\(Quitar-PausaPorClic\)')
}

# --- Los dos guiones enteros, sin abrir ni cambiar nada
$paq = Join-Path $tmp 'Lite-Prueba'; $mot = Join-Path $paq 'motor'; $jue = Join-Path $tmp 'juego'; $dat = Join-Path $tmp 'datos'
New-Item -ItemType Directory -Force $mot, $jue, (Join-Path $dat '7952987A') | Out-Null
foreach ($f in 'piezas.ps1', 'jugar.ps1', 'preparar-pc.ps1') { $o = Join-Path $aqui $f; if (Test-Path $o) { Copy-Item $o $mot } }
Set-Content -LiteralPath (Join-Path $mot 'lite.exe') 'no es un programa'; Set-Content -LiteralPath (Join-Path $jue 'game_scarlett_master.exe') 'no es un juego'
[IO.File]::WriteAllText((Join-Path $dat '7952987A\settings.ini'), "[picture]`ndisplay_mode = windowed`nframe_generation = 2x`n")
function Arranque([string]$owc, [string]$tarjeta = 'amd') {
  [IO.File]::WriteAllText((Join-Path $mot 'arranque.ini'), "juego=$jue`r`ndatos=$dat`r`ncache=$tmp\cache`r`nconsola=series-s`r`nresolucion=1920x1080`r`ntrabajadores=8`r`nlecturas=D:\Lecturas`r`ntitulo=7952987A`r`ntarjeta=$tarjeta`r`najustes=ajustes-lite-$tarjeta.ini`r`nopenwincache=$owc`r`n")
}
function Correr([string]$guion, [string[]]$con) {
  $s = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $mot $guion) @con 2>&1 | ForEach-Object { "$_" }
  @{ codigo = $LASTEXITCODE; texto = ($s -join "`n") }
}
Prueba 'jugar.ps1 -Comprobar' {
  Arranque (Join-Path $tmp 'p1.json')
  $env:LARP_KEPT_READS_GB = '99'; $env:LARP_FRAME_GENERATION = '4x'; $env:LARP_UPSCALER = 'dlss'; $env:VODKA_COSA = 'x'
  try { $r = Correr 'jugar.ps1' @('-Comprobar') } finally { Remove-Item env:LARP_KEPT_READS_GB, env:LARP_FRAME_GENERATION, env:LARP_UPSCALER, env:VODKA_COSA }
  Igual 'sale bien' $r.codigo 0
  foreach ($l in 'LARP_KEPT_READS_GB=21', 'LARP_KEPT_READS_DIR=D:\Lecturas', 'LARP_DSTORAGE_CACHE_GB=12', 'LARP_DSTORAGE_ZLIB_CAP_MB=3072',
    'LARP_KEEP_MIN_FREE_MB=8192', 'LARP_SHOW_QUEUE=1', 'LARP_RESOLUTION=1920x1080', 'LARP_AMD_GLASS_PREPASS=0', 'VODKA_SETTINGS_FILE=ajustes-lite-amd.ini', 'LITE_EDITION=amd', 'LARP_LOG_HITCH_DETAIL=1') {
    Verdad "pone $l" ($r.texto -split "`n" -contains $l)
  }
  Verdad 'no deja pasar variables que traban las teclas' ($r.texto -notmatch 'LARP_FRAME_GENERATION=' -and $r.texto -notmatch 'LARP_UPSCALER=')
  $opciones = Join-Path $aqui '..\crates\larp-game\src\settings.rs'
  if (Test-Path -LiteralPath $opciones) {
    $guion = [IO.File]::ReadAllText((Join-Path $aqui 'jugar.ps1'))
    $faltan = @([regex]::Matches([IO.File]::ReadAllText($opciones), 'env: Some\("(LARP_[A-Z0-9_]+)"\)') | ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique | Where-Object { -not $guion.Contains("'$_'") })
    Igual 'limpia todas las opciones del menu del motor' ($faltan -join ' ') ''
  }
  Verdad 'no fuerza las lecturas: el motor reconoce el disco solo' ($r.texto -notmatch '(?m)^LARP_KEPT_READS=')
  Verdad 'comprobar no crea los ajustes' (-not (Test-Path (Join-Path $dat '7952987A\ajustes-lite-amd.ini')))
  Arranque (Join-Path $tmp 'nada.json'); $r = Correr 'jugar.ps1' @('-Comprobar')
  Verdad 'sin OpenWinCache el tope es 40' ($r.texto -split "`n" -contains 'LARP_KEPT_READS_GB=40')
  Verdad 'abre lite.exe' ($r.texto -match '(?m)^motor: .*\\lite\.exe$')
  Arranque (Join-Path $tmp 'nada.json') 'nvidia'; $r = Correr 'jugar.ps1' @('-Comprobar')
  foreach ($l in 'LITE_EDITION=nvidia', 'VODKA_SETTINGS_FILE=ajustes-lite-nvidia.ini', "LARP_STREAMLINE_DIR=$mot\streamline", "LARP_DLSS_PATH=$mot\dlss") { Verdad "nvidia: $l" ($r.texto -split "`n" -contains $l) }
}
Prueba 'preparar-pc.ps1 -Simular' {
  Arranque (Join-Path $tmp 'p1.json'); $antes = [IO.File]::ReadAllText((Join-Path $tmp 'p1.json'))
  $r = Correr 'preparar-pc.ps1' @('-Simular'); Igual 'simular sale bien' $r.codigo 0
  Verdad 'dice que es una simulacion' ($r.texto -match 'no se cambi'); Verdad 'nombra la carpeta' ($r.texto -match 'Lecturas')
  Igual 'no toca el archivo de OpenWinCache' ([IO.File]::ReadAllText((Join-Path $tmp 'p1.json'))) $antes
  Verdad 'no guarda nada' (-not (Test-Path (Join-Path $paq 'tu-configuracion\antes-de-preparar.json')))
  Arranque (Join-Path $tmp 'p2.json'); $r = Correr 'preparar-pc.ps1' @('-Simular')
  Verdad 'ya clavada: lo dice y no lo repite' ($r.texto -match 'ya est.n fijadas')
}
# --- Las piezas de otros fabricantes no van en el zip: se bajan de sus paginas
Prueba 'piezas que faltan' {
  $m = Join-Path $tmp 'piezas'; New-Item -ItemType Directory -Force (Join-Path $m 'D3D12'), (Join-Path $m 'fsr') | Out-Null
  $amd = Get-Escalado @() 'amd'; $rtx30 = Get-Escalado @('NVIDIA GeForce RTX 3060') 'nvidia'; $rtx50 = Get-Escalado @('NVIDIA GeForce RTX 5070') 'nvidia'
  Igual 'sin nada, faltan las tres' ((Get-PiezasFaltan $m $amd) -join ',') 'D3D12,FSR,SDL3'
  Igual 'RTX 30: ademas DLSS' ((Get-PiezasFaltan $m $rtx30) -join ',') 'D3D12,DLSS,FSR,SDL3'
  Igual 'RTX 50: ademas la generacion de NVIDIA' ((Get-PiezasFaltan $m $rtx50) -join ',') 'D3D12,DLSS,Streamline,FSR,SDL3'
  Set-Content (Join-Path $m 'D3D12\D3D12Core.dll') 'x'; Set-Content (Join-Path $m 'SDL3.dll') 'x'
  foreach ($f in 'loader', 'upscaler') { Set-Content (Join-Path $m "fsr\amd_fidelityfx_${f}_dx12.dll") 'x' }
  Igual 'con una de AMD a medias, falta esa' ((Get-PiezasFaltan $m $amd) -join ',') 'FSR'
  Set-Content (Join-Path $m 'fsr\amd_fidelityfx_framegeneration_dx12.dll') 'x'
  Igual 'con todas, nada' @(Get-PiezasFaltan $m $amd).Count 0
  $t = Get-TextoPiezas @('D3D12', 'FSR', 'SDL3')
  Verdad 'dice de quien son y cuanto pesan' ($t -match 'Microsoft' -and $t -match 'AMD' -and $t -match 'SDL' -and $t -match '124 MB')
  $t = Get-TextoPiezas @('D3D12', 'DLSS', 'Streamline', 'FSR', 'SDL3'); Verdad 'NVIDIA: dice cuanto pesa todo' ($t -match 'DLSS \(NVIDIA\)' -and $t -match '459 MB')
  $baja = Join-Path $aqui '..\scripts\get-runtimes.ps1'
  if (Test-Path -LiteralPath $baja) { foreach ($k in Get-PiezasFaltan (Join-Path $tmp 'vacio') $rtx50) { Verdad "quien baja conoce $k" ([IO.File]::ReadAllText($baja) -match "(?m)^    $k = @\{") } }
  Verdad 'el arranque pregunta antes de bajar' ([IO.File]::ReadAllText((Join-Path $aqui 'jugar.ps1')) -match 'Preguntar \(Get-TextoPiezas \$faltan\)')
}
# --- La primera vez se elige el juego
Prueba 'elegir el juego' {
  $f = Join-Path $tmp 'elegir.ini'; Copy-Item (Join-Path $aqui 'arranque-amd.ini') $f
  Igual 'viene sin juego' (Read-Arranque $f).juego ''; Igual 'sin juego no hay nada que hallar' (Find-Juego '') ''
  Set-Juego $f 'E:\Mis juegos\Copia\'; $a = Read-Arranque $f
  Igual 'guarda la carpeta' $a.juego 'E:\Mis juegos\Copia'; Igual 'lecturas en ese disco' $a.lecturas 'E:\Lite-lecturas'; Igual 'lo demas queda' $a.titulo '7952987A'
  Set-Juego $f 'F:\Otra'; $a = Read-Arranque $f
  Igual 'cambia el juego' $a.juego 'F:\Otra'; Igual 'y no mueve las lecturas ya puestas' $a.lecturas 'E:\Lite-lecturas'
  Igual 'lo halla ahi' (Find-Juego $jue) $jue; Igual 'o una carpeta mas adentro' (Find-Juego $tmp) $jue
  Igual 'y si no esta, nada' (Find-Juego $dat) ''
}
Prueba 'archivos' {
  $b = [IO.File]::ReadAllBytes((Join-Path $aqui 'jugar.ps1')); Verdad 'jugar.ps1 es ASCII' (-not ($b | Where-Object { $_ -gt 127 }))
  foreach ($f in 'piezas.ps1', 'preparar-pc.ps1') { $b = [IO.File]::ReadAllBytes((Join-Path $aqui $f)); Verdad "$f lleva marca UTF-8" ($b[0] -eq 0xEF -and $b[1] -eq 0xBB -and $b[2] -eq 0xBF) }
  foreach ($f in 'jugar.ps1', 'piezas.ps1', 'preparar-pc.ps1', 'Preparar PC.cmd', 'Jugar Lite-AMD.cmd', 'Jugar Lite-NVIDIA.cmd', 'arranque-amd.ini', 'arranque-nvidia.ini') { Verdad "$f no nombra otros motores" (([IO.File]::ReadAllText((Join-Path $aqui $f)) -creplace 'VODKA_|''vodka''|LARP\|VODKA\|VKD3D|app\.skuza\.vodka', '') -notmatch '(?i)vodka') }
}
Remove-Item -LiteralPath $tmp -Recurse -Force
"$script:bien bien, $script:mal mal"
if ($script:mal) { exit 1 }
