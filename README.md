<p align="center"><img src="assets/icono.png" width="112" alt="Logo de Brisa"></p>
<h1 align="center">Brisa</h1>
<p align="center">Un dock para Windows 10 y 11, hecho en Rust: ligero, animado y fácil de personalizar.</p>

![Brisa con el panel del clima abierto](docs/capturas/portada.jpg)

> **In English:** Brisa is a lightweight dock for Windows 10 and 11 written in Rust. It adds an app dock, a centered search bar with
> a calculator, a music notch, weather, per-app volume, quick settings and the hidden tray icons. It uses the Win32 API and Direct2D
> directly, with no web view. The interface is in Spanish.

## Qué hace

- **Dock** con tus apps abiertas y ancladas. Las apps y las demás piezas se ordenan arrastrándolas, y el botón de inicio puede ser un GIF o una imagen tuya. Suelta encima una carpeta o un archivo para anclarlo.
- **Buscador** con Ctrl + Espacio: apps, archivos del índice de Windows, acciones, calculadora y búsqueda en la web.
- **Vista de ventanas**: miniaturas en vivo al pasar por una app, y todas a la vez con Ctrl + Alt + Espacio.
- **Modo juego**: mientras un juego ocupa la pantalla completa, Brisa suelta Ctrl + Espacio y Ctrl + Alt + Espacio. Para juegos en ventana se activa a mano, con clic derecho en el dock o en el panel de control.
- **Calendario** al hacer clic en la fecha, y **avisos de descargas** con lo que va bajando, también si la app guarda el archivo directo.
- **Música** en el dock o en un notch, sobre un fondo vivo con los colores de la portada.
- **Compartir con el teléfono**: escaneas un código y mandas archivos en los dos sentidos por tu red, cifrados, sin instalar nada en él.
- **Ventana de inicio** con tus apps fijadas en carpetas, la lista de todas y un modo para ordenarlas arrastrando. El botón también puede abrir el menú de Windows, a tu elección.
- **Temporizador** con un anillo que se gira, a la vista en el dock mientras corre, y **menú de apagado** que se confirma manteniendo pulsado.
- **Clima** con las próximas horas, y **sonido**: un anillo en el dock, y al abrirlo, la salida y el volumen de cada app.
- **Nueve temas**: Clásico, Cristal, Lavanda, Café, Bosque, Océano, Atardecer, Neón y Niebla. Cambian la barra, los paneles y los ajustes.
- **La barra donde quieras**: abajo, arriba, a la izquierda o a la derecha; flotante, de lado a lado o delgada, en una sola línea.
- **Vidrio** en la barra, los paneles, el buscador y el notch: Windows desenfoca lo que hay detrás. Se elige cuánto y se quita con los juegos.
- **Panel de control** en cuadrícula o en módulos de vidrio sueltos, con los botones que elijas, la música y el sonido, y los **iconos ocultos** de la bandeja de Windows.
- **Uso de Claude**, para quien usa Claude Code: el límite de 5 horas y el semanal.
- Puede **ocultar la barra de tareas** de Windows. Vuelve al cerrar Brisa, aunque se cierre de golpe.

| Buscador con calculadora | Notch de música |
| --- | --- |
| ![Buscador resolviendo una operación](docs/capturas/buscador.jpg) | ![Notch con una canción](docs/capturas/notch.jpg) |

![Paneles de clima, uso de Claude y ajustes rápidos](docs/capturas/paneles.jpg)

![Ventana de ajustes](docs/capturas/ajustes.jpg)

![El dock con el tema claro](docs/capturas/claro.jpg)

*Las capturas se hicieron en un entorno de pruebas, con apps y datos de ejemplo.*

## Instalar

