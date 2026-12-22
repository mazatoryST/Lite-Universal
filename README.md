# Lite-Universal

Un motor para jugar en Windows tu propia copia del juego de Xbox Series, en dos ediciones: una para cada marca de tarjeta.
Cada una se descarga y se juega sola, sin instalar nada más.

| | |
|:---:|:---:|
| ![Lite-AMD](docs/lite-amd.png) | ![Lite-NVIDIA](docs/lite-nvidia.png) |
| **Lite-AMD** · Radeon RX 6000 o más nueva · FSR | **Lite-NVIDIA** · GeForce RTX · DLSS · *de prueba* |
| [Descargar](../../releases/latest) `Lite-AMD-12.0.zip` | [Descargar](../../releases/latest) `Lite-NVIDIA-12.0.zip` |

[English summary](#english)

> [!IMPORTANT]
> - **Aquí no hay nada del juego**: ni archivos, ni partidas, ni enlaces. Necesitas tu propia copia.
> - **Lite-NVIDIA es de prueba**: se armó sin una tarjeta GeForce a mano y todavía nadie la probó dentro del juego.
> - No tiene relación con AMD, con NVIDIA, con Microsoft ni con quienes hicieron o publican el juego. AMD y Radeon son marcas de Advanced Micro
>   Devices, Inc.; NVIDIA, GeForce y DLSS, de NVIDIA Corporation. Se nombran solo para decir con qué tarjetas anda cada edición.
> - Es un proyecto aparte hecho sobre software libre de otros, que no lo respaldan: [créditos](CREDITS.md). Si algo falla, avisa aquí.

## Jugar

1. Baja el zip de tu tarjeta de [Releases](../../releases/latest) y descomprímelo en una carpeta tuya, fuera de la del juego.
2. Abre `Jugar Lite-AMD.cmd` o `Jugar Lite-NVIDIA.cmd`. La primera vez te pregunta dónde está tu copia del juego y si baja las piezas de Microsoft,
   AMD, NVIDIA y SDL que hagan falta, de sus páginas oficiales y comprobadas: no van en el zip porque son de ellos.
3. La primera carga prepara muchos shaders y puede tardar varios minutos. Las siguientes, mucho menos.

Hace falta Windows 10 u 11, una tarjeta con 8 GB o más y un procesador con AVX2. Si ya jugabas con el motor del que salió este, la primera vez copia
tu partida; la original no se toca. Todo lo demás está en el `LEEME.txt` del zip.

## Qué trae

**Texturas**
- Guarda lo que el juego lee de un disco lento y lo trae antes de que llegues a cada zona. Una barra arriba dice cuando está trayendo.

**Fluidez**
- **F1** enciende y apaga la generación de cuadros (2x) en plena partida. **F2** pone 30 cuadros parejos con generación. Lo que necesita se prepara
  aparte, para que la tecla no pare la imagen.
- Los cuadros generados salen por una cola propia de la ventana, a pasos parejos.
- Los archivos del motor quedan en memoria: la imagen no espera a que Windows los traiga del disco.

**Estabilidad**
- La memoria del juego se pide a medida que se usa, y avisa cuando a Windows le queda poca.
- Dos arreglos de congelones del propio juego.
- Una lectura que falla ya no se lleva a las demás.

**A la vista**
- Rojo en Lite-AMD, verde en Lite-NVIDIA. F12 queda libre para un menú de mods en la carpeta `mods`. Aquí no va ninguno.

## Qué está probado

**Lite-AMD, probado**

- Se probó en una sola PC: Radeon RX 6950 XT, Ryzen 9 5950X, 32 GB de RAM, Windows 11, con el juego en un disco duro, a 1920x1080 (agrandado desde 1280x720 con FSR).
- Una partida jugada el 22 de diciembre de 2026: los datos son de sus primeros 4 minutos en el mundo, sin cierres ni errores.
- Casi toda con F2 (30 cuadros parejos): la mediana fue de 30. F1 y F2 se pulsaron en plena partida; el tirón más largo junto a una pulsación fue de 0,14 segundos.
- Copiar la partida anterior a la carpeta nueva: funcionó.

**Sin probar o por resolver**

- **Lite-NVIDIA entera**: nadie la abrió todavía con una GeForce.
- Congelones: en esos 4 minutos la imagen se paró una vez casi 6 segundos y otra 1,7, además de 1,3 al entrar al mundo. Siguió sola. Todavía no se sabe la causa.
- Una partida larga con esta versión, y su comparación con la 11.0. En las RX 6000 la base tiene un cuelgue de la tarjeta sin resolver: puede pasar aquí también.
- Otras tarjetas y otras PC. La descarga de las piezas en el primer arranque, completa y en una PC nueva.
- Las pruebas automáticas no se repitieron enteras con el código final. En la vuelta anterior, con una pieza más que después se quitó, pasaron 4326 y falló 1 que depende del orden y pasa sola.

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

El motor queda en `target\x86_64-pc-windows-msvc\release\lite.exe`; si lo mueves, lleva también la carpeta `shader-replace` que queda a su lado. Es
el mismo para las dos ediciones: `LITE_EDITION=amd` o `nvidia` elige el nombre y el color. Las piezas que faltan se bajan con
`scripts\get-runtimes.ps1`. El lanzador y sus pruebas están en [lanzador](lanzador).

## Opciones propias

Se ponen como variables de entorno antes de abrir el motor.

| Variable | Qué hace |
|---|---|
| `LARP_KEPT_READS_DIR`, `LARP_KEPT_READS_GB` | Carpeta y tope en GB de las lecturas guardadas |
| `VODKA_KEPT_PARTS` | `1`: pedazos de 64 KB. `0`: bloques de 1 MB. Sin ponerla, decide según el disco |
| `VODKA_SETTINGS_FILE` | Nombre de otro archivo de ajustes |
| `VODKA_GENERATION_AHEAD` | `0`: la generación se prepara recién al apretar F1 o F2 |
| `VODKA_HOLD_FILES` | `0`: no deja los archivos del motor fijos en memoria |
| `VODKA_XMEM_ON_DEMAND` | `0`: pide toda la memoria del juego al empezar |
| `VODKA_VEHICLE_LOCK`, `VODKA_CONSTANT_ROOM` | `0`: deja esa parte del juego como viene, sin el arreglo de su congelón |
| `LARP_SHOW_QUEUE` | `1`: la ventana tiene siempre su cola propia. `0`: nunca |

## Créditos y licencia

Casi todo lo que hay aquí es trabajo de otros, que siguen siendo sus autores: están en [CREDITS.md](CREDITS.md). Los cambios propios los hizo
mazatoryST con ayuda de IA (Claude) y se probaron en una sola PC.

[GPL-3.0 o posterior](LICENSE): puedes usarlo, cambiarlo y compartirlo con esa misma licencia.

---

## English

Lite-Universal is an engine that runs your own copy of an Xbox Series title on Windows, in two standalone editions: **Lite-AMD** (Radeon, FSR) and
**Lite-NVIDIA** (GeForce RTX, DLSS; experimental, not yet run on a GeForce card). There are no game files, saves or links to them here. It is not
affiliated with AMD, NVIDIA, Microsoft or the title's makers.

It is a modified version of free software by others, who do not endorse it; see [CREDITS.md](CREDITS.md) for whose work this is. What it adds: reads
kept from slow disks and brought ahead by place; frame generation on F1 and an even 30 with generation on F2; a window queue of its own for generated
frames; the title's memory committed as it is used; and two fixes for freezes of the
title itself. Tested on one PC (Radeon RX 6000, Windows 11). GPL-3.0-or-later.
