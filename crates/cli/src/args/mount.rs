use protocol::{
    Command, Failure,
    wire::mount::{Action, Location, Origin, Scope, Source},
};

#[derive(clap::Args)]
pub(crate) struct Mount {
    pane: u64,
    #[arg(long, help = "Host instance from status (JSON array or 32 hex digits)")]
    instance: String,
    #[command(subcommand)]
    operation: Operation,
}

#[derive(clap::Subcommand)]
enum Operation {
    Show,
    Bind {
        generation: u64,
        provider: String,
        runtime: String,
        namespace: String,
        session: String,
    },
    Clear {
        generation: u64,
    },
    Read {
        generation: u64,
        #[arg(default_value = "root")]
        page: String,
        cursor: Option<String>,
    },
}

impl Mount {
    pub fn command(&self) -> Result<Command, Failure> {
        let instance = instance(&self.instance).ok_or(Failure::Identity)?;
        let pane = Command::identity(self.pane)?;
        let (generation, action) = match &self.operation {
            Operation::Show => (0, Action::Show),
            Operation::Clear { generation } => (*generation, Action::Select(None)),
            Operation::Read {
                generation,
                page,
                cursor,
            } => (
                *generation,
                Action::Read(Location {
                    page: page.clone(),
                    cursor: cursor.clone(),
                }),
            ),
            Operation::Bind {
                generation,
                provider,
                runtime,
                namespace,
                session,
            } => (
                *generation,
                Action::Select(Some(Source {
                    provider: provider.clone(),
                    origin: Origin {
                        runtime: runtime.clone(),
                        namespace: namespace.clone(),
                        session: session.clone(),
                    },
                })),
            ),
        };
        Ok(Command::Mount {
            scope: Scope {
                instance,
                pane,
                generation,
            },
            action,
        })
    }
}

fn instance(text: &str) -> Option<[u8; 16]> {
    if let Ok(bytes) = serde_json::from_str(text) {
        return Some(bytes);
    }
    if text.len() != 32 || !text.is_ascii() {
        return None;
    }
    let mut bytes = [0; 16];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}
