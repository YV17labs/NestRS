use anyhow::Result;
use migrations::Migrator;

#[nest_rs::main]
async fn main() -> Result<()> {
    nest_rs::seaorm::migrate::<Migrator>().await
}
