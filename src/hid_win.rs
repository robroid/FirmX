//! Pure-Rust Windows overlapped HID transport using `windows-sys`.
//! Avoids C build dependencies and matches the verified `MI_01&COL05`
//! (`UsagePage = 0xFF02`, `Usage = 0x0002`, 17-byte IN/OUT) endpoint.

use crate::protocol::{
    verify_checksum, ConnectionKind, DONGLE_4K_PIDS, KNOWN_PIDS, REPORT_ID, REPORT_LEN,
    USAGE_PAGE_VENDOR, USAGE_VENDOR, VID_COMPX, WIRED_PIDS,
};
use core::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FlushQueue, HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid,
    HidD_GetPreparsedData, HidD_GetProductString, HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS,
    HIDP_STATUS_SUCCESS, PHIDP_PREPARSED_DATA,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, FALSE, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE, TRUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::{CancelIo, CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

#[derive(Debug, Clone)]
pub struct DeviceIdentity {
    pub path: String,
    #[allow(dead_code)]
    pub vid: u16,
    #[allow(dead_code)]
    pub pid: u16,
    pub bcd_device: u16,
    #[allow(dead_code)]
    pub product: String,
}

impl DeviceIdentity {
    pub fn dongle_fw_string(&self) -> String {
        let major = (self.bcd_device >> 8) & 0xFF;
        let minor = self.bcd_device & 0xFF;
        format!("v{major}.{minor:02X}")
    }

    pub fn connection_kind(&self) -> ConnectionKind {
        if WIRED_PIDS.contains(&self.pid) {
            return ConnectionKind::Wired;
        }
        let upper = self.product.to_ascii_uppercase();
        if DONGLE_4K_PIDS.contains(&self.pid)
            || upper.contains("4K")
            || upper.contains("8K")
            || upper.contains("2K")
        {
            ConnectionKind::Dongle4K
        } else {
            ConnectionKind::Dongle1K
        }
    }
}

pub struct HidDevice {
    handle: HANDLE,
    pub info: DeviceIdentity,
    timeout_ms: u32,
}

// Safety: HANDLE is exclusively owned and only accessed by the single worker thread.
unsafe impl Send for HidDevice {}

impl Drop for HidDevice {
    fn drop(&mut self) {
        if self.handle != INVALID_HANDLE_VALUE && !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = INVALID_HANDLE_VALUE;
        }
    }
}

pub fn find_all_devices() -> Vec<DeviceIdentity> {
    unsafe {
        let mut guid: GUID = zeroed();
        HidD_GetHidGuid(&mut guid);

        let dev_info = SetupDiGetClassDevsW(
            &guid,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if dev_info == INVALID_HANDLE_VALUE as isize || dev_info == 0 {
            return Vec::new();
        }

        let mut results = Vec::new();
        let mut idx = 0u32;

        loop {
            let mut iface: SP_DEVICE_INTERFACE_DATA = zeroed();
            iface.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(dev_info, null(), &guid, idx, &mut iface) == FALSE {
                break;
            }
            idx += 1;

            let mut req_size = 0u32;
            SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                null_mut(),
                0,
                &mut req_size,
                null_mut(),
            );
            if req_size <= 4 {
                continue;
            }

            let mut buf = vec![0u8; req_size as usize];
            // cbSize for SP_DEVICE_INTERFACE_DETAIL_DATA_W is 8 on 64-bit Windows, 6 on 32-bit
            let cb_size: u32 = if size_of::<usize>() == 8 { 8 } else { 6 };
            buf[..4].copy_from_slice(&cb_size.to_ne_bytes());

            if SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                buf.as_mut_ptr() as *mut _,
                req_size,
                null_mut(),
                null_mut(),
            ) == FALSE
            {
                continue;
            }

            let wide_slice = std::slice::from_raw_parts(
                buf.as_ptr().add(4) as *const u16,
                (req_size as usize - 4) / 2,
            );
            let nul_pos = wide_slice.iter().position(|&c| c == 0).unwrap_or(wide_slice.len());
            let path = String::from_utf16_lossy(&wide_slice[..nul_pos]);
            let low = path.to_ascii_lowercase();

            if !low.contains(&format!("vid_{VID_COMPX:04x}")) {
                continue;
            }

            let wide_z: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let h = CreateFileW(
                wide_z.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            if h == INVALID_HANDLE_VALUE || h.is_null() {
                continue;
            }

            let mut attrs: HIDD_ATTRIBUTES = zeroed();
            attrs.Size = size_of::<HIDD_ATTRIBUTES>() as u32;
            let got_attrs = HidD_GetAttributes(h, &mut attrs) != 0;

            let mut ppd: PHIDP_PREPARSED_DATA = 0;
            let matched = if got_attrs
                && attrs.VendorID == VID_COMPX
                && KNOWN_PIDS.contains(&attrs.ProductID)
                && HidD_GetPreparsedData(h, &mut ppd) != 0
            {
                let mut caps: HIDP_CAPS = zeroed();
                let ok = HidP_GetCaps(ppd, &mut caps) == HIDP_STATUS_SUCCESS
                    && caps.UsagePage == USAGE_PAGE_VENDOR
                    && caps.Usage == USAGE_VENDOR
                    && caps.InputReportByteLength as usize == REPORT_LEN
                    && caps.OutputReportByteLength as usize == REPORT_LEN;
                HidD_FreePreparsedData(ppd);
                ok
            } else {
                false
            };

            if matched {
                let mut prod_buf = [0u16; 128];
                let product = if HidD_GetProductString(
                    h,
                    prod_buf.as_mut_ptr() as *mut c_void,
                    (prod_buf.len() * 2) as u32,
                ) != 0
                {
                    let len = prod_buf.iter().position(|&c| c == 0).unwrap_or(prod_buf.len());
                    String::from_utf16_lossy(&prod_buf[..len])
                } else {
                    "AJAZZ 2.4G 4K".to_string()
                };

                results.push(DeviceIdentity {
                    path,
                    vid: attrs.VendorID,
                    pid: attrs.ProductID,
                    bcd_device: attrs.VersionNumber,
                    product,
                });
            }

            CloseHandle(h);
        }

        SetupDiDestroyDeviceInfoList(dev_info);

        // Priority: Wired mouse (so charging & wired settings take precedence over idle dongle)
        // -> 4K receiver -> 1K receiver
        results.sort_by_key(|d| match d.connection_kind() {
            ConnectionKind::Wired => 0u8,
            ConnectionKind::Dongle4K => 1u8,
            ConnectionKind::Dongle1K => 2u8,
            ConnectionKind::Disconnected => 3u8,
        });
        results
    }
}

