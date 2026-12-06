use protocol::wire::Screen;
use std::ops::Range;
use terminal::Cell;

const LIMIT: usize = 32;
const LENGTH: usize = 2048;
const EMPTY: u8 = 1;
const BORDER: u8 = 2;

pub(super) fn scan(screen: &Screen, columns: Range<u16>, rows: Range<u16>) -> Vec<String> {
    let width = usize::from(screen.extent.width());
    let left = usize::from(columns.start);
    let right = usize::from(columns.end).min(width);
    if left >= right {
        return Vec::new();
    }
    let first = usize::from(rows.start);
    let cells: Vec<_> = rows
        .take_while(|row| *row < screen.extent.height())
        .map_while(|row| {
            let offset = usize::from(row) * width;
            screen.cells.get(offset + left..offset + right)
        })
        .collect();
    let text: Vec<Vec<u8>> = cells
        .iter()
        .map(|row| row.iter().map(glyph).collect())
        .collect();
    let area = Area {
        text,
        wraps: screen.wrapped.get(first..).unwrap_or_default(),
        complete: left == 0 && right == width,
        cropped: right < width,
    };
    let mut found = Vec::new();
    let mut until = (0, 0);
    for (index, row) in cells.into_iter().enumerate() {
        anchors(&mut found, screen, row, index);
        let start = if index == until.0 { until.1 } else { 0 };
        if index >= until.0 {
            area.find(&mut found, (index, start), &mut until);
        }
    }
    found.into_iter().rev().map(|(_, uri)| uri).collect()
}

fn glyph(cell: &Cell) -> u8 {
    match (cell.width, cell.text.as_str()) {
        (0, _) => 0,
        (_, "") => EMPTY,
        (_, "│" | "║" | "┃" | "┆" | "┊") => BORDER,
        (_, text) if text.len() == 1 && text.is_ascii() => text.as_bytes()[0],
        _ => 0,
    }
}

type Found = Vec<((usize, usize), String)>;

fn anchors(found: &mut Found, screen: &Screen, cells: &[Cell], row: usize) {
    for (column, cell) in cells.iter().enumerate().rev() {
        let Some(uri) = cell
            .link
            .and_then(|link| screen.links.get(usize::from(link.get()) - 1))
        else {
            continue;
        };
        remember(found, (row, column), uri);
    }
}

fn remember(found: &mut Found, position: (usize, usize), uri: &str) {
    if found.len() == LIMIT && found[0].0 >= position {
        return;
    }
    if let Some(index) = found.iter().position(|(_, item)| item == uri) {
        if found[index].0 >= position {
            return;
        }
        found.remove(index);
    }
    if !terminal::hyperlink(uri) {
        return;
    }
    if found.len() == LIMIT {
        found.remove(0);
    }
    let index = found.partition_point(|(other, _)| *other <= position);
    found.insert(index, (position, uri.into()));
}

struct Area<'a> {
    text: Vec<Vec<u8>>,
    wraps: &'a [bool],
    complete: bool,
    cropped: bool,
}

impl Area<'_> {
    fn find(&self, found: &mut Found, start: (usize, usize), until: &mut (usize, usize)) {
        let (row, mut column) = start;
        let line = &self.text[row];
        while let Some(delta) = line[column..].iter().position(|byte| *byte == b'h') {
            column += delta;
            if !scheme(&line[column..]) {
                column += 1;
                continue;
            }
            let (end, bytes) = self.stitch(row, column);
            *until = end;
            if let Some(uri) = trimmed(&bytes) {
                remember(found, (row, column), uri);
            }
            if end.0 > row {
                break;
            }
            column = end.1;
        }
    }

    fn stitch(&self, mut row: usize, mut start: usize) -> ((usize, usize), Vec<u8>) {
        let mut uri = Vec::new();
        let mut padding = indent(&self.text[row]);
        loop {
            let line = &self.text[row];
            let count = line[start..]
                .iter()
                .take_while(|byte| token(**byte))
                .count();
            let end = start + count;
            let room = (LENGTH + 1usize).saturating_sub(uri.len());
            uri.extend_from_slice(&line[start..start + count.min(room)]);
            let Some(next) = self.next(row, end, &mut padding) else {
                if self.cropped && end == line.len() {
                    uri.clear();
                }
                return ((row, end), uri);
            };
            row += 1;
            start = next;
        }
    }

    fn next(&self, row: usize, end: usize, padding: &mut Option<usize>) -> Option<usize> {
        if !self.complete {
            return None;
        }
        let line = &self.text[row];
        let next = self.text.get(row + 1)?;
        if self.wraps.get(row) == Some(&true) {
            return (end == line.len() && token(next[0])).then_some(0);
        }
        let start = indent(next)?;
        if padding.is_some_and(|previous| previous != start) || scheme(&next[start..]) {
            return None;
        }
        let rest = &next[start..];
        let tail = &line[end..];
        if !margin(tail) && !filled(tail, rest.first().copied()) {
            return None;
        }
        let count = rest.iter().take_while(|byte| token(**byte)).count();
        if count == 0
            || !rest[count..]
                .iter()
                .all(|byte| matches!(*byte, b' ' | EMPTY | BORDER))
        {
            return None;
        }
        *padding = Some(start);
        Some(start)
    }
}

fn indent(line: &[u8]) -> Option<usize> {
    let border = usize::from(line.first() == Some(&BORDER));
    let spaces = line[border..]
        .iter()
        .take_while(|byte| matches!(**byte, b' ' | EMPTY))
        .count();
    (1..=8).contains(&spaces).then_some(border + spaces)
}

fn margin(rest: &[u8]) -> bool {
    let blanks = rest.iter().take_while(|byte| **byte == EMPTY).count();
    if blanks > 2 {
        return false;
    }
    match &rest[blanks..] {
        [] => true,
        [BORDER, padding @ ..] => padding.iter().all(|byte| matches!(*byte, EMPTY | b' ')),
        _ => false,
    }
}

fn filled(rest: &[u8], head: Option<u8>) -> bool {
    matches!(rest, [b' '] | [b' ', b' '])
        && matches!(head, Some(b'&' | b'/' | b'%' | b'?' | b'#' | b'='))
}

fn scheme(line: &[u8]) -> bool {
    line.starts_with(b"https://") || line.starts_with(b"http://")
}

fn token(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%{}".contains(&byte)
}

fn trimmed(mut bytes: &[u8]) -> Option<&str> {
    if bytes.len() > LENGTH {
        return None;
    }
    let mut balance = [0i32; 3];
    for byte in bytes {
        match byte {
            b'(' => balance[0] += 1,
            b')' => balance[0] -= 1,
            b'[' => balance[1] += 1,
            b']' => balance[1] -= 1,
            b'{' => balance[2] += 1,
            b'}' => balance[2] -= 1,
            _ => {}
        }
    }
    while let Some((last, head)) = bytes.split_last() {
        match last {
            b'.' | b',' | b';' | b'!' | b'\'' => {}
            b')' if balance[0] < 0 => balance[0] += 1,
            b']' if balance[1] < 0 => balance[1] += 1,
            b'}' if balance[2] < 0 => balance[2] += 1,
            _ => break,
        }
        bytes = head;
    }
    std::str::from_utf8(bytes).ok()
}
