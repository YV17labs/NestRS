//! `nestrs new <name>` — infer the layout from the tree and scaffold it:
//! a fresh monorepo, or an app inside an existing workspace. Both commit
//! through a transactional `Scaffold`.

mod run;
mod workspace;

pub(crate) use run::{NewOptions, run, run_cargo_check};

pub(crate) use run::{prefix_vars, queue_agent_files, queue_env_files};
