<div align="center">

<img src="assets/umbral-logo.png" width="112" alt="Umbral iPhone Logo" />

# Umbral iPhone

**Receptor inalámbrico AirPlay Mirroring (*"Duplicar pantalla"*) para Windows, construido desde cero en Rust puro — sin librerías externas.**

[![Release](https://img.shields.io/github/v/release/codezxmax/umbral-iphone?include_prereleases&label=Descarga&color=2dd4bf&style=for-the-badge)](https://github.com/codezxmax/umbral-iphone/releases/latest)
[![Build](https://img.shields.io/github/actions/workflow/status/codezxmax/umbral-iphone/release.yml?branch=main&label=Windows%20Build&style=for-the-badge)](https://github.com/codezxmax/umbral-iphone/actions)
[![Rust](https://img.shields.io/badge/Rust-0%20Crates-orange?style=for-the-badge&logo=rust)](Cargo.toml)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011-0078D6?style=for-the-badge&logo=windows)](https://github.com/codezxmax/umbral-iphone/releases/latest)
[![License: MIT](https://img.shields.io/badge/Licencia-MIT-3b82f6?style=for-the-badge)](LICENSE)

[**Descargar Instalador (.exe)**](https://github.com/codezxmax/umbral-iphone/releases/latest) · [**Documentación de la API**](API.md) · [**Reportar un problema**](https://github.com/codezxmax/umbral-iphone/issues)

</div>

---

## ¿Qué es Umbral iPhone?

**Umbral iPhone** convierte tu PC con Windows en un receptor nativo de **Duplicar pantalla (AirPlay)** para iPhone y iPad, sin depender de ningún crate externo en `Cargo.toml` y compilando en un ejecutable nativo ligero (~700 KB) sin ventana de consola.

Toda la pila de red, criptografía, decodificación de video, audio y ventana gráfica de Windows 11 está implementada directamente sobre la biblioteca estándar de Rust y llamadas FFI nativas del sistema operativo.

---

## Descarga rápida

> [!TIP]
> Si solo quieres usar la aplicación sin compilar código, entra a [**Releases**](https://github.com/codezxmax/umbral-iphone/releases/latest) *(se actualiza automáticamente con cada mejora)*:
> - **`Umbral-iPhone-Setup.exe`** *(Recomendado)* — Instalador oficial para Windows con el sonido incluido, acceso directo en Escritorio/Menú Inicio, desinstalador y configuración automática del Firewall.
> - **`Umbral-iPhone-Windows-x64.zip`** — Versión portable, también con el sonido incluido.

---

## Características principales

<table>
<tr>
<td width="50%" valign="top">

### Video 4K UHD y Ventana Windows 11
- **Alta nitidez real**: anuncia un lienzo **4K UHD (`3840×2160`)** para recibir el iPhone vertical a `~998×2160` (4× más píxeles que 1080p).
- **Cero parpadeo**: renderizado con doble buffer (`BitBlt` atómico) y escalador bilineal HD en Rust puro.
- **Sin bordes (`frameless`)**: esquinas redondeadas nativas de Windows 11, sin barra de título y con proporción exacta al redimensionar o rotar.
- **Mejora de imagen en vivo**: filtro **Nitidez HD (`N`)**, **Brillo**, **Contraste**, **Rotación 90° (`Q`/`E`)** y **Espejo horizontal (`H`)**.

</td>
<td width="50%" valign="top">

### Audio, Productividad y Control
- **Audio AirPlay sincronizado**: receptor UDP RTP con reordenamiento de paquetes, control de volumen con la **rueda del mouse**, silencio (`V`) y ajuste fino de sincronización A/V (`+`/`-`).
- **Modo Fantasma (`G` / `Ctrl+Alt+G`)**: fija el iPhone en una esquina con opacidad reducida dejando que tus clics atraviesen la ventana hacia juegos u otras apps.
- **Barra flotante auto-ocultable**: al pasar el mouse arriba aparecen accesos rápidos (**Fijar · Captura al portapapeles `Ctrl+V` · Silencio · Cerrar**).
- **Recuperación automática + `umbral.ini`**: recuerda tu posición, tamaño, filtros, idioma y opacidad, y recupera la señal automáticamente al cambiar de app.

</td>
</tr>
</table>

### Compatible con cualquier lenguaje de programación
Al abrirse, **Umbral iPhone** expone una **API local HTTP/JSON** en `http://127.0.0.1:7200` (solo accesible desde tu propio PC) para leer el estado en vivo, obtener el fotograma actual (`GET /api/frame.bmp`) y controlar cualquier función desde **Python, JavaScript, C#, Go, Java, C++, PowerShell o curl** sin instalar SDKs.  
👉 Consulta todos los endpoints y ejemplos listos para copiar en [**API.md**](API.md).

---

## Cómo conectar tu iPhone

1. Conecta tu **iPhone** y tu **PC** a la misma red Wi-Fi.
2. Abre **Umbral iPhone** en tu PC.
3. En tu iPhone, desliza el **Centro de Control** → toca **Duplicar pantalla** → selecciona **Umbral iPhone**.

> [!NOTE]
> **Sobre `fairplay.dll`**: iOS la exige para conectar, y no viene incluida: este repositorio público contiene exclusivamente código original bajo licencia MIT y no distribuye tablas DRM propietarias de Apple. Debe cumplir la interfaz C documentada en [`fairplay_abi.h`](fairplay_abi.h).
> - El **instalador** te la pide y la guarda por ti. Al actualizar, la conserva.
> - Si falta, la app muestra el botón **Elegir fairplay.dll...** y empieza a funcionar en cuanto la eliges, sin reiniciar.
> - También puedes copiarla junto a `umbral-iphone.exe`, o indicarla con `--fairplay ruta\a\fairplay.dll`.

### Si el iPhone se queda conectando
La app te dice en pantalla qué ocurre. Lo más común es que el **Firewall de Windows** la tenga bloqueada, algo que pasa al cerrar el aviso que aparece la primera vez: el iPhone ve el PC, pero no logra entrar. Aparece el botón **Permitir en el Firewall**, que lo corrige con permiso de administrador; reinstalar con el Setup también lo arregla.

Si la app dice "AirPlay listo" y aun así no conecta, revisa que ambos estén en la misma red Wi-Fi (no en la de invitados) y que un antivirus con firewall propio no la esté bloqueando.

---

## Controles y atajos de teclado

| Acción | Control / Atajo |
| :--- | :--- |
| Mover / Redimensionar ventana | Arrastrar cualquier zona / Arrastrar bordes o esquinas |
| Subir / bajar volumen local | **Rueda del mouse** sobre la ventana |
| Silenciar / activar audio | **`V`** |
| Captura HD (guarda en *Imágenes* y copia al portapapeles) | **`S`** |
| Fijar siempre arriba | **`T`** |
| **Modo Fantasma** (atravesar clics; funciona desde cualquier app) | **`G`** / **`Ctrl + Alt + G`** |
| Rotar `-90°` / `+90°` | **`Q`** / **`E`** |
| Modo Espejo horizontal | **`H`** |
| Filtro de Nitidez HD | **`N`** |
| Ajustar sincronización de audio (`±25 ms`) | **`+`** / **`-`** |
| Pantalla completa | **`F11`** / **`F`** / **Doble clic** |
| Minimizar / Cerrar | **`M`** / **`Esc`** |
| Menú completo (Imagen, Opacidad, Sync, Idioma) | **Clic derecho** |

---

## Arquitectura (100% Rust puro · 0 dependencias)

```mermaid
flowchart LR
    iPhone["iPhone (AirPlay)"] -->|"UDP 5353"| mDNS["mdns.rs<br/>mDNS / Bonjour"]
    iPhone -->|"TCP 7000"| AirPlay["airplay.rs<br/>RTSP/HTTP · bplist00<br/>X25519 · Ed25519 · FairPlay"]
    iPhone -->|"TCP 7100 (H.264 AES-CTR)"| Video["h264_mf.rs<br/>Media Foundation MFT"]
    iPhone -->|"UDP 7011 (RTP AES-CBC)"| Audio["audio.rs<br/>RTP Reorder · WinMM"]
    Video --> UI["win32_window.rs<br/>Win32 · DWM · Bilinear HD"]
    API["api.rs<br/>HTTP/JSON 127.0.0.1:7200"] <--> UI
```

| Módulo | Responsabilidad |
| :--- | :--- |
| [`src/mdns.rs`](src/mdns.rs) | Responder mDNS / DNS-SD (`_airplay._tcp` y `_raop._tcp`) en todas las interfaces de red, con `SO_REUSEADDR` vía WinSock2 |
| [`src/firewall.rs`](src/firewall.rs) | Detecta si el Firewall de Windows bloquea la app y lo corrige con permiso del usuario |
| [`src/net.rs`](src/net.rs) | Espera de sockets con `WSAPoll`, lectura TCP sin pérdida de datos parciales y lista de interfaces IPv4 |
| [`src/crypto.rs`](src/crypto.rs) | Implementación desde cero de **SHA-512, AES-128-CTR, AES-128-CBC, X25519 y Ed25519** (verificada con vectores NIST/RFC) |
| [`src/bplist.rs`](src/bplist.rs) | Parser y serializador de **Apple Binary Plist (`bplist00`)** |
| [`src/airplay.rs`](src/airplay.rs) | Servidor RTSP/HTTP AirPlay, negociación de streams y receptor TCP de video con recuperación automática |
| [`src/fairplay.rs`](src/fairplay.rs) | Trait `FairPlayProvider` + cargador dinámico FFI de `fairplay.dll` ([`fairplay_abi.h`](fairplay_abi.h)) |
| [`src/h264_mf.rs`](src/h264_mf.rs) | Decodificador H.264 de baja latencia vía COM FFI a Windows Media Foundation + conversión NV12 → BGRA |
| [`src/audio.rs`](src/audio.rs) | Receptor UDP RTP de audio, jitter buffer, reenvío de paquetes perdidos, sincronización A/V y salida PCM vía `winmm.dll` |
| [`src/win32_window.rs`](src/win32_window.rs) | Ventana frameless Windows 11, doble buffer, filtros HD, rotación, Modo Fantasma y barra flotante |
| [`src/api.rs`](src/api.rs) | API local HTTP/JSON + exportación de frames BMP para integración desde cualquier lenguaje |
| [`src/i18n.rs`](src/i18n.rs) | Detección automática de idioma de Windows (ES, EN, PT, FR, DE, IT, JA, ZH) |
| [`src/config.rs`](src/config.rs) | Guardado y carga automática de preferencias en `umbral.ini` |

---

## Compilación desde código fuente

**Requisitos**: Windows 10/11 + Rust (`cargo`) + Windows SDK (para compilar el ícono en `build.rs`).

```powershell
git clone https://github.com/codezxmax/umbral-iphone.git
cd umbral-iphone
cargo test
cargo build --release
```

El binario optimizado se genera en `target\release\umbral-iphone.exe`.

Para correr también las pruebas que abren una ventana y puertos locales (las mismas del CI): `cargo test -- --include-ignored`. Una de ellas cambia reglas del Firewall, y necesita una consola de administrador.

### Instalador

`installer\umbral-iphone.iss` se compila con [Inno Setup 6](https://jrsoftware.org/isinfo.php). Dos piezas opcionales entran solas si existen:

- **`dist_ffmpeg\ffmpeg.exe`** — el sonido. La genera [`installer/ffmpeg/build.sh`](installer/ffmpeg/build.sh) (Linux o WSL): un FFmpeg de 2,6 MB, bajo licencia LGPL, que solo decodifica el audio del iPhone.
- **`fairplay.dll`**, en la raíz del proyecto — para un instalador completo destinado a **tus propios equipos**. Git la ignora, así que nunca llega al instalador público.

### Opciones de línea de comandos

```powershell
umbral-iphone.exe --name "Mi PC" --fairplay fairplay.dll --api-port 7200
```

---

## Licencia y Créditos

Este proyecto está distribuido bajo la licencia **MIT** — Copyright (c) 2026 **codezxmax**.  
Si utilizas, modificas o distribuyes **Umbral iPhone** (en proyectos personales, comerciales o integraciones en otros lenguajes), debes conservar el aviso de derechos de autor y acreditar a **codezxmax** (consulta [LICENSE](LICENSE)).
