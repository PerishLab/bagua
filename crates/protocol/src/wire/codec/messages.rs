use crate::Failure;

use super::super::{Lifecycle, Message, keeper};
use super::reader::{Reader, Writer};
use super::{FALLBACK, Pack, Unpack, fallback, json};

impl Pack for Message {
    fn pack(&self, out: &mut Vec<u8>) -> Result<(), Failure> {
        let mut writer = Writer(out);
        match self {
            Self::Patch { pane, state } => {
                writer.byte(0x01);
                writer.identity(*pane);
                writer.patch(state)
            }
            Self::Screen { pane, state } => {
                writer.byte(0x02);
                writer.identity(*pane);
                writer.screen(state)
            }
            Self::History { request, state } => {
                writer.byte(0x03);
                writer.long(*request);
                writer.history(state)
            }
            Self::Process {
                pane,
                io,
                closing,
                exited,
                code,
                signal,
                eof,
                fault,
            } => {
                writer.byte(0x04);
                writer.identity(*pane);
                let flags = u8::from(*io)
                    | (u8::from(*closing) << 1)
                    | (u8::from(*exited) << 2)
                    | (u8::from(*eof) << 3)
                    | (u8::from(code.is_some()) << 4)
                    | (u8::from(signal.is_some()) << 5)
                    | (u8::from(fault.is_some()) << 6);
                writer.byte(flags);
                if let Some(value) = code {
                    writer.signed(*value);
                }
                if let Some(value) = signal {
                    writer.signed(*value);
                }
                if let Some(value) = fault {
                    writer.fault(value)?;
                }
                Ok(())
            }
            Self::Finished { request, result } => {
                writer.byte(0x05);
                writer.long(*request);
                match result {
                    Ok(()) => {
                        writer.byte(0);
                        Ok(())
                    }
                    Err(fault) => {
                        writer.byte(1);
                        writer.fault(fault)
                    }
                }
            }
            Self::Lifecycle(state) => {
                writer.byte(0x06);
                let code = match state {
                    Lifecycle::Quiescing => 0,
                    Lifecycle::Restarting => 1,
                    Lifecycle::Handoff => 2,
                };
                writer.byte(code);
                Ok(())
            }
            _ => fallback(self, out),
        }
    }
}

impl Unpack for Message {
    fn unpack(bytes: &[u8]) -> Result<Self, Failure> {
        let mut reader = Reader::new(bytes);
        let tag = reader.byte()?;
        if tag == FALLBACK {
            return json(reader.rest());
        }
        let message = match tag {
            0x01 => Self::Patch {
                pane: reader.identity()?,
                state: reader.delta()?,
            },
            0x02 => Self::Screen {
                pane: reader.identity()?,
                state: reader.view()?,
            },
            0x03 => Self::History {
                request: reader.long()?,
                state: reader.history()?,
            },
            0x04 => reader.process()?,
            0x05 => reader.finished()?,
            0x06 => Self::Lifecycle(match reader.byte()? {
                0 => Lifecycle::Quiescing,
                1 => Lifecycle::Restarting,
                2 => Lifecycle::Handoff,
                _ => return Err(Failure::Payload),
            }),
            _ => return Err(Failure::Payload),
        };
        reader.finish()?;
        Ok(message)
    }
}

impl Reader<'_> {
    fn process(&mut self) -> Result<Message, Failure> {
        let pane = self.identity()?;
        let flags = self.byte()?;
        if (flags & 0x80) != 0 {
            return Err(Failure::Payload);
        }
        let code = if (flags & (1 << 4)) != 0 {
            Some(self.signed()?)
        } else {
            None
        };
        let signal = if (flags & (1 << 5)) != 0 {
            Some(self.signed()?)
        } else {
            None
        };
        let fault = if (flags & (1 << 6)) != 0 {
            Some(self.fault()?)
        } else {
            None
        };
        Ok(Message::Process {
            pane,
            io: (flags & 1) != 0,
            closing: (flags & 2) != 0,
            exited: (flags & 4) != 0,
            eof: (flags & 8) != 0,
            code,
            signal,
            fault,
        })
    }

    fn finished(&mut self) -> Result<Message, Failure> {
        let request = self.long()?;
        let result = match self.byte()? {
            0 => Ok(()),
            1 => Err(self.fault()?),
            _ => return Err(Failure::Payload),
        };
        Ok(Message::Finished { request, result })
    }
}

