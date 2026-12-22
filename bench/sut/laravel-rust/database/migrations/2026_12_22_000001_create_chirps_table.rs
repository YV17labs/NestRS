use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("chirps", |table| {
            table.uuid("id").primary();
            table.text("text");
            table.foreign_uuid("author_id").constrained();
            table.timestamp("created_at");
            table.timestamp("updated_at");
        })
        .await
}
