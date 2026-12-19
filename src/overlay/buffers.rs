//! Shared memory for the overlay's own pictures: a ring of buffers per small surface, so a new label or magnifier
//! is drawn into memory the compositor has let go of.

use super::Error;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use wayland_client::QueueHandle;
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
};

use super::state::State;

/// User data of every buffer we create: set while the compositor may still read it.
pub type Busy = Arc<AtomicBool>;

/// An anonymous memory file of `len` bytes.
pub fn memfd(len: usize) -> Result<OwnedFd, Error> {
    let err = |what: &str| Error::Memory(format!("{what}: {}", std::io::Error::last_os_error()));
    let fd = unsafe { libc::memfd_create(c"astrograph-overlay".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(err("memfd_create"));
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    if unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } != 0 {
        return Err(err("ftruncate"));
    }
    Ok(fd)
}

/// A writable mapping of a memory file, unmapped on drop.
struct Map {
    ptr: *mut u8,
    len: usize,
}

impl Map {
    fn new(fd: &OwnedFd, len: usize) -> Result<Map, Error> {
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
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
        Ok(Map {
            ptr: ptr.cast(),
            len,
        })
    }
}

impl Drop for Map {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.ptr.cast(), self.len) };
    }
}

/// One pixel of premultiplied ARGB8888 as a buffer.
pub fn pixel_buffer(
    shm: &WlShm,
    qh: &QueueHandle<State>,
    bgra: [u8; 4],
) -> Result<WlBuffer, Error> {
    let fd = memfd(4)?;
    let map = Map::new(&fd, 4)?;
    unsafe { std::ptr::copy_nonoverlapping(bgra.as_ptr(), map.ptr, 4) };
    let pool = shm.create_pool(fd.as_fd(), 4, qh, ());
    let buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, qh, Busy::default());
    pool.destroy();
    Ok(buffer)
}

struct Slot {
    buffer: Option<(WlBuffer, i32, i32)>,
    busy: Busy,
}

/// `count` slots of `slot_bytes` each, in one pool.
pub struct Ring {
    _fd: OwnedFd,
    map: Map,
    pool: WlShmPool,
    slot_bytes: usize,
    slots: Vec<Slot>,
    /// The slot last handed out.
    last: Option<usize>,
}

impl Ring {
    pub fn new(
        shm: &WlShm,
        qh: &QueueHandle<State>,
        slot_bytes: usize,
        count: usize,
    ) -> Result<Ring, Error> {
        let len = slot_bytes * count;
        let fd = memfd(len)?;
        let map = Map::new(&fd, len)?;
        let pool = shm.create_pool(fd.as_fd(), len as i32, qh, ());
        Ok(Ring {
            _fd: fd,
            map,
            pool,
            slot_bytes,
            slots: (0..count)
                .map(|_| Slot {
                    buffer: None,
                    busy: Busy::default(),
                })
                .collect(),
            last: None,
        })
    }

    /// A free slot sized `w` x `h` pixels (ARGB8888, rows packed), as its index. `None` when `w` x `h` does not
    /// fit a slot or the compositor holds them all.
    pub fn acquire(&mut self, qh: &QueueHandle<State>, w: i32, h: i32) -> Option<usize> {
        if w <= 0 || h <= 0 || (w as usize) * (h as usize) * 4 > self.slot_bytes {
            return None;
        }
        // Prefer the slot after the last one, so a buffer the compositor is about to release is not reused first.
        let n = self.slots.len();
        let start = self.last.map_or(0, |l| (l + 1) % n);
        let index = (0..n)
            .map(|i| (start + i) % n)
            .find(|i| !self.slots[*i].busy.load(Ordering::Acquire))?;
        let slot = &mut self.slots[index];
        if slot
            .buffer
            .as_ref()
            .is_none_or(|(_, bw, bh)| (*bw, *bh) != (w, h))
        {
            if let Some((old, _, _)) = slot.buffer.take() {
                old.destroy();
            }
            let buffer = self.pool.create_buffer(
                (index * self.slot_bytes) as i32,
                w,
                h,
                w * 4,
                wl_shm::Format::Argb8888,
                qh,
                slot.busy.clone(),
            );
            slot.buffer = Some((buffer, w, h));
        }
        self.last = Some(index);
        Some(index)
    }

    /// The memory of an acquired slot.
    pub fn pixels(&mut self, index: usize, w: i32, h: i32) -> &mut [u8] {
        let len = w as usize * h as usize * 4;
        assert!(index < self.slots.len() && len <= self.slot_bytes);
        // SAFETY: the slot lies inside the mapping, and `&mut self` makes this the only reference to it.
        unsafe { std::slice::from_raw_parts_mut(self.map.ptr.add(index * self.slot_bytes), len) }
    }

    /// The slot's buffer, marked as in the compositor's hands until it releases it.
    pub fn take_buffer(&self, index: usize) -> &WlBuffer {
        let slot = &self.slots[index];
        slot.busy.store(true, Ordering::Release);
        &slot.buffer.as_ref().expect("acquired slot has a buffer").0
    }

    /// Destroys every buffer and the pool. The memory goes when the compositor has let go of it.
    pub fn destroy(self) {
        for slot in self.slots {
            if let Some((buffer, _, _)) = slot.buffer {
                buffer.destroy();
            }
        }
        self.pool.destroy();
    }
}
