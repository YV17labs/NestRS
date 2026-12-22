use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("authors", |table| {
            table.uuid("id").primary();
            table.text("username");
            table.timestamp("created_at");
            table.timestamp("updated_at");
        })
        .await
}
