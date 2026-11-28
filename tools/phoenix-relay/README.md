# Phoenix Relay

Proxy cifrado TCP y UDP para el tráfico de un cliente de escritorio. Usa el mismo relay para chat, llamadas, cámara y streaming. Discord puede asignar destinos diferentes a cada sesión. El proyecto configura el transporte y comprueba la salida por la VPS. La disponibilidad de video depende también de Discord, la cuenta y el cliente.

## Compatibilidad

| Sistema | Cómo se limita el tráfico | Estado |
|---|---|---|
| Windows 11 x64 | Una ruta exacta de ejecutable en ProxiFyre. No crea una interfaz VPN ni activa el proxy del sistema. | Ruta usada en el PC original. `doctor` comprueba el relay y `Check` los listeners locales. |
| Linux x64 o arm64 con Bash 5.1+ | Namespace, sing-box y firewall de salida aislados. La interfaz virtual existe exclusivamente dentro de esa sesión. | TCP y UDP validados con Debian 13 x64. La captura gráfica y arm64 requieren una prueba en su entorno. |
| macOS Intel o Apple Silicon | Cliente y sesión aislada dentro de una VM Linux. | No cambia la red, el DNS ni las rutas de macOS. Solo pueden compartirse ventanas del invitado. No incluye una ruta nativa de macOS. |
| Android, iOS y otros sistemas | El SOCKS5 sirve para aplicaciones que admiten TCP y UDP por SOCKS. Para captura transparente en móviles normalmente se necesita la API VPN del sistema o administración del dispositivo. | Sin instalador nativo ni promesa de compatibilidad. |

