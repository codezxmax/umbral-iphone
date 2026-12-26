/*
 * fairplay_abi.h — ABI C mínima para conectar `fairplay.dll` a Umbral iPhone.
 *
 * Coloca la DLL compilada como `fairplay.dll` junto a `umbral-iphone.exe`
 * (o pásala con `--fairplay ruta\a\fairplay.dll`).
 */

#ifndef UMBRAL_FAIRPLAY_ABI_H
#define UMBRAL_FAIRPLAY_ABI_H

#include <stddef.h>
#include <stdint.h>

#ifdef _WIN32
#define FP_EXPORT __declspec(dllexport)
#else
#define FP_EXPORT
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* Crea el contexto interno de sesión FairPlay. Devuelve NULL en caso de error. */
FP_EXPORT void* fp_create(void);

/* Libera el contexto creado con fp_create(). */
FP_EXPORT void fp_destroy(void* ctx);

/* Opcional: reinicia el estado entre conexiones de clientes AirPlay. */
FP_EXPORT void fp_reset(void* ctx);

/*
 * Procesa `POST /fp-setup`:
 *   - Etapa 1: req_len == 16  -> escribe 142 bytes en out_buf y devuelve 142.
 *   - Etapa 2: req_len == 164 -> escribe 32 bytes en out_buf y devuelve 32.
 * Devuelve > 0 (bytes escritos) si tuvo éxito, o <= 0 si ocurrió un error.
 */
FP_EXPORT int fp_setup(
    void* ctx,
    const uint8_t* req,
    size_t req_len,
    uint8_t* out_buf,
    size_t out_cap
);

/*
 * Descifra `ekey` (72 bytes) recibido en `SETUP` y escribe la clave AES-128
 * resultante (16 bytes) en `key_out`.
 * Devuelve 0 si tuvo éxito, o distinto de 0 en caso de error.
 */
FP_EXPORT int fp_decrypt_ekey(
    void* ctx,
    const uint8_t* ekey,
    size_t ekey_len,
    uint8_t key_out[16]
);

#ifdef __cplusplus
}
#endif

#endif /* UMBRAL_FAIRPLAY_ABI_H */
