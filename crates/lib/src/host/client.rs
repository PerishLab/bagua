use protocol::{
    Failure, Subscriptions,
    wire::{self, Message},
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};
use terminal::Revision;
use workspace::Id;

const BYTES: usize = 262_144;
const MESSAGES: usize = 64;

pub(super) struct Client {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub pid: Option<u32>,
    pub last: u64,
    pub watches: Subscriptions,
    pub wanted: BTreeMap<Id, u64>,
    pub seen: BTreeMap<Id, Revision>,
    pub observed: BTreeMap<Id, Message>,
    pub cursor: Option<Id>,
    pub catalog: u64,
    pub catalogue: bool,
    pub history: Option<(u64, Id, wire::Read)>,
    queue: VecDeque<Arc<[u8]>>,
    bytes: usize,
    writing: Option<(Arc<[u8]>, usize)>,
    quota: u8,
}

impl Client {
    pub fn new(id: Id, host: &super::Host) -> Result<Self, Failure> {
        let mut client = Self {
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            pid: None,
            last: 0,
            watches: Subscriptions::default(),
            wanted: BTreeMap::new(),
            seen: BTreeMap::new(),
            observed: BTreeMap::new(),
            cursor: None,
            catalog: 0,
            catalogue: true,
            history: None,
            queue: VecDeque::new(),
            bytes: 0,
            writing: None,
            quota: 0,
        };
        client.push(Message::Hello {
            version: protocol::VERSION,
            identity: host.identity,
            instance: Some(host.instance),
            witness: host.witness.clone(),
            restoration: host.restoration(),
            upgrade: wire::Upgrade::native(),
            isolated: host.isolated,
            client: id,
            canvas: workspace::Geometry::new(super::COLUMNS, super::ROWS).unwrap(),
        })?;
        Ok(client)
    }

    pub fn room(&self) -> Result<(), Failure> {
        if self.bytes > BYTES - 16_384 || self.queue.len() > MESSAGES - 8 {
            return Err(Failure::Capacity);
        }
        Ok(())
    }

    pub fn reserve(&self, message: &Message) -> Result<(), Failure> {
        let bytes = wire::encode(message, BYTES)?;
        if self.bytes + bytes.len() + 16_384 > BYTES || self.queue.len() + 3 > MESSAGES {
            return Err(Failure::Capacity);
        }
        Ok(())
    }

    pub fn push(&mut self, message: Message) -> Result<(), Failure> {
        let bytes = wire::encode(&message, BYTES)?;
        if self.bytes + bytes.len() > BYTES || self.queue.len() >= MESSAGES {
            return Err(Failure::Capacity);
        }
        self.bytes += bytes.len();
        self.queue.push_back(Arc::from(bytes));
        Ok(())
    }

    pub fn raw(&mut self, bytes: Arc<[u8]>) -> bool {
        if !self.available() {
            return false;
        }
        self.writing = Some((bytes, 0));
        self.quota = 0;
        true
    }

    pub fn present(&mut self, message: Message) -> Result<bool, Failure> {
        if !self.available() {
            return Ok(false);
        }
        let bytes = wire::encode(&message, wire::FRAME)?;
        Ok(self.raw(Arc::from(bytes)))
    }

    pub fn idle(&self) -> bool {
        self.queue.is_empty() && self.writing.is_none()
    }

    pub fn available(&self) -> bool {
        self.writing.is_none() && (self.queue.is_empty() || self.quota >= 4)
    }

    pub fn resume(&mut self) {
        self.quota = 0;
    }

    pub fn output(&mut self) -> Option<&[u8]> {
        if self.writing.is_none() {
            let pending =
                !self.watches.empty() || !self.wanted.is_empty() || self.history.is_some();
            if self.quota >= 4 && pending {
                return None;
            }
            let bytes = self.queue.pop_front()?;
            self.bytes -= bytes.len();
            self.writing = Some((bytes, 0));
            self.quota = self.quota.saturating_add(1);
        }
        let (bytes, offset) = self.writing.as_ref()?;
        Some(&bytes[*offset..])
    }

    pub fn consume(&mut self, count: usize) -> bool {
        let Some((bytes, offset)) = &mut self.writing else {
            return false;
        };
        *offset += count.min(bytes.len() - *offset);
        if *offset == bytes.len() {
            self.writing = None;
            return false;
        }
        count > 0
    }

    pub fn queued(&self) -> usize {
        self.bytes
            + self
                .writing
                .as_ref()
                .map_or(0, |(bytes, offset)| bytes.len() - offset)
    }
}

pub(super) fn isolated() -> Result<bool, Failure> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::{
            RemoteDesktop::ProcessIdToSessionId, Threading::GetCurrentProcessId,
        };
        let mut session = 0;
        if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } == 0 {
            return Err(Failure::Unavailable);
        }
        Ok(session == 0)
    }
    #[cfg(not(windows))]
    Ok(false)
}