La descarga y disponibilidad de Phoenix dependen de la plataforma. Si ya tienes Phoenix o Discord instalado, utiliza su ejecutable real. [Matriz de Sunbird](https://sunbird.tools/)

## 1. Crea las configuraciones

Instala Node.js 20 o posterior y asegúrate de tener `tar` y OpenSSH. Ejecuta los comandos desde esta carpeta. Sustituye en todos los ejemplos `IP_VPS` por la IPv4 pública de la VPS, `IP_CLIENTE` por la IPv4 pública desde la que conectarás y `usuario` por tu usuario SSH. La IP que el servidor ve al iniciar sesión por SSH puede consultarse con `echo "$SSH_CONNECTION"` en la VPS. El primer valor suele ser `IP_CLIENTE` si SSH salió por la misma conexión.

```sh
node relay.mjs init --server IP_VPS --client-ip IP_CLIENTE
```

El comando crea `private/` con una clave aleatoria de 32 bytes. `client.json` y `server.json` contienen la misma clave y deben tratarse como secretos. `clients.acl` limita el relay a la IPv4 pública del cliente y bloquea destinos privados y de metadatos. Si cambia esa IP, ajusta la línea bajo `[white_list]` y vuelve a ejecutar el instalador del servidor con los mismos archivos. Puedes pasar `--server-port 18488` al crear un perfil adicional si la VPS ya usa el puerto 18388.

## 2. Instala el servidor

Usa una VPS Linux con systemd, Node.js y un puerto disponible en **TCP y UDP**. Si hay un firewall del proveedor, permite el puerto elegido solo desde `IP_CLIENTE/32` para los dos protocolos. Mantén la regla SSH existente y verifica la huella SSH de la VPS con tu proveedor en la primera conexión.

```sh
ssh usuario@IP_VPS 'umask 077; mkdir -p relay-setup'
scp -r relay.mjs releases.json server private/server.json private/clients.acl usuario@IP_VPS:relay-setup/
ssh usuario@IP_VPS
```

Dentro de la VPS:

```sh
cd ~/relay-setup
chmod 600 server.json
node relay.mjs fetch --tool ssserver
sudo bash server/install.sh bin/ssserver server.json clients.acl
sudo systemctl status phoenix-media-relay.service --no-pager
```

La instalación usa un usuario de servicio dinámico y credenciales protegidas por systemd. Si el instalador falla, restaura los archivos previos de ese servicio. Para detenerlo y desactivarlo, ejecuta `sudo systemctl disable --now phoenix-media-relay.service`. El instalador no cambia las reglas SSH ni el firewall de la nube. [Shadowsocks Rust y sus ACL](https://github.com/shadowsocks/shadowsocks-rust/tree/v1.25.0#acl)

## 3. Conecta el cliente

Para configurar el perfil desde la interfaz de escritorio, vuelve a la [guía de Relay Desk](../../README.md#configuración). Los pasos de esta sección permiten usar y diagnosticar el relay por terminal.

### Windows

Instala PowerShell 7 y ProxiFyre 2.7.0 x64 con su driver usando el instalador oficial. Cierra completamente Phoenix, incluida la bandeja. En una terminal normal:

```powershell
node .\relay.mjs fetch --tool sslocal
node .\relay.mjs start
```

Deja esa terminal abierta. En otra, verifica primero el proxy:

```powershell
node .\relay.mjs doctor
node .\relay.mjs scope-check
pwsh -File .\windows.ps1 -Action Preview
```

Luego, en **PowerShell 7 como administrador**:

```powershell
pwsh -File .\windows.ps1 -Action Apply
pwsh -File .\windows.ps1 -Action Check
```

Abre Phoenix como lo haces habitualmente. Para apuntar a otra instalación de Discord, usa `-Executable 'C:\ruta\a\Discord.exe'` en `Preview`, `Apply` y `Check`. En equipos con más de un adaptador también puedes indicar `-InterfaceAlias 'Ethernet'` y `-LocalAddress '192.168.1.50'`. Usa el adaptador de una red de confianza.

La regla permite que cambie la IP remota, porque ProxiFyre conserva esa dirección en el paquete que redirige localmente. El permiso se limita al binario **ProxiFyre**, a los dos puertos de redirección activos y al adaptador y la IPv4 local seleccionados. Los puertos cambian si se reinicia ProxiFyre. Si cambia el adaptador, la IP local o el servicio, cierra Phoenix y vuelve a ejecutar **Apply**. El perfil usa IPv4 y el DNS normal de Windows. Para restaurar la configuración previa, ejecuta `pwsh -File .\windows.ps1 -Action Restore` como administrador y vuelve a abrir el cliente. [Instalador y listeners de ProxiFyre](https://github.com/wiresock/proxifyre/blob/v2.7.0/docs/installer.md)

Si ProxiFyre ya está funcionando con el ejecutable y el SOCKS TCP/UDP indicados, puedes aplicar solo las reglas de los puertos activos con `-Action Apply -KeepRunning`. Esto evita reiniciar la aplicación y el servicio durante una llamada.

### Linux

Se necesitan `iproute2`, `nftables`, `slirp4netns`, `runuser`, Node.js y `/dev/net/tun`. Por ejemplo, en Debian o Ubuntu los paquetes suelen ser `iproute2 nftables slirp4netns util-linux nodejs`. Comprueba que `node --version` indique 20 o superior. Cierra las instancias que ya estén abiertas.

```sh
node relay.mjs fetch --tool sing-box
node relay.mjs linux-config --output private/linux.json
sudo bash linux/run.sh bin/sing-box private/linux.json -- "$(command -v node)" "$PWD/relay.mjs" doctor --config "$PWD/private/client.json" --direct
```

Después del diagnóstico, lanza el ejecutable o el launcher real del cliente dentro de la sesión:

```sh
sudo --preserve-env=DISPLAY,WAYLAND_DISPLAY,XDG_RUNTIME_DIR,DBUS_SESSION_BUS_ADDRESS,XAUTHORITY \
  bash linux/run.sh bin/sing-box private/linux.json -- /ruta/al/launcher
```

El script ejecuta el cliente como el usuario de escritorio. El DNS de la sesión sale a través del relay mediante HTTPS. La política de salida de esa sesión bloquea la salida directa si se cae sing-box. Mantén la terminal abierta mientras uses el cliente y ciérralo normalmente al terminar. Si ya había una instancia abierta, ciérrala antes de probar. [Namespaces con slirp4netns](https://github.com/rootless-containers/slirp4netns/blob/master/slirp4netns.1.md) · [Interfaz aislada de sing-box](https://sing-box.sagernet.org/configuration/inbound/tun/)

### macOS

Usa una VM Linux con red NAT en el hipervisor. Instala el cliente dentro de la VM y sigue los pasos de Linux en el invitado. Si usas un Mac Apple Silicon, elige primero un cliente Linux arm64 compatible con tu instalación. Prueba el micrófono y la aceleración gráfica del invitado, que dependen del hipervisor.

## 4. Prueba voz y video

Haz una prueba con una segunda persona. Abre la llamada directa, la grupal y el canal de voz que te interesan y verifica que cada uno muestre **Voice Connected**. En cada uno, confirma voz en ambos sentidos, mira un directo y después comparte una ventana a 720p y 30 FPS. La confirmación del espectador es la que valida la transmisión. El indicador **LIVE** confirma que se anunció la sesión.

| Síntoma | Cómo aislarlo |
|---|---|
| `doctor` pasa TCP pero falla UDP | Revisa UDP en el firewall del proveedor, la ACL y que la IPv4 del cliente siga siendo la misma. Un reenvío OpenSSH `-D` no transporta UDP. |
| `doctor` pasa ambos y Phoenix queda en **RTC Connecting** | Comprueba `windows.ps1 -Action Check` y que se abrió el ejecutable seleccionado. En Linux vuelve a lanzar el cliente dentro del namespace. |
| Se ve un directo, pero el propio da **2007** | En el registro busca `no IP discovery answer` o `stream-reconnecting`. Si aparecen, diagnostica la ruta UDP antes de modificar resolución o codificador. Si hay cuadros codificados y enviados, contrasta con un espectador. |
| Se ve **2012** al mirar o el aviso regional | El 2012 indica espera agotada al iniciar la recepción. Discord también informa de una restricción regional que incluye enviar y ver video. Un TCP/UDP correcto no verifica acceso al video. |

[Códigos de Discord](https://support.discord.com/hc/en-us/articles/30952914470807) · [Disponibilidad de video en Brasil](https://support.discord.com/hc/en-us/articles/42704051358359)

### Qué mide `doctor`

Comprueba que una petición HTTPS validada sale con la IPv4 de la VPS y que un mensaje UDP SOCKS5 recibe respuesta de un resolver público. Con `--direct` prueba la red donde se ejecuta, por ejemplo el namespace Linux. No comprueba funciones de la cuenta ni captura contenido. Si tu VPS tiene una IP de entrada y otra de salida diferentes, indica su IPv4 pública de salida con `--expect-ip`.

Ejecuta `node relay.mjs scope-check` desde una terminal normal del host, fuera de la sesión aislada. Comprueba que ese proceso sigue usando un acceso HTTPS distinto al de la VPS. Para revisar Windows, combínalo con `windows.ps1 -Action Check`.

### Qué hay en el proyecto

- `relay.mjs` genera perfiles y claves, verifica los binarios descargados y prueba TCP y UDP.
- `windows.ps1` previsualiza, aplica, comprueba y restaura el perfil de Windows.
- `linux/run.sh` crea y elimina la sesión aislada de red.
- `server/` instala el relay Linux como servicio y conserva la configuración anterior si falla.
- `releases.json` fija versiones y hashes de los binarios de terceros. Este paquete no incluye binarios, perfiles privados ni credenciales.
