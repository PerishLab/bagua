use crate::{Edge, Failure, Id, Pane, Session, Sizing, Split, Window, World, layout::Tree, valid};
use std::collections::{BTreeMap, BTreeSet};

pub const FORMAT: u16 = 1;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u16,
    pub instance: [u8; 16],
    pub expires: u64,
    pub sessions: Vec<Saved>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior: Option<[Id; 2]>,
    pub name: String,
    pub selected: usize,
    pub header: bool,
    pub edge: Edge,
    pub sizing: Sizing,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    pub windows: Vec<Panel>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub name: String,
    pub automatic: bool,
    pub focus: usize,
    pub layout: Plan,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum Plan {
    Leaf(Leaf),
    Split {
        split: Split,
        #[serde(rename = "first")]
        leading: Box<Self>,
        #[serde(rename = "second")]
        trailing: Box<Self>,
    },
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Keeper {
    pub path: String,
    pub instance: [u8; 16],
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Leaf {
    pub cwd: Option<String>,
    #[serde(default)]
    pub keeper: Option<Keeper>,
}

impl Manifest {
    pub fn capture(
        world: &World,
        instance: [u8; 16],
        expires: u64,
        leaves: &BTreeMap<Id, Leaf>,
    ) -> Self {
        let sessions = world
            .sessions
            .values()
            .map(|session| save(session, leaves))
            .collect();
        Self {
            version: FORMAT,
            instance,
            expires,
            sessions,
        }
    }

    pub fn validate(&self, now: u64) -> Result<(), Failure> {
        if self.version != FORMAT || now > self.expires {
            return Err(Failure::State);
        }
        if self.sessions.len() > 32 {
            return Err(Failure::Capacity);
        }
        let mut names = BTreeSet::new();
        let mut total = 0usize;
        for session in &self.sessions {
            if !valid(&session.name) || !names.insert(session.name.as_str()) {
                return Err(Failure::Name);
            }
            if !session.sizing.geometry().valid() {
                return Err(Failure::Geometry);
            }
            if session.windows.is_empty() || session.windows.len() > 32 {
                return Err(Failure::Capacity);
            }
            if session.selected >= session.windows.len() {
                return Err(Failure::State);
            }
            let mut tabs = BTreeSet::new();
            for tab in &session.windows {
                if !valid(&tab.name) || !tabs.insert(tab.name.as_str()) {
                    return Err(Failure::Name);
                }
                let count = count(&tab.layout)?;
                if tab.focus >= count {
                    return Err(Failure::State);
                }
                total = total.checked_add(count).ok_or(Failure::Capacity)?;
                if total > 32 {
                    return Err(Failure::Capacity);
                }
            }
        }
        Ok(())
    }

    pub fn restore(&self, now: u64) -> Result<(World, BTreeMap<Id, Leaf>), Failure> {
        self.validate(now)?;
        let mut world = World::default();
        let mut leaves = BTreeMap::new();
        let mut next = 1u64;
        for saved in &self.sessions {
            let sid = alloc(&mut next)?;
            let mut windows = BTreeMap::new();
            let mut selected = None;
            for (index, tab) in saved.windows.iter().enumerate() {
                let wid = alloc(&mut next)?;
                if index == saved.selected {
                    selected = Some(wid);
                }
                let mut builder = Builder {
                    next: &mut next,
                    panes: BTreeMap::new(),
                    order: Vec::new(),
                    leaves: &mut leaves,
                };
                let tree = builder.build(&tab.layout)?;
                let focus = *builder.order.get(tab.focus).ok_or(Failure::State)?;
                let window = Window::restored(wid, tab, focus, (tree, builder.panes));
                let canvas = crate::Canvas {
                    geometry: saved.sizing.geometry(),
                    header: saved.header,
                    edge: saved.edge,
                };
                window.placements(canvas)?;
                windows.insert(wid, window);
            }
            let session = Session::restored(sid, saved, windows, selected);
            world.sessions.insert(sid, session);
        }
        world.revision = 1;
        world.seed(next);
        Ok((world, leaves))
    }
}

fn alloc(next: &mut u64) -> Result<Id, Failure> {
    let id = Id::new(*next).ok_or(Failure::Capacity)?;
    *next = next.checked_add(1).ok_or(Failure::Capacity)?;
    Ok(id)
}

fn save(session: &Session, leaves: &BTreeMap<Id, Leaf>) -> Saved {
    let list: Vec<&Window> = session.windows().collect();
    let selected = session
        .selected()
        .and_then(|id| list.iter().position(|w| w.id() == id))
        .unwrap_or(0);
    let windows = list
        .into_iter()
        .map(|window| {
            let mut order = Vec::new();
            let layout = encode(window.tree(), leaves, &mut order);
            let focus = order
                .iter()
                .position(|id| *id == window.focus())
                .unwrap_or(0);
            Panel {
                name: window.name().into(),
                automatic: window.automatic(),
                focus,
                layout,
            }
        })
        .collect();
    Saved {
        prior: session.controller().map(|actor| [session.id(), actor]),
        name: session.name().into(),
        selected,
        header: session.header(),
        edge: session.edge(),
        sizing: session.sizing(),
        origin: session.origin.clone(),
        windows,
    }
}

fn encode(tree: &Tree, leaves: &BTreeMap<Id, Leaf>, order: &mut Vec<Id>) -> Plan {
    match tree {
        Tree::Pane(id) => {
            order.push(*id);
            Plan::Leaf(leaves.get(id).cloned().unwrap_or_default())
        }
        Tree::Split {
            split,
            leading,
            trailing,
        } => Plan::Split {
            split: *split,
            leading: Box::new(encode(leading, leaves, order)),
            trailing: Box::new(encode(trailing, leaves, order)),
        },
    }
}

fn count(plan: &Plan) -> Result<usize, Failure> {
    match plan {
        Plan::Leaf(_) => Ok(1),
        Plan::Split {
            leading, trailing, ..
        } => count(leading)?
            .checked_add(count(trailing)?)
            .ok_or(Failure::Capacity),
    }
}

struct Builder<'a> {
    next: &'a mut u64,
    panes: BTreeMap<Id, Pane>,
    order: Vec<Id>,
    leaves: &'a mut BTreeMap<Id, Leaf>,
}

impl Builder<'_> {
    fn build(&mut self, plan: &Plan) -> Result<Tree, Failure> {
        match plan {
            Plan::Leaf(leaf) => {
                let id = alloc(self.next)?;
                self.panes.insert(id, Pane::new(id));
                self.order.push(id);
                if leaf.cwd.is_some() || leaf.keeper.is_some() {
                    self.leaves.insert(id, leaf.clone());
                }
                Ok(Tree::Pane(id))
            }
            Plan::Split {
                split,
                leading,
                trailing,
            } => Ok(Tree::Split {
                split: *split,
                leading: Box::new(self.build(leading)?),
                trailing: Box::new(self.build(trailing)?),
            }),
        }
    }
}
