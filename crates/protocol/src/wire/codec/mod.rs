mod cells;
mod frames;
mod messages;
mod reader;
mod requests;

use crate::Failure;
use serde::{Serialize, de::DeserializeOwned};

pub const MAGIC: u8 = 0x8e;
pub(super) const FALLBACK: u8 = 0x7f;

pub trait Pack {
    fn pack(&self, out: &mut Vec<u8>) -> Result<(), Failure>;
}

pub trait Unpack: DeserializeOwned {
    fn unpack(bytes: &[u8]) -> Result<Self, Failure>;
}

impl<T: Pack + ?Sized> Pack for &T {
    fn pack(&self, out: &mut Vec<u8>) -> Result<(), Failure> {
        (*self).pack(out)
    }
}

impl Pack for str {
    fn pack(&self, out: &mut Vec<u8>) -> Result<(), Failure> {
        out.extend_from_slice(self.as_bytes());
        Ok(())
    }
}

pub(super) fn fallback(value: &impl Serialize, out: &mut Vec<u8>) -> Result<(), Failure> {
    out.push(FALLBACK);
    serde_json::to_writer(out, value).map_err(|_| Failure::Payload)
}

pub(super) fn json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Failure> {
    serde_json::from_slice(bytes).map_err(|_| Failure::Payload)
}

pub fn encode<T: Pack + ?Sized>(value: &T, limit: usize) -> Result<Vec<u8>, Failure> {
    let bound = limit.min(super::FRAME);
    if bound == 0 {
        return Err(Failure::Payload);
    }
    let mut bytes = Vec::with_capacity(64);
    bytes.extend_from_slice(&0_u32.to_be_bytes());
    bytes.push(MAGIC);
    value.pack(&mut bytes)?;
    let payload = bytes.len() - 4;
    if payload == 0 || payload > bound {
        return Err(Failure::Payload);
    }
    let length = u32::try_from(payload).map_err(|_| Failure::Payload)?;
    bytes[..4].copy_from_slice(&length.to_be_bytes());
    Ok(bytes)
}

pub fn legacy(value: &impl Serialize, limit: usize) -> Result<Vec<u8>, Failure> {
    let payload = serde_json::to_vec(value).map_err(|_| Failure::Payload)?;
    if payload.is_empty() || payload.len() > limit.min(super::FRAME) {
        return Err(Failure::Payload);
    }
    let length = u32::try_from(payload.len()).map_err(|_| Failure::Payload)?;
    let mut bytes = Vec::with_capacity(payload.len() + 4);
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(&payload);
    Ok(bytes)
}

pub fn unpack<T: Unpack>(payload: &[u8]) -> Result<T, Failure> {
    let Some((&first, rest)) = payload.split_first() else {
        return Err(Failure::Payload);
    };
    if first == MAGIC {
        T::unpack(rest)
    } else {
        serde_json::from_slice(payload).map_err(|_| Failure::Payload)
    }
}

pub struct Decoder {
    bytes: Vec<u8>,
    limit: usize,
}

impl Decoder {
    pub fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit: limit.min(super::FRAME),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        if self.bytes.len().saturating_add(bytes.len()) > self.limit + 4 {
            return Err(Failure::Payload);
        }
        self.bytes.extend_from_slice(bytes);
        self.length()?;
        Ok(())
    }

    pub fn room(&self) -> usize {
        self.limit + 4 - self.bytes.len()
    }

    pub fn empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn take<T: Unpack>(&mut self) -> Result<Option<T>, Failure> {
        let Some(length) = self.length()? else {
            return Ok(None);
        };
        if self.bytes.len() < length + 4 {
            return Ok(None);
        }
        let value = unpack(&self.bytes[4..length + 4])?;
        self.bytes.drain(..length + 4);
        Ok(Some(value))
    }

    fn length(&self) -> Result<Option<usize>, Failure> {
        let Some(header) = self.bytes.get(..4) else {
            return Ok(None);
        };
        let length = u32::from_be_bytes(header.try_into().unwrap()) as usize;
        if length == 0 || length > self.limit {
            return Err(Failure::Payload);
        }
        Ok(Some(length))
    }
}
