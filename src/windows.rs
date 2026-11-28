use crate::{
    CONNECTED_STATUS,
    config::{Preferences, Settings},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    mem::{offset_of, size_of},
    net::{Ipv4Addr, UdpSocket},
    os::windows::{ffi::OsStrExt, fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    ptr, thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
        MIB_UDPROW_OWNER_MODULE, MIB_UDPTABLE_OWNER_MODULE, TCP_TABLE_OWNER_PID_LISTENER,
        UDP_TABLE_OWNER_MODULE,
    },
    Networking::WinSock::AF_INET,
    System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_HANDLE,
        SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_START, SERVICE_STATUS_PROCESS, SERVICE_STOPPED, StartServiceW,
    },
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::Shell::ShellExecuteW,
};

const TASK: &str = "Relay Desk";
const NO_WINDOW: u32 = 0x0800_0000;

fn system_tool(name: &str) -> Result<PathBuf> {
    Ok(
        PathBuf::from(env::var_os("SystemRoot").context("Could not find SystemRoot.")?)
            .join("System32")
            .join(name),
    )
}

fn tool(name: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(system_tool(name)?)
        .args(args)
        .creation_flags(NO_WINDOW)
        .output()?;
    if !output.status.success() {
        let code = output.status.code().unwrap_or(-1);
        let error = String::from_utf8_lossy(if output.stderr.is_empty() {
            &output.stdout
        } else {
            &output.stderr
        });
        let summary: String = error.trim().chars().take(200).collect();
        bail!("{name} exited with code {code}. {summary}");
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn program_files() -> Result<PathBuf> {
    Ok(PathBuf::from(
        env::var_os("ProgramFiles").context("Could not find Program Files.")?,
    ))
}

pub fn install_dir() -> Result<PathBuf> {
    Ok(program_files()?.join("Relay Desk"))
}

pub fn status() -> String {
    install_dir()
        .ok()
        .and_then(|dir| fs::read_to_string(dir.join("status.txt")).ok())
        .map(|stored| display_status(&stored).to_owned())
        .unwrap_or_else(|| "Setup required".into())
}

fn display_status(stored: &str) -> &str {
    // Read status files written by the 0.1.0 Windows worker during upgrades.
    match stored {
        "Activo · solo Discord" => CONNECTED_STATUS,
        "Iniciando" => "Starting",
        "Detenido" => "Stopped",
        "Esperando la red o ProxiFyre" => "Waiting for the network or ProxiFyre",
        previous if previous.starts_with("Pendiente · ") => {
            "The relay needs attention. Save settings to update the background worker."
        }
        current => current,
    }
}

fn write_status(value: &str) {
    if let Ok(dir) = install_dir() {
        let path = dir.join("status.txt");
        if fs::read_to_string(&path).ok().as_deref() != Some(value) {
            let _ = fs::write(path, value);
        }
    }
}

pub fn report_error(error: &anyhow::Error) {
    write_status(&format!("Pending · {error}"));
}

fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}

pub fn elevate(action: &str, path: Option<&Path>) -> Result<()> {
    let exe = env::current_exe()?;
    let arguments = match path {
        Some(path) => format!("{action} \"{}\"", path.display()),
        None => action.to_owned(),
    };
    let verb = wide("runas".as_ref());
    let file = wide(exe.as_os_str());
    let args = wide(arguments.as_ref());
    // The OS owns the consent dialog. No secret is passed on the command line.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            args.as_ptr(),
            ptr::null(),
            0,
        )
    };
    ensure!((result as usize) > 32, "Windows did not approve the change.");
    Ok(())
}

