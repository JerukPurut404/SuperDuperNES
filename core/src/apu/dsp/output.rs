//! Stereo output queue between the DSP and the frontend.
//!
//! Each DSP output sample pushes one left/right pair. `take_planar` drains
//! everything queued so far, in order, as planar little-endian bytes: all left
//! samples, then all right samples.
//!
//! The queue is fixed-size and allocated once, so pushing never allocates.
//! When the frontend falls behind, the oldest frames are dropped and counted.
//!
//! The queue is I/O, not emulation state. `save_state` does not write it, and
//! a loaded state starts with an empty queue.

/// 8192 stereo frames: 256 ms at 32 kHz.
pub const OUTPUT_CAPACITY: usize = 1 << 13;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioQueue {
    frames: Vec<[i16; 2]>,
    /// Index of the oldest queued frame.
    head: usize,
    len: usize,
    dropped: u64,
}

impl AudioQueue {
    pub fn new() -> Self {
        AudioQueue {
            frames: vec![[0, 0]; OUTPUT_CAPACITY],
            head: 0,
            len: 0,
            dropped: 0,
        }
    }

    /// Queues one frame. If the queue is full, the oldest frame is dropped.
    pub fn push(&mut self, frame: [i16; 2]) {
        if self.len == OUTPUT_CAPACITY {
            self.head = (self.head + 1) % OUTPUT_CAPACITY;
            self.len -= 1;
            self.dropped += 1;
        }
        let slot = (self.head + self.len) % OUTPUT_CAPACITY;
        self.frames[slot] = frame;
        self.len += 1;
    }

    /// Drains the queue as planar bytes: all left samples, then all right
    /// samples, each little-endian i16. The result is 4 bytes per frame.
    pub fn take_planar(&mut self) -> Vec<u8> {
        let (head, len) = (self.head, self.len);
        let mut out = Vec::with_capacity(len * 4);
        for channel in [0usize, 1] {
            for k in 0..len {
                let frame = self.frames[(head + k) % OUTPUT_CAPACITY];
                out.extend_from_slice(&frame[channel].to_le_bytes());
            }
        }
        self.head = 0;
        self.len = 0;
        out
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Frames lost to overflow since the queue was created.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

impl Default for AudioQueue {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_queue_takes_nothing_and_stays_empty() {
        let mut q = AudioQueue::new();
        assert!(q.is_empty());
        assert!(q.take_planar().is_empty());
        q.push([5, 6]);
        assert_eq!(q.take_planar().len(), 4);
        assert!(q.take_planar().is_empty());
    }

    #[test]
    fn planar_layout_is_all_left_then_all_right_little_endian() {
        let mut q = AudioQueue::new();
        q.push([0x1234, -2]);
        q.push([0x0001, 0x7FFF]);
        assert_eq!(
            q.take_planar(),
            vec![0x34, 0x12, 0x01, 0x00, 0xFE, 0xFF, 0xFF, 0x7F]
        );
    }

    #[test]
    fn overflow_drops_the_oldest_frames_and_counts_them() {
        let mut q = AudioQueue::new();
        for i in 0..OUTPUT_CAPACITY + 3 {
            q.push([i as i16, 0]);
        }
        assert_eq!(q.len(), OUTPUT_CAPACITY);
        assert_eq!(q.dropped(), 3);
        let out = q.take_planar();
        assert_eq!(out.len(), OUTPUT_CAPACITY * 4);
        // The oldest surviving left sample is frame 3; the newest is frame cap+2.
        assert_eq!(&out[..2], &3i16.to_le_bytes());
        let last_left = (OUTPUT_CAPACITY - 1) * 2;
        assert_eq!(
            &out[last_left..last_left + 2],
            &((OUTPUT_CAPACITY + 2) as i16).to_le_bytes()
        );
    }
}
