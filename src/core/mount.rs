//! Windows disc mounting.
//!
//! Preferred path: attach the ISO with virtdisk.dll's native ISO provider.
//! That requires SE_MANAGE_VOLUME_PRIVILEGE, so when Tray is running
//! unelevated we fall back to the shell's own "Mount" verb (the same path
//! Explorer uses) and discover the new drive letter by diffing CD-ROM drives.

use anyhow::{Context, Result, bail};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GENERIC_READ, HANDLE, WIN32_ERROR,
};
use windows::Win32::Security::{
    CheckTokenMembership, CreateWellKnownSid, PSID, WinBuiltinAdministratorsSid,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, DeleteVolumeMountPointW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW,
    OPEN_EXISTING, QueryDosDeviceW, SetVolumeMountPointW,
};
use windows::Win32::Storage::Vhd::{
    ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME, ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY,
    ATTACH_VIRTUAL_DISK_PARAMETERS, ATTACH_VIRTUAL_DISK_PARAMETERS_0,
    ATTACH_VIRTUAL_DISK_PARAMETERS_0_0, ATTACH_VIRTUAL_DISK_VERSION_1,
    AttachVirtualDisk, DETACH_VIRTUAL_DISK_FLAG_NONE, DetachVirtualDisk,
    GetVirtualDiskPhysicalPath, OPEN_VIRTUAL_DISK_FLAG_NONE, OPEN_VIRTUAL_DISK_PARAMETERS,
    OPEN_VIRTUAL_DISK_PARAMETERS_0, OPEN_VIRTUAL_DISK_PARAMETERS_0_0, OPEN_VIRTUAL_DISK_VERSION_1,
    OpenVirtualDisk, VIRTUAL_DISK_ACCESS_DETACH, VIRTUAL_DISK_ACCESS_READ, VIRTUAL_STORAGE_TYPE,
    VIRTUAL_STORAGE_TYPE_DEVICE_ISO, VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::IOCTL_STORAGE_EJECT_MEDIA;
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{BOOL, PCWSTR, PWSTR};

const DRIVE_CDROM: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountMethod {
    Native,
    Shell,
}

impl MountMethod {
    pub fn label(self) -> &'static str {
        match self {
            MountMethod::Native => "native",
            MountMethod::Shell => "shell",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Mounted {
    pub drive: char,
    pub method: MountMethod,
    pub physical: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CdRom {
    pub letter: char,
    pub label: Option<String>,
    pub file_system: String,
    pub has_media: bool,
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

fn drive_bit(letter: char) -> u32 {
    let idx = (letter.to_ascii_uppercase() as u8).saturating_sub(b'A');
    1u32 << idx.min(31)
}

pub fn drive_exists(letter: char) -> bool {
    unsafe { GetLogicalDrives() & drive_bit(letter) != 0 }
}

pub fn drive_type(letter: char) -> u32 {
    let root = wide(format!("{}:\\", letter.to_ascii_uppercase()));
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }
}

pub fn is_cdrom(letter: char) -> bool {
    drive_type(letter) == DRIVE_CDROM
}

pub fn volume_label(letter: char) -> Option<String> {
    let root = wide(format!("{}:\\", letter.to_ascii_uppercase()));
    let mut name = [0u16; 256];
    let mut fs = [0u16; 64];
    let ok = unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            Some(&mut name),
            None,
            None,
            None,
            Some(&mut fs),
        )
        .is_ok()
    };
    if ok {
        let label = from_wide(&name);
        if label.is_empty() { None } else { Some(label) }
    } else {
        None
    }
}

pub fn cdrom_drives() -> Vec<CdRom> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        if !is_cdrom(letter) {
            continue;
        }
        let root = wide(format!("{letter}:\\"));
        let mut name = [0u16; 256];
        let mut fs = [0u16; 64];
        let ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(root.as_ptr()),
                Some(&mut name),
                None,
                None,
                None,
                Some(&mut fs),
            )
            .is_ok()
        };
        out.push(CdRom {
            letter,
            label: if ok {
                let l = from_wide(&name);
                if l.is_empty() { None } else { Some(l) }
            } else {
                None
            },
            file_system: from_wide(&fs),
            has_media: ok,
        });
    }
    out
}

