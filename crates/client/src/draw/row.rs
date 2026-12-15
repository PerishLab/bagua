use std::{fmt::Write, ops::Range};
use terminal::{Cell, Color, Style, Text};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(crate) struct Row {
    cells: Vec<Cell>,
    links: Vec<Option<String>>,
    targets: Vec<Option<workspace::Id>>,
}

pub(super) fn tone(color: bool, index: u8, active: bool) -> Style {
    let background = if color {
        Color::Indexed(index)
    } else {
        Color::Default
    };
    let mut style = Style::with(Color::Default, background);
    style.emphasize(active);
    style.invert(!color && active);
    style
}

impl Row {
    pub fn new(width: u16) -> Self {
        Self {
            cells: vec![
                Cell {
                    text: Text::new(),
                    width: 1,
                    style: tone(false, 0, false),
                    link: None,
                };
                usize::from(width)
            ],
            links: vec![None; usize::from(width)],
            targets: vec![None; usize::from(width)],
        }
    }

    pub fn fill(&mut self, range: Range<u16>, style: Style) {
        for x in range {
            if let Some(cell) = self.cells.get_mut(usize::from(x)) {
                *cell = Cell {
                    text: Text::new(),
                    width: 1,
                    style,
                    link: None,
                };
                self.links[usize::from(x)] = None;
                self.targets[usize::from(x)] = None;
            }
        }
    }

    pub fn mark(&mut self, range: Range<u16>, target: Option<workspace::Id>) {
        for x in range {
            if let Some(slot) = self.targets.get_mut(usize::from(x)) {
                *slot = target;
            }
        }
    }

    pub fn target(&self, column: u16) -> Option<workspace::Id> {
        self.targets.get(usize::from(column)).copied().flatten()
    }

    pub fn label(&mut self, range: Range<u16>, text: &str, style: Style) -> u16 {
        let mut x = range.start;
        let mut last = None;
        for c in text.chars() {
            let c = if c.is_control() { '?' } else { c };
            let size = UnicodeWidthChar::width(c).unwrap_or(0) as u16;
            if size == 0 {
                if let Some(index) = last {
                    self.combine(index, c);
                }
                continue;
            }
            if x + size > range.end || usize::from(x + size) > self.cells.len() {
                break;
            }
            self.cells[usize::from(x)] = Cell {
                text: Text::from(c),
                width: size as u8,
                style,
                link: None,
            };
            self.links[usize::from(x)] = None;
            last = Some(usize::from(x));
            if size == 2 {
                self.cells[usize::from(x + 1)] = Cell {
                    text: Text::new(),
                    width: 0,
                    style,
                    link: None,
                };
                self.links[usize::from(x + 1)] = None;
            }
            x += size;
        }
        x
    }

    fn combine(&mut self, index: usize, value: char) {
        let _ = self.cells[index].text.push(value);
    }

    pub fn put(&mut self, index: u16, mut cell: Cell, mut uri: Option<String>) {
        let index = usize::from(index);
        if index >= self.cells.len() {
            return;
        }
        match cell.width {
            0 if index == 0 || self.cells[index - 1].width != 2 => {
                cell.width = 1;
                cell.text.clear();
                uri = None;
            }
            2 if index + 1 == self.cells.len() => {
                cell.width = 1;
                cell.text.clear();
                uri = None;
            }
            _ => {}
        }
        cell.link = None;
        self.cells[index] = cell;
        self.links[index] = uri;
    }

    pub fn encode(&self) -> String {
        render(&self.cells, |index, _| self.links[index].as_deref())
    }
}

pub(super) fn encode(cells: &[Cell], links: &[String]) -> String {
    render(cells, |_, cell| {
        cell.link
            .and_then(|slot| links.get(usize::from(slot.get() - 1)))
            .map(String::as_str)
    })
}