fn secure_dir(path: &Path, read_by_users: bool) -> Result<()> {
    fs::create_dir_all(path)?;
    ensure!(
        fs::symlink_metadata(path)?.file_attributes() & 0x400 == 0,
        "The installation path is a link."
    );
    let path = path.to_str().context("Invalid installation path.")?;
    let mut args = vec![
        path,
        "/inheritance:r",
        "/grant:r",
        "*S-1-5-18:(OI)(CI)F",
        "*S-1-5-32-544:(OI)(CI)F",
    ];
    if read_by_users {
        args.push("*S-1-5-32-545:(OI)(CI)RX");
    }
    tool("icacls.exe", &args)?;
    Ok(())
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn account_sid() -> Result<String> {
    let output = tool("whoami.exe", &["/user", "/fo", "csv", "/nh"])?;
    let sid = output
        .split('"')
        .find(|part| {
            part.starts_with("S-1-")
                && part[4..]
                    .bytes()
                    .all(|ch| ch.is_ascii_digit() || ch == b'-')
        })
        .context("Could not find the Windows user SID.")?;
    Ok(sid.to_owned())
}

pub fn profile(path: &Path) -> Result<Settings> {
    let prefs: Preferences = serde_json::from_slice(&fs::read(path)?)?;
    Settings::import(&prefs)
}

pub fn setup(path: &Path) -> Result<()> {
    let settings = profile(path)?;
    let dir = install_dir()?;
    secure_dir(&dir, true)?;
    let private = dir.join("private");
    secure_dir(&private, false)?;
    let source = env::current_exe()?;
    let image = dir.join("relay-desk.exe");
    if !source.eq(&image) {
        if image.exists() {
            ensure!(
                private.join("settings.json").is_file()
                    && fs::symlink_metadata(&image)?.file_attributes() & 0x400 == 0,
                "The existing file does not appear to be a Relay Desk installation."
            );
            let _ = tool("schtasks.exe", &["/End", "/TN", TASK]);
        }
        let staged = dir.join(format!("relay-desk.{}.pending", std::process::id()));
        let mut input = fs::File::open(&source)?;
        let mut output = fs::File::create_new(&staged)?;
        io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        drop(output);
        let mut updated = fs::rename(&staged, &image);
        for _ in 0..10 {
            if !updated
                .as_ref()
                .is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied)
            {
                break;
            }
            thread::sleep(Duration::from_millis(200));
            updated = fs::rename(&staged, &image);
        }
        if let Err(error) = updated {
            let _ = fs::remove_file(&staged);
            return Err(error)
                .context("Close the installed copy of Relay Desk and save settings again.");
        }
    }

    // Refuse shared ProxiFyre profiles before touching the scheduled task.
    configure_proxifyre(&settings)?;
    let _ = tool("schtasks.exe", &["/End", "/TN", TASK]);
    fs::write(
        private.join("settings.json"),
        serde_json::to_vec_pretty(&settings)?,
    )?;
    let triggers = if settings.start_on_login {
        format!(
            "<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{}</UserId></LogonTrigger></Triggers>",
            account_sid()?
        )
    } else {
        String::new()
    };
    let task_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.3" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
{triggers}
<Principals><Principal id="Relay"><UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><RestartOnFailure><Interval>PT1M</Interval><Count>8</Count></RestartOnFailure></Settings>
<Actions Context="Relay"><Exec><Command>{}</Command><Arguments>--worker</Arguments></Exec></Actions>
</Task>"#,
        xml(image.to_str().context("Invalid installation path.")?)
    );
    let task = private.join("task.xml");
    let xml_bytes: Vec<_> = std::iter::once(0xfeffu16)
        .chain(task_xml.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    fs::write(&task, xml_bytes)?;
    tool(
        "schtasks.exe",
        &[
            "/Create",
            "/TN",
            TASK,
            "/XML",
            task.to_str().context("Invalid scheduled task path.")?,
            "/F",
        ],
    )?;
    write_status("Starting");
    tool("schtasks.exe", &["/Run", "/TN", TASK])?;
    Ok(())
}

pub fn control(start: bool) -> Result<()> {
    if start {
        tool("schtasks.exe", &["/Run", "/TN", TASK])?;
    } else {
        let settings: Settings =
            serde_json::from_slice(&fs::read(install_dir()?.join("private/settings.json"))?)?;
        ensure_active_profile(&settings)?;
        tool("schtasks.exe", &["/End", "/TN", TASK])?;
        tool("sc.exe", &["stop", "ProxiFyreService"])?;
    }
    write_status(if start { "Starting" } else { "Stopped" });
    Ok(())
}

fn matches_profile(config: &Value, settings: &Settings) -> bool {
    let Some([rule]) = config["proxies"].as_array().map(Vec::as_slice) else {
        return false;
    };
    let Some([name]) = rule["appNames"].as_array().map(Vec::as_slice) else {
        return false;
    };
    name.as_str()
        .zip(settings.discord.to_str())
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        && rule["socks5ProxyEndpoint"] == format!("127.0.0.1:{}", settings.local_port)
        && rule["supportedProtocols"]
            .as_array()
            .is_some_and(|items| items.contains(&json!("TCP")) && items.contains(&json!("UDP")))
        && config["dns"]["mode"] == "Direct"
}

