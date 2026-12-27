# Umbral iPhone — API Local para Cualquier Lenguaje

Al abrir `umbral-iphone.exe`, se levanta automáticamente una API local HTTP/JSON en **`http://127.0.0.1:7200`** (puerto configurable con `--api-port <puerto>`, o `--api-port 0` para desactivarla).

Cualquier programa en **Python, JavaScript/Node.js, C#, Go, Java, C++, PowerShell o curl** puede leer el estado en vivo, obtener fotogramas del iPhone y controlar la ventana sin instalar librerías ni SDKs.

---

## Endpoints

| Método | Ruta | Descripción |
| :--- | :--- | :--- |
| `GET` | `/api/status` | Devuelve JSON con resolución, FPS, volumen, rotación, filtros, modo fantasma, IP, versión, etc. |
| `GET` | `/api/frame.bmp` | Devuelve el fotograma actual del iPhone en resolución completa (`image/bmp`). |
| `GET` / `POST` | `/api/cmd?<params>` | Ejecuta uno o varios comandos en vivo y devuelve el estado actualizado. |

### Parámetros de `/api/cmd`
- `volume=0..100` — Ajusta el volumen local (`%`)
- `mute=true|false|toggle` — Silencia o activa el audio
- `pin=true|false|toggle` — Fijar siempre arriba
- `ghost=true|false|toggle` — Modo Fantasma (atravesar clics); al salir, la ventana recupera la opacidad y el "siempre arriba" que tenía
- `opacity=90..255` — Opacidad de la ventana (`255` = 100%, `178` = 70%)
- `rotate=0|90|180|270` — Fija la rotación en esos grados
- `rotate=left|right` — Gira 90° más hacia ese lado
- `mirror=true|false|toggle` — Espejo horizontal
- `sharpen=true|false|toggle` — Filtro Nitidez HD
- `brightness=-30..40` — Brillo (`%`)
- `contrast=0..30` — Contraste (`%`)
- `audio_delay=0..500` — Sincronización de audio en milisegundos
- `screenshot=1` — Toma captura y la copia al portapapeles
- `fullscreen=true|false|toggle` — Pantalla completa
- `close=1` — Cierra Umbral iPhone

La respuesta llega cuando los cambios ya se aplicaron: `status` trae el estado nuevo. Un parámetro desconocido o con un valor no válido (por ejemplo `pin=off`) se ignora y no suma en `applied`.

### Campo `problem` de `/api/status`
Dice qué impide usar la app, o `null` si todo está en orden: `port` (el puerto 7000 está ocupado), `decoder`, `no_fairplay`, `bad_fairplay`, `discovery` (no se pudo anunciar en la red), `firewall` (Windows bloquea al iPhone), `fairplay_session` o `no_ffmpeg` (sin sonido).

### Quién puede usar la API
- **Programas de este PC** (Python, C#, Go, curl, PowerShell...): sin restricciones.
- **Páginas web servidas desde este PC** (`http://localhost:...` o `http://127.0.0.1:...`): permitidas, con CORS.
- **Cualquier otra página web**: rechazada con `403`. Sin esta regla, un sitio cualquiera abierto en el navegador podría ver la pantalla del iPhone. Un `.html` abierto con doble clic (`file://`) también cuenta como externo: sírvelo con, por ejemplo, `python -m http.server`.

---

## Ejemplos rápidos

### Python
```python
import urllib.request, json

# Leer estado
status = json.loads(urllib.request.urlopen("http://127.0.0.1:7200/api/status").read())
print(status["width"], "x", status["height"], "@", status["fps"], "FPS")

# Controlar (fijar arriba, nitidez ON, volumen 75%)
urllib.request.urlopen("http://127.0.0.1:7200/api/cmd?pin=true&sharpen=true&volume=75")

# Descargar fotograma actual del iPhone (ideal para OpenCV / PIL / OCR / IA)
urllib.request.urlretrieve("http://127.0.0.1:7200/api/frame.bmp", "iphone.bmp")
```

### JavaScript / Node.js / Navegador (página servida desde `localhost`)
```js
const status = await fetch("http://127.0.0.1:7200/api/status").then(r => r.json());
console.log(status);

await fetch("http://127.0.0.1:7200/api/cmd?ghost=toggle&opacity=180");
```

### C# (.NET)
```csharp
using var http = new HttpClient();
var json = await http.GetStringAsync("http://127.0.0.1:7200/api/status");
await http.GetAsync("http://127.0.0.1:7200/api/cmd?rotate=right&volume=80");
var bmpBytes = await http.GetByteArrayAsync("http://127.0.0.1:7200/api/frame.bmp");
```

### Go
```go
resp, _ := http.Get("http://127.0.0.1:7200/api/cmd?sharpen=true&pin=true")
defer resp.Body.Close()
```

### PowerShell / curl
```powershell
Invoke-RestMethod "http://127.0.0.1:7200/api/status"
Invoke-RestMethod "http://127.0.0.1:7200/api/cmd?volume=60&sharpen=true"
```
