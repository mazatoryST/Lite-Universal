# Lite-AMD

![Lite-AMD](docs/lite-amd.png)

Motor para jugar en Windows tu propia copia del juego de Xbox Series. Lo hace Hyper30X a partir de
[VODKA](https://github.com/skuza-oss/vodka) 0.9.0-rc.4, de skuza, y sigue siendo software libre (GPL-3.0 o posterior).

[English summary](#english)

> [!IMPORTANT]
> - **No es el VODKA oficial** ni lo respaldan sus autores. El oficial está en [vodka.build](https://vodka.build/) y en
>   [skuza-oss/vodka](https://github.com/skuza-oss/vodka). Si algo falla con este motor, avisa aquí y no a ellos.
> - **Aquí no hay nada del juego**: ni archivos, ni partidas, ni enlaces. Necesitas tu propia copia.
> - No tiene relación con quienes hicieron o publican el juego, ni con Microsoft, ni con AMD. AMD es una marca de Advanced Micro Devices, Inc.
>   El nombre solo dice para qué tarjetas está pensado.

## Descargar y jugar

1. Baja `Lite-AMD-11.0.zip` de [Releases](../../releases/latest) y descomprímelo en una carpeta tuya, fuera de la del juego.
2. Abre `Jugar Lite-AMD.cmd`. La primera vez te pregunta dónde está tu copia del juego y si baja las piezas de Microsoft, AMD y SDL (124 MB, de
   sus páginas oficiales y comprobadas): no van en el zip porque son de ellos.
3. La primera carga prepara muchos shaders y puede tardar varios minutos.

Hace falta Windows 10 u 11, una tarjeta con 8 GB o más y un procesador con AVX2. Usa la misma carpeta de partidas que VODKA: guarda antes una
copia de la tuya. Todo lo demás está en el `LEEME.txt` del zip; su código, en [lanzador](lanzador).

## Qué le agrega a la base

**Texturas**
- Guarda lo que el juego lee de un disco lento y lo trae antes de que llegues a cada zona.
- Reconoce el disco de [OpenWinCache](https://github.com/openwincache/openwincache) y le pide pedazos de 64 KB, los que él guarda.
- Una barra arriba dice cuando está trayendo texturas.

**Fluidez**
- **F1** enciende y apaga la generación de cuadros (2x) en plena partida. **F2** pone 30 cuadros parejos con generación.
  Lo que necesita se prepara aparte, para que la tecla no pare la imagen.
- Los cuadros generados salen por una cola propia de la ventana, a pasos parejos.
- Los archivos del motor quedan en memoria: la imagen no espera a que Windows los traiga del disco.

**Estabilidad**
- La memoria del juego se pide a medida que se usa, no toda de una vez.
- Avisa cuando a Windows le queda poca memoria total, antes de que falte.
- Dos arreglos de congelones del propio juego (ver [Créditos](#créditos)).

**A la vista**
- Colores propios (morado) en el panel, el menú y las barras.
- F12 queda libre para un menú de mods: el motor carga los que pongas en su carpeta `mods`. Aquí no va ninguno.

## Qué está probado

**Probado**

- Se probó en una sola PC: Radeon RX 6950 XT, Ryzen 9 5950X, 32 GB de RAM, Windows 11, con el juego en un disco duro, a 1920x1080.
- Tres partidas cortas de 2 a 7 minutos por la ciudad, el 22 de diciembre de 2026: ningún cierre ni error.
- En la de 4 minutos de paseo: 45 cuadros por segundo de promedio, sin generación. Cinco tirones de 0,1 a 0,5 segundos en el primer minuto y ninguno en los tres siguientes.
- F1 y F2, encendidas y apagadas cuatro veces: ya no paran la imagen varios segundos. Lo más largo junto a una pulsación fue 0,3 segundos.
- F9, F10 y F12 se pulsaron sin que el juego fallara.

**Sin probar o por resolver**

- Una partida larga: la prueba de 25 minutos se cortó a los 2 por un reinicio de la PC. En las RX 6000 la base tiene un cuelgue de la tarjeta sin resolver: puede pasar aquí también.
- Las lecturas de 64 KB para OpenWinCache: pasan sus pruebas automáticas, pero no se midieron dentro del juego.
- Otras tarjetas, otras PC, Linux. En NVIDIA e Intel no se probó nada.
- La entrada al mundo todavía puede quedarse quieta unos segundos: casi 6 en una de las partidas.
- La descarga de las piezas en el primer arranque, completa y en una PC nueva.

Pruebas automáticas: 4271 pasan. Cuatro fallan según cómo se corran y pasan solas; una de ellas ya fallaba en la base.

## Teclas

| Tecla | Qué hace |
|---|---|
| F1 | Generación de cuadros, 2x |
| F2 | Modo fluido: 30 parejos con generación |
| F5 a F8 | A pie, cursor, primera persona, centrar cámara |
| F9 | Panel de rendimiento |
| F10 | Ajustes del motor |

F1 y F2 duran solo esa partida.

## Compilar

Hace falta Windows x64, Rust (la versión de `rust-toolchain.toml`), las herramientas de C++ de Microsoft y el SDK de Windows 10.0.26100.

```powershell
$env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
cargo build --release --locked -p larp --target x86_64-pc-windows-msvc
```

El motor queda en `target\x86_64-pc-windows-msvc\release\vodka.exe`; si lo mueves, lleva también la carpeta `shader-replace` que queda a su lado. Las
piezas que faltan (Direct3D 12, FSR, SDL3) se bajan con `scripts\get-runtimes.ps1`, como en la base. Lo demás está en
[docs/README-VODKA.md](docs/README-VODKA.md).

## Opciones propias

Se ponen como variables de entorno antes de abrir el motor. Las de la base siguen iguales.

| Variable | Qué hace |
|---|---|
| `LARP_KEPT_READS_DIR`, `LARP_KEPT_READS_GB` | Carpeta y tope en GB de las lecturas guardadas |
| `VODKA_KEPT_PARTS` | `1`: pedazos de 64 KB. `0`: bloques de 1 MB. Sin ponerla, decide según el disco |
| `VODKA_SETTINGS_FILE` | Nombre de otro archivo de ajustes, para no tocar el que usan otros motores |
| `VODKA_GENERATION_AHEAD` | `0`: la generación se prepara recién al apretar F1 o F2 |
| `VODKA_HOLD_FILES` | `0`: no deja los archivos del motor fijos en memoria |
| `VODKA_XMEM_ON_DEMAND` | `0`: pide toda la memoria del juego al empezar |
| `VODKA_VEHICLE_LOCK`, `VODKA_CONSTANT_ROOM` | `0`: deja esa parte del juego como viene, sin el arreglo de su congelón |
| `LARP_SHOW_QUEUE` | `1`: la ventana tiene siempre su cola propia. `0`: nunca |
| `LARP_LOG_HITCH_DETAIL` | `1`: anota qué hacía la PC en cada tirón largo |

## Créditos

Este motor existe por el trabajo de otros, que siguen siendo sus autores:

- **[VODKA](https://github.com/skuza-oss/vodka)**, de skuza y quienes colaboran con él, y antes **larp** y **[VIctory](https://github.com/Marvisak/VIctory)**
  (de Marvisak), de donde salió. Es casi todo lo que hay aquí: su historia está en los commits de este repositorio y su lista de créditos, en
  [docs/README-VODKA.md](docs/README-VODKA.md#license-and-credits).
- **[PengVIn](https://git.gtahub.st/joshdude/PengVIn)**, de joshdude (GPL-3.0 o posterior): encontró la causa de dos congelones del juego. El arreglo
  de los autos (`vehicle_update.rs`) es el suyo; el del espacio de los datos de los objetos (`constant_room.rs`) está hecho con lo que averiguó.
- **[larp-more-better](https://github.com/larp-more-better/larp-more-better)** (GPL-3.0 o posterior), hecho sobre larp-frontier de CuddlyBlanket:
  la idea de pedir la memoria a medida que se usa (`xmem.rs`).
- **hodenbaer** ([VODKA #1556](https://github.com/skuza-oss/vodka/pull/1556)): de su ritmo de los cuadros generados partió el nuestro.

Las partes de otros autores que trae la base conservan su licencia junto a su código.

Los cambios propios se hicieron con ayuda de IA (Claude Opus 5.6 con Claude Code) y se probaron en una sola PC.

## Licencia

[GPL-3.0 o posterior](LICENSE), la misma de la base. Puedes usarlo, cambiarlo y compartirlo con esa misma licencia.

---

## English

Lite-AMD is Hyper30X's own build of [VODKA](https://github.com/skuza-oss/vodka) 0.9.0-rc.4 (GPL-3.0-or-later), a compatibility layer that runs your own copy of
an Xbox Series title on Windows. **It is not the official VODKA and its authors do not endorse it**: report problems with this build here, not to them.
There are no game files, saves or links to them in this repository.

What it adds: reads kept from slow disks and brought ahead by place, in 64 KB parts behind OpenWinCache; frame generation on F1 and an even 30 with
generation on F2, made ready ahead so that the key does not stop the picture; a window queue of its own for generated frames; the engine's own files held in
memory; the title's memory committed as it is used; a notice when Windows runs short of memory; and two fixes for freezes of the title itself, found by
PengVIn. It was tested on one PC (Radeon RX 6000, Windows 11). See the credits above for whose work this is built on.