fn ensure_active_profile(settings: &Settings) -> Result<()> {
    let path = program_files()?.join("ProxiFyre/app-config.json");
    let config = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(
        matches_profile(&config, settings),
        "ProxiFyre is missing its Discord-only profile. Check the configuration."
    );
    Ok(())
}

fn configure_proxifyre(settings: &Settings) -> Result<()> {
    let base = program_files()?.join("ProxiFyre");
    ensure!(
        base.join("ProxiFyre.exe").is_file(),
        "Install ProxiFyre 2.7 and its driver first."
    );
    let path = base.join("app-config.json");
    let original = fs::read(&path)?;
    let mut config: Value = serde_json::from_slice(&original)?;
    if matches_profile(&config, settings) {
        return Ok(());
    }
    let rules = config["proxies"]
        .as_array()
        .context("The ProxiFyre profile is invalid.")?;
    let discord = settings
        .discord
        .to_str()
        .context("Invalid Discord path.")?;
    if let [rule] = rules.as_slice() {
        let names = rule["appNames"]
            .as_array()
            .context("Could not verify which applications ProxiFyre routes.")?;
        ensure!(
            names.len() == 1
                && names[0]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(discord)),
            "ProxiFyre has rules for other apps. Create a separate profile."
        );
    } else if !rules.is_empty() {
        bail!("ProxiFyre has rules for other apps. Create a separate profile.");
    }
    let backup = install_dir()?.join("private/proxifyre-before.json");
    if !backup.exists() {
        fs::write(backup, original)?;
    }
    config["proxies"] = json!([{"id":"relay-desk","appNames":[discord],
        "socks5ProxyEndpoint":format!("127.0.0.1:{}",settings.local_port),"socks5Transport":"TCP",
        "supportedProtocols":["TCP","UDP"],"supportedAddressFamilies":["IPv4"]}]);
    config["dns"] = json!({"mode":"Direct"});
    config["bypassLan"] = json!(true);
    // The service reads this file at start. Existing working sessions take the earlier return.
    let _ = tool("sc.exe", &["stop", "ProxiFyreService"]);
    fs::write(path, serde_json::to_vec_pretty(&config)?)?;
    Ok(())
}

struct ServiceHandle(SC_HANDLE);

impl Drop for ServiceHandle {
    fn drop(&mut self) {
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}

fn service_pid() -> Result<u32> {
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let manager = ServiceHandle(manager);
    let name = wide("ProxiFyreService".as_ref());
    let service = unsafe {
        OpenServiceW(
            manager.0,
            name.as_ptr(),
            SERVICE_QUERY_STATUS | SERVICE_START,
        )
    };
    if service.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let service = ServiceHandle(service);
    let mut info = SERVICE_STATUS_PROCESS::default();
    let mut required = 0;
    let queried = unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            (&mut info as *mut SERVICE_STATUS_PROCESS).cast(),
            size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut required,
        )
    };
    if queried == 0 {
        return Err(io::Error::last_os_error().into());
    }
    if info.dwCurrentState == SERVICE_RUNNING {
        return Ok(info.dwProcessId);
    }
    if info.dwCurrentState == SERVICE_STOPPED
        && unsafe { StartServiceW(service.0, 0, ptr::null()) } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(0)
}

fn rows<T: Copy>(
    offset: usize,
    fetch: impl Fn(*mut std::ffi::c_void, &mut u32) -> u32,
) -> Result<Vec<T>> {
    let mut bytes = 0;
    fetch(ptr::null_mut(), &mut bytes);
    for _ in 0..3 {
        ensure!(
            bytes > 0 && bytes < 8_000_000,
            "Invalid connection table size."
        );
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let result = fetch(buffer.as_mut_ptr().cast(), &mut bytes);
        if result == 122 {
            continue;
        }
        if result != 0 {
            return Err(io::Error::from_raw_os_error(result as i32).into());
        }
        let count = buffer[0] as u32 as usize;
        ensure!(
            offset + count * size_of::<T>() <= buffer.len() * 8,
            "Incomplete connection table."
        );
        // Windows lays each row out using the corresponding repr(C) MIB table.
        return Ok(unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>().add(offset).cast::<T>(), count)
                .to_vec()
        });
    }
    bail!("The connection table changed while it was being read.")
}

