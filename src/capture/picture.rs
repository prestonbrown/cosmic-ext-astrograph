//! A captured picture: shared memory plus the facts needed to read it.

use super::Error;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use wayland_client::protocol::wl_shm::Format;

/// The shared-memory formats cosmic-comp can offer. All are 4 bytes per pixel, little-endian words; the names
/// list channels from the most significant bits down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Argb8888,
    Xrgb8888,
    Abgr8888,
    Xbgr8888,
    Argb2101010,
    Xrgb2101010,
    Abgr2101010,
    Xbgr2101010,
}

impl PixelFormat {
    pub fn from_wl(format: Format) -> Option<PixelFormat> {
        Some(match format {
            Format::Argb8888 => PixelFormat::Argb8888,
            Format::Xrgb8888 => PixelFormat::Xrgb8888,
            Format::Abgr8888 => PixelFormat::Abgr8888,
            Format::Xbgr8888 => PixelFormat::Xbgr8888,
            Format::Argb2101010 => PixelFormat::Argb2101010,
            Format::Xrgb2101010 => PixelFormat::Xrgb2101010,
            Format::Abgr2101010 => PixelFormat::Abgr2101010,
            Format::Xbgr2101010 => PixelFormat::Xbgr2101010,
            _ => return None,
        })
    }

    pub fn to_wl(self) -> Format {
        match self {
            PixelFormat::Argb8888 => Format::Argb8888,
            PixelFormat::Xrgb8888 => Format::Xrgb8888,
            PixelFormat::Abgr8888 => Format::Abgr8888,
            PixelFormat::Xbgr8888 => Format::Xbgr8888,
            PixelFormat::Argb2101010 => Format::Argb2101010,
            PixelFormat::Xrgb2101010 => Format::Xrgb2101010,
            PixelFormat::Abgr2101010 => Format::Abgr2101010,
            PixelFormat::Xbgr2101010 => Format::Xbgr2101010,
        }
    }

    /// Whether the format has an alpha channel (as opposed to unused padding).
    pub fn has_alpha(self) -> bool {
        matches!(
            self,
            PixelFormat::Argb8888
                | PixelFormat::Abgr8888
                | PixelFormat::Argb2101010
                | PixelFormat::Abgr2101010
        )
    }

    fn is_ten_bit(self) -> bool {
        matches!(
            self,
            PixelFormat::Argb2101010
                | PixelFormat::Xrgb2101010
                | PixelFormat::Abgr2101010
                | PixelFormat::Xbgr2101010
        )
    }

    /// Lower is better. 8-bit before 10-bit. With `want_alpha`, formats with alpha come first (a window with
    /// rounded corners); otherwise formats without it do, so a screen's padding byte is never read as alpha.
    pub(super) fn rank(self, want_alpha: bool) -> u8 {
        let ten_bit = if self.is_ten_bit() { 8 } else { 0 };
        let alpha_mismatch = if self.has_alpha() == want_alpha { 0 } else { 2 };
        let abgr_order = match self {
            PixelFormat::Abgr8888
            | PixelFormat::Xbgr8888
            | PixelFormat::Abgr2101010
            | PixelFormat::Xbgr2101010 => 1,
            _ => 0,
        };
        ten_bit + alpha_mismatch + abgr_order
    }
}

/// How the compositor turned the upright image into the picture's memory, in `wl_output.transform` terms:
/// `Rotate90` is the upright image rotated 90 degrees counter-clockwise; `Flipped*` mirror left to right first,
/// then rotate. `to_rgb` undoes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    Normal,
    Rotate90,
    Rotate180,
    Rotate270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

impl Transform {
    pub fn from_wl(value: u32) -> Result<Transform, Error> {
        Ok(match value {
            0 => Transform::Normal,
            1 => Transform::Rotate90,
            2 => Transform::Rotate180,
            3 => Transform::Rotate270,
            4 => Transform::Flipped,
            5 => Transform::Flipped90,
            6 => Transform::Flipped180,
            7 => Transform::Flipped270,
            other => return Err(Error::BadTransform(other)),
        })
    }

    /// Whether the picture's width is the upright image's height.
    pub fn swaps_axes(self) -> bool {
        matches!(
            self,
            Transform::Rotate90
                | Transform::Rotate270
                | Transform::Flipped90
                | Transform::Flipped270
        )
    }
}

/// A picture in shared memory, as the compositor wrote it: not rotated or flipped back, not converted. The
/// shape is fixed at creation, so every read stays inside the memory.
#[derive(Debug)]
pub struct Picture {
    width: u32,
    height: u32,
    stride: u32,
    format: PixelFormat,
    transform: Transform,
    fd: OwnedFd,
}

