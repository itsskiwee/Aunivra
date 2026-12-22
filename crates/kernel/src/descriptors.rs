//! Per-process descriptors and bounded kernel pipes.

pub const MAX_DESCRIPTORS: usize = 64;
pub const PIPE_BYTES: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Descriptor {
    Input,
    Output,
    Error,
    File(u64),
    Socket(u64),
    PipeRead(u64),
    PipeWrite(u64),
}

pub fn standard() -> [Option<Descriptor>; MAX_DESCRIPTORS] {
    let mut descriptors = [None; MAX_DESCRIPTORS];
    descriptors[0] = Some(Descriptor::Input);
    descriptors[1] = Some(Descriptor::Output);
    descriptors[2] = Some(Descriptor::Error);
    descriptors
}

pub struct Pipe {
    pub id: u64,
    bytes: [u8; PIPE_BYTES],
    head: usize,
    length: usize,
}

impl Pipe {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            bytes: [0; PIPE_BYTES],
            head: 0,
            length: 0,
        }
    }
    pub fn len(&self) -> usize {
        self.length
    }
    pub fn available(&self) -> usize {
        PIPE_BYTES - self.length
    }
    pub fn peek(&self, output: &mut [u8]) -> usize {
        let count = output.len().min(self.length);
        for (i, byte) in output[..count].iter_mut().enumerate() {
            *byte = self.bytes[(self.head + i) % PIPE_BYTES];
        }
        count
    }
    pub fn consume(&mut self, count: usize) {
        assert!(count <= self.length);
        self.head = (self.head + count) % PIPE_BYTES;
        self.length -= count;
    }
    pub fn write(&mut self, input: &[u8]) -> usize {
        let count = input.len().min(self.available());
        for (i, &byte) in input[..count].iter().enumerate() {
            self.bytes[(self.head + self.length + i) % PIPE_BYTES] = byte;
        }
        self.length += count;
        count
    }
}