pub fn cdrom_letters() -> Vec<char> {
    cdrom_drives().into_iter().map(|d| d.letter).collect()
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut sid = [0u8; 68];
        let mut size = sid.len() as u32;
        if CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            None,
            Some(PSID(sid.as_mut_ptr() as *mut _)),
            &mut size,
        )
        .is_err()
        {
            return false;
        }
        let mut member = BOOL(0);
        if CheckTokenMembership(None, PSID(sid.as_mut_ptr() as *mut _), &mut member).is_err() {
            return false;
        }
        member.as_bool()
    }
}

fn storage_type() -> VIRTUAL_STORAGE_TYPE {
    VIRTUAL_STORAGE_TYPE {
        DeviceId: VIRTUAL_STORAGE_TYPE_DEVICE_ISO,
        VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT,
    }
}

fn open_params() -> OPEN_VIRTUAL_DISK_PARAMETERS {
    OPEN_VIRTUAL_DISK_PARAMETERS {
        Version: OPEN_VIRTUAL_DISK_VERSION_1,
        Anonymous: OPEN_VIRTUAL_DISK_PARAMETERS_0 {
            Version1: OPEN_VIRTUAL_DISK_PARAMETERS_0_0 { RWDepth: 1 },
        },
    }
}

fn attach_params() -> ATTACH_VIRTUAL_DISK_PARAMETERS {
    ATTACH_VIRTUAL_DISK_PARAMETERS {
        Version: ATTACH_VIRTUAL_DISK_VERSION_1,
        Anonymous: ATTACH_VIRTUAL_DISK_PARAMETERS_0 {
            Version1: ATTACH_VIRTUAL_DISK_PARAMETERS_0_0 { Reserved: 0 },
        },
    }
}

fn device_tail(s: &str) -> String {
    s.trim()
        .to_ascii_uppercase()
        .rsplit('\\')
        .next()
        .unwrap_or("")
        .to_string()
}

fn physical_path(handle: HANDLE) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let err = unsafe { GetVirtualDiskPhysicalPath(handle, &mut size, PWSTR(buf.as_mut_ptr())) };
    if err == ERROR_SUCCESS {
        Some(from_wide(&buf))
    } else {
        None
    }
}

fn letter_for_device(tail: &str) -> Option<char> {
    if tail.is_empty() {
        return None;
    }
    for i in 0..26u32 {
        let letter = (b'A' + i as u8) as char;
        if !drive_exists(letter) {
            continue;
        }
        let key = wide(format!("{}:", letter));
        let mut target = [0u16; 512];
        let n = unsafe { QueryDosDeviceW(PCWSTR(key.as_ptr()), Some(&mut target)) };
        if n == 0 {
            continue;
        }
        let t = from_wide(&target);
        if device_tail(&t) == tail {
            return Some(letter);
        }
    }
    None
}

fn wait_for_physical_letter(handle: HANDLE, timeout: Duration) -> Option<(char, String)> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if let Some(path) = physical_path(handle) {
            let tail = device_tail(&path);
            if let Some(letter) = letter_for_device(&tail) {
                return Some((letter, path));
            }
        }
        sleep(Duration::from_millis(120));
    }
    None
}

