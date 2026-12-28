use anyhow::{Result, ensure};
use std::{io, ptr};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
    Storage::FileSystem::GetLogicalDrives,
};
use zeroize::{Zeroize, Zeroizing};

pub fn dpapi(bytes: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let label = "FerrumDrive\0".encode_utf16().collect::<Vec<_>>();
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    let status = unsafe {
        if protect {
            CryptProtectData(
                &input,
                label.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if status == 0 {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(!output.pbData.is_null(), "DPAPI returned no data");
    let result = unsafe {
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = Zeroizing::new(data.to_vec());
        data.zeroize();
        LocalFree(output.pbData.cast());
        copy
    };
    Ok(result)
}
pub fn free_letter(letter: char) -> Result<()> {
    ensure!(
        ('E'..='Z').contains(&letter),
        "Choose a drive letter from E to Z"
    );
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(
        mask & (1 << (letter as u32 - 'A' as u32)) == 0,
        "This drive letter is already in use"
    );
    Ok(())
}
pub fn letter_present(letter: char) -> Result<bool> {
    ensure!(
        ('E'..='Z').contains(&letter),
        "Choose a drive letter from E to Z"
    );
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(mask & (1 << (letter as u32 - 'A' as u32)) != 0)
}
