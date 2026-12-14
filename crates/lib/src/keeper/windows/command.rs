use std::{cmp::Ordering, ffi::OsStr, io, os::windows::ffi::OsStrExt, process::Command};
use windows_sys::Win32::Globalization::{CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringOrdinal};

pub(super) fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut units: Vec<u16> = value.encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "embedded NUL"));
    }
    units.push(0);
    Ok(units)
}

pub(super) fn line(command: &Command) -> io::Result<Vec<u16>> {
    let mut units = vec![b'"' as u16];
    let mut program = wide(command.get_program())?;
    program.pop();
    units.extend(program);
    units.push(b'"' as u16);
    for argument in command.get_args() {
        units.push(b' ' as u16);
        quote(&wide(argument)?, &mut units);
    }
    units.push(0);
    Ok(units)
}

fn quote(argument: &[u16], units: &mut Vec<u16>) {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    units.push(QUOTE);
    let mut slashes = 0;
    for &unit in argument {
        if unit == SLASH {
            slashes += 1;
            continue;
        }
        let padding = match unit {
            QUOTE => slashes * 2 + 1,
            0 => slashes * 2,
            _ => slashes,
        };
        units.extend(std::iter::repeat_n(SLASH, padding));
        units.push(if unit == 0 { QUOTE } else { unit });
        slashes = 0;
    }
}

pub(super) fn block(command: &Command) -> io::Result<Vec<u16>> {
    let mut entries = Vec::new();
    for (key, value) in command.get_envs() {
        if let Some(value) = value {
            entries.push((wide(key)?, wide(value)?));
        }
    }
    entries.sort_by(|(left, _), (right, _)| compare(left, right));
    let mut block = Vec::new();
    for (mut key, value) in entries {
        *key.last_mut().expect("terminated environment key") = b'=' as u16;
        block.extend(key);
        block.extend(value);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn compare(left: &[u16], right: &[u16]) -> Ordering {
    match unsafe { CompareStringOrdinal(left.as_ptr(), -1, right.as_ptr(), -1, 1) } {
        CSTR_LESS_THAN => Ordering::Less,
        CSTR_GREATER_THAN => Ordering::Greater,
        _ => Ordering::Equal,
    }
}
