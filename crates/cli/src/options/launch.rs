#[derive(clap::Args)]
pub(crate) struct Launch {
    #[arg(long, requires = "cwd")]
    pub executable: Option<String>,
    #[arg(long, requires = "executable")]
    pub cwd: Option<String>,
    #[arg(long = "arg", allow_hyphen_values = true, requires = "executable")]
    pub arguments: Vec<String>,
    #[arg(long = "env", requires = "executable")]
    pub environment: Vec<String>,
}
