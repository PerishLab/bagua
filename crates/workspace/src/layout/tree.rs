use crate::{Canvas, Failure, Geometry, Id, Placement, Rect, Split};

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tree {
    Pane(Id),
    Split {
        split: Split,
        #[serde(rename = "first")]
        leading: Box<Self>,
        #[serde(rename = "second")]
        trailing: Box<Self>,
    },
}

impl Tree {
    pub fn insert(&mut self, pane: Id, next: Id, split: Split) -> bool {
        match self {
            Self::Pane(id) if *id == pane => {
                *self = Self::Split {
                    split,
                    leading: Box::new(Self::Pane(pane)),
                    trailing: Box::new(Self::Pane(next)),
                };
                true
            }
            Self::Pane(_) => false,
            Self::Split {
                leading, trailing, ..
            } => leading.insert(pane, next, split) || trailing.insert(pane, next, split),
        }
    }

    pub fn contains(&self, pane: Id) -> bool {
        match self {
            Self::Pane(id) => *id == pane,
            Self::Split {
                leading, trailing, ..
            } => leading.contains(pane) || trailing.contains(pane),
        }
    }

    pub fn remove(&self, pane: Id) -> Option<Self> {
        match self {
            Self::Pane(id) => (*id != pane).then_some(self.clone()),
            Self::Split {
                split,
                leading,
                trailing,
            } => match (leading.remove(pane), trailing.remove(pane)) {
                (Some(leading), Some(trailing)) => Some(Self::Split {
                    split: *split,
                    leading: Box::new(leading),
                    trailing: Box::new(trailing),
                }),
                (leading, trailing) => leading.or(trailing),
            },
        }
    }

    pub fn depth(&self) -> usize {
        match self {
            Self::Pane(_) => 1,
            Self::Split {
                leading, trailing, ..
            } => 1 + leading.depth().max(trailing.depth()),
        }
    }

    pub fn placements(&self, canvas: Canvas) -> Result<Vec<Placement>, Failure> {
        let geometry = canvas.geometry;
        if !geometry.valid() {
            return Err(Failure::Geometry);
        }
        let mut placements = Vec::new();
        self.collect(
            Rect {
                x: 0,
                y: 0,
                geometry,
            },
            &mut placements,
            canvas,
        )?;
        Ok(placements)
    }

    fn collect(
        &self,
        rect: Rect,
        output: &mut Vec<Placement>,
        canvas: Canvas,
    ) -> Result<(), Failure> {
        match self {
            Self::Pane(pane) => {
                let inset = u16::from(canvas.header);
                let top = if canvas.edge == crate::Edge::Top {
                    inset
                } else {
                    0
                };
                let height = rect
                    .geometry
                    .rows()
                    .checked_sub(inset)
                    .ok_or(Failure::Geometry)?;
                let geometry =
                    Geometry::new(rect.geometry.columns(), height).ok_or(Failure::Geometry)?;
                output.push(Placement {
                    pane: *pane,
                    frame: rect,
                    rect: Rect {
                        y: rect.y + top,
                        geometry,
                        ..rect
                    },
                });
            }
            Self::Split {
                split,
                leading,
                trailing,
            } => {
                let (left, right) = rect.split(*split)?;
                leading.collect(left, output, canvas)?;
                trailing.collect(right, output, canvas)?;
            }
        }
        Ok(())
    }
}