#[allow(dead_code)]
pub fn find_device() -> Option<DeviceIdentity> {
    find_all_devices().into_iter().next()
}

impl HidDevice {
    #[allow(dead_code)]
    pub fn open(timeout_ms: u32) -> Result<Self, String> {
        let info = find_device()
            .ok_or_else(|| "AJAZZ mouse or receiver not found (VID 0x3554)".to_string())?;
        Self::open_identity(info, timeout_ms)
    }

    pub fn open_identity(info: DeviceIdentity, timeout_ms: u32) -> Result<Self, String> {
        let wide_z: Vec<u16> = info.path.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = unsafe {
            CreateFileW(
                wide_z.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            let err = unsafe { GetLastError() };
            return Err(format!("Failed to open HID device (Win32 error {err})"));
        }
        Ok(Self {
            handle,
            info,
            timeout_ms,
        })
    }

    pub fn xfer(
        &self,
        req: &[u8; REPORT_LEN],
        retries: usize,
    ) -> Result<([u8; REPORT_LEN], f32), (String, bool)> {
        let mut last_err = String::new();
        let mut fatal = false;
        for attempt in 0..=retries {
            match self.xfer_once(req) {
                Ok(ok) => return Ok(ok),
                Err((e, is_fatal)) => {
                    last_err = e;
                    fatal = is_fatal;
                    if is_fatal {
                        break;
                    }
                    if attempt < retries {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
            }
        }
        Err((last_err, fatal))
    }

    fn xfer_once(&self, req: &[u8; REPORT_LEN]) -> Result<([u8; REPORT_LEN], f32), (String, bool)> {
        let started = Instant::now();
        unsafe {
            HidD_FlushQueue(self.handle);

            // --- Overlapped Write ---
            let ev_w = CreateEventW(null(), TRUE, FALSE, null());
            if ev_w.is_null() {
                return Err(("CreateEventW (write) failed".to_string(), false));
            }
            let mut ov_w: OVERLAPPED = zeroed();
            ov_w.hEvent = ev_w;
            let mut written = 0u32;
            let ok = WriteFile(
                self.handle,
                req.as_ptr(),
                REPORT_LEN as u32,
                &mut written,
                &mut ov_w,
            );
            if ok == FALSE {
                let err = GetLastError();
                if err == ERROR_IO_PENDING {
                    if WaitForSingleObject(ev_w, self.timeout_ms) == WAIT_OBJECT_0 {
                        if GetOverlappedResult(self.handle, &ov_w, &mut written, FALSE) == FALSE {
                            let rerr = GetLastError();
                            CloseHandle(ev_w);
                            return Err((format!("Write error {rerr}"), is_disconnect_err(rerr)));
                        }
                    } else {
                        let (_, rerr) = cancel_and_drain_overlapped(self.handle, &mut ov_w);
                        CloseHandle(ev_w);
                        if rerr != 0 && is_disconnect_err(rerr) {
                            return Err((format!("Write error {rerr}"), true));
                        }
                        return Err(("Write timeout".to_string(), false));
                    }
                } else {
                    CloseHandle(ev_w);
                    return Err((format!("Write error {err}"), is_disconnect_err(err)));
                }
            }
            CloseHandle(ev_w);

            // --- Overlapped Read (skip unrelated inbound notifications) ---
            for _ in 0..6 {
                let ev_r = CreateEventW(null(), TRUE, FALSE, null());
                if ev_r.is_null() {
                    return Err(("CreateEventW (read) failed".to_string(), false));
                }
                let mut ov_r: OVERLAPPED = zeroed();
                ov_r.hEvent = ev_r;
                let mut buf = [0u8; REPORT_LEN];
                let mut read_n = 0u32;
                let ok = ReadFile(
                    self.handle,
                    buf.as_mut_ptr(),
                    REPORT_LEN as u32,
                    &mut read_n,
                    &mut ov_r,
                );
                if ok == FALSE {
                    let err = GetLastError();
                    if err == ERROR_IO_PENDING {
                        if WaitForSingleObject(ev_r, self.timeout_ms) == WAIT_OBJECT_0 {
                            if GetOverlappedResult(self.handle, &ov_r, &mut read_n, FALSE) == FALSE {
                                let rerr = GetLastError();
                                CloseHandle(ev_r);
                                return Err((format!("Read error {rerr}"), is_disconnect_err(rerr)));
                            }
                        } else {
                            let (_, rerr) = cancel_and_drain_overlapped(self.handle, &mut ov_r);
                            CloseHandle(ev_r);
                            if rerr != 0 && is_disconnect_err(rerr) {
                                return Err((format!("Read error {rerr}"), true));
                            }
                            return Err(("Timeout (mouse asleep or busy)".to_string(), false));
                        }
                    } else {
                        CloseHandle(ev_r);
                        return Err((format!("Read error {err}"), is_disconnect_err(err)));
                    }
                }
                CloseHandle(ev_r);

                if read_n as usize == REPORT_LEN && buf[0] == REPORT_ID && buf[1] == req[1] {
                    if !verify_checksum(&buf) {
                        return Err(("Checksum mismatch".to_string(), false));
                    }
                    let ms = started.elapsed().as_secs_f32() * 1000.0;
                    return Ok((buf, ms));
                }
            }
        }
        Err(("No matching response frame".to_string(), false))
    }
}

/// Cancels a pending overlapped HID operation and blocks until the kernel driver
/// finishes releasing `ov` and its associated stack buffer, preventing stack corruption.
unsafe fn cancel_and_drain_overlapped(handle: HANDLE, ov: &mut OVERLAPPED) -> (bool, u32) {
    const ERROR_NOT_FOUND: u32 = 1168;
    const ERROR_OPERATION_ABORTED: u32 = 995;

    let cancelled = CancelIoEx(handle, ov);
    if cancelled == FALSE {
        let cerr = GetLastError();
        if cerr != ERROR_NOT_FOUND {
            let _ = CancelIo(handle);
        }
    }

    let mut transferred = 0u32;
    let ok = GetOverlappedResult(handle, ov, &mut transferred, TRUE);
    if ok != FALSE {
        (true, 0)
    } else {
        let err = GetLastError();
        if err == ERROR_OPERATION_ABORTED || err == ERROR_NOT_FOUND {
            (false, 0)
        } else {
            (false, err)
        }
    }
}

fn is_disconnect_err(code: u32) -> bool {
    // ERROR_DEVICE_NOT_CONNECTED (1167), ERROR_GEN_FAILURE (31), ERROR_INVALID_HANDLE (6), ERROR_BAD_COMMAND (22)
    matches!(code, 6 | 22 | 31 | 1167 | 55)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(pid: u16, product: &str) -> DeviceIdentity {
        DeviceIdentity {
            path: String::new(),
            vid: VID_COMPX,
            pid,
            bcd_device: 0x0126,
            product: product.to_string(),
        }
    }

    #[test]
    fn classifies_4k_1k_and_wired_connections() {
        let d4k = id(0xF567, "AJAZZ 2.4G 4K").connection_kind();
        assert_eq!(d4k, ConnectionKind::Dongle4K);
        assert!(d4k.has_receiver_led());
        assert!(d4k.supports_high_polling());

        let d1k = id(0xF501, "AJAZZ 2.4G Receiver").connection_kind();
        assert_eq!(d1k, ConnectionKind::Dongle1K);
        assert!(!d1k.has_receiver_led());
        assert!(!d1k.supports_high_polling());

        let wired = id(0xF500, "AJAZZ AJ139 PRO").connection_kind();
        assert_eq!(wired, ConnectionKind::Wired);
        assert!(!wired.has_receiver_led());
        assert!(!wired.supports_high_polling());
    }
}
