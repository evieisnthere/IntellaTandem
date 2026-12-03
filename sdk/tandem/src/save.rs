//! Saves, kept per profile in the console's 16 MB internal flash.
//! Names are up to 64 characters of letters, digits, `-`, `_` and `.`.

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The flash is full.
    Full,
    Failed,
}

pub fn write(name: &str, data: &[u8]) -> Result<(), Error> {
    match unsafe { crate::sys::save_write(name.as_ptr(), name.len(), data.as_ptr(), data.len()) } {
        -2 => Err(Error::Full),
        n if n < 0 => Err(Error::Failed),
        _ => Ok(()),
    }
}

pub fn read(name: &str) -> Option<Vec<u8>> {
    let n = unsafe { crate::sys::save_read(name.as_ptr(), name.len(), core::ptr::null_mut(), 0) };
    if n < 0 {
        return None;
    }
    let mut buf = vec![0u8; n as usize];
    unsafe { crate::sys::save_read(name.as_ptr(), name.len(), buf.as_mut_ptr(), buf.len()) };
    Some(buf)
}
