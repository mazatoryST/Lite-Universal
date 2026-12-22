# Créditos

Lite-Universal es una versión modificada de **[VODKA](https://github.com/skuza-oss/vodka)** 0.9.0-rc.4, de skuza y quienes colaboran con él
(GPL-3.0 o posterior). Las modificaciones son de diciembre de 2026, de mazatoryST con ayuda de Claude. **No es el VODKA oficial** ni lo respaldan sus
autores, que siguen siendo los autores de su trabajo. La historia de cada cambio está en su repositorio, en la etiqueta
[v0.9.0-rc.4](https://github.com/skuza-oss/vodka/tree/v0.9.0-rc.4).

## Traído a esta versión

- **[PengVIn](https://git.gtahub.st/joshdude/PengVIn)**, de joshdude (GPL-3.0 o posterior): encontró la causa de dos congelones del juego. El arreglo
  de los autos (`vehicle_update.rs`) es el suyo; el del espacio de los datos de los objetos (`constant_room.rs`) está hecho con lo que averiguó.
- **[larp-more-better](https://github.com/larp-more-better/larp-more-better)** (GPL-3.0 o posterior), hecho sobre larp-frontier de CuddlyBlanket:
  la idea de pedir la memoria a medida que se usa (`xmem.rs`).
- **hodenbaer** ([#1556](https://github.com/skuza-oss/vodka/pull/1556)): de su ritmo de los cuadros generados partió el nuestro.
- **[larp](https://github.com/larpcity/larp)** (GPL-3.0 o posterior), arreglos traídos en la 12.0:
  - Jesse Casco (#4659): comparar los programas guardados por pedazos.
  - startRED (#4991): menos consultas a Windows al cargar.
  - couldbelightz-glitch (#2436): copiar la vibración del mando por tramos.
  - turnip (#3327): el tamaño que anuncia el juego ya no se desborda.
  - RedactedMule (#5855): reinicio completo de la prueba de vibración.
  - Saurabh Bhoir (#4970): cerrar lo que se abre al reiniciar el juego.
  - liam-mcelhaney122 (#5129): avisar si no se puede leer el espacio usado.
  - s3lverd (#4359 y #4371): las piezas del juego se buscan solo en su carpeta, y una lectura que falla
    no se lleva a las demás.
  - Jordanmuss99 y ExzoTikStyle (#2911), aptenstudio y Jumbled (#4581).
  - Assaf112 (#3702): un cierre al preguntar por la forma de una textura.
  - yaro (#5591 y #5561): cuentas de memoria de la tarjeta, y el orden al publicar una copia.

## Créditos de la base

Tal como los escribe VODKA 0.9.0-rc.4:

VODKA is licensed under **GPL-3.0-or-later**. Third-party source retains its upstream notices. Publish each binary release alongside equivalent access to the complete corresponding source for that exact build at no additional charge, including its build scripts, shader sources, and launcher sources when applicable. See [LICENSE](LICENSE) and [GPLv3 section 6](https://www.gnu.org/licenses/gpl-3.0.html#section6).

- **VIctory**, by Marvisak and contributors, provides the original Xbox Series compatibility layer. [VIctory](https://github.com/Marvisak/VIctory).
- **XCL**, by ivall and contributors, served as a reference for title behavior. The resulting fixes were written in VIctory's code. [XCL](https://github.com/ivall/xcl).
- **[@frizzynero](https://github.com/nerofrizzy)** (GitHub nerofrizzy) contributed the ideas and implementation behind the shader cache write fallback and opt-in sun-shadow tile packing adapted from [Whiskey v0.1.1](https://github.com/nerofrizzy/Whiskey/releases/tag/v0.1.1).
- **[oVolkra](https://github.com/skuza-oss/vodka/pull/991)** corrected the layout of 3D texture mip levels across depth blocks in VODKA and [LarpCity](https://github.com/larpcity/larp/pull/4123).
- **[wh0am-i](https://github.com/skuza-oss/vodka/pull/1314)** contributed the design for retaining warm pipeline lists across configurations.
- **[borxR](https://github.com/skuza-oss/vodka/pull/1324)** contributed save read size checks.
- **[YCX81](https://github.com/skuza-oss/vodka/pull/1327)** contributed launcher diagnostics for fatal missing imports.
- **[CreativeNa](https://github.com/skuza-oss/vodka/issues/1323)** reported a compiler compatibility problem in two replacement shaders.
- **[VGLALALA](https://github.com/VGLALALA/vodka-rdna/pull/63)** identified five pixel shaders for the optional Radeon discard workaround.
- **[joshdude/PengVIn](https://git.gtahub.st/joshdude/PengVIn)** (GPL-3.0-or-later) provided the basis for Linux PCIe and Resizable BAR diagnostics, log search that ignores ANSI escape sequences, and the sharded texture layout cache.
- **[larp-more-better](https://github.com/larp-more-better/larp-more-better)** (GPL-3.0-or-later): **EmanuelErnesto** provided single-pass mip-0 detiling and direct plain-file DirectStorage reads (larp-more-better PR #219).
- **[geektechniquestudios](https://github.com/larpcity/larp/pull/2998)** developed the fog tile bounds fix, ported to VODKA by **[rinsrevenge](https://github.com/skuza-oss/vodka/pull/404)**.
- **Darner**, by TrustNo1 and contributors, provided mouse and keyboard bindings, 1:1 mouse look, map and menu hooks, and post-processing shader/hook strips (`depth_of_field`, `vignette`, `aim_vignette`, `dark_edges`, originally by way of VIda and ZiZc3's VI-Patch) ported from `v2026.12.04.01`. Darner also provided the benchmark baseline. [Darner](https://git.gtahub.st/TrustNo1/Darner).
- **larp (CNF build)** and its contributors provided the direct source base for this fork. [CNF-larp-GTA-6](https://github.com/roystonfernz21/CNF-larp-GTA-6).
- **Community Enhanced larp** (`gamingwithhomie/larp`) and its contributors provided several ported correctness, stability, performance, and screen-effect toggles (save recovery, indirect-record validation, BC7 dictionary decoding, GPU buffer sync/readback, `Wait32BitValueX` mask, Chapter 1 hang fix, upload deduplication, VRAM/RT/query optimizations, and PR #591 screen-effect wiring). [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp).
- **VI-Ultrawide**, by outcome, provides ultrawide and any-resolution support with a scaled HUD (v0.1.9, built in as `crates/larp-ultrawide`). [outcome/VI-Ultrawide](https://github.com/outcome/VI-Ultrawide).
- **Universal MFG-Unlocker** (`dashdogy/MFG-Unlocker`), downloaded on demand with pinned SHA-256 verification by the launcher and `scripts/get-runtimes.ps1`, unlocks native Streamline DLSS Frame Generation on RTX 20/30/40 GPUs. [dashdogy/MFG-Unlocker](https://github.com/dashdogy/MFG-Unlocker).
- **OceanDrive**, by SpaYco and contributors (GPL-3.0), provided async depth-tested geometry / depth-only / shadow / quad-mask PSO compilation, slow PSO stall diagnostics, Series S native TAAU upscaler fallback, and automatic NVIDIA shader-heap profile setup. [OceanDrive](https://oceanport.site/SpaYco/OceanDrive).
- **Upstream `larpcity/larp`** contributors (GPL-3.0-or-later) provided dozens of ported CPU/GPU/DXR/shader/correctness improvements integrated across `v0.3.0`–`v0.4.0` (including `#930`, `#1017`, `#1092`, `#1127`, `#1140`, `#1400`, `#1403`, `#1418`, `#1432`, `#1436`, `#1437`, `#1444`, `#1447`, `#1459`, `#1465`, `#1477`, `#1526`, `#1549`, `#1585`, `#1640`, `#1679`, `#1684`, `#1700`, `#1712`, `#1713`, `#1716`, `#1717`, `#1719`, `#1735`, `#1755`, `#1769`, `#1774`, `#1818`, `#1820`, `#1837`, `#1860`, `#1864`, `#1874`, `#1965`, `#2458`, `#3096`, `#3121`, `#3145`, `#3251`, `#3531`). [larpcity/larp](https://github.com/larpcity/larp).
- **GIMZZY** (`GimzzyLarpSrcV3.0.0`, GPL-3.0-or-later) provided the audio crackling fix suite (MMCSS `"Pro Audio"` + `THREAD_PRIORITY_TIME_CRITICAL`, x86_64 MXCSR FTZ+DAZ denormal flushing, 60 ms XMA decoded-ahead lead buffer, pooled XMA/Opus buffers, non-blocking refill, 50 ms dry-hold), RAM/VRAM leak & settle-hitch cures (`drivercache` NVIDIA DXCache working-set trimmer, `sweepfree`, `cardwait`, placed-view shape ring & descriptor normalization), GPU overlap/RT improvements (`sendprep`, `placeline`, `cullfirst`, `LARP_RT_FAST_TRACE`), and `larp-shader` passes (`meshexact`, `interphigh`, `f16native`).
- **DropItLikeItsHot** (`RicerBoy/DropItLikeItsHot`, GPL-3.0-or-later), **MiniXS** (`Androtim/MiniXS`, GPL-3.0-or-later), and **Boxon** (`CaullenOmdahl/Boxon`, GPL-3.0-or-later) provided `LARP_FILLED_LEVELS` (`#764`), the `descriptor::remake` / `with_host_or_pending` fixes (`#469`/`#471`), 64-way address-striped `watch.rs` + 4 KiB dirty tracking + 2 MiB `cold_skip` + hybrid `frame.rs` spin-sleep + dynamic MMCSS `"Games"` worker boost (`MiniXS #482`).

## Quienes tienen cambios en la base

Según la historia de VODKA hasta la etiqueta v0.9.0-rc.4:

1tsethan, 60un, Adam, Altroo, andrewpozdnakov7-jpg, Blaue Gurke, Byte Wizard, CAT, CHampppppppp, Cuk-o, Dal Cerro Enzo, dim-ghub, dsh38, Eclipse team, fantastic-candy, Finesse9x, Gabriel Girouard, hajrs, harkis123, hodenbaer, HombaGay420, hombx, Joldibaev, justlacia, Kal0s-design, KurepaBoss, LarpedChimera, liandraraiane, lixonik, lunaeme, Mathis Hoarau, Mattouriste, Max Cleiton, mito551, notgoodatstocks, nvdw1, openmubr, pitxyqq, QuantumOracle, R0hl1k, rinsrevenge, ripsnortntear, SACHIN YADAV, Selene0623, SixEyedVixen, SKUZA, skuza-oss, skuzadev, slashkeyvalue, smasimar, somacoder, Sting Zhang, tckqt, Troy, v8816, VGLALALA.