impl Picture {
    /// Pixels per row of the memory.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Rows of the memory.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Bytes from the start of one row to the next.
    pub fn stride(&self) -> u32 {
        self.stride
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }

    pub fn transform(&self) -> Transform {
        self.transform
    }

    /// Wraps memory the compositor filled. Checks that the memory is large enough for the stated shape.
    pub(super) fn from_fd(
        fd: OwnedFd,
        width: u32,
        height: u32,
        stride: u32,
        format: PixelFormat,
        transform: Transform,
    ) -> Result<Picture, Error> {
        let picture = Picture {
            width,
            height,
            stride,
            format,
            transform,
            fd,
        };
        picture.check()?;
        Ok(picture)
    }

    /// A picture holding `bytes` (rows of `stride` bytes). For tests and tools that need a picture without a
    /// compositor.
    pub fn from_bytes(
        bytes: &[u8],
        width: u32,
        height: u32,
        stride: u32,
        format: PixelFormat,
        transform: Transform,
    ) -> Result<Picture, Error> {
        let fd = memfd(bytes.len())?;
        let mut map = Mapping::new(&fd, bytes.len(), true)?;
        map.as_mut_slice().copy_from_slice(bytes);
        drop(map);
        Picture::from_fd(fd, width, height, stride, format, transform)
    }

    /// A picture with rows packed without padding, whose bytes `fill` writes.
    pub(super) fn filled(
        width: u32,
        height: u32,
        format: PixelFormat,
        transform: Transform,
        fill: impl FnOnce(&mut [u8]),
    ) -> Result<Picture, Error> {
        let len = width as usize * height as usize * 4;
        let fd = memfd(len)?;
        let mut map = Mapping::new(&fd, len, true)?;
        fill(map.as_mut_slice());
        drop(map);
        Picture::from_fd(fd, width, height, width * 4, format, transform)
    }

    fn check(&self) -> Result<(), Error> {
        let bad = |what: &str| {
            Err(Error::BadPicture(format!(
                "{what} ({}x{}, stride {})",
                self.width, self.height, self.stride
            )))
        };
        if self.width == 0 || self.height == 0 {
            return bad("empty");
        }
        if (self.stride as u64) < self.width as u64 * 4 {
            return bad("stride shorter than a row");
        }
        let need = self.stride as u64 * (self.height as u64 - 1) + self.width as u64 * 4;
        let have = file_len(&self.fd)?;
        if have < need {
            return Err(Error::BadPicture(format!(
                "memory holds {have} bytes, the picture needs {need}"
            )));
        }
        Ok(())
    }

    /// Width and height of the image once `transform` is undone.
    pub fn upright_size(&self) -> (u32, u32) {
        if self.transform.swaps_axes() {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    /// The memory, for handing to the compositor or reading. Never closed by the caller.
    pub fn fd(&self) -> &OwnedFd {
        &self.fd
    }

    /// Maps the picture read-only.
    pub fn map(&self) -> Result<Mapping, Error> {
        let len = self.stride as usize * (self.height as usize - 1) + self.width as usize * 4;
        Mapping::new(&self.fd, len, false)
    }
}

fn file_len(fd: &OwnedFd) -> Result<u64, Error> {
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut stat) } != 0 {
        return Err(Error::Memory(std::io::Error::last_os_error().to_string()));
    }
    Ok(stat.st_size as u64)
}

/// An anonymous memory file of `len` bytes.
pub(super) fn memfd(len: usize) -> Result<OwnedFd, Error> {
    let err = |what: &str| Error::Memory(format!("{what}: {}", std::io::Error::last_os_error()));
    let fd = unsafe { libc::memfd_create(c"astrograph-picture".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(err("memfd_create"));
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    if unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } != 0 {
        return Err(err("ftruncate"));
    }
    Ok(fd)
}

/// A memory mapping of a picture, unmapped on drop.
pub struct Mapping {
    ptr: *mut u8,
    len: usize,
}

impl Mapping {
    fn new(fd: &OwnedFd, len: usize, writable: bool) -> Result<Mapping, Error> {
        if len == 0 {
            return Err(Error::Memory("empty mapping".into()));
        }
        let prot = if writable {
            libc::PROT_READ | libc::PROT_WRITE
        } else {
            libc::PROT_READ
        };
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                prot,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(Error::Memory(format!(
                "mmap: {}",
                std::io::Error::last_os_error()
            )));
        }
        Ok(Mapping {
            ptr: ptr as *mut u8,
            len,
        })
    }

    pub fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.len);
        }
    }
}
