//! Minimal binding to WinDivert 2.2, loaded at run time from the folder of relay-desk.exe so
//! the interface still opens when the DLL is missing.

use anyhow::{Context, Result, bail};
use std::{
    ffi::{CStr, CString, c_void},
    io,
    mem::transmute,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    System::LibraryLoader::{GetProcAddress, LoadLibraryW},
};

pub const LAYER_NETWORK: i32 = 0;
pub const LAYER_SOCKET: i32 = 3;
pub const FLAG_SNIFF: u64 = 0x1;
pub const FLAG_RECV_ONLY: u64 = 0x4;
pub const EVENT_SOCKET_CLOSE: u8 = 7;
/// Largest packet WinDivert hands out (`WINDIVERT_MTU_MAX`).
pub const MTU_MAX: usize = 40 + 0xffff;

const OUTBOUND: u32 = 1 << 17;
const LOOPBACK: u32 = 1 << 18;

/// `WINDIVERT_ADDRESS`: timestamp, bit fields, and 64 bytes of layer data.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Address {
    timestamp: i64,
    flags: u32,
    reserved: u32,
    data: [u8; 64],
}

impl Address {
    /// An inbound network-layer packet for the given interface and sub-interface.
    pub fn inbound(interface: (u32, u32)) -> Self {
        let mut address = Self {
            timestamp: 0,
            flags: 0,
            reserved: 0,
            data: [0; 64],
        };
        address.data[..4].copy_from_slice(&interface.0.to_ne_bytes());
        address.data[4..8].copy_from_slice(&interface.1.to_ne_bytes());
        address
    }

    /// An outbound loopback packet; Windows routes it by its destination.
    pub fn loopback() -> Self {
        let mut address = Self::inbound((0, 0));
        address.flags = OUTBOUND | LOOPBACK;
        address
    }

    pub fn is_loopback(&self) -> bool {
        self.flags & LOOPBACK != 0
    }

    pub fn event(&self) -> u8 {
        (self.flags >> 8) as u8
    }

    pub fn interface(&self) -> (u32, u32) {
        (self.u32_at(0), self.u32_at(4))
    }

    pub fn socket_process(&self) -> u32 {
        self.u32_at(16)
    }

    pub fn socket_local_port(&self) -> u16 {
        u16::from_ne_bytes([self.data[52], self.data[53]])
    }

    pub fn socket_protocol(&self) -> u8 {
        self.data[56]
    }

    fn u32_at(&self, offset: usize) -> u32 {
        u32::from_ne_bytes(
            self.data[offset..offset + 4]
                .try_into()
                .expect("four bytes"),
        )
    }
}

struct Api {
    open: unsafe extern "C" fn(*const u8, i32, i16, u64) -> HANDLE,
    recv: unsafe extern "C" fn(HANDLE, *mut c_void, u32, *mut u32, *mut Address) -> i32,
    send: unsafe extern "C" fn(HANDLE, *const c_void, u32, *mut u32, *const Address) -> i32,
    close: unsafe extern "C" fn(HANDLE) -> i32,
    checksums: unsafe extern "C" fn(*mut c_void, u32, *mut Address, u64) -> i32,
    compile: unsafe extern "C" fn(*const u8, i32, *mut u8, u32, *mut *const u8, *mut u32) -> i32,
}

static API: OnceLock<Api> = OnceLock::new();

fn api() -> &'static Api {
    API.get()
        .expect("WinDivert is loaded before any handle opens")
}

/// Loads WinDivert.dll by full path; the driver file must sit next to it.
pub fn load(folder: &Path) -> Result<()> {
    let path: Vec<u16> = folder
        .join("WinDivert.dll")
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let module = unsafe { LoadLibraryW(path.as_ptr()) };
    if module.is_null() {
        return Err(io::Error::last_os_error())
            .context("Could not load WinDivert.dll. Reinstall Relay Desk from the full download.");
    }
    let symbol = |name: &str| {
        let name = CString::new(name).expect("symbol names have no NUL");
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .with_context(|| format!("WinDivert.dll does not export {}.", name.to_string_lossy()))
    };
    // SAFETY: each symbol has the C signature declared in windivert.h 2.2.
    let api = unsafe {
        Api {
            open: transmute(symbol("WinDivertOpen")?),
            recv: transmute(symbol("WinDivertRecv")?),
            send: transmute(symbol("WinDivertSend")?),
            close: transmute(symbol("WinDivertClose")?),
            checksums: transmute(symbol("WinDivertHelperCalcChecksums")?),
            compile: transmute(symbol("WinDivertHelperCompileFilter")?),
        }
    };
    let _ = API.set(api);
    Ok(())
}

pub struct Handle(HANDLE);

// WinDivert handles accept concurrent receive and send calls from several threads.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    pub fn open(filter: &str, layer: i32, flags: u64) -> Result<Self> {
        let filter = CString::new(filter)?;
        let handle = unsafe { (api().open)(filter.as_ptr().cast(), layer, 0, flags) };
        if handle == INVALID_HANDLE_VALUE {
            let error = io::Error::last_os_error();
            filter_error(&filter, layer)?;
            return Err(error).context("WinDivert could not start the capture");
        }
        Ok(Self(handle))
    }

    pub fn recv(&self, buffer: &mut [u8]) -> io::Result<(usize, Address)> {
        let mut address = Address::inbound((0, 0));
        let mut len = 0;
        let received = unsafe {
            (api().recv)(
                self.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut len,
                &mut address,
            )
        };
        if received == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((len as usize, address))
    }

    /// Recomputes the checksums, then injects the packet.
    pub fn send(&self, packet: &mut [u8], address: &mut Address) -> io::Result<()> {
        unsafe { (api().checksums)(packet.as_mut_ptr().cast(), packet.len() as u32, address, 0) };
        self.pass(packet, address)
    }

    /// Injects a packet as it is.
    pub fn pass(&self, packet: &[u8], address: &Address) -> io::Result<()> {
        let sent = unsafe {
            (api().send)(
                self.0,
                packet.as_ptr().cast(),
                packet.len() as u32,
                ptr::null_mut(),
                address,
            )
        };
        if sent == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Explains why WinDivert rejects a filter, which it otherwise reports as an invalid parameter.
fn filter_error(filter: &CStr, layer: i32) -> Result<()> {
    let mut message = ptr::null();
    let mut position = 0;
    let compiled = unsafe {
        (api().compile)(
            filter.as_ptr().cast(),
            layer,
            ptr::null_mut(),
            0,
            &mut message,
            &mut position,
        )
    };
    if compiled != 0 {
        return Ok(());
    }
    let message = unsafe { CStr::from_ptr(message.cast()) }.to_string_lossy();
    bail!("WinDivert rejected the capture filter at character {position}: {message}.")
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (api().close)(self.0) };
    }
}
