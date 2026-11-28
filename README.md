# Relay Desk

Relay Desk envía el tráfico TCP y UDP de Phoenix o Discord a través de una VPS propia. Sirve para probar otra ruta cuando la conexión de voz, cámara o pantalla compartida falla. En Windows selecciona el ejecutable del cliente y en Linux lo ejecuta en una sesión de red aislada. Las demás aplicaciones conservan la conexión habitual. La interfaz de escritorio está escrita en Rust con [Rune](https://github.com/anomalyco/rune) y sigue la estética de [shadcn/ui](https://ui.shadcn.com/).

## Descargas

[Descargar la última versión](https://github.com/0xkuze/relay-desk/releases/latest)

Elige el archivo que termina en la plataforma de tu equipo. `SHA256SUMS.txt` contiene la suma de cada descarga.

| Sistema | Intel o AMD de 64 bits | ARM de 64 bits | Enrutamiento |
| --- | --- | --- | --- |
| Windows 11 | `x86_64-pc-windows-msvc.zip` | `aarch64-pc-windows-msvc.zip` | Requiere el controlador ProxiFyre. El flujo se probó en x64. El controlador en ARM64 queda por validar. |
| Linux | `x86_64-unknown-linux-gnu.tar.gz` | `aarch64-unknown-linux-gnu.tar.gz` | Usa un namespace de red. Los binarios se compilan con Ubuntu 24.04 y requieren bibliotecas compatibles. |
| macOS | `x86_64-apple-darwin.tar.gz` | `aarch64-apple-darwin.tar.gz` | El binario abre la interfaz nativa. Para enrutar Discord, se usa la edición Linux dentro de una VM. |

## Configuración

1. Usa una VPS Linux bajo tu control. Sigue la [guía para instalar el relay y generar `client.json`](tools/phoenix-relay/README.md#1-crea-las-configuraciones). El servidor usa Shadowsocks con TCP y UDP y limita el acceso por IP de origen. Conserva en privado el perfil y las credenciales.
2. Descarga el archivo de tu plataforma, descomprímelo y abre `relay-desk` o `relay-desk.exe`. Importa `client.json` en **Perfil de la VPS** y selecciona el ejecutable de Phoenix o Discord.
3. Completa el paso de tu sistema y verifica voz, video y pantalla compartida con otra persona. La disponibilidad de cada función depende también de Discord, la cuenta y el cliente.

### Windows

Instala [ProxiFyre 2.7 con su controlador](https://github.com/wiresock/proxifyre/blob/v2.7.0/docs/installer.md). Marca **Iniciar con Windows** si quieres activar el relay al iniciar sesión. Pulsa **Guardar configuración** y acepta la autorización de Windows. Cuando el estado indique **Activo · solo Discord**, abre el cliente. Puedes cerrar Relay Desk y dejar el proceso en segundo plano. Para pausarlo, pulsa **Detener**.

Si cambia tu dirección IPv4 pública y la VPS filtra por IP, actualiza la ACL del servidor siguiendo la guía de instalación.

### Linux

Instala `iproute2`, `nftables`, `slirp4netns`, `sing-box` 1.14.5 y `pkexec`. El sistema también debe proporcionar `/dev/net/tun` y las bibliotecas de escritorio `libxkbcommon` y `libwayland-client`. Cierra la instancia de Discord y pulsa **Abrir Discord aislado**. El lanzador crea una sesión de red separada y ejecuta el cliente con tu usuario habitual. El sistema puede pedir autorización. Abre el cliente desde Relay Desk cada vez que quieras usar la VPS.

### macOS

Para usar el relay, ejecuta Relay Desk y Discord dentro de una VM Linux con red NAT. Discord puede compartir ventanas del invitado. El binario nativo de Relay Desk en macOS ofrece la interfaz y la configuración.

## Desarrollo y publicación

Instala Rust 1.100.1 y el toolchain nativo. En Windows, usa Visual Studio Build Tools con la carga de trabajo C++ de escritorio. En Ubuntu, instala `libxkbcommon-dev`, `libwayland-dev` y `pkg-config`.

```sh
cargo build --release --locked
node --test tools/phoenix-relay/relay.test.mjs
```

GitHub Actions compila las seis variantes en pull requests, ejecuciones manuales y etiquetas de versión. Para publicar, cambia la versión en `Cargo.toml` y `Cargo.lock`, actualiza el [registro de cambios](CHANGELOG.md), crea una etiqueta `vX.Y.Z` y súbela. El workflow verifica que la etiqueta coincida con la versión del código y publica el release después de reunir y verificar las seis descargas.

Consulta [el aviso de Rune](RUNE-THIRD-PARTY-NOTICES.md) y las licencias incluidas para las dependencias redistribuidas.