/// Native ISO attach. Returns the drive letter on success.
fn direct_attach(iso: &Path) -> std::result::Result<Mounted, WIN32_ERROR> {
    let path_w = wide(iso.as_os_str());
    let st = storage_type();
    let op = open_params();
    let mut handle = HANDLE::default();
    let access = VIRTUAL_DISK_ACCESS_READ;
    let err = unsafe {
        OpenVirtualDisk(
            &st,
            PCWSTR(path_w.as_ptr()),
            access,
            OPEN_VIRTUAL_DISK_FLAG_NONE,
            Some(&op),
            &mut handle,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(err);
    }

    let ap = attach_params();
    let flags = ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY | ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME;
    let err = unsafe { AttachVirtualDisk(handle, None, flags, 0, Some(&ap), None) };
    if err != ERROR_SUCCESS {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return Err(err);
    }

    let got = wait_for_physical_letter(handle, Duration::from_secs(10));
    unsafe {
        let _ = CloseHandle(handle);
    }
    match got {
        Some((drive, physical)) => Ok(Mounted {
            drive,
            method: MountMethod::Native,
            physical: Some(physical),
        }),
        None => {
            let _ = direct_detach(iso);
            Err(ERROR_FILE_NOT_FOUND)
        }
    }
}

pub fn direct_detach(iso: &Path) -> Result<()> {
    let path_w = wide(iso.as_os_str());
    let st = storage_type();
    let mut handle = HANDLE::default();
    let err = unsafe {
        OpenVirtualDisk(
            &st,
            PCWSTR(path_w.as_ptr()),
            VIRTUAL_DISK_ACCESS_DETACH,
            OPEN_VIRTUAL_DISK_FLAG_NONE,
            None,
            &mut handle,
        )
    };
    if err != ERROR_SUCCESS {
        bail!("OpenVirtualDisk for detach failed (error {})", err.0);
    }
    let err = unsafe { DetachVirtualDisk(handle, DETACH_VIRTUAL_DISK_FLAG_NONE, 0) };
    unsafe {
        let _ = CloseHandle(handle);
    }
    if err != ERROR_SUCCESS {
        bail!("DetachVirtualDisk failed (error {})", err.0);
    }
    Ok(())
}

fn shell_verb(verb: &str, target: &OsStr) -> Result<()> {
    let verb_w = wide(verb);
    let target_w = wide(target);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(target_w.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).context("ShellExecuteEx failed")?;
        if !info.hProcess.is_invalid() {
            let _ = CloseHandle(info.hProcess);
        }
    }
    Ok(())
}

fn wait_for_new_drive(before: &[char], timeout: Duration) -> Option<char> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if let Some(letter) = cdrom_letters().into_iter().find(|l| !before.contains(l)) {
            return Some(letter);
        }
        sleep(Duration::from_millis(180));
    }
    None
}

/// Ask the Windows shell to mount the ISO (no elevation prompt).
fn shell_mount(iso: &Path) -> Result<Mounted> {
    let before = cdrom_letters();
    shell_verb("Mount", iso.as_os_str()).context("the shell refused the Mount verb")?;
    if let Some(drive) = wait_for_new_drive(&before, Duration::from_secs(15)) {
        return Ok(Mounted {
            drive,
            method: MountMethod::Shell,
            physical: None,
        });
    }
    // The shell may have mounted to a letter that existed but had no media.
    if before.iter().all(|l| volume_label(*l).is_none()) {
        if let Some(letter) = cdrom_letters().into_iter().find(|l| volume_label(*l).is_some()) {
            return Ok(Mounted {
                drive: letter,
                method: MountMethod::Shell,
                physical: None,
            });
        }
    }
    bail!("Windows did not produce a new CD-ROM drive");
}

pub fn mount_iso(iso: &Path) -> Result<Mounted> {
    if std::env::var_os("TRAY_FORCE_SHELL").is_some() {
        return shell_mount(iso);
    }
    match direct_attach(iso) {
        Ok(m) => return Ok(m),
        Err(err) => {
            let native = format!("error {}", err.0);
            match shell_mount(iso) {
                Ok(m) => return Ok(m),
                Err(shell_err) => {
                    bail!(
                        "could not mount the disc\n  native attach: {native}\n  shell mount: {shell_err}"
                    );
                }
            }
        }
    }
}

fn eject_ioctl(letter: char) -> Result<()> {
    let path = wide(format!("\\\\.\\{}:", letter.to_ascii_uppercase()));
    let handle = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .context("opening the optical drive")?
    };
    let res = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_EJECT_MEDIA,
            None,
            0,
            None,
            0,
            None,
            None,
        )
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    res.context("IOCTL_STORAGE_EJECT_MEDIA failed")
}