fn blank(cell: &Cell, linked: bool) -> bool {
    if linked || cell.width != 1 || cell.style != Style::default() {
        return false;
    }
    cell.text.is_empty() || cell.text.view() == " "
}

fn render<'a>(cells: &[Cell], mut link: impl FnMut(usize, &Cell) -> Option<&'a str>) -> String {
    let mut trimmed = cells.len();
    while trimmed > 0 {
        let index = trimmed - 1;
        let cell = &cells[index];
        if blank(cell, link(index, cell).is_some()) {
            trimmed -= 1;
        } else {
            break;
        }
    }
    let limit = if cells.len() - trimmed >= 3 {
        trimmed
    } else {
        cells.len()
    };
    let mut output = String::with_capacity(limit + 16);
    let mut previous = Style::default();
    let mut active: Option<&str> = None;
    for (index, cell) in cells[..limit].iter().enumerate() {
        if cell.width == 0 {
            continue;
        }
        let next = link(index, cell);
        if active != next {
            if active.is_some() {
                output.push_str("\x1b]8;;\x1b\\");
            }
            if let Some(uri) = next {
                write!(output, "\x1b]8;;{uri}\x1b\\").unwrap();
            }
            active = next;
        }
        if previous != cell.style {
            sgr(&mut output, previous, cell.style);
            previous = cell.style;
        }
        match (
            cell.text.is_empty(),
            UnicodeWidthStr::width(cell.text.view()) == usize::from(cell.width),
        ) {
            (false, true) => output.push_str(&cell.text),
            _ if cell.width == 2 => output.push_str("  "),
            _ => output.push(' '),
        }
    }
    if active.is_some() {
        output.push_str("\x1b]8;;\x1b\\");
    }
    if limit < cells.len() {
        if previous != Style::default() {
            output.push_str("\x1b[0m");
        }
        output.push_str("\x1b[K");
    }
    output
}

fn emit(output: &mut String, first: &mut bool, code: &str) {
    if !*first {
        output.push(';');
    }
    output.push_str(code);
    *first = false;
}

fn color(output: &mut String, first: &mut bool, codes: (u8, u8), value: Color) {
    if !*first {
        output.push(';');
    }
    let (prefix, reset) = codes;
    match value {
        Color::Default => write!(output, "{reset}").unwrap(),
        Color::Indexed(index) => write!(output, "{prefix};5;{index}").unwrap(),
        Color::Rgb(r, g, b) => write!(output, "{prefix};2;{r};{g};{b}").unwrap(),
    }
    *first = false;
}

fn cleared(previous: Style, next: Style) -> bool {
    if previous.bold() && !next.bold() {
        return true;
    }
    previous.dim() && !next.dim()
}

fn sgr(output: &mut String, previous: Style, next: Style) {
    if next == Style::default() {
        output.push_str("\x1b[0m");
        return;
    }
    output.push_str("\x1b[");
    let mut first = true;
    if cleared(previous, next) {
        emit(output, &mut first, "22");
        if next.bold() {
            emit(output, &mut first, "1");
        }
        if next.dim() {
            emit(output, &mut first, "2");
        }
    } else {
        if !previous.bold() && next.bold() {
            emit(output, &mut first, "1");
        }
        if !previous.dim() && next.dim() {
            emit(output, &mut first, "2");
        }
    }
    if previous.italic() != next.italic() {
        emit(output, &mut first, if next.italic() { "3" } else { "23" });
    }
    if previous.underline() != next.underline() {
        emit(
            output,
            &mut first,
            if next.underline() { "4" } else { "24" },
        );
    }
    if previous.inverse() != next.inverse() {
        emit(output, &mut first, if next.inverse() { "7" } else { "27" });
    }
    if previous.foreground() != next.foreground() {
        color(output, &mut first, (38, 39), next.foreground());
    }
    if previous.background() != next.background() {
        color(output, &mut first, (48, 49), next.background());
    }
    output.push('m');
}