1. **[Descarga el instalador](https://github.com/maqrawr/Brisa/raw/main/Brisa-Instalador.exe)** (versión 0.12.0) y ábrelo.
2. Elige si quieres que inicie con Windows y un acceso directo en el escritorio.
3. Haz clic derecho en el dock para abrir los ajustes.

No pide permisos de administrador. El programa no está firmado, así que Windows puede mostrar "Windows protegió su PC": hay que
pulsar **Más información** y **Ejecutar de todas formas**.

Brisa avisa cuando hay una versión nueva. Para actualizar, abre el instalador más nuevo: conserva tus ajustes. Para quitarla, ve a Configuración → Aplicaciones → Brisa.

Si algún día la barra de Windows no vuelve, pulsa **Ctrl + Alt + Mayús + B**.

## Sobre compartir con el teléfono

Brisa solo escucha en la red mientras el código está activo, y se cierra a los diez minutos sin uso. Solo responde a quien tenga la clave
del código, que cambia cada vez. Lo que llega va a Descargas, sin reemplazar nada ni abrirse solo. La primera vez, Windows pregunta si
permites el acceso a la red.

Los nombres y los archivos viajan **cifrados** (ChaCha20-Poly1305, con una clave por mensaje derivada con HKDF). El secreto está solo en el
código: nunca pasa por la red, así que quien la escuche no puede leer nada, ni cambiarlo sin que se note, ni volver a mandarlo.

Lo que no cubre: la página que abre el teléfono se entrega por HTTP, porque un navegador no acepta sin avisos el certificado de una PC de
casa. Alguien que controle la red y la modifique mientras se abre, como el dueño de un Wi-Fi ajeno, podría cambiar la página y quedarse con el
secreto. En tu casa es poco probable; para algo muy delicado, o en una red que no es tuya, usa un cable o un servicio cifrado de extremo a extremo.

## Cómo está hecha

- **Rust** con las API de Windows (`windows-rs`), sin navegador incrustado ni otros entornos. El programa pesa poco más de 1 MB.
- **Dibujo propio** con Direct2D y DirectWrite. Solo se redibuja lo que cambia, y las animaciones son muelles que dependen del tiempo real.
- **En reposo no hace casi nada:** un solo hilo de interfaz que duerme hasta que pasa algo. En una PC con Windows 11 y el notch a la vista se
  midió cerca del 3 % de un núcleo y 30 MB de memoria.
- **Un proceso guardián** devuelve la barra de Windows si Brisa se cierra de golpe.
- **La lógica está separada de Windows**, así que las pruebas también corren en Linux.

| Carpeta | Contenido |
| --- | --- |
| `src/` | Lógica sin nada de Windows: geometría del dock, animaciones, calculadora, búsqueda, clima, GIF y ajustes, con sus pruebas |
| `src/win/` | Ventanas, dibujo, audio, música, bandeja, ajustes rápidos e instalación |
| `assets/` | Logos e icono |
| `instalador/` | Instalador y desinstalador, con NSIS |
| `docs/capturas/` | Las imágenes de este documento |

## Compilar

Hace falta [Rust](https://rustup.rs) 1.88 o posterior, en Windows:

```
cargo test
cargo build --release
```

El programa queda en `target\release\brisa.exe`. Con `--aqui` se abre sin instalarse: `brisa.exe --aqui`. El icono del .exe necesita `windres`
(viene con MinGW-w64); sin él compila igual, pero sin icono.

Para crear el instalador, con [NSIS](https://nsis.sourceforge.io) 3:

```
makensis instalador\brisa.nsi
```

Desde Linux también se puede, con MinGW-w64: `cargo build --release --target x86_64-pc-windows-gnu` y
`makensis -DORIGEN=../target/x86_64-pc-windows-gnu/release/brisa.exe instalador/brisa.nsi`.

## Publicar una versión

1. Cambia el número en `Cargo.toml` y en `version.txt` (una prueba comprueba que coincidan) y en el enlace de descarga de este documento.
2. Crea el instalador y guárdalo en la raíz como `Brisa-Instalador.exe`, siempre con ese nombre.
3. Súbelo todo en el mismo commit a `main`. Las copias instaladas lo avisan en un plazo de un día.

## Privacidad

- Usa internet para el clima: open-meteo.com recibe la ciudad que buscas y sus coordenadas. Buscar en la web abre tu navegador.
- Una vez al día lee `version.txt` de este repositorio para saber si hay una versión nueva. No manda datos tuyos, y se apaga en Ajustes → Acerca de.
- Los archivos se buscan en el índice que Windows ya tiene, y las descargas se deducen de tu carpeta Descargas. Nada de eso sale de tu PC.
- El uso de Claude se lo pregunta a Claude Code, el programa oficial, con tu propia sesión. Brisa no lee ni guarda contraseñas ni claves.
- No captura la pantalla, no registra el teclado y no inyecta código en otros programas.
- Los ajustes y un registro corto de fallos se guardan en `%APPDATA%\Brisa` y no salen del equipo.

## Límites conocidos

- Funciona en un solo monitor.
- El vidrio necesita Windows 11 y los efectos de transparencia activados; si no, Brisa se ve con fondo liso.
- Los iconos que Windows pone por su cuenta, como red o batería, pueden no aparecer entre los ocultos.
- Cambiar la salida de audio abre los ajustes de Windows.

## Créditos

Creado por **Emi Montes** y **Leonardo Mack**.

La idea de algunas funciones viene de [Lucent Obsidian](https://github.com/Ayoub-Yone/Lucent-Obsidian); Brisa no usa su código. El clima viene de
[Open-Meteo](https://open-meteo.com). Las bibliotecas de código abierto están en [LICENCIAS-DE-TERCEROS.txt](LICENCIAS-DE-TERCEROS.txt).
Brisa no tiene relación con Microsoft ni con Anthropic.

© 2026 Emi Montes y Leonardo Mack. Todos los derechos reservados.
