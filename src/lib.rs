pub mod storage;
#[cfg(windows)]
pub mod windows;

#[cfg(all(windows, feature = "telegram"))]
pub mod telegram;

#[cfg(all(windows, feature = "telegram"))]
pub mod drive;
#[cfg(all(windows, feature = "telegram"))]
pub mod sync;

#[cfg(all(windows, feature = "telegram"))]
pub mod transfer_io;
#[cfg(feature = "telegram")]
pub mod transfers;
