# Umbral iPhone

Receptor inalámbrico **AirPlay Mirroring ("Duplicar pantalla")** para Windows construido desde cero en **Rust puro (0 dependencias externas en `Cargo.toml`)**, con ventana nativa sin bordes de Windows 11, video 4K UHD, audio sincronizado y API local HTTP/JSON para conectarlo desde cualquier lenguaje de programación.

## Descarga directa

Si solo quieres usar la aplicación sin compilar, descarga el instalador **`Umbral-iPhone-Setup.exe`** (o la versión portable `.zip`) desde [**Releases**](https://github.com/codezxmax/umbral-iphone/releases/latest) *(se actualiza automáticamente con cada cambio en `main`)*.

## Características principales

- **0 crates externos**: 100% biblioteca estándar de Rust + FFI directo a DLLs nativas de Windows (`user32`, `gdi32`, `dwmapi`, `ole32`, `mfplat`, `winmm`, `ws2_32`).
- **Pila AirPlay desde cero**:
  - Responder **mDNS / Bonjour** (`224.0.0.251:5353`) con `SO_REUSEADDR`.
  - Servidor **RTSP / HTTP** (TCP 7000) y receptor de video **Mirroring H.264** (TCP 7100).
  - Codificador/decodificador **Apple Binary Plist (`bplist00`)**.
  - Criptografía desde cero verificada con vectores NIST/RFC: **SHA-512**, **AES-128-CTR**, **AES-128-CBC**, **X25519** y **Ed25519**.
  - Interfaz enchufable **`FairPlayProvider`** ([fairplay_abi.h](fairplay_abi.h)) con carga dinámica de `fairplay.dll`.
- **Video HD y Audio sincronizado**:
  - Lienzo **4K UHD (`3840×2160`)** para máxima nitidez en vertical (`~998×2160`) y horizontal.
  - Decodificador H.264 nativo vía **Windows Media Foundation** + escalador bilineal HD + doble buffer sin parpadeo.
  - Audio AirPlay RAOP (UDP 7011) con reordenamiento RTP, sincronización A/V ajustable en vivo (`+` / `-`), control de volumen con la rueda del mouse y silencio (`V`).
- **Ventana flotante de Windows 11**:
  - Sin barra de título, esquinas redondeadas nativas, bloqueo automático de relación de aspecto al redimensionar o rotar.
  - **Modo Fantasma (`G` / `Ctrl+Alt+G`)** para atravesar clics + **Fijar siempre arriba (`T`)** + **Opacidad ajustable**.
  - **Mejora de imagen en vivo**: Filtro Nitidez HD (`N`), Brillo y Contraste.
  - **Rotación (`Q`/`E`)**, **Modo Espejo (`H`)**, **Captura al portapapeles (`S`)**, barra flotante auto-ocultable y persistencia automática en `umbral.ini`.
- **Multi-idioma**: detección automática del idioma de Windows (Español, English, Português, Français, Deutsch, Italiano, 日本語, 中文).
- **API local para cualquier lenguaje**: servidor HTTP/JSON en `http://127.0.0.1:7200` (ver [API.md](API.md) con ejemplos en Python, JavaScript, C#, Go y PowerShell).

## Atajos de teclado

| Atajo | Acción |
| :--- | :--- |
| Arrastrar ventana / bordes | Mover / Redimensionar (proporción exacta) |
| Rueda del mouse | Subir / bajar volumen local |
| `V` | Silenciar / activar audio |
| `S` | Captura de pantalla (guarda en Imágenes y copia al portapapeles) |
| `T` | Fijar siempre arriba |
| `G` / `Ctrl+Alt+G` | Modo Fantasma (atravesar clics; `Ctrl+Alt+G` funciona globalmente) |
| `Q` / `E` | Rotar `-90°` / `+90°` |
| `H` | Modo Espejo horizontal |
| `N` | Filtro Nitidez HD |
| `+` / `-` | Ajustar sincronización de audio (`±25 ms`) |
| `F11` / Doble clic | Pantalla completa |
| `M` | Minimizar |
| `Esc` | Salir de pantalla completa / Cerrar |
| Clic derecho | Menú completo (Imagen, Opacidad, Sync, Idioma) |

## Compilación

Requisitos: Rust (`cargo`) y Windows 10/11 (con `ffmpeg` en el `PATH` para audio AAC-ELD).

```powershell
cargo test
cargo build --release
```

El ejecutable queda en `target\release\umbral-iphone.exe`. Para activar el handshake FairPlay `/fp-setup`, coloca una `fairplay.dll` compatible con [fairplay_abi.h](fairplay_abi.h) junto al ejecutable (o pásala con `--fairplay ruta\a\fairplay.dll`).

## Opciones CLI

```powershell
umbral-iphone.exe --name "Mi PC" --fairplay fairplay.dll --api-port 7200
```

## Licencia y Créditos

Distribuido bajo la licencia **MIT** — Copyright (c) 2026 **codezxmax**.  
Si utilizas, modificas o distribuyes este proyecto, debes mantener el aviso de derechos de autor y dar crédito a **codezxmax** (ver [LICENSE](LICENSE)).