fn listener_ports(pid: u32) -> Result<(u16, u16)> {
    let tcp = tcp_listeners()?;
    let udp = rows::<MIB_UDPROW_OWNER_MODULE>(
        offset_of!(MIB_UDPTABLE_OWNER_MODULE, table),
        |buf, size| unsafe {
            GetExtendedUdpTable(buf, size, 0, AF_INET as u32, UDP_TABLE_OWNER_MODULE, 0)
        },
    )?;
    let tcp: Vec<_> = tcp
        .into_iter()
        .filter(|row| row.dwOwningPid == pid && row.dwLocalAddr == 0)
        .collect();
    let mut udp: Vec<_> = udp
        .into_iter()
        .filter(|row| row.dwOwningPid == pid && row.dwLocalAddr == 0)
        .collect();
    udp.sort_by_key(|row| row.liCreateTimestamp);
    ensure!(
        tcp.len() == 1
            && !udp.is_empty()
            && (udp.len() == 1 || udp[0].liCreateTimestamp != udp[1].liCreateTimestamp),
        "Could not identify both ProxiFyre IPv4 listeners."
    );
    Ok((
        u16::from_be(tcp[0].dwLocalPort as u16),
        u16::from_be(udp[0].dwLocalPort as u16),
    ))
}

fn tcp_listeners() -> Result<Vec<MIB_TCPROW_OWNER_PID>> {
    rows::<MIB_TCPROW_OWNER_PID>(
        offset_of!(MIB_TCPTABLE_OWNER_PID, table),
        |buf, size| unsafe {
            GetExtendedTcpTable(
                buf,
                size,
                0,
                AF_INET as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        },
    )
}

fn route_ports(local: Ipv4Addr, tcp: u16, udp: u16) -> Result<()> {
    let path = program_files()?.join("ProxiFyre").join("ProxiFyre.exe");
    let program = format!("program={}", path.display());
    for (protocol, port) in [("TCP", tcp), ("UDP", udp)] {
        let rule = format!("name=ProxiFyre ({protocol}-In)");
        tool(
            "netsh.exe",
            &[
                "advfirewall",
                "firewall",
                "set",
                "rule",
                &rule,
                "dir=in",
                &program,
                &format!("protocol={protocol}"),
                "new",
                &format!("localport={port}"),
                &format!("localip={local}"),
                "remoteip=any",
                "edge=no",
                "enable=yes",
            ],
        )
        .with_context(|| format!("{protocol} rule for local destination {local}:{port}"))?;
    }
    Ok(())
}

fn local_relay_pid(port: u16) -> Result<Option<u32>> {
    let loopback = u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets());
    let listeners: Vec<_> = tcp_listeners()?
        .into_iter()
        .filter(|row| {
            (row.dwLocalAddr == loopback || row.dwLocalAddr == 0)
                && u16::from_be(row.dwLocalPort as u16) == port
        })
        .collect();
    if listeners.is_empty() {
        return Ok(None);
    }
    ensure!(
        listeners.len() == 1 && listeners[0].dwLocalAddr == loopback,
        "The relay port must be bound to 127.0.0.1 only."
    );
    Ok(Some(listeners[0].dwOwningPid))
}

fn allow_existing_relay(pid: u32) -> Result<()> {
    if pid == std::process::id() {
        return Ok(());
    }
    let mut buffer = [0u16; 2048];
    let mut length = buffer.len() as u32;
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let result = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut length) };
    let error = io::Error::last_os_error();
    unsafe {
        CloseHandle(handle);
    }
    if result == 0 {
        return Err(error.into());
    }
    let image = String::from_utf16(&buffer[..length as usize])?;
    let path = Path::new(&image);
    ensure!(
        image.as_bytes().get(1) == Some(&b':')
            && path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("sslocal.exe"))
            && fs::metadata(path)?.len() < 32 * 1024 * 1024,
        "Another application is using the relay port."
    );
    let digest = Sha256::digest(fs::read(path)?);
    let verified = [
        0xbd, 0xb0, 0xcf, 0x7e, 0x8b, 0x95, 0xf2, 0x9d, 0x9b, 0xf2, 0x0b, 0x35, 0x2b, 0x78, 0xe4,
        0x1a, 0x07, 0xf3, 0xe4, 0x19, 0x5c, 0x4c, 0xc2, 0xfb, 0xcf, 0x19, 0x05, 0x61, 0x71, 0xb8,
        0x54, 0xbc,
    ];
    ensure!(
        digest[..] == verified,
        "The running sslocal is not the verified version supported for migration."
    );
    Ok(())
}

