use nest_rs::seaorm::expose;
use sea_orm::entity::prelude::*;

#[expose(name = "Chirp", timestamps)]
#[sea_orm::model]
#[derive(Clone, Debug, DeriveEntityModel)]
#[sea_orm(table_name = "chirps")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    #[expose]
    pub id: Uuid,
    #[sea_orm(column_type = "Text")]
    #[expose]
    pub text: String,
    #[expose]
    pub author_id: Uuid,
    #[expose]
    pub created_at: DateTimeWithTimeZone,
    #[expose]
    pub updated_at: DateTimeWithTimeZone,
}
