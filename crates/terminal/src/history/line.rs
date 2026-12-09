use crate::{Cell, Style, Text};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub id: u64,
    pub columns: u16,
    pub wrapped: bool,
    bytes: Box<[u8]>,
    meta: Box<[u8]>,
    styles: Box<[(u16, Style)]>,
}

impl Line {
    pub(crate) fn capture(cells: &[Cell], columns: u16, wrapped: bool) -> Self {
        let active = cells
            .iter()
            .rposition(|cell| !cell.blank())
            .map_or(0, |index| index + 1);
        let retained = &cells[..active];
        let simple = retained
            .iter()
            .all(|cell| cell.width == 1 && cell.text.len() <= 1);
        let (bytes, meta) = if simple {
            let packed = retained
                .iter()
                .map(|cell| cell.text.as_bytes().first().copied().unwrap_or(0))
                .collect::<Vec<_>>()
                .into_boxed_slice();
            (packed, Box::default())
        } else {
            pack(retained)
        };
        Self {
            id: 0,
            columns,
            wrapped,
            bytes,
            meta,
            styles: runs(retained),
        }
    }

    pub fn text(&self) -> String {
        let active = self.retained();
        if active == 0 {
            return String::new();
        }
        let mut output = String::with_capacity(active);
        let mut cursor = 0usize;
        let mut skip = false;
        for index in 0..active {
            let (width, slice) = self.entry(index, &mut cursor);
            if std::mem::take(&mut skip) {
                continue;
            }
            skip = width == 2;
            if slice.is_empty() {
                output.push(' ');
            } else {
                output.push_str(slice);
            }
        }
        output
    }

    pub(crate) fn slice(&self, column: u16, width: u16) -> Vec<Cell> {
        let start = usize::from(column);
        let count = usize::from(width);
        let active = self.retained();
        let mut cells = vec![Cell::new(); count];
        if start >= active || count == 0 {
            return cells;
        }
        let limit = (start + count).min(active);
        if self.meta.is_empty() {
            for (slot, &byte) in cells[..limit - start]
                .iter_mut()
                .zip(&self.bytes[start..limit])
            {
                if byte != 0 {
                    slot.text = Text::ascii(byte);
                }
            }
        } else {
            let mut cursor = 0usize;
            for index in 0..limit {
                let (span, slice) = self.entry(index, &mut cursor);
                if index >= start {
                    let slot = &mut cells[index - start];
                    slot.width = span;
                    slot.text = Text::from(slice);
                }
            }
        }
        self.paint(&mut cells, start, limit);
        cells
    }

    pub(crate) fn cost(&self) -> usize {
        let payload = self.bytes.len() + self.meta.len() + std::mem::size_of_val(&*self.styles);
        std::mem::size_of::<Self>() + 16 + payload
    }

    fn retained(&self) -> usize {
        if self.meta.is_empty() {
            self.bytes.len()
        } else {
            self.meta.len()
        }
    }

    fn entry<'a>(&'a self, index: usize, cursor: &mut usize) -> (u8, &'a str) {
        if self.meta.is_empty() {
            let byte = self.bytes[index];
            let slice = if byte == 0 {
                ""
            } else {
                std::str::from_utf8(&self.bytes[index..=index]).unwrap_or("")
            };
            return (1, slice);
        }
        let header = self.meta[index];
        let width = header >> 5;
        let length = usize::from(header & 0x1f);
        let next = *cursor + length;
        let slice = std::str::from_utf8(&self.bytes[*cursor..next]).unwrap_or("");
        *cursor = next;
        (width, slice)
    }

    fn paint(&self, cells: &mut [Cell], start: usize, limit: usize) {
        if self.styles.is_empty() {
            return;
        }
        let mut offset = 0usize;
        for &(span, style) in &*self.styles {
            let end = offset + usize::from(span);
            if end > start && offset < limit {
                let from = offset.max(start) - start;
                let until = end.min(limit) - start;
                for cell in &mut cells[from..until] {
                    cell.style = style;
                }
            }
            offset = end;
            if offset >= limit {
                break;
            }
        }
    }
}

fn pack(cells: &[Cell]) -> (Box<[u8]>, Box<[u8]>) {
    let total: usize = cells.iter().map(|cell| cell.text.len()).sum();
    let mut bytes = Vec::with_capacity(total);
    let mut meta = Vec::with_capacity(cells.len());
    for cell in cells {
        let slice = cell.text.as_bytes();
        bytes.extend_from_slice(slice);
        meta.push((cell.width << 5) | (slice.len() as u8 & 0x1f));
    }
    (bytes.into_boxed_slice(), meta.into_boxed_slice())
}

fn runs(cells: &[Cell]) -> Box<[(u16, Style)]> {
    if cells.iter().all(|cell| cell.style == Style::new()) {
        return Box::default();
    }
    let mut list: Vec<(u16, Style)> = Vec::new();
    for cell in cells {
        if let Some((count, current)) = list.last_mut()
            && *current == cell.style
        {
            *count += 1;
        } else {
            list.push((1, cell.style));
        }
    }
    list.into_boxed_slice()
}
