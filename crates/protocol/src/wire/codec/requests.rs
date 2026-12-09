use crate::{Command, Failure, Input, Request};
use terminal::{Action, Button, Direction, Key, Modifiers, Mouse, Point};
use workspace::Operation;

use super::super::REQUEST;
use super::reader::{Reader, Writer};
use super::{FALLBACK, Pack, Unpack, fallback, json};

const SIMPLE: [Key; 15] = [
    Key::Up,
    Key::Down,
    Key::Left,
    Key::Right,
    Key::Home,
    Key::End,
    Key::Insert,
    Key::Delete,
    Key::Previous,
    Key::Next,
    Key::Enter,
    Key::Tabulate,
    Key::Backspace,
    Key::Backtab,
    Key::Escape,
];

impl Pack for Request {
    fn pack(&self, out: &mut Vec<u8>) -> Result<(), Failure> {
        let mut writer = Writer(out);
        match &self.command {
            Command::Send { pane, input } => {
                writer.byte(0x01);
                writer.header(self);
                writer.identity(*pane);
                writer.input(input)
            }
            Command::History { pane, read } => {
                writer.byte(0x02);
                writer.header(self);
                writer.identity(*pane);
                writer.read(read);
                Ok(())
            }
            Command::Workspace(Operation::Resize { session, geometry }) => {
                writer.byte(0x03);
                writer.header(self);
                writer.identity(*session);
                writer.geometry(*geometry);
                Ok(())
            }
            Command::Inspect(pane) => {
                writer.byte(0x04);
                writer.header(self);
                writer.identity(*pane);
                Ok(())
            }
            Command::Describe(pane) => {
                writer.byte(0x05);
                writer.header(self);
                writer.identity(*pane);
                Ok(())
            }
            Command::Capabilities => {
                writer.byte(0x06);
                writer.header(self);
                Ok(())
            }
            Command::Status => {
                writer.byte(0x07);
                writer.header(self);
                Ok(())
            }
            Command::Shutdown => {
                writer.byte(0x08);
                writer.header(self);
                Ok(())
            }
            _ => fallback(self, out),
        }
    }
}

impl Unpack for Request {
    fn unpack(bytes: &[u8]) -> Result<Self, Failure> {
        let mut reader = Reader::new(bytes);
        let tag = reader.byte()?;
        if tag == FALLBACK {
            return json(reader.rest());
        }
        let version = reader.short()?;
        let id = reader.long()?;
        let command = match tag {
            0x01 => Command::Send {
                pane: reader.identity()?,
                input: reader.input()?,
            },
            0x02 => Command::History {
                pane: reader.identity()?,
                read: reader.read()?,
            },
            0x03 => Command::Workspace(Operation::Resize {
                session: reader.identity()?,
                geometry: reader.geometry()?,
            }),
            0x04 => Command::Inspect(reader.identity()?),
            0x05 => Command::Describe(reader.identity()?),
            0x06 => Command::Capabilities,
            0x07 => Command::Status,
            0x08 => Command::Shutdown,
            _ => return Err(Failure::Payload),
        };
        reader.finish()?;
        Ok(Self {
            version,
            id,
            command,
        })
    }
}

impl Writer<'_> {
    fn header(&mut self, request: &Request) {
        self.short(request.version);
        self.long(request.id);
    }

    fn input(&mut self, value: &Input) -> Result<(), Failure> {
        match value {
            Input::Text(text) => {
                self.byte(0);
                self.text(text)
            }
            Input::Paste(text) => {
                self.byte(1);
                self.text(text)
            }
            Input::Key(value) => {
                self.byte(2);
                self.key(*value);
                Ok(())
            }
            Input::Mouse(value) => {
                self.byte(3);
                self.mouse(*value);
                Ok(())
            }
        }
    }

    fn key(&mut self, value: Key) {
        if let Some(index) = SIMPLE.iter().position(|&item| item == value) {
            self.byte(index as u8);
            return;
        }
        match value {
            Key::Alt(ch) => {
                self.byte(15);
                self.word(u32::from(ch));
            }
            Key::Function(number) => {
                self.byte(16);
                self.byte(number);
            }
            Key::Control(ch) => {
                self.byte(17);
                self.word(u32::from(ch));
            }
            Key::Modified { code, modifiers } => {
                self.byte(18);
                self.word(code);
                self.byte(mask(modifiers));
            }
            _ => unreachable!(),
        }
    }

    fn mouse(&mut self, value: Mouse) {
        self.short(value.position.x);
        self.short(value.position.y);
        self.byte(mask(value.modifiers));
        match value.action {
            Action::Press(choice) => {
                self.byte(0);
                self.byte(button(choice));
            }
            Action::Release(choice) => {
                self.byte(1);
                self.byte(button(choice));
            }
            Action::Move(None) => self.byte(2),
            Action::Move(Some(choice)) => {
                self.byte(3);
                self.byte(button(choice));
            }
            Action::Wheel(Direction::Up) => self.byte(4),
            Action::Wheel(Direction::Down) => self.byte(5),
        }
    }
}

impl Reader<'_> {
    fn input(&mut self) -> Result<Input, Failure> {
        match self.byte()? {
            0 => Ok(Input::Text(self.text(REQUEST)?)),
            1 => Ok(Input::Paste(self.text(REQUEST)?)),
            2 => Ok(Input::Key(self.key()?)),
            3 => Ok(Input::Mouse(self.mouse()?)),
            _ => Err(Failure::Payload),
        }
    }

    fn key(&mut self) -> Result<Key, Failure> {
        let code = self.byte()?;
        if let Some(&item) = SIMPLE.get(usize::from(code)) {
            return Ok(item);
        }
        match code {
            15 => Ok(Key::Alt(
                char::from_u32(self.word()?).ok_or(Failure::Payload)?,
            )),
            16 => Ok(Key::Function(self.byte()?)),
            17 => Ok(Key::Control(
                char::from_u32(self.word()?).ok_or(Failure::Payload)?,
            )),
            18 => Ok(Key::Modified {
                code: self.word()?,
                modifiers: unmask(self.byte()?)?,
            }),
            _ => Err(Failure::Payload),
        }
    }

    fn mouse(&mut self) -> Result<Mouse, Failure> {
        let x = self.short()?;
        let y = self.short()?;
        let modifiers = unmask(self.byte()?)?;
        let action = match self.byte()? {
            0 => Action::Press(unbutton(self.byte()?)?),
            1 => Action::Release(unbutton(self.byte()?)?),
            2 => Action::Move(None),
            3 => Action::Move(Some(unbutton(self.byte()?)?)),
            4 => Action::Wheel(Direction::Up),
            5 => Action::Wheel(Direction::Down),
            _ => return Err(Failure::Payload),
        };
        Ok(Mouse {
            position: Point { x, y },
            action,
            modifiers,
        })
    }
}

fn button(value: Button) -> u8 {
    match value {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
    }
}

fn unbutton(value: u8) -> Result<Button, Failure> {
    match value {
        0 => Ok(Button::Left),
        1 => Ok(Button::Middle),
        2 => Ok(Button::Right),
        _ => Err(Failure::Payload),
    }
}

fn mask(modifiers: Modifiers) -> u8 {
    u8::from(modifiers.shift) | (u8::from(modifiers.alt) << 1) | (u8::from(modifiers.control) << 2)
}

fn unmask(flags: u8) -> Result<Modifiers, Failure> {
    if flags > 7 {
        return Err(Failure::Payload);
    }
    Ok(Modifiers {
        shift: (flags & 1) != 0,
        alt: (flags & 2) != 0,
        control: (flags & 4) != 0,
    })
}