pub fn worker() -> Result<()> {
    let path = install_dir()?.join("private/settings.json");
    let settings: Settings = serde_json::from_slice(&fs::read(path)?)?;
    settings.validate()?;
    configure_proxifyre(&settings)?;
    let mut observed = None;
    let mut relay_thread = None;
    let mut trusted_relay = None;
    let mut startup_checks = 0;
    let socks_json = settings.socks_json();
    loop {
        if relay_thread
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
        {
            if let Some(handle) = relay_thread.take() {
                let _ = handle.join();
            }
        }
        let relay_pid = local_relay_pid(settings.local_port);
        if relay_thread.is_none() && matches!(relay_pid, Ok(None)) {
            let cfg = socks_json.clone();
            relay_thread = Some(thread::spawn(move || serve_socks(&cfg)));
        }
        let current = (|| -> Result<Option<(u32, Ipv4Addr, u16, u16)>> {
            let Some(relay_pid) = relay_pid? else {
                return Ok(None);
            };
            if trusted_relay != Some(relay_pid) {
                allow_existing_relay(relay_pid)?;
                trusted_relay = Some(relay_pid);
            }
            let pid = service_pid()?;
            if pid == 0 {
                return Ok(None);
            }
            let probe = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
            probe.connect((settings.server, settings.server_port))?;
            let std::net::SocketAddr::V4(local) = probe.local_addr()? else {
                return Ok(None);
            };
            let (tcp, udp) = listener_ports(pid)?;
            let current = (pid, *local.ip(), tcp, udp);
            if observed != Some(current) {
                ensure_active_profile(&settings)?;
                route_ports(*local.ip(), tcp, udp)?;
            }
            Ok(Some(current))
        })();
        match current {
            Ok(Some(value)) => {
                observed = Some(value);
                write_status(CONNECTED_STATUS);
            }
            Ok(None) => write_status("Waiting for the network or ProxiFyre"),
            Err(error) => write_status(&format!("Pending · {error:#}")),
        }
        let delay = if observed.is_none() && startup_checks < 8 {
            startup_checks += 1;
            Duration::from_millis(700)
        } else {
            Duration::from_secs(12)
        };
        thread::sleep(delay);
    }
}

pub fn serve_socks(json: &str) -> Result<()> {
    use shadowsocks_service::{
        config::{Config, ConfigType},
        local,
    };
    let config = Config::load_from_json_str(json, ConfigType::Local)?;
    config.check_integrity()?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(local::run(config))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_worker_status_preserves_the_connected_state() {
        assert_eq!(display_status("Activo · solo Discord"), CONNECTED_STATUS);
        assert_eq!(display_status(CONNECTED_STATUS), CONNECTED_STATUS);
    }

    #[test]
    fn active_profile_must_be_exclusive_and_udp_enabled() {
        let settings = Settings {
            server: Ipv4Addr::new(8, 8, 8, 8),
            server_port: 18388,
            password: String::new(),
            local_port: 19052,
            discord: PathBuf::from(r"C:\Apps\Discord.exe"),
            start_on_login: true,
        };
        let config = json!({
            "proxies":[{"appNames":[settings.discord],"socks5ProxyEndpoint":"127.0.0.1:19052",
                "supportedProtocols":["TCP","UDP"]}],"dns":{"mode":"Direct"}
        });
        assert!(matches_profile(&config, &settings));
        let mut shared = config.clone();
        shared["proxies"][0]["appNames"] = json!([settings.discord, "browser.exe"]);
        assert!(!matches_profile(&shared, &settings));
        let mut tcp_only = config.clone();
        tcp_only["proxies"][0]["supportedProtocols"] = json!(["TCP"]);
        assert!(!matches_profile(&tcp_only, &settings));
        let mut shared_dns = config;
        shared_dns["dns"]["mode"] = json!("Proxy");
        assert!(!matches_profile(&shared_dns, &settings));
    }
}
