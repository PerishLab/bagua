use super::{App, Row, frame::Frame, row::tone};
use crate::{
    Header, Line, Status,
    template::{Span, Tone},
};
use std::ops::Range;
use terminal::{Color, Style};
use unicode_width::UnicodeWidthStr;
use workspace::Placement;

pub(super) struct Theme {
    pub base: Style,
    pub(super) active: Style,
    inactive: Style,
}

impl Theme {
    pub fn header(header: &Header, active: bool) -> Self {
        let on = style(header.color, header.active, header.highlight, true);
        let off = style(header.color, header.inactive, header.foreground, false);
        Self {
            base: if active { on } else { off },
            active: on,
            inactive: off,
        }
    }
    pub fn status(status: &Status) -> Self {
        let active = style(status.color, status.active, status.highlight, true);
        let inactive = style(status.color, status.inactive, status.foreground, false);
        Self {
            base: inactive,
            active,
            inactive,
        }
    }
    fn tone(&self, tone: Tone) -> Style {
        match tone {
            Tone::Base => self.base,
            Tone::Active => self.active,
            Tone::Inactive => self.inactive,
        }
    }
}

fn style(color: bool, background: u8, foreground: Option<u8>, active: bool) -> Style {
    let mut value = tone(color, background, active);
    if color && let Some(foreground) = foreground {
        value.foreground = Color::Indexed(foreground);
    }
    value
}

fn width(spans: &[Span]) -> u16 {
    spans
        .iter()
        .map(|s| s.text.width())
        .sum::<usize>()
        .min(u16::MAX as usize) as u16
}

fn put(row: &mut Row, span: Range<u16>, spans: &[Span], theme: &Theme) {
    let mut x = span.start;
    for value in spans {
        let next = row.label(x..span.end, &value.text, theme.tone(value.tone));
        row.mark(x..next, value.target);
        x = next;
    }
}

impl App {
    pub(crate) fn trim(&self, pane: workspace::Id, span: Range<u16>) -> Range<u16> {
        let width = span.end.saturating_sub(span.start);
        if width == 0 || self.reading().is_some() {
            return span;
        }
        let Some(badge) = self.badge(pane) else {
            return span;
        };
        let size = (badge.width() + 2).min(usize::from(width)) as u16;
        span.start..span.end.saturating_sub(size)
    }

    pub(super) fn stamp(
        &self,
        row: &mut Row,
        pane: workspace::Id,
        span: Range<u16>,
        style: Style,
    ) -> Range<u16> {
        let body = self.trim(pane, span.clone());
        if body.end < span.end
            && let Some(badge) = self.badge(pane)
        {
            row.label(body.end..span.end, &format!(" {badge} "), style);
        }
        body
    }

    pub(super) fn label(&self, row: &mut Row, place: Placement) -> bool {
        let header = &self.decor.header;
        let Some(template) = &header.template else {
            return false;
        };
        let span = self.span(
            place.frame.x,
            place.frame.x + place.frame.geometry.columns(),
        );
        let theme = Theme::header(header, self.focus() == Some(place.pane));
        if header.border {
            row.label(
                span.clone(),
                &"─".repeat(usize::from(span.end.saturating_sub(span.start))),
                tone(false, 0, false),
            );
        } else {
            row.fill(span.clone(), theme.base);
        }
        let body = self.stamp(row, place.pane, span, theme.active);
        let mut frame = Frame::new(self, Some(place.pane));
        frame.width = usize::from(body.end.saturating_sub(body.start));
        put(row, body, &template.render(&frame), &theme);
        true
    }

    pub(crate) fn bars(&self) -> Vec<Row> {
        let mut rows = match &self.decor.status.layout {
            Some(layout) => {
                let mut rows: Vec<_> = layout.lines.iter().map(|line| self.line(line)).collect();
                let system = self.system();
                if !system.is_empty() {
                    let width = self.viewport.width();
                    let theme = Theme::status(&self.decor.status);
                    let mut row = Row::new(width);
                    let text = if system.width() + 2 <= usize::from(width) {
                        format!(" {system} ")
                    } else {
                        system
                    };
                    let style = if self.alert() {
                        theme.active
                    } else {
                        row.fill(0..width, theme.base);
                        theme.base
                    };
                    row.label(0..width, &text, style);
                    rows[0] = row;
                }
                rows
            }
            None => vec![self.bar()],
        };
        if self.decor.status.separator {
            let mut row = Row::new(self.viewport.width());
            row.label(
                0..self.viewport.width(),
                &"─".repeat(usize::from(self.viewport.width())),
                tone(false, 0, false),
            );
            if self.decor.status.inset() > 0 {
                rows.push(row);
            } else {
                rows.insert(0, row);
            }
        }
        rows
    }

    fn line(&self, line: &Line) -> Row {
        let width = self.viewport.width();
        let theme = Theme::status(&self.decor.status);
        let mut frame = Frame::new(self, None);
        let right = line.right.render(&frame);
        let end = width.saturating_sub(self::width(&right));
        frame.width = usize::from(end);
        let center = line.center.render(&frame);
        let start = (width.saturating_sub(self::width(&center)) / 2)
            .min(end.saturating_sub(self::width(&center)));
        let limit = if center.is_empty() { end } else { start };
        frame.width = usize::from(limit);
        let left = line.left.render(&frame);
        let mut row = Row::new(width);
        if line.fill {
            row.fill(0..width, theme.base);
        }
        put(&mut row, 0..limit, &left, &theme);
        put(&mut row, start..end, &center, &theme);
        put(&mut row, end..width, &right, &theme);
        row
    }

    fn headed(&self) -> bool {
        self.session().is_some_and(workspace::Session::header) && self.reading().is_none()
    }

    fn alert(&self) -> bool {
        [
            self.urgent,
            self.recovering,
            self.reconnecting,
            self.leader.is_some(),
            self.drift,
            self.isolated,
            self.reading().is_some(),
            !self.headed() && self.local(),
        ]
        .into_iter()
        .any(std::convert::identity)
    }

    fn system(&self) -> String {
        let mut values = Vec::new();
        let mode = self.mode();
        if self.headed() {
            if !self.controller() {
                values.push("Observe".into());
            }
            if self.reconnecting {
                values.push("Reconnecting".into());
            } else if self.recovering {
                values.push("Recovering".into());
            }
        } else {
            if !self.controller() && !mode.starts_with("Observe") {
                values.push("Observe".into());
            }
            if mode != "Live" {
                values.push(mode);
            }
        }
        if let Some(prefix) = &self.leader {
            values.push(format!("{prefix}: prefix pending"));
        }
        if !self.notice.is_empty() {
            values.push(self.notice.clone());
        }
        if self.drift {
            let tag = if self.qualified {
                "[host-drift]"
            } else {
                "[unqualified-drift]"
            };
            values.push(tag.into());
        }
        if self.isolated {
            values.push("[session-0]".into());
        }
        values.join(" | ")
    }
}
