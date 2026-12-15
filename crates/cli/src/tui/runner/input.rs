use super::Runner;
use crate::error::Error;
use client::{Gesture, Terminal};
use crossterm::event::{Event, KeyEventKind};
use protocol::{Command, Failure};
use std::time::Instant;

impl Runner {
    pub(super) fn key(&mut self, key: crossterm::event::KeyEvent) -> Result<Vec<Command>, Failure> {
        if key.kind == crossterm::event::KeyEventKind::Release {
            return Ok(Vec::new());
        }
        self.app.prefix(None);
        if self.app.pointing()
            && key.code == crossterm::event::KeyCode::Esc
            && key.modifiers.is_empty()
        {
            self.app.cancel();
            self.app.status("Pointer gesture cancelled");
            return Ok(Vec::new());
        }
        let gesture = self.config.keys().translate(key, self.leader);
        self.leader = false;
        let gesture = gesture?;
        if matches!(gesture, Gesture::Mount | Gesture::Links) {
            if self.idle() {
                return self.app.handle(gesture);
            }
            self.stage(gesture)?;
            return Ok(Vec::new());
        }
        if gesture == Gesture::Help {
            self.app.status(format!("Prefix: {} | defaults for keys without overrides: d/q detach, \\/- split, = window, Tab pane, w next, l links, m mount, r reload, PgUp/PgDn history, End live; bagua config lists binding overrides", self.config.prefix()));
            return Ok(Vec::new());
        }
        if gesture == Gesture::Reload {
            if self.recovery.is_some() || (!self.fenced() && self.intents.is_empty()) {
                self.reload();
            } else {
                self.stage(gesture)?;
            }
            return Ok(Vec::new());
        }
        if gesture == Gesture::Detach {
            self.leaving = Some(Instant::now());
            return Ok(Vec::new());
        }
        if gesture == Gesture::Leader {
            self.leader = true;
            self.app.prefix(Some(self.config.prefix()));
            return Ok(Vec::new());
        }
        if self.suspended && gesture != Gesture::Detach {
            return Err(Failure::Payload);
        }
        if gesture != Gesture::Ignore {
            self.stage(gesture)?;
        }
        Ok(Vec::new())
    }

    pub(super) fn input(&mut self, terminal: &mut Terminal) -> Result<bool, Error> {
        if !self.accepting() {
            return Ok(false);
        }
        let mut bytes = [0; 4096];
        let length = self.keyboard.room().min(bytes.len());
        let count = terminal.read(&mut bytes[..length])?;
        self.keyboard.push(&bytes[..count])?;
        for _ in 0..16 {
            if !self.accepting() {
                return Ok(false);
            }
            match self.keyboard.next(Instant::now()) {
                Some(Ok(event)) => {
                    self.active();
                    let interactive = matches!(event, Event::Paste(_))
                        || matches!(event, Event::Key(key) if key.kind != KeyEventKind::Release);
                    if interactive {
                        self.latency.keyed(Instant::now());
                    }
                    self.event(event)?;
                }
                Some(Err(error)) => {
                    self.leader = false;
                    self.app.prefix(None);
                    self.app.error(notice(error));
                }
                None => return Ok(false),
            }
            if self.leaving.is_some() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn notice(error: Failure) -> &'static str {
    match error {
        Failure::Unavailable => "Unsupported key sequence",
        other => other.message(),
    }
}

#[derive(Default)]
pub(super) struct Browser {
    #[cfg(target_os = "linux")]
    children: Vec<std::process::Child>,
}

impl Runner {
    pub(super) fn picker(&mut self, event: &Event) -> bool {
        match event {
            Event::Key(key) => {
                if key.kind != KeyEventKind::Release
                    && key.modifiers.is_empty()
                    && let Err(error) = self.open(key.code)
                {
                    self.app.error(error.message());
                }
                true
            }
            Event::Paste(_) => true,
            _ => false,
        }
    }

    fn open(&mut self, key: crossterm::event::KeyCode) -> Result<(), Failure> {
        let Some(uri) = self.app.pick(key)? else {
            return Ok(());
        };
        if self.config.browser() && terminal::hyperlink(&uri) && self.browser.launch(&uri) {
            self.app.opened();
        } else {
            self.app.capture()?;
            self.app.status("Copied link (browser unavailable)");
        }
        Ok(())
    }
}

impl Browser {
    pub(super) fn reap(&mut self) {
        #[cfg(target_os = "linux")]
        self.children
            .retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    }

    #[cfg(target_os = "linux")]
    fn launch(&mut self, uri: &str) -> bool {
        use std::process::{Command, Stdio};
        if self.children.len() >= 4 {
            return false;
        }
        let child = Command::new("xdg-open")
            .arg(uri)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(child) = child else {
            return false;
        };
        self.children.push(child);
        true
    }

    #[cfg(target_os = "windows")]
    fn launch(&mut self, uri: &str) -> bool {
        use std::ptr::null;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        if !desktop() {
            return false;
        }
        let text: Vec<_> = uri.encode_utf16().chain([0]).collect();
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                null(),
                text.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        result as isize > 32
    }
}

#[cfg(target_os = "windows")]
fn desktop() -> bool {
    use windows_sys::Win32::{
        System::StationsAndDesktops::{
            GetProcessWindowStation, GetUserObjectInformationW, UOI_FLAGS, USEROBJECTFLAGS,
        },
        UI::WindowsAndMessaging::WSF_VISIBLE,
    };
    let mut flags = USEROBJECTFLAGS::default();
    let mut length = 0;
    let result = unsafe {
        GetUserObjectInformationW(
            GetProcessWindowStation(),
            UOI_FLAGS,
            (&mut flags as *mut USEROBJECTFLAGS).cast(),
            std::mem::size_of::<USEROBJECTFLAGS>() as u32,
            &mut length,
        )
    };
    result != 0 && flags.dwFlags & WSF_VISIBLE as u32 != 0
}