fn wait_for_media_gone(letter: char, timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if !drive_exists(letter) || volume_label(letter).is_none() {
            return true;
        }
        sleep(Duration::from_millis(150));
    }
    !drive_exists(letter) || volume_label(letter).is_none()
}

/// Detach every permanent attachment of the same ISO. Windows allows the same
/// image to be attached more than once, and each detach removes one.
pub fn detach_all(iso: &Path) -> usize {
    let mut n = 0;
    for _ in 0..6 {
        if direct_detach(iso).is_ok() {
            n += 1;
            sleep(Duration::from_millis(120));
        } else {
            break;
        }
    }
    n
}

/// Eject a mounted disc. Tries the kernel media-eject ioctl first (works
/// unelevated), then native detach, then the shell's Eject/Unmount verbs.
pub fn eject_drive(letter: char, iso_hint: Option<&Path>) -> Result<String> {
    let letter = letter.to_ascii_uppercase();
    if !drive_exists(letter) {
        return Ok("already gone".into());
    }

    if eject_ioctl(letter).is_ok() && wait_for_media_gone(letter, Duration::from_secs(4)) {
        if let Some(iso) = iso_hint {
            let n = detach_all(iso);
            if n > 0 {
                wait_for_media_gone(letter, Duration::from_secs(2));
                return Ok(format!("eject + detached {} drive(s)", n));
            }
        }
        return Ok("eject".into());
    }

    if let Some(iso) = iso_hint {
        if iso.exists() && direct_detach(iso).is_ok() && wait_for_media_gone(letter, Duration::from_secs(3))
        {
            let _ = detach_all(iso);
            return Ok("native detach".into());
        }
    }

    let root = std::ffi::OsString::from(format!("{letter}:\\"));
    for verb in ["Eject", "Unmount"] {
        if shell_verb(verb, &root).is_ok() && wait_for_media_gone(letter, Duration::from_secs(3)) {
            if let Some(iso) = iso_hint {
                let _ = detach_all(iso);
            }
            return Ok(format!("shell {verb}"));
        }
    }

    if let Some(iso) = iso_hint {
        for verb in ["Unmount", "Eject"] {
            if shell_verb(verb, iso.as_os_str()).is_ok()
                && wait_for_media_gone(letter, Duration::from_secs(3))
            {
                let _ = detach_all(iso);
                return Ok(format!("shell {verb}"));
            }
        }
    }

    bail!("Windows would not eject drive {}", letter)
}

/// Move an already-mounted volume onto a preferred drive letter.
pub fn remount_to(current: char, target: char) -> Result<()> {
    if current.eq_ignore_ascii_case(&target) {
        return Ok(());
    }
    if drive_exists(target) {
        bail!("{}: is already in use", target.to_ascii_uppercase());
    }
    let src_root = wide(format!("{}:\\", current.to_ascii_uppercase()));
    let mut volume = [0u16; 64];
    unsafe {
        GetVolumeNameForVolumeMountPointW(PCWSTR(src_root.as_ptr()), &mut volume)
            .context("could not resolve the mounted volume")?;
    }
    let dst_root = wide(format!("{}:\\", target.to_ascii_uppercase()));
    unsafe {
        SetVolumeMountPointW(PCWSTR(dst_root.as_ptr()), PCWSTR(volume.as_ptr()))
            .context("could not assign the requested drive letter")?;
        let _ = DeleteVolumeMountPointW(PCWSTR(src_root.as_ptr()));
    }
    Ok(())
}

pub fn open_drive(letter: char) -> Result<()> {    let target = wide(format!("{}:\\", letter.to_ascii_uppercase()));
    let verb = wide("open");
    let h = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if h.0 as usize <= 32 {
        bail!("could not open drive {}", letter);
    }
    Ok(())
}

pub fn reveal_file(path: &Path) -> Result<()> {
    let arg = format!("/select,\"{}\"", path.display());
    let exe = wide("explorer.exe");
    let params = wide(arg);
    let verb = wide("open");
    let h = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(exe.as_ptr()),
            PCWSTR(params.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if h.0 as usize <= 32 {
        bail!("could not reveal {}", path.display());
    }
    Ok(())
}