impl Pack for keeper::Request {
    fn pack(&self, out: &mut Vec<u8>) -> Result<(), Failure> {
        let mut writer = Writer(out);
        match self {
            Self::Input(bytes) => {
                writer.byte(keeper::INPUT);
                writer.raw(bytes);
            }
            Self::Write(bytes) => {
                writer.byte(keeper::WRITE);
                writer.raw(bytes);
            }
            Self::Resize { columns, rows } => {
                writer.byte(0x02);
                writer.short(*columns);
                writer.short(*rows);
            }
            Self::Context => writer.byte(0x03),
            Self::Terminate => writer.byte(0x04),
        }
        Ok(())
    }
}

impl Unpack for keeper::Request {
    fn unpack(bytes: &[u8]) -> Result<Self, Failure> {
        let mut reader = Reader::new(bytes);
        let tag = reader.byte()?;
        if tag == FALLBACK {
            return json(reader.rest());
        }
        if tag == keeper::WRITE {
            return Ok(Self::Write(reader.rest().to_vec()));
        }
        if tag == keeper::INPUT {
            return Ok(Self::Input(reader.rest().to_vec()));
        }
        let request = match tag {
            0x02 => Self::Resize {
                columns: reader.short()?,
                rows: reader.short()?,
            },
            0x03 => Self::Context,
            0x04 => Self::Terminate,
            _ => return Err(Failure::Payload),
        };
        reader.finish()?;
        Ok(request)
    }
}

impl Pack for keeper::Event {
    fn pack(&self, out: &mut Vec<u8>) -> Result<(), Failure> {
        let mut writer = Writer(out);
        match self {
            Self::Output(bytes) => {
                writer.byte(keeper::OUTPUT);
                writer.raw(bytes);
                Ok(())
            }
            Self::Written(count) => {
                writer.byte(0x04);
                writer.word(*count);
                Ok(())
            }
            Self::Eof => {
                writer.byte(0x02);
                Ok(())
            }
            Self::Exit(exit) => {
                writer.byte(0x03);
                let flags = u8::from(exit.code.is_some()) | (u8::from(exit.signal.is_some()) << 1);
                writer.byte(flags);
                if let Some(code) = exit.code {
                    writer.signed(code);
                }
                if let Some(signal) = exit.signal {
                    writer.signed(signal);
                }
                Ok(())
            }
            _ => fallback(self, out),
        }
    }
}

impl Unpack for keeper::Event {
    fn unpack(bytes: &[u8]) -> Result<Self, Failure> {
        let mut reader = Reader::new(bytes);
        let tag = reader.byte()?;
        if tag == FALLBACK {
            return json(reader.rest());
        }
        if tag == keeper::OUTPUT {
            return Ok(Self::Output(reader.rest().to_vec()));
        }
        let event = match tag {
            0x02 => Self::Eof,
            0x04 => Self::Written(reader.word()?),
            0x03 => {
                let flags = reader.byte()?;
                if flags > 3 {
                    return Err(Failure::Payload);
                }
                let code = if (flags & 1) != 0 {
                    Some(reader.signed()?)
                } else {
                    None
                };
                let signal = if (flags & 2) != 0 {
                    Some(reader.signed()?)
                } else {
                    None
                };
                Self::Exit(keeper::Exit { code, signal })
            }
            _ => return Err(Failure::Payload),
        };
        reader.finish()?;
        Ok(event)
    }
}
